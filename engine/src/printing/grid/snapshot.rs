//! A single borderless in-memory page at the dimensions of the chosen cells.
//! No printer, paper settings, source path or temporary export is involved.
use super::*;
use image::{
    ExtendedColorType, ImageEncoder,
    codecs::png::{CompressionType, FilterType, PngEncoder},
};
use std::io::{self, Write};
#[cfg(test)]
mod tests;

const MAX_TEXT: usize = 1024 * 1024;
const EDGE: f32 = 4096.;
const PIXELS: usize = 8_000_000;
const MAX_RATIO: f32 = 128.;
const TOO_LARGE: &str = "选区过大或过于狭长，无法生成清晰的图片，请分段复制";

// Measuring registers glyphs too. Keep both passes bounded, including cells
// with an explicit row height that skip the initial measurement pass.
#[derive(Default)]
pub(super) struct TextBudget(usize);
impl TextBudget {
    pub fn done(&self, stop: &AtomicBool) -> bool {
        self.0 > MAX_TEXT || stop.load(Relaxed)
    }
    pub fn accept(&mut self, text: &str) -> bool {
        self.0 = if bounded(text).len() != text.len() {
            MAX_TEXT + 1
        } else {
            self.0.saturating_add(text.len())
        };
        self.0 <= MAX_TEXT
    }
    pub fn validate(&self, stop: &AtomicBool) -> Result<()> {
        check(stop)?;
        ensure!(
            self.0 <= MAX_TEXT,
            "选区文字过多，无法完整生成图片，请缩小选区"
        );
        Ok(())
    }
}

pub struct SheetSnapshot {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub formulas: FormulaReport,
}

impl Area {
    fn for_snapshot(sh: &Sheet, view: &SheetView, stop: &AtomicBool) -> Result<Self> {
        let (first, last) = view.selection.context("请先选择一个连续的单元格区域")?;
        ensure!(
            first.0 <= last.0 && first.1 <= last.1 && last.0 < ROWS && last.1 < COLS,
            "选区无效，请重新选择"
        );
        let rows = last.0 - first.0 + 1;
        let cols = last.1 - first.1 + 1;
        ensure!(
            rows.saturating_mul(cols) <= AUTO_CELLS,
            "一次最多复制 {AUTO_CELLS} 个单元格，请缩小选区"
        );
        ensure!(
            !sh.hidden && !sh.chart_sheet(),
            "请在可见的普通工作表中选择单元格"
        );
        // Merge definitions and conditional formats follow sheetData. Only
        // index the source here, never materialize the whole worksheet.
        sh.finish_index(stop)?;
        check(stop)?;
        let mut area = Self {
            first,
            rows,
            cols,
            mapped: view.filtered.clone(),
            snapshot: true,
        };
        if let Some(map) = &view.filtered {
            let order = map
                .get(first.0..=last.0)
                .context("筛选范围已变化，请重新选择")?;
            let mut used = HashSet::with_capacity(rows);
            let bottom = sh.view_extent().0;
            ensure!(
                order
                    .iter()
                    .all(|&r| r < ROWS && r <= bottom && used.insert(r)),
                "筛选行已变化，请重新筛选"
            );
            if order.windows(2).all(|pair| pair[1] == pair[0] + 1) {
                area.first.0 = order[0];
                area.mapped = None;
            }
        }
        area.validate_snapshot(sh, stop)?;
        Ok(area)
    }

    fn validate_snapshot(&self, sh: &Sheet, stop: &AtomicBool) -> Result<()> {
        let cols = (self.first.1..self.first.1 + self.cols)
            .filter(|&c| !sh.column_hidden(c))
            .collect::<Vec<_>>();
        ensure!(!cols.is_empty(), "所选列均已隐藏");
        let width = cols.iter().map(|&c| drawings::width(sh, c)).sum::<f32>();
        ensure!(width > 0. && width <= EDGE, "{TOO_LARGE}");
        let default = sh.default_row_height().unwrap_or(BASE_ROW);
        let mut height = 0.;
        let mut merged = HashSet::new();
        for i in 0..self.rows {
            check(stop)?;
            let row = self.row(i);
            if sh.row_hidden(row) {
                continue;
            }
            height += sh.custom_row_height(row).unwrap_or(default);
            ensure!(height <= EDGE, "{TOO_LARGE}");
            for &col in &cols {
                let (a, b) = sh.merged_bounds((row, col));
                if a == b || !merged.insert(a) {
                    continue;
                }
                // An anchor hidden or sorted out of the selection would
                // otherwise turn a populated merge into a plausible blank.
                let count = b.0 - a.0 + 1;
                let intact = i.checked_sub(row - a.0).is_some_and(|start| {
                    start + count <= self.rows && (0..count).all(|n| self.row(start + n) == a.0 + n)
                });
                ensure!(
                    intact
                        && a.1 >= self.first.1
                        && b.1 < self.first.1 + self.cols
                        && !sh.row_hidden(a.0)
                        && !sh.column_hidden(a.1),
                    "请完整选择合并区域 {}:{}，并确保首格可见、行序连续",
                    address(a),
                    address(b)
                );
            }
        }
        ensure!(height > 0., "所选行均已隐藏");
        Ok(())
    }
}

struct EncoderOutput<'a> {
    png: Vec<u8>,
    stop: &'a AtomicBool,
}
impl Write for EncoderOutput<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.stop.load(Relaxed) {
            return Err(io::Error::other("已取消"));
        }
        self.png.write(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The rectangle is inclusive and uses displayed row numbers like SheetView.
/// Cells outside it, including those hidden by a filter, never contribute
/// pixels. The caller decides how to report cached/unavailable formula values.
pub fn sheet_snapshot(
    book: &Book,
    view: &SheetView,
    grid_lines: bool,
    stop: &AtomicBool,
) -> Result<SheetSnapshot> {
    check(stop)?;
    let sh = book.sheets.get(view.index).context("所选工作表已不存在")?;
    let area = Area::for_snapshot(sh, view, stop)?;
    let opt = GridOptions {
        scope: Scope::Selection,
        scale: Scale::Actual,
        grid_lines,
        center: false,
        ..Default::default()
    };
    let mut budget = 16usize << 20;
    let mut f = Frame {
        x: 0.,
        y: 0.,
        w: EDGE,
        h: EDGE,
    };
    let table = Table::new(book, view.index, area, f, &opt, stop, &mut budget)?;
    check(stop)?;
    ensure!(table.pages() == 1 && !table.limited, "{TOO_LARGE}");
    f.w = table.widths.iter().sum();
    f.h = (0..table.area.rows).map(|r| table.height(r)).sum();
    let (short, long) = (f.w.min(f.h), f.w.max(f.h));
    ensure!(
        short >= 1. && long <= EDGE && long / short <= MAX_RATIO,
        "{TOO_LARGE}"
    );
    // A 192 DPI target gives two pixels for one 96 DPI worksheet pixel.
    // Never shrink below one pixel per point to force a huge selection to fit.
    let scale = (192.0f32 / 72.)
        .min(EDGE / long)
        .min((PIXELS as f32 / (f.w * f.h)).sqrt());
    ensure!(scale >= 1., "{TOO_LARGE}");
    let mut writer = Writer::new()?;
    writer.page(f.w, f.h);
    writer.geom(0, [0., 0., f.w, f.h], 0xffffff);
    let formulas = table.draw(book, 0, &mut writer, f, &opt, stop)?;
    drop(table);
    check(stop)?;
    let pdf = crate::native::Pdf::read(&writer.finish()?)?;
    check(stop)?;
    ensure!(pdf.pages.len() == 1, "未能完整生成选区图片");
    let page = &pdf.pages[0];
    let mut request = (f.w * scale).floor().max(1.) as usize;
    let [w, h] = page.render_size(request);
    if w.saturating_mul(h) > PIXELS {
        request = request.saturating_sub(1).max(1);
    }
    let [w, h] = page.render_size(request);
    ensure!(
        w > 0 && h > 0 && w.saturating_mul(h) <= PIXELS,
        "{TOO_LARGE}"
    );
    let ([w, h], rgba) = page.render(request)?;
    drop(pdf);
    check(stop)?;
    let (width, height) = (w as u32, h as u32);
    let mut output = EncoderOutput {
        png: Vec::new(),
        stop,
    };
    let encoded = PngEncoder::new_with_quality(&mut output, CompressionType::Fast, FilterType::Sub)
        .write_image(&rgba, width, height, ExtendedColorType::Rgba8);
    check(stop)?;
    encoded?;
    Ok(SheetSnapshot {
        png: output.png,
        width,
        height,
        formulas,
    })
}
