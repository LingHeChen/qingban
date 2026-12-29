//! Lower Markdown to printable paragraphs and figures. Every code block has
//! a text or figure payload. Its optional border is a separate paint command.
use super::*;
use crate::{
    markdown::{BlockKind, parse},
    office::word::TableCell,
};

#[derive(Default)]
pub(super) struct Marks {
    pub table_headers: Vec<usize>,
    pub code: HashMap<usize, Border>,
}

#[derive(Clone, Copy)]
pub(super) enum Border {
    Code,
    Mermaid,
}

pub(in crate::printing) fn markdown(
    source: &str,
    path: Option<&Path>,
    f: Frame,
    stop: &AtomicBool,
) -> Result<Document> {
    let mut numbering = ListState::default();
    let mut flow = Flow::new(f, (1, f.w, f.w), &mut numbering)?;
    let mut lines: Vec<Paragraph> = Vec::new();
    let mut marks = Marks::default();
    let mut previous_heading = false;
    for (i, block) in parse(source).into_iter().enumerate() {
        check(stop)?;
        let mut p = Paragraph::default();
        p.text = block.content.text;
        // Measure a Mermaid fence once, before adding list/quote prefixes.
        // If layout fails, keep the original source as printable code.
        if let BlockKind::Code(lang) = &block.kind {
            let mermaid = lang.eq_ignore_ascii_case("mermaid");
            if mermaid && let Some(line) = diagram::line(&p.text, f, &flow.metrics.font, stop) {
                flow.figures.insert(lines.len(), line);
                if previous_heading && let Some(heading) = lines.last_mut() {
                    heading.set_keep_next(true);
                }
            } else {
                marks.code.insert(
                    lines.len(),
                    if mermaid {
                        Border::Mermaid
                    } else {
                        Border::Code
                    },
                );
            }
        } else if block.indent > 0 {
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
        if block.quote > 0 && !matches!(block.kind, BlockKind::Code(_)) {
            p.style.color = 0x087a68;
            p.text = format!("│  {}", p.text);
        }
        previous_heading = matches!(block.kind, BlockKind::Heading(_));
        match block.kind {
            BlockKind::Heading(n) => {
                p.style.bold = true;
                p.style.size = [23., 18., 15., 14., 13., 12.][(n - 1) as usize];
                p.before = if lines.is_empty() { 0. } else { 10. };
            }
            BlockKind::Code(_) => {
                p.style.size = 10.;
                p.style.font = Some("Courier New");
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
                if header && cols > 0 {
                    marks.table_headers.push(lines.len());
                }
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
    check(stop)?;
    flow.paginate(&lines, &[], marks, stop)
}

impl Flow<'_> {
    /// Each page slice has its own outline. Keep the code as searchable
    /// text and use the same bounded line wrapper as the rest of the document.
    pub(super) fn code_block(
        &mut self,
        p: &Paragraph,
        index: usize,
        border: Border,
        stop: &AtomicBool,
    ) -> Result<()> {
        const PAD: f32 = 9.;
        let mut lines = wrap(
            p,
            String::new(),
            self.f.w - 2. * PAD,
            self.f.h - 2. * PAD,
            Exclusions::default(),
            &mut self.metrics,
            stop,
        )?
        .into_iter()
        .peekable();
        while let Some(start) = lines.peek() {
            check(stop)?;
            if self.space() + 0.01 < 2. * PAD + start.height {
                self.next(false)?;
            }
            if self.doc.1[index] == usize::MAX {
                self.doc.1[index] = self.doc.0.len() - 1;
            }
            let (x, top, w) = (self.f.x, self.y, self.f.w);
            let slot = self.page().len();
            self.page().push(Placed {
                rect: [x, top, w, 0.],
                content: Ink::BlockBorder(border),
            });
            self.y += PAD;
            // Take at least one line. The wrap height limit above guarantees
            // it fits on an empty page, even at the narrowest allowed size.
            loop {
                let line = lines.next().unwrap();
                let y = self.y;
                self.y += line.height;
                line.put(self.page(), x + PAD, y);
                if !lines
                    .peek()
                    .is_some_and(|l| l.height + PAD <= self.space() + 0.01)
                {
                    break;
                }
            }
            self.y += PAD;
            self.page()[slot].rect[3] = self.y - top;
        }
        self.y += p.after;
        Ok(())
    }
}

impl Border {
    pub(super) fn draw(self, out: &mut Writer, rect: [f32; 4], borders: MarkdownBorders) {
        let enabled = match self {
            Self::Code => borders.code,
            Self::Mermaid => borders.mermaid,
        };
        if enabled {
            rounded::outline(out, rect, 6., 0xb8c8cd, 0.8);
        }
    }
}
