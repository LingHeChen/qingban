//! Mutate only outline dictionaries in an intact source. PDF handles remain
//! on the UI thread. A worker verifies the full outline and page identities
//! before a replacement document can be installed.
use super::*;
use lopdf::{Dictionary, Object, dictionary, text_string};
use std::{collections::HashMap, sync::atomic::AtomicBool};

pub enum BookmarkChange {
    Add {
        page: usize,
        title: String,
        parent: Option<Bookmark>,
        /// Optional upper-left target in displayed page points.
        point: Option<[f32; 2]>,
    },
    Rename {
        bookmark: Bookmark,
        title: String,
    },
    Retarget {
        bookmark: Bookmark,
        page: usize,
    },
    Remove(Bookmark),
}

pub struct BookmarkInput {
    bytes: Vec<u8>,
    order: Vec<usize>,
    turns: Vec<i32>,
    change: BookmarkChange,
}

pub struct BookmarkRevision {
    previous: Vec<u8>,
    updated: Vec<u8>,
    order: Vec<usize>,
    turns: Vec<i32>,
}

impl Pdf {
    pub fn bookmark_input(&self, change: BookmarkChange) -> Result<BookmarkInput> {
        ensure!(
            self.editable() && self.pages.iter().all(Page::copyable),
            "此 PDF 限制书签编辑"
        );
        ensure!(
            self.complete_source(),
            "请先将合并或拆分的 PDF 另存并重新打开，再编辑书签"
        );
        let data = self.pages[0].source_bytes()?;
        ensure!(
            data.len() <= 256 * 1024 * 1024,
            "此 PDF 过大，暂不支持编辑书签"
        );
        Ok(BookmarkInput {
            bytes: data.to_vec(),
            order: self.pages.iter().map(Page::ordinal).collect(),
            turns: self.pages.iter().map(|p| p.turns).collect(),
            change,
        })
    }
}

impl BookmarkRevision {
    pub fn apply(self, d: &mut Pdf) -> Result<()> {
        ensure!(
            d.editable()
                && d.complete_source()
                && d.pages.iter().map(Page::ordinal).eq(self.order)
                && d.pages.iter().map(|p| p.turns).eq(self.turns)
                && d.pages[0].source_bytes()? == self.previous,
            "文档已变化，请重新编辑书签"
        );
        let next =
            transaction::reopen(self.updated).context("更新书签后无法打开 PDF，已保留原稿")?;
        ensure!(
            next.pages.len() == d.pages.len()
                && next.editable()
                && next.pages.iter().all(Page::copyable),
            "更新书签后页数或权限异常，已保留原稿"
        );
        let source = next.pages[0].src.clone();
        for page in &mut d.pages {
            // Keep unsaved rotations, current order, and pending notes.
            page.src = source.clone();
        }
        Ok(())
    }
}

fn title(text: String) -> Result<String> {
    let name = text.trim();
    ensure!(
        !name.is_empty() && name.chars().count() <= 256 && !name.chars().any(char::is_control),
        "请输入 1 到 256 个字符的书签名称"
    );
    Ok(name.to_owned())
}

fn reference(dict: &Dictionary, name: &[u8]) -> Result<Option<ObjectId>> {
    if !dict.has(name) {
        return Ok(None);
    }
    Ok(Some(
        dict.get(name)?
            .as_reference()
            .context("书签结构不支持安全修改")?,
    ))
}

pub(super) fn root(doc: &mut Document) -> Result<ObjectId> {
    if let Some(id) = reference(doc.catalog()?, b"Outlines")? {
        let d = doc.get_dictionary(id)?;
        ensure!(
            !d.has(b"Type") || d.get(b"Type")?.as_name()? == b"Outlines",
            "书签目录类型无效"
        );
        return Ok(id);
    }
    let id = doc.add_object(dictionary! {"Type"=>"Outlines"});
    doc.catalog_mut()?.set("Outlines", id);
    Ok(id)
}

fn read(doc: &Document, order: &[usize]) -> Result<(Vec<ObjectId>, Vec<Bookmark>)> {
    let ids: Vec<_> = doc.page_iter().take(order.len() + 1).collect();
    ensure!(ids.len() == order.len(), "原始页数不一致，已停止修改书签");
    let ordered: Vec<_> = order.iter().map(|&ordinal| ids[ordinal]).collect();
    let map = ordered
        .iter()
        .enumerate()
        .map(|(i, &id)| (id, i))
        .collect::<HashMap<_, _>>();
    ensure!(map.len() == ids.len(), "页面编号不唯一，已停止修改书签");
    let result = navigation::collect(doc, &map, &AtomicBool::new(false), navigation::LIMIT)?;
    ensure!(!result.partial, "部分书签无法读取，已停止修改");
    Ok((ordered, result.bookmarks))
}

fn node(mark: &Bookmark) -> Result<ObjectId> {
    mark.node.context("此 PDF 的书签结构不支持安全修改")
}

// Reject inconsistent parent/previous pointers rather than serialising a
// truncated tree. We never infer a parent from a destination or page number.
pub(super) fn validate(doc: &Document, root: ObjectId, marks: &[Bookmark]) -> Result<()> {
    let mut ancestors = vec![root];
    let mut last = HashMap::new();
    for mark in marks {
        let id = node(mark)?;
        let depth = usize::from(mark.level);
        ensure!(
            id != root && depth > 0 && depth <= ancestors.len(),
            "书签层级异常"
        );
        ancestors.truncate(depth);
        let parent = ancestors[depth - 1];
        let d = doc.get_dictionary(id)?;
        ensure!(
            d.has(b"Title")
                && reference(d, b"Parent")? == Some(parent)
                && reference(d, b"Prev")? == last.get(&parent).copied(),
            "书签层级不一致，已保留原稿"
        );
        if last.insert(parent, id).is_none() {
            ensure!(
                reference(doc.get_dictionary(parent)?, b"First")? == Some(id),
                "书签目录首项不一致"
            );
        }
        ancestors.push(id);
    }
    for id in std::iter::once(root).chain(marks.iter().filter_map(|m| m.node)) {
        let d = doc.get_dictionary(id)?;
        ensure!(
            reference(d, b"Last")? == last.get(&id).copied()
                && d.has(b"First") == last.contains_key(&id),
            "书签目录末项不一致"
        );
    }
    Ok(())
}

fn link(doc: &mut Document, id: ObjectId, key: &str, next: Option<ObjectId>) -> Result<()> {
    let d = doc.get_dictionary_mut(id)?;
    if let Some(n) = next {
        d.set(key, n);
    } else {
        d.remove(key.as_bytes());
    }
    Ok(())
}

pub(super) fn counts(doc: &mut Document, root: ObjectId, marks: &[Bookmark]) -> Result<()> {
    // An expanded parent contributes its visible children. A collapsed
    // parent retains its negative count and contributes only itself.
    let mut children = HashMap::<ObjectId, i64>::new();
    for mark in marks.iter().rev() {
        let id = node(mark)?;
        let d = doc.get_dictionary_mut(id)?;
        let parent = d.get(b"Parent")?.as_reference()?;
        let expanded = !d.has(b"Count") || d.get(b"Count")?.as_i64()? >= 0;
        let count = children.get(&id).copied().unwrap_or_default();
        if count > 0 {
            d.set("Count", if expanded { count } else { -count });
        } else {
            d.remove(b"Count");
        }
        *children.entry(parent).or_default() += 1 + if expanded { count } else { 0 };
    }
    doc.get_dictionary_mut(root)?
        .set("Count", children.get(&root).copied().unwrap_or_default());
    Ok(())
}

fn destination(ids: &[ObjectId], page: usize) -> Result<Object> {
    Ok(Object::Array(vec![
        Object::Reference(*ids.get(page).context("书签目标页不存在")?),
        Object::Name(b"Fit".to_vec()),
    ]))
}

impl BookmarkInput {
    pub fn prepare(self) -> Result<BookmarkRevision> {
        let mut doc = page::open(&self.bytes)?;
        let (ids, mut marks) = read(&doc, &self.order)?;
        let root = root(&mut doc)?;
        validate(&doc, root, &marks)?;
        let locate = |mark: &Bookmark| {
            marks
                .iter()
                .position(|b| b == mark)
                .context("书签已变化，请重新选择")
        };
        match self.change {
            BookmarkChange::Add {
                title: name,
                page,
                parent,
                point,
            } => {
                ensure!(marks.len() < navigation::LIMIT, "书签数量已达上限");
                let name = title(name)?;
                let (container, level, at) = if let Some(parent) = parent {
                    let index = locate(&parent)?;
                    ensure!(parent.level < 64, "书签嵌套层级已达上限");
                    let end = (index + 1..marks.len())
                        .find(|&i| marks[i].level <= parent.level)
                        .unwrap_or(marks.len());
                    (node(&parent)?, parent.level + 1, end)
                } else {
                    (root, 1, marks.len())
                };
                let (dest, point) = if let Some(xy) = point {
                    let target = *ids.get(page).context("书签目标页不存在")?;
                    let space = Space::read(&doc, target, self.turns[page])?;
                    ensure!(
                        xy.iter()
                            .zip(space.size())
                            .all(|(&x, size)| x.is_finite() && (0.0..=size).contains(&x)),
                        "书签位置超出页面"
                    );
                    let [x, y] = space.to_pdf(xy).map(f32::round);
                    (
                        Object::Array(vec![
                            Object::Reference(target),
                            Object::Name(b"XYZ".to_vec()),
                            x.into(),
                            y.into(),
                            Object::Null,
                        ]),
                        Some([x, y]),
                    )
                } else {
                    (destination(&ids, page)?, None)
                };
                let id = doc.add_object(dictionary! {
                    "Parent"=>container, "Title"=>text_string(&name), "Dest"=>dest
                });
                if let Some(last) = reference(doc.get_dictionary(container)?, b"Last")? {
                    link(&mut doc, last, "Next", Some(id))?;
                    link(&mut doc, id, "Prev", Some(last))?;
                } else {
                    link(&mut doc, container, "First", Some(id))?;
                }
                link(&mut doc, container, "Last", Some(id))?;
                marks.insert(
                    at,
                    Bookmark {
                        node: Some(id),
                        title: name,
                        page: Some(page),
                        point,
                        level,
                        unresolved: String::new(),
                    },
                );
                counts(&mut doc, root, &marks)?;
            }
            BookmarkChange::Rename {
                bookmark,
                title: name,
            } => {
                let index = locate(&bookmark)?;
                let name = title(name)?;
                doc.get_dictionary_mut(node(&bookmark)?)?
                    .set("Title", text_string(&name));
                marks[index].title = name;
            }
            BookmarkChange::Retarget { bookmark, page } => {
                let index = locate(&bookmark)?;
                let id = node(&bookmark)?;
                let d = doc.get_dictionary(id)?;
                ensure!(
                    bookmark.page.is_some() && !d.has(b"AA"),
                    "仅支持修改普通本地书签的目标页"
                );
                let dest = destination(&ids, page)?;
                if d.has(b"A") {
                    let mut action = d.get_deref(b"A", &doc)?.as_dict()?.clone();
                    ensure!(
                        !d.has(b"Dest")
                            && !action.has(b"Next")
                            && action.get(b"S")?.as_name()? == b"GoTo",
                        "此书签含复杂动作，已保留原目标"
                    );
                    action.set("D", dest);
                    doc.get_dictionary_mut(id)?.set("A", action);
                } else {
                    doc.get_dictionary_mut(id)?.set("Dest", dest);
                }
                marks[index].page = Some(page);
                marks[index].point = None;
            }
            BookmarkChange::Remove(bookmark) => {
                let index = locate(&bookmark)?;
                let id = node(&bookmark)?;
                let d = doc.get_dictionary(id)?;
                ensure!(!d.has(b"First"), "请先移除下级书签");
                let parent = d.get(b"Parent")?.as_reference()?;
                let prev = reference(d, b"Prev")?;
                let next = reference(d, b"Next")?;
                if let Some(prev) = prev {
                    link(&mut doc, prev, "Next", next)?;
                } else {
                    link(&mut doc, parent, "First", next)?;
                }
                if let Some(next) = next {
                    link(&mut doc, next, "Prev", prev)?;
                } else {
                    link(&mut doc, parent, "Last", prev)?;
                }
                marks.remove(index);
                counts(&mut doc, root, &marks)?;
            }
        }
        let bytes = page::write(doc)?;
        let fresh = page::open(&bytes)?;
        let (written, after) = read(&fresh, &self.order)?;
        validate(&fresh, root, &after)?;
        ensure!(
            written == ids && after == marks,
            "书签或页序未通过重开校验，已保留原稿"
        );
        Ok(BookmarkRevision {
            previous: self.bytes,
            updated: bytes,
            order: self.order,
            turns: self.turns,
        })
    }
}
