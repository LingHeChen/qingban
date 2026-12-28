//! Keep a split set private until every part has been reopened and verified.
//! Only the owner of the staged directory may publish the complete set.
use super::*;
use lopdf::dictionary;
use std::sync::atomic::{AtomicUsize, Ordering};

/// For one unannotated input, parse the PDF only once, even for a thousand
/// one-page outputs. Each part gets just its own transitive set of resources.
pub(super) struct SharedSource {
    doc: Document,
    ids: Vec<ObjectId>,
}

impl SharedSource {
    pub(super) fn new(doc: Document, ids: Vec<ObjectId>) -> Self {
        Self { doc, ids }
    }

    pub(super) fn assemble(&self, pages: &[Page], stop: &AtomicBool) -> Result<Vec<u8>> {
        let mut out = Document::with_version(self.doc.version.clone());
        out.max_id = self.doc.max_id;
        let parent = out.try_new_object_id()?;
        let mut kids = Vec::with_capacity(pages.len());
        for p in pages {
            ensure_active(stop)?;
            let id = self.ids[p.ordinal()];
            let mut page = self.doc.get_dictionary(id)?.clone();
            ensure!(
                !page.has(b"AA") && !page.has(b"B") && !page.has(b"PresSteps"),
                "页面包含动作或跨页文章，无法安全拆分"
            );
            for key in [b"MediaBox".as_slice(), b"CropBox", b"Resources"] {
                if !page.has(key)
                    && let Some(value) = assembly::inherited(&self.doc, id, key)?
                {
                    page.set(key.to_vec(), value);
                }
            }
            page.set("Parent", parent);
            page.set("Rotate", Space::read(&self.doc, id, p.turns)?.rotation);
            out.set_object(id, page);
            kids.push(Object::Reference(id));
        }
        out.set_object(
            parent,
            dictionary! {
                "Type" => "Pages", "Count" => kids.len() as i64, "Kids" => Object::Array(kids)
            },
        );
        let root = out.try_add_object(dictionary! { "Type" => "Catalog", "Pages" => parent })?;
        out.trailer.set("Root", root);
        // The original object IDs are retained while copying. Resolve each
        // layer of references once, then compact IDs for a short xref table.
        for _ in 0..128 {
            ensure_active(stop)?;
            let before = out.objects.len();
            for id in out.traverse_objects(|_| {}) {
                if out.objects.contains_key(&id) {
                    continue;
                }
                let object = self.doc.objects.get(&id).context("页面资源引用缺失")?;
                ensure!(
                    !matches!(
                        object
                            .as_dict()
                            .and_then(|d| d.get(b"Type"))
                            .and_then(Object::as_name),
                        Ok(b"Page" | b"Pages" | b"Catalog")
                    ),
                    "页面引用了其他页面，无法安全拆分"
                );
                out.set_object(id, object.clone());
            }
            if before == out.objects.len() {
                out.renumber_objects();
                return page::write(out);
            }
        }
        bail!("页面的资源引用层级过深，已停止拆分")
    }
}

impl SearchSource {
    /// End indices are exclusive, sorted, and include the final page.
    pub fn stage_split(
        self,
        folder: &Path,
        ends: &[usize],
        cancel: &AtomicBool,
        completed: &AtomicUsize,
    ) -> Result<SplitOutput> {
        let cancelled = || ensure_active(cancel);
        cancelled()?;
        ensure!(folder.is_dir(), "请选择有效的输出目录");
        let limit = crate::printing::MAX_OUTPUT_PAGES;
        ensure!(
            (2..=limit).contains(&ends.len()),
            "请分成 2 至 {limit} 个文件"
        );
        let mut start = 0;
        for &end in ends {
            ensure!(
                end > start && end - start <= limit,
                "拆分页码无效或单份超过 {limit} 页"
            );
            start = end;
        }
        let pdf = self.comparison_pdf(cancel)?;
        ensure!(
            pdf.editable() && pdf.pages.len() == start,
            "页数或权限变化，已停止拆分"
        );
        let expected = pdf.extraction_checks(true, cancel)?;
        cancelled()?;
        let dir = tempfile::Builder::new()
            .prefix(".qingban-split-")
            .tempdir_in(folder)
            .context("无法创建临时目录，请检查写入权限")?;
        let digits = pdf.pages.len().to_string().len().max(3);
        let mut begin = 0;
        for (i, &end) in ends.iter().enumerate() {
            cancelled()?;
            let first = begin + 1;
            let name = if first == end {
                format!("{first:0digits$}.pdf")
            } else {
                format!("{first:0digits$}-{end:0digits$}.pdf")
            };
            let target = dir.path().join(&name);
            let selection = Pdf {
                pages: pdf.pages[begin..end].to_vec(),
            };
            let part = selection
                .stage_selected(
                    &target,
                    &expected.annotations[begin..end],
                    expected.source.as_ref(),
                    cancel,
                )
                .with_context(|| format!("无法拆分第 {first} 至 {end} 页"))?;
            cancelled()?;
            part.persist_noclobber(target)
                .map_err(|e| e.error)
                .context("无法写入拆分文件")?;
            completed.store(i + 1, Ordering::Relaxed);
            begin = end;
        }
        cancelled()?;
        Ok(PageFiles {
            stage: dir,
            suffix: "拆分",
        })
    }
}
