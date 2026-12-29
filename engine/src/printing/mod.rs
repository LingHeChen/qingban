//! Print layout is independent of the window, the printer and the PDF viewer.
//! An immutable plan can render either a single preview page or a set of output
//! pages. No printer or native dialog is touched by the pagination worker.
mod document;
mod grid;
mod pages;
pub(crate) mod placement;
#[path = "../slides/print.rs"]
pub(crate) mod slides;

pub use grid::{GridOptions, Scale, Scope, SheetSnapshot, SheetView, sheet_snapshot};
pub use pages::{PageChoice, page_numbers};

use crate::{
    Align, Body, Style,
    native::Writer,
    office::{
        formula::FormulaReport,
        sheet::Book,
        slides::Deck,
        word::{PageContent, PageLayout, Paragraph, Section},
    },
};
use anyhow::{Context, Result, ensure};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};

pub const MAX_OUTPUT_PAGES: usize = 1000;
pub const POINTS_PER_MM: f32 = 72. / 25.4;

/// Render the same editable object used by the sheet and slide painters.
/// The temporary page stays in memory, including when running via MCP.
#[cfg(feature = "mcp")]
pub fn drawing_preview(object: &crate::office::DrawingObject, pixels: usize) -> Result<Vec<u8>> {
    let [w, h] = object.size();
    let mut out = Writer::new()?;
    out.page(w, h);
    let rect = [0., 0., w, h];
    out.geom(0, rect, 0xffffff);
    slides::draw_embedded(&mut out, object, rect, rect);
    let pdf = crate::native::Pdf::read(&out.finish()?)?;
    let ([width, height], rgba) = pdf.pages[0].render(pixels.clamp(1, 1024))?;
    let mut image = std::io::Cursor::new(Vec::new());
    image::write_buffer_with_format(
        &mut image,
        &rgba,
        width as u32,
        height as u32,
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )?;
    Ok(image.into_inner())
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Paper {
    #[default]
    A4,
    A3,
    A5,
    B5,
    Letter,
    Legal,
    Original([f32; 2]),
}

impl Paper {
    pub const STANDARD: [Self; 6] = [
        Self::A4,
        Self::A3,
        Self::A5,
        Self::B5,
        Self::Letter,
        Self::Legal,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::A4 => "A4",
            Self::A3 => "A3",
            Self::A5 => "A5",
            Self::B5 => "B5",
            Self::Letter => "Letter",
            Self::Legal => "Legal",
            Self::Original(_) => "文档原尺寸",
        }
    }
    pub fn size(self) -> [f32; 2] {
        match self {
            Self::A4 => [595., 842.],
            Self::A3 => [842., 1191.],
            Self::A5 => [420., 595.],
            Self::B5 => [499., 709.],
            Self::Letter => [612., 792.],
            Self::Legal => [612., 1008.],
            Self::Original(size) => size,
        }
    }
    fn from_size([w, h]: [f32; 2]) -> Self {
        let raw = [w.min(h), w.max(h)];
        Self::STANDARD
            .into_iter()
            .find(|p| {
                let size = p.size();
                (size[0] - raw[0]).abs() < 1.5 && (size[1] - raw[1]).abs() < 1.5
            })
            .unwrap_or(Self::Original(raw))
    }
}

/// Applied only when painting. These options never decide which blocks
/// are parsed, what is printed, or where a page break falls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarkdownBorders {
    pub code: bool,
    pub mermaid: bool,
}
impl Default for MarkdownBorders {
    fn default() -> Self {
        Self {
            code: true,
            mermaid: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub paper: Paper,
    pub landscape: bool,
    /// Top, right, bottom and left, in millimetres.
    pub margins: [f32; 4],
    pub header: bool,
    pub page_numbers: bool,
    pub markdown_borders: MarkdownBorders,
    pub grid: GridOptions,
    pub slides_per_page: usize,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            paper: Paper::A4,
            landscape: false,
            margins: [20.; 4],
            header: false,
            page_numbers: false,
            markdown_borders: MarkdownBorders::default(),
            grid: GridOptions::default(),
            slides_per_page: 1,
        }
    }
}
impl Settings {
    fn sheet_defaults() -> Self {
        Self {
            landscape: true,
            margins: [12.; 4],
            header: true,
            page_numbers: true,
            ..Default::default()
        }
    }
    /// Apply the active sheet's explicit settings without forcing an
    /// uninitialized or partially indexed workbook to load.
    pub fn for_sheet(sh: &crate::office::sheet::Sheet) -> Self {
        use crate::office::sheet::address;
        let mut s = Self::sheet_defaults();
        let mut first = 0;
        let mut last = if sh.initialized() && sh.has_dimension() {
            sh.view_extent().0
        } else {
            crate::office::sheet::ROWS - 1
        };
        if let Some((a, b)) = sh.print_area {
            s.grid.scope = Scope::Area;
            s.grid.area = format!("{}:{}", address(a), address(b));
            first = a.0;
            last = last.min(b.0);
        }
        if let Some((a, b)) = sh.print_titles
            && a >= first
            && b <= last
        {
            s.grid.repeat = a - first + 1;
            s.grid.repeat_rows = b - a + 1;
        }
        if let Some(setup) = sh.print_layout() {
            if let Some(percent) = setup.scale {
                s.grid.scale = Scale::Percent;
                s.grid.percent = percent;
            }
            s.grid.grid_lines = setup.grid_lines.unwrap_or_else(|| sh.show_grid_lines());
            s.landscape = setup.landscape.unwrap_or(s.landscape);
            s.paper = match setup.paper {
                Some(1) => Paper::Letter,
                Some(5) => Paper::Legal,
                Some(8) => Paper::A3,
                Some(9) => Paper::A4,
                Some(11) => Paper::A5,
                _ => s.paper,
            };
            if let Some(m) = setup.margins_mm {
                s.margins = m;
                if s.frame().is_err() {
                    s.margins = [12.; 4]
                }
            }
            s.grid.breaks = setup
                .row_breaks
                .iter()
                .copied()
                .filter(|&row| row > first && row <= last)
                .map(|row| (row - first + 1).to_string())
                .collect::<Vec<_>>()
                .join(",");
        }
        s
    }
    pub fn for_body(body: &Body) -> Self {
        let mut s = Self::default();
        match body {
            Body::Sheet(_) => return Self::sheet_defaults(),
            Body::Word(d) => {
                if let Some([w, h]) = d.page_size {
                    s.paper = Paper::from_size([w, h]);
                    s.landscape = w > h;
                }
                if let Some(points) = d.margins {
                    s.margins = points.map(|v| (v / POINTS_PER_MM * 10.).round() * 0.1);
                    if s.frame().is_err() {
                        s.margins = [20.; 4]
                    }
                }
            }
            Body::Slides(_) => {
                s.landscape = true;
                s.margins = [10.; 4];
            }
            _ => {}
        }
        s
    }
    pub fn size(&self) -> [f32; 2] {
        let [w, h] = self.paper.size();
        if self.landscape { [h, w] } else { [w, h] }
    }
    fn frame(&self) -> Result<Frame> {
        let [width, height] = self.size();
        ensure!(
            [width, height].iter().all(|n| (144.0..=2880.0).contains(n)),
            "纸张尺寸无效"
        );
        ensure!(
            self.margins.iter().all(|n| n.is_finite() && *n >= 0.),
            "页边距不能为负数"
        );
        let [top, right, bottom, left] = self.margins.map(|v| v * POINTS_PER_MM);
        let top = if self.header { top.max(32.) } else { top };
        let bottom = if self.page_numbers {
            bottom.max(30.)
        } else {
            bottom
        };
        let w = width - left - right;
        let h = height - top - bottom;
        ensure!(w >= 72. && h >= 72., "页边距过大，请减小边距或更换纸张");
        Ok(Frame {
            x: left,
            y: top,
            w,
            h,
        })
    }
}

#[derive(Clone, Copy, Debug)]
struct Frame {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

/// Only data that can be shared with an offscreen print worker. PDFKit
/// documents remain on the UI thread, including any access restrictions.
pub enum Source {
    Grid(Book, SheetView),
    Text(Vec<Paragraph>),
    Word(Vec<Paragraph>, Arc<Section>),
    Markdown(String, Option<PathBuf>),
    Slides(Deck),
}
impl Source {
    pub fn capture(body: &Body, path: Option<&Path>, view: SheetView) -> Result<Arc<Self>> {
        Ok(Arc::new(match body {
            Body::Word(d) => Self::Word(d.lines.clone(), d.final_section.clone()),
            Body::Markdown(d) => Self::Markdown(d.text.clone(), path.map(Path::to_owned)),
            Body::Sheet(b) => Self::Grid(b.clone(), view),
            Body::Slides(d) => Self::Slides(d.clone()),
            Body::Pdf(_) => anyhow::bail!("PDF 保留原始页面"),
        }))
    }
}
enum Layout {
    Text(document::Document),
    Grid(Vec<grid::Table>),
    Slides,
}

struct PrintSection {
    first: usize,
    size: [f32; 2],
    frame: Frame,
    bands: PageLayout,
}

pub struct Plan {
    source: Arc<Source>,
    settings: Settings,
    name: String,
    frame: Frame,
    sections: Vec<PrintSection>,
    layout: Layout,
    count: usize,
}

pub(super) fn check(stop: &AtomicBool) -> Result<()> {
    ensure!(!stop.load(Relaxed), "已取消");
    Ok(())
}

impl Plan {
    pub fn create(
        source: Arc<Source>,
        settings: Settings,
        name: String,
        stop: &AtomicBool,
    ) -> Result<Self> {
        check(stop)?;
        let frame = settings.frame()?;
        let mut sections = vec![];
        let (layout, count) = match source.as_ref() {
            Source::Grid(book, view) => {
                let tables = grid::paginate(book, view, frame, &settings.grid, stop)?;
                let pages = tables.iter().map(grid::Table::pages).sum();
                (Layout::Grid(tables), pages)
            }
            Source::Word(lines, last) => {
                let mut doc = document::Document::default();
                let mut numbering = Default::default();
                let ranges = last.ranges(lines);
                let first = ranges.first().context("没有可打印的内容")?.1;
                // Keep the original page setup across section breaks unless
                // the user explicitly selected a different paper or margins.
                let original_size = first.page_size.is_some_and(|[w, h]| {
                    settings.paper == Paper::from_size([w, h]) && settings.landscape == (w > h)
                });
                let original_margins = first.margins.is_some_and(|m| {
                    m.map(|v| (v / POINTS_PER_MM * 10.).round() * 0.1) == settings.margins
                });
                for (range, section) in ranges {
                    check(stop)?;
                    let mut local = settings.clone();
                    if original_size && let Some([w, h]) = section.page_size {
                        local.paper = Paper::from_size([w, h]);
                        local.landscape = w > h;
                    }
                    if original_margins && let Some(m) = section.margins {
                        local.margins = m.map(|v| v / POINTS_PER_MM);
                    }
                    let [w, h] = local.size();
                    let mut f = local.frame().or_else(|_| {
                        // Invalid margins in a later section must not reuse a
                        // frame computed for a different paper or orientation.
                        local.margins = [(w.min(h) * 0.1).min(60.) / POINTS_PER_MM; 4];
                        local.frame()
                    })?;
                    let margins = [f.y, w - f.x - f.w, h - f.y - f.h, f.x];
                    let bands = section.layout([w, h], margins);
                    let [top, _, bottom, _] = bands.margins;
                    f.y = top;
                    f.h = h - top - bottom;
                    let first = doc.0.len();
                    let endnotes = if range.end == lines.len() {
                        lines.as_slice()
                    } else {
                        &[]
                    };
                    doc.append(document::paginate_columns(
                        &lines[range],
                        f,
                        section.columns(f.w),
                        Some(&bands),
                        &mut numbering,
                        endnotes,
                        stop,
                    )?)?;
                    sections.push(PrintSection {
                        first,
                        size: [w, h],
                        frame: f,
                        bands,
                    });
                }
                let pages = doc.0.len();
                (Layout::Text(doc), pages)
            }
            Source::Text(lines) => {
                let doc = document::paginate(lines, frame, stop)?;
                let pages = doc.0.len();
                (Layout::Text(doc), pages)
            }
            Source::Markdown(s, path) => {
                let doc = document::markdown(s, path.as_deref(), frame, stop)?;
                let pages = doc.0.len();
                (Layout::Text(doc), pages)
            }
            Source::Slides(deck) => {
                ensure!(
                    matches!(settings.slides_per_page, 1 | 2 | 4 | 6 | 9),
                    "无效的讲义布局"
                );
                (
                    Layout::Slides,
                    deck.slides.len().div_ceil(settings.slides_per_page),
                )
            }
        };
        check(stop)?;
        ensure!(count > 0, "没有可打印的内容");
        Ok(Self {
            source,
            settings,
            name,
            frame,
            sections,
            layout,
            count,
        })
    }
    pub fn pages(&self) -> usize {
        self.count
    }
    pub fn start_page(&self, index: usize) -> usize {
        match &self.layout {
            Layout::Text(doc) => doc.page_for(index),
            Layout::Slides => index / self.settings.slides_per_page,
            Layout::Grid(_) => 0,
        }
        .min(self.count.saturating_sub(1))
    }
    pub fn size(&self) -> [f32; 2] {
        self.settings.size()
    }
    fn section_at(&self, page: usize) -> Option<&PrintSection> {
        self.sections
            .partition_point(|s| s.first <= page)
            .checked_sub(1)
            .map(|i| &self.sections[i])
    }
    /// Paper size in points, indexed by the original zero-based page.
    pub fn page_size(&self, page: usize) -> [f32; 2] {
        self.section_at(page)
            .map_or_else(|| self.size(), |s| s.size)
    }
    pub fn settings(&self) -> &Settings {
        &self.settings
    }
    /// Redraw the existing pages without running the paginator or Mermaid again.
    pub fn set_markdown_borders(&mut self, borders: MarkdownBorders) {
        self.settings.markdown_borders = borders;
    }
    pub fn describe(&self, page: usize) -> String {
        if page >= self.count {
            return String::new();
        }
        match (&self.layout, self.source.as_ref()) {
            (Layout::Grid(tables), Source::Grid(book, _)) => {
                let (table, n) = grid::lookup(tables, page);
                table.describe(book, n)
            }
            (Layout::Slides, Source::Slides(deck)) => {
                let n = self.settings.slides_per_page;
                let start = page * n + 1;
                let end = ((page + 1) * n).min(deck.slides.len());
                if end == start {
                    format!("第 {start} 张幻灯片")
                } else {
                    format!("第 {start}–{end} 张幻灯片")
                }
            }
            _ => String::new(),
        }
    }
    pub fn seek_progress(&self, page: usize) -> Option<(usize, usize)> {
        if let (Layout::Grid(tables), Source::Grid(book, _)) = (&self.layout, self.source.as_ref())
            && page < self.count
        {
            let (table, n) = grid::lookup(tables, page);
            return table.seek_progress(book, n);
        }
        None
    }
    pub fn hint(&self, page: usize) -> Option<&'static str> {
        if let Layout::Grid(tables) = &self.layout
            && page < self.count
        {
            return grid::lookup(tables, page).0.hint();
        }
        None
    }
    pub fn validate_output(&self, pages: &[usize]) -> Result<()> {
        ensure!(!pages.is_empty(), "没有选中页面");
        ensure!(
            pages.len() <= MAX_OUTPUT_PAGES,
            "一次最多输出 {MAX_OUTPUT_PAGES} 页，请选择页码范围"
        );
        ensure!(pages.iter().all(|&p| p < self.count), "页码超出范围");
        if let Layout::Grid(tables) = &self.layout {
            let total: usize = pages
                .iter()
                .map(|&page| {
                    let (table, n) = grid::lookup(tables, page);
                    table.cells(n)
                })
                .sum();
            ensure!(
                total <= 500_000,
                "所选页面超过 50 万格，请缩小页码或打印区域"
            );
        }
        Ok(())
    }
    /// Page indices are zero-based and refer to the original layout. Page
    /// numbers are stable when printing a subset or exporting individual pages.
    pub fn render(
        &self,
        pages: &[usize],
        stop: &AtomicBool,
        progress: impl FnMut(usize),
    ) -> Result<Vec<u8>> {
        Ok(self.render_report(pages, stop, progress)?.0)
    }
    pub fn render_report(
        &self,
        pages: &[usize],
        stop: &AtomicBool,
        mut progress: impl FnMut(usize),
    ) -> Result<(Vec<u8>, FormulaReport)> {
        self.validate_output(pages)?;
        check(stop)?;
        let mut report = FormulaReport::default();
        let mut out = Writer::new()?;
        for (completed, &page) in pages.iter().enumerate() {
            check(stop)?;
            let section = self.section_at(page);
            let [w, h] = section.map_or_else(|| self.size(), |s| s.size);
            let f = section.map_or(self.frame, |s| s.frame);
            out.page(w, h);
            if let Some(section) = section {
                for item in section.bands.items_in_section(page, section.first) {
                    check(stop)?;
                    match &item.content {
                        PageContent::Image(pic) => out.picture(&pic.bytes, item.rect),
                        PageContent::Rule(color) => out.geom(0, item.rect, *color),
                        PageContent::Text(text, style) => {
                            out.line(&PageLayout::text(text, page, self.count), item.rect, *style)
                        }
                    }
                }
            }
            let mut title = self.name.as_str();
            match (&self.layout, self.source.as_ref()) {
                (Layout::Grid(tables), Source::Grid(book, _)) => {
                    let (table, n) = grid::lookup(tables, page);
                    title = table.name(book);
                    report.append(table.draw(book, n, &mut out, f, &self.settings.grid, stop)?);
                }
                (Layout::Text(doc), _) => {
                    doc.draw(page, &mut out, self.settings.markdown_borders, stop)?
                }
                (Layout::Slides, Source::Slides(deck)) => {
                    slides::draw(&mut out, deck, f, page, self.settings.slides_per_page, stop)?
                }
                _ => unreachable!(),
            }
            let label = Style {
                size: 9.,
                color: 0x53646a,
                ..Style::default()
            };
            if self.settings.header {
                out.line(
                    title,
                    [f.x, f.y - 21., f.w, 15.],
                    Style {
                        bold: true,
                        ..label
                    },
                );
                out.geom(0, [f.x, f.y - 6., f.w, 0.5], 0xd4dfe0);
            }
            if self.settings.page_numbers {
                out.line(
                    &format!("{} / {}", page + 1, self.count),
                    [f.x, f.y + f.h + 7., f.w, 16.],
                    Style {
                        align: Align::Center,
                        ..label
                    },
                );
            }
            progress(completed + 1);
        }
        check(stop)?;
        Ok((out.finish()?, report))
    }
}
