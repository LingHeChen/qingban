//! Extracted files always go through a private, thread-owned native reader.
//! A failed validation drops the staged file, never changing the open PDF.
use super::*;
mod split;
use lopdf::Object;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::Write,
    path::Path,
    sync::atomic::AtomicBool,
};

type Annotations = BTreeMap<Vec<u8>, usize>;
struct CheckedPages {
    annotations: Vec<Annotations>,
    source: Option<split::SharedSource>,
}

fn annotations(doc: &Document, id: ObjectId) -> Result<Annotations> {
    let mut counts = Annotations::new();
    let d = doc.get_dictionary(id)?;
    if let Ok(annots) = d.get(b"Annots") {
        let array = doc.dereference(annots)?.1.as_array()?;
        ensure!(array.len() <= 50_000, "此页批注过多，已停止提取");
        for a in array {
            let a = doc.dereference(a)?.1.as_dict()?;
            let ty = doc.dereference(a.get(b"Subtype")?)?.1.as_name()?;
            ensure!(
                ty != b"Widget",
                "此页有交互表单，提取可能导致表单失效，已停止"
            );
            // A PDF writer may synthesize an empty popup for a sticky note.
            if ty != b"Popup" {
                *counts.entry(ty.to_vec()).or_default() += 1;
            }
        }
    }
    Ok(counts)
}

impl Pdf {
    /// Snapshot only the source documents used by the requested pages. No
    /// native handle, draft buffer or undo history crosses the thread boundary.
    pub fn extract_source(&self, pages: &[usize]) -> Result<SearchSource> {
        ensure!(self.editable(), "此 PDF 限制提取页面");
        ensure!(
            (1..=crate::printing::MAX_OUTPUT_PAGES).contains(&pages.len()),
            "请选择 1 至 {} 页",
            crate::printing::MAX_OUTPUT_PAGES
        );
        ensure!(
            pages.windows(2).all(|pair| pair[0] < pair[1]),
            "请按原页序选择页面，每页只提取一次"
        );
        let mut selected = Vec::with_capacity(pages.len());
        for &i in pages {
            let p = self.pages.get(i).context("页码已变化，请重新选择")?;
            ensure!(p.copyable(), "第 {} 页不允许复制", i + 1);
            selected.push(p.clone());
        }
        Pdf { pages: selected }.search_source()
    }

    fn extraction_checks(&self, reuse: bool, stop: &AtomicBool) -> Result<CheckedPages> {
        let mut groups = HashMap::new();
        for (i, p) in self.pages.iter().enumerate() {
            groups
                .entry(Rc::as_ptr(&p.src))
                .or_insert_with(Vec::new)
                .push(i);
        }
        let mut expected = vec![Annotations::new(); self.pages.len()];
        let mut shared = None;
        let reuse = reuse && self.complete_source();
        for group in groups.into_values() {
            ensure_active(stop)?;
            let source = &self.pages[group[0]];
            let doc = page::open(source.source_bytes()?).context("无法安全提取原文件")?;
            let root = doc.catalog()?;
            ensure!(
                !root.has(b"AcroForm") && !root.has(b"OCProperties"),
                "此 PDF 含交互表单或可选图层，提取可能改变内容，已停止"
            );
            let ids: Vec<_> = doc.page_iter().take(source.src.count + 1).collect();
            ensure!(ids.len() == source.src.count, "原始页数不一致，已停止提取");
            for i in group {
                ensure_active(stop)?;
                let p = &self.pages[i];
                let id = ids[p.ordinal()];
                let mut counts = annotations(&doc, id)?;
                for note in &p.notes {
                    let ty = if note.inline {
                        b"FreeText".as_slice()
                    } else {
                        b"Text".as_slice()
                    };
                    *counts.entry(ty.to_vec()).or_default() += 1;
                }
                expected[i] = counts;
            }
            if reuse && expected.iter().all(Annotations::is_empty) {
                shared = Some(split::SharedSource::new(doc, ids));
            }
        }
        Ok(CheckedPages {
            annotations: expected,
            source: shared,
        })
    }
}

impl SearchSource {
    pub fn stage_pdf(self, path: &Path) -> Result<tempfile::NamedTempFile> {
        let stop = AtomicBool::new(false);
        let selected = self.comparison_pdf(&stop)?;
        ensure!(selected.editable(), "此 PDF 限制提取页面");
        ensure!(
            (1..=crate::printing::MAX_OUTPUT_PAGES).contains(&selected.pages.len()),
            "页数超出可提取范围"
        );
        let expected = selected.extraction_checks(false, &stop)?;
        selected.stage_selected(path, &expected.annotations, None, &stop)
    }
}

fn ensure_active(stop: &AtomicBool) -> Result<()> {
    ensure!(
        !stop.load(std::sync::atomic::Ordering::Relaxed),
        "已取消拆分"
    );
    Ok(())
}

impl Pdf {
    fn stage_selected(
        mut self,
        path: &Path,
        expected: &[Annotations],
        source: Option<&split::SharedSource>,
        stop: &AtomicBool,
    ) -> Result<tempfile::NamedTempFile> {
        ensure_active(stop)?;
        let bytes = if let Some(source) = source {
            source.assemble(&self.pages, stop)?
        } else {
            // Native page copying can silently substitute CJK characters or
            // drop symbols. Reattach original resources after adding notes.
            for p in &mut self.pages {
                p.preserve_content = true;
            }
            self.bytes().context("无法组装所选页")?
        };
        ensure!(
            bytes.len() <= 256 * 1024 * 1024,
            "提取结果超过 256 MiB，请分批提取"
        );
        ensure_active(stop)?;
        let check = page::open(&bytes).context("提取后的 PDF 结构异常")?;
        let ids: Vec<_> = check.page_iter().take(expected.len() + 1).collect();
        let present: HashSet<_> = ids.iter().copied().collect();
        ensure!(
            ids.len() == expected.len() && present.len() == ids.len(),
            "提取后的页数不正确"
        );
        // In particular, a link or thread must not smuggle an omitted page's
        // contents into a file that the user may share with somebody else.
        ensure!(
            check.objects.iter().all(|(id, o)| {
                !matches!(
                    o.as_dict()
                        .and_then(|d| d.get(b"Type"))
                        .and_then(Object::as_name),
                    Ok(b"Page")
                ) || present.contains(id)
            }),
            "存在指向未选页面的引用，已停止提取"
        );
        for (i, id) in ids.into_iter().enumerate() {
            ensure!(
                annotations(&check, id)? == expected[i],
                "输出第 {} 页的批注或链接发生变化，已停止提取",
                i + 1
            );
        }
        drop(check);
        let verified = Pdf::read(&bytes).context("提取后的 PDF 无法重新打开")?;
        ensure!(verified.pages.len() == expected.len(), "提取后的页数不正确");
        for (i, (before, after)) in self.pages.iter().zip(&verified.pages).enumerate() {
            ensure_active(stop)?;
            ensure!(
                before
                    .size()
                    .iter()
                    .zip(after.size())
                    .all(|(a, b)| (a - b).abs() < 0.05)
                    && before.comparison_text()? == after.comparison_text()?,
                "输出第 {} 页的尺寸或文字不匹配，已停止提取",
                i + 1
            );
        }
        crate::stage_file(path, false, |file| Ok(file.write_all(&bytes)?))
    }
}
