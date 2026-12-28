use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MarkKind {
    Link,
    Comment,
    Revision(RevisionKind),
}
#[derive(Clone)]
pub struct Mark {
    pub range: Range<usize>,
    pub kind: MarkKind,
}
pub(super) fn anchors<'a>(p: Node<'a, 'a>) -> Vec<(Node<'a, 'a>, Range<usize>)> {
    let mut out = Vec::new();
    if !raw(p).contains("hyperlink")
        && !["ins", "del", "moveFrom", "moveTo", "PrChange"]
            .iter()
            .any(|s| raw(p).contains(s))
        && !raw(p).contains("bookmarkStart")
        && !raw(p).contains("comment")
    {
        return out;
    }
    let mut runs = pieces(p).peekable();
    let mut at = 0;
    for n in p.descendants().filter(|n| {
        n.is_element()
            && n.tag_name().namespace() == Some(W)
            && (revisions::kind(*n).is_some()
                || matches!(
                    n.tag_name().name(),
                    "hyperlink"
                        | "commentRangeStart"
                        | "commentRangeEnd"
                        | "commentReference"
                        | "bookmarkStart"
                ))
            && !n.ancestors().skip(1).take_while(|&a| a != p).any(|a| {
                matches!(
                    a.tag_name().name(),
                    "del" | "txbxContent" | "drawing" | "pict"
                )
            })
    }) {
        while let Some(t) = runs.next_if(|t| t.range().start < n.range().start) {
            at += piece(t).chars().count();
        }
        let end = if matches!(
            n.tag_name().name(),
            "hyperlink" | "ins" | "moveFrom" | "moveTo"
        ) {
            at + pieces(n).map(|t| piece(t).chars().count()).sum::<usize>()
        } else {
            at
        };
        out.push((n, at..end));
    }
    out
}

impl Paragraph {
    pub(in crate::office::word) fn read_marks(&mut self, p: Node) {
        let mut out = Vec::new();
        let mut notes = HashMap::new();
        for (el, r) in anchors(p) {
            if let Some(kind) = revisions::kind(el) {
                out.push(Mark {
                    range: r,
                    kind: MarkKind::Revision(kind),
                });
            } else if tag(el, "hyperlink") {
                out.push(Mark {
                    range: r,
                    kind: MarkKind::Link,
                });
            } else if let Some(id) = attr(el, "id") {
                if tag(el, "commentRangeStart") {
                    notes.insert(id, out.len());
                    out.push(Mark {
                        range: r,
                        kind: MarkKind::Comment,
                    });
                } else if tag(el, "commentRangeEnd")
                    && let Some(&i) = notes.get(id)
                {
                    out[i].range.end = r.end;
                } else if tag(el, "commentReference") && !notes.contains_key(id) {
                    out.push(Mark {
                        range: r,
                        kind: MarkKind::Comment,
                    });
                }
            }
        }
        if !out.is_empty() {
            self.marks = Some(Arc::from(out));
        }
    }
    pub fn review_marks(&self) -> &[Mark] {
        self.marks.as_deref().unwrap_or_default()
    }
}

pub(super) fn paragraph_at<'a>(body: Node<'a, 'a>, span: TextSpan) -> Result<Node<'a, 'a>> {
    ensure!(
        span.start.0 == span.end.0 && span.start <= span.end,
        "请在同一段落或单元格内选择文字"
    );
    let p = body_paragraphs(body)
        .nth(span.start.0)
        .context("所选段落已变化")?;
    ensure!(
        p.parent().is_some_and(|n| tag(n, "body") || tag(n, "tc"))
            && !p
                .ancestors()
                .any(|n| matches!(n.tag_name().name(), "sdt" | "ins" | "del"))
            && !p.descendants().any(|n| matches!(
                n.tag_name().name(),
                "fldChar"
                    | "instrText"
                    | "sectPrChange"
                    | "pPrChange"
                    | "rPrChange"
                    | "ins"
                    | "del"
                    | "moveFrom"
                    | "moveTo"
            )),
        "本段含域、修订或受保护内容，暂不修改"
    );
    Ok(p)
}

// Only split the two boundary runs. Fully selected runs stay byte-for-byte
// intact, and no paragraph, revision or relationship is ever duplicated.
pub(super) fn mark_range(body: Node, span: TextSpan, start: &str, end: &str) -> Result<Splices> {
    let p = paragraph_at(body, span)?;
    let a = span.start.1;
    let b = span.end.1;
    let mut at = 0;
    let mut first = None;
    let mut last = 0;
    let mut marked = String::new();
    let mut before = String::new();
    let mut after = String::new();
    let mut runs = pieces(p).peekable();
    for n in p.children().filter(Node::is_element) {
        if tag(n, "pPr") {
            continue;
        }
        let from = at;
        while let Some(t) = runs.next_if(|t| t.range().start < n.range().end) {
            at += piece(t).chars().count();
        }
        if a == b && a == from {
            let pos = n.range().start;
            return Ok(vec![(pos..pos, format!("{start}{end}"))]);
        }
        if from >= b {
            break;
        }
        if at <= a {
            continue;
        }
        ensure!(
            tag(n, "r")
                && n.tag_name().namespace() == Some(W)
                && n.children()
                    .filter(Node::is_element)
                    .all(|t| t.tag_name().namespace() == Some(W)
                        && matches!(t.tag_name().name(), "rPr" | "t")),
            "选区穿过链接、批注、对象或换行，请缩小选区"
        );
        if first.is_some() {
            ensure!(n.range().start >= last, "无法定位选区");
            let gap = &n.document().input_text()[last..n.range().start];
            ensure!(gap.trim().is_empty(), "选区含有其他标记");
            marked.push_str(gap);
        }
        first.get_or_insert(n.range().start);
        last = n.range().end;
        if a <= from && at <= b {
            marked.push_str(raw(n));
            continue;
        }
        let text = n
            .children()
            .filter(|&t| tag(t, "t"))
            .map(piece)
            .collect::<String>();
        let chars: Vec<_> = text.chars().collect();
        ensure!(chars.len() == at - from, "无法定位文字");
        let part = |r: Range<usize>| {
            if r.is_empty() {
                return String::new();
            }
            let s = chars[r].iter().collect::<String>();
            let props = child(n, "rPr").map_or("", raw);
            wrap(n, &format!("{props}{}", text_nodes(&s)))
        };
        let left = a.saturating_sub(from);
        let right = b.min(at) - from;
        before.push_str(&part(0..left));
        marked.push_str(&part(left..right));
        after.push_str(&part(right..chars.len()));
    }
    if let Some(first) = first {
        ensure!(b <= at, "所选文字已变化");
        return Ok(vec![(
            first..last,
            format!("{before}{start}{marked}{end}{after}"),
        )]);
    }
    ensure!(a == b && at == a, "请选择有效文字");
    if raw(p).ends_with("/>") {
        return Ok(vec![(p.range(), wrap(p, &format!("{start}{end}")))]);
    }
    let pos = p.range().start + raw(p).rfind("</").context("段落结构不完整")?;
    Ok(vec![(pos..pos, format!("{start}{end}"))])
}

impl Paragraph {
    pub(in crate::office::word) fn shift_marks(
        &mut self,
        head: usize,
        tail: usize,
        old: usize,
        new: usize,
    ) {
        let Some(marks) = &mut self.marks else { return };
        let shift = |at: usize| {
            if at < head || (at == head && old - tail != head) {
                at
            } else if at >= old - tail {
                new - old.saturating_sub(at)
            } else {
                new - tail
            }
        };
        for mark in Arc::make_mut(marks) {
            mark.range = shift(mark.range.start)..shift(mark.range.end);
        }
    }
}
