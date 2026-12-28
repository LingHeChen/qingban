//! A normal edit, a page replacement and a whole-document replacement use
//! exactly the same validation path. No live Page is touched until the last
//! edited source has passed both the native reader and the content parser.
use super::*;
use std::collections::{HashMap, HashSet};

/// Zero-based visible page index. An assembled document can contain several
/// independent copies of the same original PDF page.
#[derive(Debug)]
pub struct EditPage(pub usize);

impl std::fmt::Display for EditPage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "第 {} 页", self.0 + 1)
    }
}

fn close(a: [f32; 4], b: [f32; 4]) -> bool {
    a.into_iter().zip(b).all(|(x, y)| (x - y).abs() < 0.12)
}

fn verify(before: &[Item], after: &[Item], changes: &[Change]) -> Result<()> {
    let old: HashSet<_> = changes.iter().filter_map(|c| c.id).collect();
    let new: HashSet<_> = changes
        .iter()
        .filter_map(|c| c.after.as_ref().map(|a| a.id))
        .collect();
    let found: HashMap<_, _> = after.iter().map(|it| (it.id, it)).collect();
    ensure!(found.len() == after.len(), "页面对象编号重复，已保留原稿");
    for c in changes {
        if let Some(id) = c.id
            && !new.contains(&id)
        {
            ensure!(!found.contains_key(&id), "无法移除原内容，已保留原稿");
        }
        let Some(want) = &c.after else { continue };
        let got = found
            .get(&want.id)
            .context("写入的内容无法重新读取，已保留原稿")?;
        match &want.content {
            Content::Text(_) => {
                ensure!(
                    got.content == want.content
                        && got.style == want.style
                        && got.color == want.color
                        && (want.size - got.size).abs() < 0.05,
                    "写入的文字或样式与输入不一致，已保留原稿"
                );
                if matches!(want.id, Id::Added(_)) {
                    ensure!(
                        close(want.rect, got.rect),
                        "文字排版与输入不一致，已保留原稿"
                    );
                }
            }
            Content::Image(_) | Content::EmbeddedImage { .. } => {
                ensure!(
                    matches!(
                        got.content,
                        Content::Image(_) | Content::EmbeddedImage { .. }
                    ) && close(want.rect, got.rect),
                    "写入的图片位置异常，已保留原稿"
                );
            }
            _ => ensure!(close(want.rect, got.rect), "标记位置异常，已保留原稿"),
        }
    }
    let mut unchanged = after.iter().filter(|it| !new.contains(&it.id));
    for item in before.iter().filter(|it| !old.contains(&it.id)) {
        let other = unchanged.next().context("页面内容缺失，已保留原稿")?;
        ensure!(
            item.id == other.id
                && close(item.rect, other.rect)
                && (!matches!(item.content, Content::Text(_)) || item.content == other.content),
            "编辑会改变其他内容或位置，已保留原稿"
        );
    }
    ensure!(unchanged.next().is_none(), "页面内容意外增加，已保留原稿");
    layout::guard(before, after, changes)
}

impl Parsed {
    fn take(doc: Document, page: ObjectId, source: &Page) -> Result<Self> {
        ensure!(source.copyable(), "此 PDF 限制读取或编辑正文");
        let space = Space::read(&doc, page, source.turns)?;
        ensure!(
            space
                .size()
                .iter()
                .zip(source.size())
                .all(|(a, b)| (*a - b).abs() < 0.5),
            "页面显示与编辑尺寸不一致，已停止编辑"
        );
        Ok(Self { doc, page, space })
    }
}

fn open(source: &Page) -> Result<(Document, Vec<ObjectId>)> {
    let doc = page::open(source.source_bytes()?)?;
    let ids: Vec<_> = doc.page_iter().take(source.src.count + 1).collect();
    ensure!(
        ids.len() == source.src.count,
        "编辑前后 PDF 页数不一致，已保留原稿"
    );
    Ok((doc, ids))
}

pub(super) fn reopen(bytes: Vec<u8>) -> Result<Pdf> {
    #[cfg(windows)]
    {
        Pdf::from_vec(bytes)
    }
    #[cfg(target_os = "macos")]
    {
        Pdf::read(&bytes)
    }
}

impl Pdf {
    pub(super) fn transaction(
        &mut self,
        changes: &mut [(usize, Vec<Change>)],
        text_only: bool,
    ) -> Result<()> {
        self.page_transaction(
            changes,
            |parsed, edits| {
                let items = if text_only {
                    parsed.scan_text(false)
                } else {
                    parsed.scan(false, None)
                }?;
                paragraph::expand(&items, edits)?;
                parsed.modify(&items, edits)?;
                Ok(items)
            },
            |parsed, _, next, edits, items| {
                let require_original = items.iter().any(|it| matches!(it.id, Id::Original(_)));
                let new = if text_only {
                    parsed.scan_text(require_original)
                } else {
                    parsed.scan(require_original, Some(&next.items))
                }
                .context("无法验证编辑结果，已保留原稿")?;
                verify(&items, &new, edits)?;
                if !text_only {
                    let _ = next.items.objects.set(Ok(new));
                }
                Ok(())
            },
        )
    }

    /// Group multiple edits on a source into one rewrite and validate every
    /// affected page before publishing any revision. Used for both document
    /// content and multi-page PDF annotations.
    pub(super) fn page_transaction<E, T>(
        &mut self,
        changes: &mut [(usize, E)],
        edit: impl Fn(&mut Parsed, &mut E) -> Result<T>,
        validate: impl Fn(&Parsed, &Page, &Page, &E, T) -> Result<()>,
    ) -> Result<()> {
        ensure!(self.editable(), "此 PDF 限制编辑");
        // A duplicated page must never accidentally inherit edits made on
        // another copy. Split only such copies into independent revisions.
        let mut groups = Vec::<Vec<usize>>::new();
        let mut slots = HashMap::new();
        let mut copies = HashMap::new();
        let mut pages = HashSet::new();
        for (n, (i, _)) in changes.iter().enumerate() {
            let p = self.pages.get(*i).context("找不到此页")?;
            ensure!(pages.insert(*i), "同一页面出现重复操作");
            let key = Rc::as_ptr(&p.src);
            let copy = copies.entry((key, p.ordinal())).or_insert(0usize);
            let slot = slots.entry((key, *copy)).or_insert_with(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
            *copy += 1;
            groups[*slot].push(n);
        }
        let mut result = self.clone();
        for group in groups {
            let first = &self.pages[changes[group[0]].0];
            let (mut doc, ids) = open(first)?;
            let mut previous = Vec::with_capacity(group.len());
            let mut changed_ordinals = HashSet::new();
            for &n in &group {
                let (i, edits) = &mut changes[n];
                let source = &self.pages[*i];
                let ordinal = source.ordinal();
                changed_ordinals.insert(ordinal);
                let mut parsed = Parsed::take(doc, ids[ordinal], source).context(EditPage(*i))?;
                previous.push(edit(&mut parsed, edits).context(EditPage(*i))?);
                doc = parsed.doc;
            }
            let fresh =
                reopen(page::write(doc)?).context("编辑后的文件无法重新打开，已保留原稿")?;
            ensure!(
                fresh.pages.len() == first.src.count,
                "文件页数发生变化，已保留原稿"
            );
            let (mut doc, ids) = open(&fresh.pages[0])?;
            for (&n, before) in group.iter().zip(previous) {
                let (i, edits) = &changes[n];
                let source = &self.pages[*i];
                let ordinal = source.ordinal();
                let mut next = fresh.pages[ordinal].clone();
                next.turns = source.turns;
                next.preserve_content = true;
                next.merged = source.merged;
                if next.size() != source.size() {
                    return Err(anyhow::anyhow!("页面尺寸发生变化，已保留原稿"))
                        .context(EditPage(*i));
                }
                let parsed = Parsed::take(doc, ids[ordinal], &next).context(EditPage(*i))?;
                validate(&parsed, source, &next, edits, before).context(EditPage(*i))?;
                doc = parsed.doc;
                next.notes = std::mem::take(&mut result.pages[*i].notes);
                result.pages[*i] = next;
            }
            // Keep unmodified pages sharing their source, except untouched
            // duplicates of an edited page which must stay on the old bytes.
            for (i, p) in result.pages.iter_mut().enumerate() {
                if !pages.contains(&i)
                    && Rc::ptr_eq(&first.src, &p.src)
                    && !changed_ordinals.contains(&p.ordinal())
                {
                    p.src = fresh.pages[p.ordinal()].src.clone();
                }
            }
        }
        *self = result;
        Ok(())
    }
}
