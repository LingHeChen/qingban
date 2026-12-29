//! A permutation keeps the source catalog and page identities. When an
//! assembly actually needs a new document, restore edited resource graphs
//! that may have been flattened while copying or annotating native pages.
use super::*;
use lopdf::Object;
use std::collections::BTreeMap;

mod links;

pub(super) fn inherited(doc: &Document, mut page: ObjectId, key: &[u8]) -> Result<Option<Object>> {
    for _ in 0..128 {
        let dict = doc.get_dictionary(page)?;
        if let Ok(obj) = dict.get(key) {
            return Ok(Some(obj.clone()));
        }
        let Ok(parent) = dict.get(b"Parent") else {
            return Ok(None);
        };
        page = parent.as_reference()?;
    }
    bail!("原文件的页面树无效")
}

impl Pdf {
    /// A verified merge uses one coherent source for edits and links, but
    /// must still be saved as a separate file until that copy is reopened.
    pub fn needs_copy(&self) -> bool {
        self.pages.iter().any(|p| p.merged) || !self.complete_source()
    }

    /// True only for a permutation of a single source, including identity.
    /// A duplicate and a deletion can leave the page count unchanged.
    pub fn complete_source(&self) -> bool {
        let Some(first) = self.pages.first() else {
            return false;
        };
        if first.src.count != self.pages.len() {
            return false;
        }
        let mut seen = vec![false; self.pages.len()];
        self.pages.iter().all(|p| {
            Rc::ptr_eq(&p.src, &first.src)
                && p.ordinal() < seen.len()
                && !std::mem::replace(&mut seen[p.ordinal()], true)
        })
    }

    pub(crate) fn reordered_bytes(&self) -> Result<Vec<u8>> {
        // The native annotation writer understands notes and calls back into
        // bytes() with an identity permutation. It never builds a blank catalog.
        let mut doc = page::open(self.pages[0].source_bytes()?)?;
        let annotated = self.pages.iter().any(|p| !p.notes.is_empty());
        if annotated {
            let mut ordered = self.clone();
            ordered.pages.sort_unstable_by_key(Page::ordinal);
            let updated = page::open(&ordered.bytes()?)?;
            check_catalog(&doc, &updated)?;
            doc = updated;
        }
        let root = doc.catalog()?.get(b"Pages")?.as_reference()?;
        let ids = doc
            .page_iter()
            .take(self.pages.len() + 1)
            .collect::<Vec<_>>();
        ensure!(
            ids.len() == self.pages.len()
                && ids.iter().collect::<std::collections::HashSet<_>>().len() == ids.len(),
            "无法确认原始 PDF 页序，已停止保存"
        );
        let mut order = Vec::with_capacity(ids.len());
        let mut resources = BTreeMap::new();
        for p in &self.pages {
            let id = ids[p.ordinal()];
            let turns = if annotated { 0 } else { p.turns };
            let space = Space::read(&doc, id, turns)?;
            let parent = doc.get_dictionary(id)?.get(b"Parent")?.as_reference()?;
            if parent != root {
                // Flatten only this branch. Inherited resources can be large
                // direct dictionaries, so share one per original parent.
                for key in [b"MediaBox".as_slice(), b"CropBox", b"Resources"] {
                    if doc.get_dictionary(id)?.has(key) {
                        continue;
                    }
                    let value = if key == b"Resources" {
                        if let Some(value) = resources.get(&parent) {
                            Some(Object::clone(value))
                        } else {
                            inherited(&doc, parent, key)?.map(|res| {
                                let shared = match res {
                                    Object::Reference(_) => res,
                                    _ => Object::Reference(doc.add_object(res)),
                                };
                                resources.insert(parent, shared.clone());
                                shared
                            })
                        }
                    } else {
                        inherited(&doc, parent, key)?
                    };
                    if let Some(value) = value {
                        doc.get_dictionary_mut(id)?.set(key.to_vec(), value);
                    }
                }
            }
            let page = doc.get_dictionary_mut(id)?;
            page.set("Parent", root);
            if turns != 0 || parent != root {
                page.set("Rotate", space.rotation);
            }
            order.push(id);
        }
        let tree = doc.get_dictionary_mut(root)?;
        tree.set("Count", order.len() as i64);
        tree.set(
            "Kids",
            Object::Array(order.iter().copied().map(Object::Reference).collect()),
        );
        let bytes = page::write(doc)?;
        let parsed = page::open(&bytes)?;
        ensure!(
            parsed.page_iter().take(order.len() + 1).eq(order),
            "保存后的页序不正确，已保留原稿"
        );
        drop(parsed);
        let check = Self::read(&bytes).context("无法重开调序后的 PDF，已保留原稿")?;
        ensure!(check.pages.len() == self.pages.len(), "保存后页数不一致");
        Ok(bytes)
    }

    pub(crate) fn restore_content(&self, bytes: Vec<u8>) -> Result<Vec<u8>> {
        // A full native rewrite for FreeText can silently drop the Names
        // tree, including embedded files. Import the new annotations and
        // their appearances into the original document, not vice versa.
        let complete = self.complete_source();
        if self.has_form_hint()
            || complete
                && (self.pages[0].merged
                    || self.pages[0].preserves_content()
                        && trim::marked(self.pages[0].source_bytes()?)
                    || self.pages.iter().any(|p| p.notes.iter().any(|n| n.inline)))
        {
            return forms::merge_notes(self, bytes);
        }
        // Partial page copying can change local destinations on either
        // platform. PDFKit also recreates fonts and loses CJK symbols.
        let mut groups = BTreeMap::<_, Vec<_>>::new();
        for (i, p) in self
            .pages
            .iter()
            .enumerate()
            .filter(|(_, p)| !complete || p.preserves_content())
        {
            groups.entry(Rc::as_ptr(&p.src)).or_default().push((i, p));
        }
        if groups.is_empty() {
            return Ok(bytes);
        }
        let mut target = page::open(&bytes)?;
        drop(bytes);
        let dest: Vec<_> = target.page_iter().take(self.pages.len() + 1).collect();
        ensure!(
            dest.len() == self.pages.len(),
            "重组后的 PDF 页数不正确，已停止保存"
        );
        for entries in groups.into_values() {
            let first = entries[0].1;
            let mut src = page::open(first.source_bytes()?)?;
            if src.version > target.version {
                target.version = src.version.clone()
            }
            // Map object references once per input document. Shared fonts and
            // images stay shared, even if the user duplicates a page.
            ensure!(
                u32::MAX - target.max_id > src.objects.len() as u32 + 1,
                "PDF 文件包含过多对象"
            );
            src.renumber_objects_with(target.max_id + 1);
            let ids: Vec<_> = src.page_iter().take(first.src.count + 1).collect();
            ensure!(ids.len() == first.src.count, "无法确认原始页序");
            // Reserve source IDs before allocating any per-copy annotations.
            target.max_id = src.max_id;
            let links = (!complete)
                .then(|| {
                    links::Links::new(
                        &src,
                        entries.iter().map(|(i, p)| (ids[p.ordinal()], dest[*i])),
                    )
                })
                .transpose()?;
            for (i, p) in entries {
                let from = ids[p.ordinal()];
                let to = dest[i];
                let expected = Space::read(&src, from, p.turns)?;
                let actual = Space::read(&target, to, 0)?;
                ensure!(
                    expected.rotation == actual.rotation
                        && expected
                            .crop
                            .iter()
                            .zip(actual.crop)
                            .all(|(x, y)| (x - y).abs() < 0.05),
                    "第 {} 页的裁剪区域或旋转信息发生变化，已停止保存",
                    i + 1
                );
                if let Some(links) = &links {
                    links.restore(&mut target, from, to)?;
                }
                // A blank page can have links even without page contents.
                let old = src.get_dictionary(from)?;
                if let Ok(marker) = old.get(trim::KEY) {
                    target
                        .get_dictionary_mut(to)?
                        .set(trim::KEY.to_vec(), marker.clone());
                }
                let Ok(contents) = old.get(b"Contents") else {
                    continue;
                };
                let Some(res) = inherited(&src, from, b"Resources")? else {
                    continue;
                };
                let page = target.get_dictionary_mut(to)?;
                page.set("Resources", res);
                page.set("Contents", contents.clone());
                if let Ok(group) = old.get(b"Group") {
                    page.set("Group", group.clone());
                }
            }
            target.objects.append(&mut src.objects);
        }
        let bytes = page::write(target)?;
        let check = Self::read(&bytes).context("无法重开重组后的 PDF，已停止保存")?;
        ensure!(check.pages.len() == self.pages.len(), "保存后页数不一致");
        Ok(bytes)
    }
}

fn check_catalog(before: &Document, after: &Document) -> Result<()> {
    let source = before.catalog()?;
    let target = after.catalog()?;
    for key in [
        b"Outlines".as_slice(),
        b"Names",
        b"AF",
        b"Dests",
        b"AcroForm",
        b"PageLabels",
        b"StructTreeRoot",
        b"Metadata",
    ] {
        ensure!(
            !source.has(key) || target.has(key),
            "添加批注后无法保留 PDF 文档结构（{}），已停止保存",
            String::from_utf8_lossy(key)
        );
    }
    ensure!(
        !before.trailer.has(b"Info") || after.trailer.has(b"Info"),
        "无法保留 PDF 文档属性，已停止保存"
    );
    Ok(())
}
