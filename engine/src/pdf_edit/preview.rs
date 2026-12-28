//! Text replacement previews use the actual edit transaction on an isolated
//! source. Only immutable bytes and view state leave the UI thread.
use super::{Content, Id, Item, Pdf};
use crate::native::Note;
use anyhow::{Context, Result, ensure};
use std::sync::Arc;

const SOURCE_LIMIT: usize = 32 * 1024 * 1024;

/// Cache while the source page, its rotation and its pending notes are
/// unchanged. Cloning this value for another draft shares the same snapshot.
#[derive(Clone)]
pub struct PreviewSource {
    data: Arc<[u8]>,
    ordinal: usize,
    turns: i32,
    notes: Arc<[Note]>,
}

pub struct PreviewPage {
    /// Actual post-transaction selection in rotated, visible page points.
    pub rect: [f32; 4],
    pub metrics: TextMetrics,
    /// Width and height of the rendered page, in pixels.
    pub size: [usize; 2],
    pub rgba: Vec<u8>,
}

/// Width is the longest measured line, not the width of its enclosing box.
/// For a retained original line the source PDF defines the advance.
#[derive(Debug, Clone)]
pub struct TextMetrics {
    pub original: bool,
    pub lines: usize,
    pub width: f32,
    pub height: f32,
    pub width_per_mille: u16,
    pub fonts: Vec<String>,
}

impl Item {
    /// Measure an editable text box using the same glyphs and breaks that
    /// will be embedded in the PDF. Never estimate original glyph advances
    /// with the UI font.
    pub fn text_metrics(&self) -> Result<TextMetrics> {
        let Content::Text(text) = &self.content else {
            anyhow::bail!("仅支持文字排版")
        };
        match self.id {
            Id::Original(_) => Ok(TextMetrics {
                original: true,
                lines: 1,
                width: self.rect[2],
                height: self.rect[3],
                width_per_mille: self.style.width_per_mille,
                fonts: Vec::new(),
            }),
            Id::New | Id::Added(_) => {
                super::objects::text_metrics(text, self.size, self.rect[2], self.style)
            }
            _ => anyhow::bail!("请选择已排版的文字"),
        }
    }
}

impl Pdf {
    pub fn preview_source(&self, index: usize) -> Result<PreviewSource> {
        let page = self.pages.get(index).context("找不到此页")?;
        ensure!(self.editable() && page.copyable(), "此 PDF 限制编辑");
        ensure!(
            page.src.len <= SOURCE_LIMIT,
            "原文件超过 32 MiB，已关闭实时预览，仍可应用修改"
        );
        Ok(PreviewSource {
            data: Arc::from(page.source_bytes()?),
            ordinal: page.ordinal(),
            turns: page.turns,
            notes: Arc::from(page.notes.as_slice()),
        })
    }
}

impl PreviewSource {
    /// Run on a worker. Never share a PDFKit/PDFium handle with the editor.
    pub fn render(&self, after: Item, width: usize) -> Result<PreviewPage> {
        ensure!(width > 0, "无效的预览宽度");
        ensure!(
            matches!(
                after.id,
                Id::Original(_) | Id::Paragraph { .. } | Id::Added(_)
            ) && matches!(&after.content, Content::Text(text) if !text.trim().is_empty()),
            "请选择已有的文字并输入预览内容"
        );
        // A visible page may have been reordered, duplicated or imported.
        // Its source ordinal, not the editor's page index, identifies it.
        let mut page = {
            let mut source = Pdf::read(&self.data)?;
            ensure!(self.ordinal < source.pages.len(), "找不到预览的原始页面");
            source.pages.swap_remove(self.ordinal)
        };
        page.turns = self.turns;
        page.notes = self.notes.to_vec();
        let mut local = Pdf { pages: vec![page] };
        // Missing glyphs can move a replacement from its original text
        // operator to a new embedded-font object. Follow the resulting ID.
        let id = local
            .apply_item(0, Some(after.id), Some(after))?
            .context("预览文字为空")?;
        let item = local
            .items(0)?
            .iter()
            .find(|item| item.id == id)
            .context("无法定位替换后的文字")?;
        let rect = item.rect;
        let mut metrics = item.text_metrics()?;
        if let Some(name) = local.source_font(0, id) {
            metrics.fonts.push(name.to_owned());
        }
        let (size, rgba) = local.pages[0].render(width)?;
        Ok(PreviewPage {
            rect,
            metrics,
            size,
            rgba,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;

    fn check_render(doc: &Pdf, index: usize, after: Item) -> Result<(Pdf, Id)> {
        let source = doc.preview_source(index)?;
        let draft = after.clone();
        let page = std::thread::spawn(move || source.render(draft, 490))
            .join()
            .expect("preview worker")?;
        let mut saved = doc.clone();
        let id = saved
            .apply_item(index, Some(after.id), Some(after))?
            .unwrap();
        let actual = saved.items(index)?.iter().find(|it| it.id == id).unwrap();
        let (size, pixels) = saved.pages[index].render(490)?;
        assert_eq!(page.rect, actual.rect);
        assert_eq!(page.metrics.original, matches!(id, Id::Original(_)));
        assert!(page.metrics.lines >= 1 && page.metrics.width <= page.rect[2] + 0.05);
        assert!(!page.metrics.fonts.is_empty());
        assert_eq!(page.size, size);
        assert!(page.rgba == pixels, "preview differs from the applied edit");
        Ok((saved, id))
    }

    #[test]
    fn isolated_preview_matches_edit_after_reorder_font_fallback_and_rotation() -> Result<()> {
        let mut doc = Pdf::read(Kind::Pdf.example().1)?;
        doc.pages.swap(0, 1);
        doc.pages[1].notes.push(Note {
            x: 0.7,
            y: 0.6,
            text: "备注".into(),
            inline: false,
            size: 12.,
        });
        let mut latin = doc
            .items(1)?
            .iter()
            .find(|it| matches!(&it.content, Content::Text(s) if s.contains("Q I N G S H I")))
            .cloned()
            .context("找不到示例文字")?;
        latin.content = Content::Text("春日路线 Route".into());
        let (mut changed, id) = check_render(&doc, 1, latin)?;
        assert!(matches!(id, Id::Added(_)));
        assert!(doc.pages[1].text().contains("Q I N G S H I"));
        changed.pages[1].rotate();
        let mut rotated = changed
            .items(1)?
            .iter()
            .find(|it| it.id == id)
            .unwrap()
            .clone();
        rotated.color = 0x1166aa;
        check_render(&changed, 1, rotated)?;
        Ok(())
    }
}
