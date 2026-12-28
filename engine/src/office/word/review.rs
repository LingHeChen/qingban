//! Word review objects have their own parts and IDs. Load their full metadata
//! only on request, and splice changes into a snapshot of the current document.
use super::*;

mod comments;
mod links;
mod positions;
mod revisions;
pub(super) mod tracking;
pub use positions::{Mark, MarkKind};
use positions::{anchors, mark_range};
pub use revisions::{Revision, RevisionKind};

#[derive(Clone, Debug)]
pub struct Hyperlink {
    pub span: TextSpan,
    pub target: String,
    pub editable: bool,
    node: Range<usize>,
}
#[derive(Clone, Debug)]
pub struct Comment {
    pub id: i64,
    pub span: Option<TextSpan>,
    pub author: String,
    pub text: String,
    pub editable: bool,
}
#[derive(Clone, Debug)]
pub struct Bookmark {
    pub name: String,
    pub at: (usize, usize),
}
#[derive(Default)]
pub struct Review {
    pub links: Vec<Hyperlink>,
    pub comments: Vec<Comment>,
    pub bookmarks: Vec<Bookmark>,
    pub comments_read_only: bool,
    pub revisions: Vec<Revision>,
    pub other_revisions: usize,
}

pub enum ReviewChange {
    AddLink {
        span: TextSpan,
        target: String,
        label: String,
    },
    Link {
        index: usize,
        target: Option<String>,
    },
    AddComment {
        span: TextSpan,
        author: String,
        text: String,
    },
    Comment {
        id: i64,
        text: Option<String>,
    },
    Bookmark {
        span: TextSpan,
        name: String,
    },
}

struct Source {
    pkg: Package,
    body: String,
    relations: String,
}
impl Source {
    fn open(d: &Word) -> Result<Self> {
        let pkg = d.current_package()?;
        let body = pkg.xml(PART)?;
        let rel = rel_path(PART);
        let relations = if pkg.part_names().any(|p| p == rel) {
            pkg.xml(&rel)?
        } else {
            new_rels()
        };
        Ok(Self {
            pkg,
            body,
            relations,
        })
    }
    fn inspect(&self) -> Result<Review> {
        let doc = Document::parse(&self.body)?;
        let body = child(doc.root_element(), "body").context("缺少文档正文")?;
        let rels = Document::parse(&self.relations)?;
        let mut out = Review::default();
        let mut comments = comments::Ranges::default();
        let links = links::targets(&rels);
        for (i, p) in body_paragraphs(body).enumerate() {
            let mut safe = None;
            for (el, r) in anchors(p) {
                if let Some(kind) = revisions::kind(el) {
                    let allowed = *safe.get_or_insert_with(|| revisions::supported(p));
                    out.revisions.push(Revision::read(
                        el,
                        kind,
                        TextSpan::new((i, r.start), (i, r.end)),
                        allowed,
                    ));
                    continue;
                }
                match el.tag_name().name() {
                    "hyperlink" => out.links.push(links::inspect(
                        el,
                        TextSpan::new((i, r.start), (i, r.end)),
                        &links,
                    )),
                    "bookmarkStart" => {
                        if let Some(name) =
                            attr(el, "name").filter(|n| !n.is_empty() && *n != "_GoBack")
                        {
                            out.bookmarks.push(Bookmark {
                                name: name.into(),
                                at: (i, r.start),
                            });
                        }
                    }
                    _ => comments.add(el, (i, r.start)),
                }
            }
        }
        out.other_revisions = body
            .descendants()
            .filter(|&n| revisions::kind(n).is_some())
            .count()
            .saturating_sub(out.revisions.len());
        // A broken or unsupported comments part should not block navigating
        // bookmarks and hyperlinks in the rest of an otherwise valid file.
        if comments::read(&self.pkg, &rels, &comments, &mut out).is_err() {
            out.comments_read_only = true;
        }
        Ok(out)
    }
    fn apply(&self, edit: ReviewChange) -> Result<Changes> {
        let doc = Document::parse(&self.body)?;
        let body = child(doc.root_element(), "body").context("缺少文档正文")?;
        ensure!(
            body.lookup_namespace_uri(Some("w")) == Some(W),
            "此文档的命名空间暂不支持审阅修改"
        );
        let mut changes = Changes::new();
        let mut rels = self.relations.clone();
        let edits = match edit {
            ReviewChange::AddLink { span, target, .. } => {
                let link = links::opening(body, &target, &mut rels)?;
                mark_range(body, span, &link, "</w:hyperlink>")?
            }
            ReviewChange::Link { index, target } => {
                let review = self.inspect()?;
                let link = review.links.get(index).context("链接位置已变化")?;
                links::edit(body, link, target.as_deref(), &mut rels)?
            }
            ReviewChange::Bookmark { span, name } => links::bookmark(body, span, &name)?,
            ReviewChange::AddComment { span, author, text } => comments::insert(
                &self.pkg,
                body,
                &mut rels,
                &mut changes,
                span,
                &author,
                &text,
            )?,
            ReviewChange::Comment { id, text } => {
                let review = self.inspect()?;
                ensure!(
                    !review.comments_read_only
                        && review.comments.iter().any(|n| n.id == id && n.editable),
                    "此批注包含复杂排版或回复，仅可查看"
                );
                comments::change(&self.pkg, body, &rels, &mut changes, id, text.as_deref())?
            }
        };
        if rels != self.relations {
            changes.insert(rel_path(PART), rels.into_bytes());
        }
        if !edits.is_empty() {
            changes.insert(PART.to_owned(), patch(&self.body, edits)?.into_bytes());
        }
        Ok(changes)
    }
}
type Splices = Vec<(Range<usize>, String)>;

impl Word {
    pub fn review(&self) -> Result<Review> {
        Source::open(self)?.inspect()
    }
    pub fn change_review(&mut self, mut edit: ReviewChange) -> Result<()> {
        // Typing a label at the caret is part of the same atomic operation.
        let mut scratch;
        let expected = if let ReviewChange::AddLink { span, label, .. } = &mut edit
            && span.start == span.end
        {
            ensure!(
                !label.trim().is_empty()
                    && label.chars().count() <= 2048
                    && !label.chars().any(char::is_control),
                "请填写单行显示文字"
            );
            scratch = self.clone();
            let (i, at) = span.start;
            scratch.lines.get(i).context("链接位置已变化")?;
            ensure!(
                scratch.can_split(i) || scratch.lines[i].cell.is_some(),
                "请在普通段落中插入链接，或先选中文字"
            );
            let p = &mut scratch.lines[i];
            let old = p.text.clone();
            ensure!(at <= old.chars().count(), "插入位置已变化");
            let byte = old.char_indices().nth(at).map_or(old.len(), |(i, _)| i);
            p.text.insert_str(byte, label);
            p.reflow(&old);
            span.end.1 += label.chars().count();
            &scratch
        } else {
            &*self
        };
        let source = Source::open(expected)?;
        let changes = source.apply(edit)?;
        let rebuilt = expected.checked_body(&source.pkg, changes)?;
        *self = rebuilt;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
