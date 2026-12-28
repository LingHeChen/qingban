//! Resolve a tracked text change by removing just its revision wrapper, or
//! the wrapper and its payload. All unrelated runs remain byte-for-byte intact.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevisionKind {
    Insert,
    Delete,
    Move,
    Format,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Revision {
    pub kind: RevisionKind,
    pub span: TextSpan,
    pub author: String,
    pub date: String,
    pub text: String,
    pub editable: bool,
    node: Range<usize>,
    id: String,
}
pub(super) fn kind(n: Node) -> Option<RevisionKind> {
    use RevisionKind::*;
    (n.tag_name().namespace() == Some(W)).then_some(())?;
    Some(match n.tag_name().name() {
        "ins" => Insert,
        "del" => Delete,
        "moveFrom" | "moveTo" => Move,
        "pPrChange" | "rPrChange" | "sectPrChange" | "trPrChange" | "tcPrChange"
        | "tblPrChange" | "tblGridChange" | "cellIns" | "cellDel" | "cellMerge" => Format,
        _ => return None,
    })
}
pub(super) fn supported(p: Node) -> bool {
    p.parent().is_some_and(|n| tag(n, "body") || tag(n, "tc"))
        && !p.ancestors().skip(1).any(|n| {
            matches!(
                n.tag_name().name(),
                "sdt" | "ins" | "del" | "moveFrom" | "moveTo" | "customXml"
            )
        })
        && !p.descendants().any(|n| {
            (kind(n).is_some() && n.parent() != Some(p))
                || matches!(
                    n.tag_name().name(),
                    "hyperlink"
                        | "sdt"
                        | "fldSimple"
                        | "fldChar"
                        | "instrText"
                        | "commentRangeStart"
                        | "commentRangeEnd"
                        | "commentReference"
                        | "bookmarkStart"
                        | "bookmarkEnd"
                        | "sectPr"
                        | "pPrChange"
                        | "rPrChange"
                        | "moveFrom"
                        | "moveTo"
                        | "drawing"
                        | "object"
                        | "pict"
                        | "footnoteReference"
                        | "endnoteReference"
                )
        })
}
fn simple(n: Node, ty: RevisionKind) -> bool {
    if !matches!(ty, RevisionKind::Insert | RevisionKind::Delete)
        || !n.parent().is_some_and(word_paragraph)
        || opening(n).contains("xmlns")
        || n.attribute((W, "id")).is_none()
    {
        return false;
    }
    let text = if ty == RevisionKind::Insert {
        "t"
    } else {
        "delText"
    };
    n.children().all(|r| {
        if !r.is_element() {
            return r.is_text() && r.text().is_none_or(|s| s.trim().is_empty());
        }
        r.tag_name().namespace() == Some(W)
            && tag(r, "r")
            && r.children().filter(Node::is_element).all(|c| {
                c.tag_name().namespace() == Some(W)
                    && (tag(c, "rPr")
                        || (tag(c, text) && !c.children().any(|n| n.is_element()))
                        || tag(c, "tab")
                        || tag(c, "cr")
                        || (tag(c, "br") && attr(c, "type").is_none_or(|v| v == "textWrapping")))
            })
    })
}
impl Revision {
    pub(super) fn read(n: Node, kind: RevisionKind, span: TextSpan, safe: bool) -> Self {
        let text = n
            .descendants()
            .filter(|t| {
                t.is_element()
                    && t.tag_name().namespace() == Some(W)
                    && matches!(t.tag_name().name(), "t" | "delText" | "tab" | "br" | "cr")
                    && t.parent().is_some_and(|r| tag(r, "r"))
            })
            .map(piece)
            .collect::<String>();
        let editable = safe && !text.is_empty() && simple(n, kind);
        Self {
            kind,
            span,
            text,
            author: attr(n, "author").unwrap_or_default().into(),
            date: attr(n, "date").unwrap_or_default().into(),
            editable,
            node: n.range(),
            id: attr(n, "id").unwrap_or_default().into(),
        }
    }
}
fn restore(deleted: Node) -> Result<String> {
    let mut changes = vec![];
    let start = deleted.range().start;
    for n in deleted.descendants().filter(|&n| tag(n, "delText")) {
        let at = n.range().start - start;
        let name = qname(n);
        let prefix = name
            .strip_suffix("delText")
            .context("删除文字格式不受支持")?;
        let tag = format!("{prefix}t");
        changes.push((at + 1..at + 1 + name.len(), tag.clone()));
        if let Some(end) = raw(n).rfind("</") {
            changes.push((at + end + 2..at + end + 2 + name.len(), tag));
        }
    }
    let wrapped = patch(raw(deleted), changes)?;
    let begin = wrapped.find('>').context("删除文字缺少开始标记")? + 1;
    let end = wrapped.rfind("</").context("删除文字缺少结束标记")?;
    Ok(wrapped[begin..end].into())
}

impl Paragraph {
    pub fn has_revisions(&self) -> bool {
        self.review_marks()
            .iter()
            .any(|m| matches!(m.kind, MarkKind::Revision(_)))
    }
}
impl Review {
    pub fn can_resolve_all(&self) -> bool {
        self.other_revisions == 0
            && !self.revisions.is_empty()
            && self.revisions.iter().all(|r| r.editable)
    }
}

impl Word {
    pub fn resolve_revision(&mut self, expected: &Revision, accept: bool) -> Result<()> {
        self.resolve_revisions(std::slice::from_ref(expected), accept, false)
    }

    pub fn resolve_all_revisions(&mut self, expected: &Review, accept: bool) -> Result<()> {
        ensure!(expected.can_resolve_all(), "文档中有复杂修订，请逐条处理");
        self.resolve_revisions(&expected.revisions, accept, true)
    }

    // Compare against the snapshot shown by the review dialog, then rewrite once.
    // Rejected replacements can contain adjacent deletions at the same position.
    // Walk the old text in document order so their original order is retained.
    fn resolve_revisions(&mut self, expected: &[Revision], accept: bool, all: bool) -> Result<()> {
        const STALE: &str = "修订位置已变化，请重新打开审阅";
        let pkg = self.current_package()?;
        let xml = pkg.xml(PART)?;
        let document = Document::parse(&xml)?;
        let body = child(document.root_element(), "body").context(STALE)?;
        if all {
            ensure!(
                body.descendants().filter(|&n| kind(n).is_some()).count() == expected.len(),
                "{STALE}"
            );
        }
        let mut predicted = (!accept).then(|| self.clone());
        let mut edits = Vec::with_capacity(expected.len());
        for (i, p) in body_paragraphs(body).enumerate() {
            let Some(next) = expected.get(edits.len()) else {
                break;
            };
            if i < next.span.start.0 {
                continue;
            }
            let line = self.lines.get(i).context(STALE)?;
            ensure!(
                i == next.span.start.0 && !line.is_toc() && supported(p),
                "此修订含格式、域或复杂结构，仅可查看"
            );
            let mut chars = line.text.chars();
            let mut restored = String::new();
            let mut cursor = 0;
            for (n, range) in anchors(p) {
                let Some(item) = expected.get(edits.len()) else {
                    break;
                };
                if item.node != n.range() {
                    continue;
                }
                let span = TextSpan::new((i, range.start), (i, range.end));
                let current = Revision::read(n, kind(n).context(STALE)?, span, true);
                ensure!(&current == item, "{STALE}");
                ensure!(current.editable, "此修订含格式、域或复杂结构，仅可查看");
                let insert = current.kind == RevisionKind::Insert;
                let value = if insert && accept {
                    contents(n).to_owned()
                } else if !insert && !accept {
                    restore(n)?
                } else {
                    String::new()
                };
                edits.push((n.range(), value));
                if !accept {
                    ensure!(cursor <= range.start, "{STALE}");
                    restored.extend(chars.by_ref().take(range.start - cursor));
                    if insert {
                        ensure!(
                            chars.by_ref().take(range.len()).eq(current.text.chars()),
                            "{STALE}"
                        );
                    } else {
                        restored.push_str(&current.text);
                    }
                    cursor = range.end;
                }
            }
            if let Some(draft) = &mut predicted {
                restored.push_str(chars.as_str());
                draft.lines[i].text = restored;
            }
        }
        ensure!(edits.len() == expected.len(), "{STALE}");
        let revised = patch(&xml, edits)?;
        let changes = Changes::from([(PART.to_owned(), revised.into_bytes())]);
        *self = predicted
            .as_ref()
            .unwrap_or(self)
            .checked_body(&pkg, changes)?;
        Ok(())
    }
}
