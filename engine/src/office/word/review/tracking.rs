//! Track the unchanged intervals of a paragraph. Everything in a gap was
//! deleted from the original and/or inserted into the visible text. Typing
//! never opens the ZIP, and undo can share the unmodified baseline.
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

const UNSAFE: &str = "仅普通正文支持记录修订。含对象、表格、分页符或原修订的段落已保留";

pub(in crate::office::word) fn allows(p: Node) -> bool {
    p.lookup_namespace_uri(Some("w")) == Some(W)
        && p.children().all(|r| {
            if !r.is_element() {
                return r.is_text() && r.text().is_none_or(|s| s.trim().is_empty());
            }
            r.tag_name().namespace() == Some(W)
                && (tag(r, "pPr")
                    || (tag(r, "r")
                        && r.children().filter(Node::is_element).all(|n| {
                            n.tag_name().namespace() == Some(W)
                                && matches!(n.tag_name().name(), "rPr" | "t" | "cr" | "tab" | "br")
                                && (!tag(n, "br")
                                    || attr(n, "type").is_none_or(|s| s == "textWrapping"))
                        })))
        })
}

#[derive(Clone, Copy)]
struct Kept {
    old: usize,
    now: usize,
    len: usize,
}
#[derive(Clone)]
pub(in crate::office::word) struct Pending {
    before: Arc<Paragraph>,
    kept: Vec<Kept>,
    original_len: usize,
    date: String,
    author: String,
}
fn timestamp() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let (year, month, day) = crate::office::calendar_date((seconds / 86400) as i64);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60
    )
}

impl Pending {
    fn edit(&mut self, head: usize, tail: usize, old: usize, new: usize) {
        let mut kept = Vec::with_capacity(self.kept.len() + 1);
        let mut keep = |k: Kept| {
            if k.len == 0 {
                return;
            }
            if let Some(last) = kept.last_mut() {
                let last: &mut Kept = last;
                if last.now + last.len == k.now && last.old + last.len == k.old {
                    last.len += k.len;
                    return;
                }
            }
            kept.push(k);
        };
        for &k in &self.kept {
            if k.now < head {
                keep(Kept {
                    len: k.len.min(head - k.now),
                    ..k
                });
            }
            let end = k.now + k.len;
            if end > old - tail {
                let len = k.len.min(end - (old - tail));
                keep(Kept {
                    old: k.old + k.len - len,
                    now: new - (old - end) - len,
                    len,
                });
            }
        }
        self.kept = kept;
    }

    fn changes(&self, end: usize) -> impl Iterator<Item = (Range<usize>, Range<usize>)> {
        let (mut old, mut now) = (0, 0);
        self.kept
            .iter()
            .copied()
            .chain([Kept {
                old: self.original_len,
                now: end,
                len: 0,
            }])
            .map(move |k| {
                let change = (old..k.old, now..k.now);
                old = k.old + k.len;
                now = k.now + k.len;
                change
            })
            .filter(|(old, now)| !old.is_empty() || !now.is_empty())
    }
}

impl Paragraph {
    pub(in crate::office::word) fn before_tracking(&self) -> &Self {
        self.pending.as_ref().map_or(self, |p| &p.before)
    }
    pub fn can_record(&self) -> bool {
        self.pending.is_some()
            || (self.trackable
                && self.simple
                && !self.toc
                && self.cell.is_none()
                && self.section_end.is_none()
                && self.marks.is_none()
                && self.page_splits.is_empty()
                && self.drawings.is_empty()
                && self.images.is_empty()
                && self.floating.is_empty())
    }
    /// Called after a committed text event. IME preedit stays in the field.
    /// Anchor equal-letter insertions to the caret, not to the end of the run.
    pub fn record_edit(&mut self, previous: String, caret: usize, author: &str) -> Result<()> {
        if self.text == previous {
            return Ok(());
        }
        if self.text.chars().any(|c| {
            matches!(c, '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}')
                && !matches!(c, '\n' | '\r' | '\t')
        }) {
            self.text = previous;
            bail!("输入含文档不支持的控制字符，已保留原文");
        }
        if !self.can_record() {
            self.text = previous;
            bail!(UNSAFE);
        }
        if let Some(pending) = &self.pending
            && self.text == pending.before.text
        {
            *self = (*pending.before).clone();
            return Ok(());
        }
        let (old, new) = (previous.chars().count(), self.text.chars().count());
        let (mut head, mut tail) = rich::difference(&previous, &self.text);
        let after = new.saturating_sub(caret);
        if after > tail
            && after <= old
            && self
                .text
                .chars()
                .rev()
                .take(after)
                .eq(previous.chars().rev().take(after))
        {
            head = head.min(old.min(new) - after);
            tail = after;
        }
        if self.pending.is_none() {
            let mut base = self.clone();
            base.text = previous;
            self.pending = Some(Arc::new(Pending {
                before: Arc::new(base),
                kept: vec![Kept {
                    old: 0,
                    now: 0,
                    len: old,
                }],
                original_len: old,
                date: timestamp(),
                author: author
                    .trim()
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(48)
                    .collect(),
            }));
            self.simple = false;
        }
        self.reflow_range(head, tail, old, new);
        let pending = Arc::make_mut(self.pending.as_mut().expect("tracking started above"));
        pending.edit(head, tail, old, new);
        let mut marks = vec![];
        for (removed, added) in pending.changes(new) {
            if !removed.is_empty() {
                marks.push(Mark {
                    range: added.start..added.start,
                    kind: MarkKind::Revision(RevisionKind::Delete),
                });
            }
            if !added.is_empty() {
                marks.push(Mark {
                    range: added,
                    kind: MarkKind::Revision(RevisionKind::Insert),
                });
            }
        }
        self.marks = Some(marks.into());
        Ok(())
    }
}

fn offsets(s: &str) -> Vec<usize> {
    s.char_indices().map(|(i, _)| i).chain([s.len()]).collect()
}

impl Pending {
    fn xml(&self, p: Node, line: &Paragraph, next: &mut u32) -> Result<String> {
        ensure!(
            allows(p) && pieces(p).map(piece).collect::<String>() == self.before.text,
            "{UNSAFE}"
        );
        let before = offsets(&self.before.text);
        let after = offsets(&line.text);
        let mut len = 0;
        let runs: Vec<_> = p
            .children()
            .filter(|&n| tag(n, "r"))
            .map(|r| {
                let start = len;
                len += pieces(r).map(|n| piece(n).chars().count()).sum::<usize>();
                (start..len, r)
            })
            .collect();
        ensure!(len == self.original_len, "修订原文长度发生变化");
        let emit = |range: Range<usize>, deleted: bool| {
            let mut out = String::new();
            for (span, r) in &runs[runs.partition_point(|(s, _)| s.end <= range.start)..] {
                if span.start >= range.end {
                    break;
                }
                if !deleted && range.start <= span.start && span.end <= range.end {
                    out.push_str(raw(*r));
                } else {
                    let text = &self.before.text
                        [before[span.start.max(range.start)]..before[span.end.min(range.end)]];
                    let props = child(*r, "rPr").map_or("", raw);
                    let body = named_text_nodes(text, if deleted { "delText" } else { "t" });
                    out.push_str(&wrap(*r, &format!("{props}{body}")));
                }
            }
            out
        };
        let mut record = |kind: &str, runs: String| -> Result<String> {
            *next = next.checked_add(1).context("修订编号已用尽")?;
            Ok(format!(
                r#"<w:{kind} w:id="{next}" w:author="{}" w:date="{}">{runs}</w:{kind}>"#,
                esc(if self.author.is_empty() {
                    "轻办"
                } else {
                    &self.author
                }),
                self.date
            ))
        };
        let mut out = child(p, "pPr").map_or_else(String::new, |n| raw(n).to_owned());
        let mut at = 0;
        for (removed, added) in self.changes(after.len() - 1) {
            out.push_str(&emit(at..removed.start, false));
            if !removed.is_empty() {
                out.push_str(&record("del", emit(removed.clone(), true))?);
            }
            if !added.is_empty() {
                let source = runs
                    .get(runs.partition_point(|(s, _)| s.end <= removed.start))
                    .or_else(|| runs.last())
                    .map(|(s, r)| (*r, &*self.before, s.start, s.end));
                let mark = typing_props(p).map(|n| (n, self.before.style.font));
                out.push_str(&record(
                    "ins",
                    line.rendered_runs(source, mark, added, &after),
                )?);
            }
            at = removed.end;
        }
        out.push_str(&emit(at..len, false));
        Ok(wrap(p, &out))
    }
}

pub(in crate::office::word) fn write(xml: &str, lines: &[Paragraph]) -> Result<String> {
    let doc = Document::parse(xml)?;
    let body = child(doc.root_element(), "body").context(UNSAFE)?;
    let mut next = body
        .descendants()
        .filter_map(|n| n.attribute((W, "id"))?.parse::<u32>().ok())
        .max()
        .unwrap_or(0);
    let mut changes = Vec::new();
    for (p, line) in body_paragraphs(body).zip(lines) {
        if let Some(pending) = &line.pending {
            changes.push((p.range(), pending.xml(p, line, &mut next)?));
        }
    }
    ensure!(
        changes.len() == lines.iter().filter(|p| p.pending.is_some()).count(),
        "{UNSAFE}"
    );
    let result = patch(xml, changes)?;
    let doc = Document::parse(&result)?;
    let body = child(doc.root_element(), "body").context(UNSAFE)?;
    {
        let mut paragraphs = body_paragraphs(body);
        for line in lines {
            let p = paragraphs.next().context(UNSAFE)?;
            if line.pending.is_some() {
                ensure!(
                    pieces(p).map(piece).collect::<String>() == line.text,
                    "修订校验失败，已保留原文档"
                );
            }
        }
        ensure!(paragraphs.next().is_none(), "{UNSAFE}");
    }
    Ok(result)
}
