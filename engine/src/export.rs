//! PDF export shares layout and drawing with the print preview.
use crate::{
    Align, Body, Picture,
    native::Writer,
    office::word::Paragraph,
    printing::{PageChoice, Plan, Scope, Settings, Source, page_numbers, slides::draw_slide},
};
use anyhow::{Result, ensure};
use std::sync::atomic::AtomicBool;

pub fn pdf(body: &Body) -> Result<Vec<u8>> {
    pdf_at(body, None)
}
pub fn pdf_at(body: &Body, path: Option<&std::path::Path>) -> Result<Vec<u8>> {
    match body {
        Body::Pdf(p) => p.bytes(),
        Body::Slides(d) => {
            let mut out = Writer::new()?;
            for slide in &d.slides {
                out.page(d.width, d.height);
                draw_slide(&mut out, slide, [0., 0., d.width, d.height], 1.);
            }
            out.finish()
        }
        _ => {
            let mut settings = Settings::for_body(body);
            settings.grid.scope = Scope::Workbook;
            let source = Source::capture(body, path, Default::default())?;
            let stop = AtomicBool::new(false);
            let name = path
                .and_then(|path| path.file_stem())
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let plan = Plan::create(source, settings, name, &stop)?;
            let pages = page_numbers(PageChoice::All, 0, plan.pages(), "")?;
            plan.render(&pages, &stop, |_| {})
        }
    }
}
pub fn images(images: &[Picture]) -> Result<Vec<u8>> {
    ensure!(!images.is_empty(), "请选择图片");
    let mut out = Writer::new()?;
    for pic in images {
        let (w, h) = if pic.width > pic.height {
            (842., 595.)
        } else {
            (595., 842.)
        };
        let scale = ((w - 32.) / pic.width).min((h - 32.) / pic.height);
        let (iw, ih) = (pic.width * scale, pic.height * scale);
        out.page(w, h);
        out.picture(&pic.bytes, [(w - iw) / 2., (h - ih) / 2., iw, ih]);
    }
    out.finish()
}
pub(crate) fn markdown(text: &str, path: Option<&std::path::Path>) -> Vec<Paragraph> {
    use crate::{
        markdown::{BlockKind, parse},
        office::word::TableCell,
    };
    let mut lines = Vec::new();
    for (i, block) in parse(text).into_iter().enumerate() {
        let mut p = Paragraph::default();
        p.text = block.content.text;
        if block.indent > 0 {
            let marker = match block.task {
                Some(true) => "[x]",
                Some(false) => "[ ]",
                None => &block.marker,
            };
            p.text = format!(
                "{}{marker}  {}",
                "   ".repeat(block.indent.saturating_sub(1).min(12)),
                p.text
            );
        }
        if block.quote > 0 {
            p.style.color = 0x087a68;
            p.text = format!("│  {}", p.text);
        }
        match block.kind {
            BlockKind::Heading(n) => {
                p.style.bold = true;
                p.style.size = [23., 18., 15., 14., 13., 12.][(n - 1) as usize];
                p.before = if i > 0 { 10. } else { 0. };
            }
            BlockKind::Code(_) => {
                p.style.size = 10.5;
                p.style.color = 0x294d64;
                p.text.truncate(p.text.trim_end_matches('\n').len());
            }
            BlockKind::Image(url) => {
                if let Some(pic) = crate::markdown::picture(path, &url) {
                    p.images.push(pic);
                } else if p.text.is_empty() {
                    p.text = "（图片不可用）".into()
                }
                p.style.align = Align::Center;
                p.style.size = 10.;
            }
            BlockKind::Row { header, columns } => {
                let cols = block.cells.len();
                for (col, cell) in block.cells.into_iter().enumerate() {
                    let mut item = Paragraph::default();
                    item.text = cell.text;
                    item.style.bold = header;
                    item.style.size = 10.5;
                    item.style.align = columns.get(col).copied().unwrap_or_default();
                    item.cell = Some(TableCell { row: i, col, cols });
                    lines.push(item);
                }
                continue;
            }
            BlockKind::Rule => {
                p.text = "─".repeat(28);
                p.style.color = 0xcbd6d3;
            }
            BlockKind::Text => {}
        }
        lines.push(p)
    }
    lines
}
