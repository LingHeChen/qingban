//! Transfer an editable PDF to a background save without ever sending
//! platform PDF handles (or their reference counts) across threads.
use crate::native::{Note, Pdf};
use anyhow::{Context, Result, ensure};
use std::{collections::HashMap, rc::Rc};

struct PageState {
    source: usize,
    index: usize,
    notes: Vec<Note>,
    turns: i32,
    merged: bool,
    preserve_content: bool,
}

pub struct PdfDraft {
    sources: Vec<Vec<u8>>,
    pages: Vec<PageState>,
}

impl PdfDraft {
    pub fn capture(pdf: &Pdf) -> Result<Self> {
        ensure!(
            pdf.editable() && pdf.pages.iter().all(|p| p.copyable()),
            "此 PDF 限制本地备份"
        );
        let mut ids = HashMap::new();
        let mut sources = Vec::new();
        let mut size = 0_u64;
        let mut pages = Vec::with_capacity(pdf.pages.len());
        for p in &pdf.pages {
            let id = ids.len();
            let source = *ids.entry(Rc::as_ptr(&p.src)).or_insert(id);
            if source == sources.len() {
                let data = p.source_bytes()?;
                size += data.len() as u64;
                ensure!(
                    size <= 256 * 1024 * 1024,
                    "PDF 源文件合计过大，请手动另存副本"
                );
                sources.push(data.to_vec());
            }
            pages.push(PageState {
                source,
                index: p.ordinal(),
                notes: p.notes.clone(),
                turns: p.turns,
                merged: p.merged,
                preserve_content: p.preserve_content,
            });
        }
        Ok(Self { sources, pages })
    }

    pub fn bytes(self) -> Result<Vec<u8>> {
        let mut sources = Vec::with_capacity(self.sources.len());
        for data in self.sources {
            #[cfg(windows)]
            let doc = Pdf::from_vec(data)?;
            #[cfg(target_os = "macos")]
            let doc = Pdf::read(&data)?;
            sources.push(doc);
        }
        let mut pages = Vec::with_capacity(self.pages.len());
        for state in self.pages {
            let mut page = sources[state.source]
                .pages
                .get(state.index)
                .context("PDF 备份缺少源页面")?
                .clone();
            page.notes = state.notes;
            page.turns = state.turns;
            page.merged = state.merged;
            page.preserve_content = state.preserve_content;
            pages.push(page);
        }
        Pdf { pages }.bytes()
    }
}
