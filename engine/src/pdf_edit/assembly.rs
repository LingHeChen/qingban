//! A native page assembly can flatten a Form XObject while copying or
//! annotating. Keep the native page tree, annotations, links and rotation,
//! then graft back each edited page's exact content and resource graph.
use super::*;
use lopdf::Object;
use std::collections::BTreeMap;

fn inherited(doc: &Document, mut page: ObjectId, key: &[u8]) -> Result<Option<Object>> {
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
    pub(crate) fn restore_content(&self, bytes: Vec<u8>) -> Result<Vec<u8>> {
        let mut groups = BTreeMap::<_, Vec<_>>::new();
        for (i, p) in self
            .pages
            .iter()
            .enumerate()
            .filter(|(_, p)| p.preserve_content)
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
            for (i, p) in entries {
                let from = ids[p.ordinal()];
                let to = dest[i];
                // The file-level marker may be on a different page. A
                // blank page need not have either /Contents or /Resources.
                let old = src.get_dictionary(from)?;
                let Ok(contents) = old.get(b"Contents") else {
                    continue;
                };
                let Some(res) = inherited(&src, from, b"Resources")? else {
                    continue;
                };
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
                let page = target.get_dictionary_mut(to)?;
                page.set("Resources", res);
                page.set("Contents", contents.clone());
                if let Ok(group) = old.get(b"Group") {
                    page.set("Group", group.clone());
                }
            }
            target.max_id = src.max_id;
            target.objects.append(&mut src.objects);
        }
        let bytes = page::write(target)?;
        let check = Self::read(&bytes).context("无法重开重组后的 PDF，已停止保存")?;
        ensure!(check.pages.len() == self.pages.len(), "保存后页数不一致");
        Ok(bytes)
    }
}
