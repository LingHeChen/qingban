//! Convert worksheet anchors to print coordinates once per plan. Positions
//! are kept in points (f64 for accurate differences near row 1,048,576).
use super::*;
use crate::office::sheet::SheetDrawing;

pub(super) fn width(sh: &Sheet, col: usize) -> f32 {
    (sh.column_width(col) * 0.75).clamp(0.75, 3072.)
}
pub(super) fn extent(sh: &Sheet, used: Coord) -> Coord {
    sh.drawings().iter().fold(used, |(r, c), d| {
        let (y, x) = d.from;
        let (row, col) = if let Some(((end_y, end_x), off)) = d.to {
            (
                end_y.saturating_sub(usize::from(off[1] <= 0.)),
                end_x.saturating_sub(usize::from(off[0] <= 0.)),
            )
        } else {
            let [w, h] = d.object.size();
            let unit = sh.default_row_height().unwrap_or(BASE_ROW);
            let bottom = sh.row_top(y, unit) + f64::from(h + d.offset[1]);
            let (mut row, mut last) = (y, ROWS - 1);
            while row < last {
                let mid = row + (last - row) / 2;
                if sh.row_top(mid + 1, unit) + 0.001 < bottom {
                    row = mid + 1;
                } else {
                    last = mid;
                }
            }
            let mut room = w + d.offset[0];
            let mut col = x;
            while col < COLS - 1 && room > width(sh, col) + 0.001 {
                room -= width(sh, col);
                col += 1;
            }
            (row, col)
        };
        (r.max(row).max(y), c.max(col).max(x))
    })
}

fn prefix(values: &[f32]) -> Vec<f64> {
    let mut p = Vec::with_capacity(values.len() + 1);
    p.push(0.);
    for v in values {
        p.push(p.last().unwrap() + f64::from(*v));
    }
    p
}
#[derive(Default)]
pub(super) struct Regions {
    xs: Vec<f64>,
    ys: Vec<f64>,
    row_unit: f64,
    positions: Vec<[f64; 4]>,
}
impl Regions {
    fn row(&self, i: usize) -> f64 {
        self.ys.get(i).copied().unwrap_or(i as f64 * self.row_unit)
    }
    pub(super) fn new(plan: &Table, sh: &Sheet) -> Self {
        if plan.area.mapped.is_some() || sh.is_csv() || sh.drawings().is_empty() {
            return Self::default();
        }
        let mut regions = Self {
            xs: prefix(&plan.widths),
            ys: prefix(&plan.heights),
            row_unit: f64::from(plan.default_height),
            positions: vec![],
        };
        // No row allocation in fixed-height mode, even for the last sheet row.
        let (r, c) = plan.area.first;
        let end = c + plan.area.cols;
        let position = |(row, col): Coord, off: [f32; 2]| {
            let y = if row < r {
                -((r - row) as f64) * regions.row_unit
            } else {
                let n = row - r;
                regions.row(n.min(plan.area.rows))
                    + n.saturating_sub(plan.area.rows) as f64 * regions.row_unit
            };
            let x = if col < c {
                -(col..c).map(|n| f64::from(width(sh, n))).sum::<f64>()
            } else if col > end {
                regions.xs[plan.area.cols]
                    + (end..col).map(|n| f64::from(width(sh, n))).sum::<f64>()
            } else {
                regions.xs[col - c]
            };
            [x + f64::from(off[0]), y + f64::from(off[1])]
        };
        regions.positions = sh
            .drawings()
            .iter()
            .map(|d: &SheetDrawing| {
                let [x, y] = position(d.from, d.offset);
                let [w, h] = d.object.size().map(f64::from);
                let [right, bottom] =
                    d.to.map(|(at, off)| position(at, off))
                        .unwrap_or([x + w, y + h]);
                [x, y, right - x, bottom - y]
            })
            .collect();
        regions
    }
    /// Derive indivisible column/row intervals from the actual print
    /// coordinates. Explicit page breaks still win. Oversize objects are
    /// intentionally tiled, so they can never force an empty page.
    pub(super) fn protected_bands(&self, vertical: bool, capacity: f32) -> Vec<Range<usize>> {
        let prefix = if vertical { &self.ys } else { &self.xs };
        let uniform = vertical && prefix.len() <= 1;
        let unit = self.row_unit;
        let i = usize::from(vertical);
        let mut bands = vec![];
        for p in &self.positions {
            let start = p[i];
            let stop = start + p[i + 2];
            if start < 0. || stop <= start || stop - start > f64::from(capacity) + 0.01 {
                continue;
            }
            let first = if uniform {
                ((start + 0.01) / unit).floor() as usize
            } else {
                prefix
                    .partition_point(|x| *x <= start + 0.01)
                    .saturating_sub(1)
            };
            let end = if uniform {
                ((stop - 0.01) / unit).ceil() as usize
            } else {
                prefix.partition_point(|x| *x < stop - 0.01)
            };
            let (a, b) = if uniform {
                (first as f64 * unit, end as f64 * unit)
            } else {
                let (Some(&a), Some(&b)) = (prefix.get(first), prefix.get(end)) else {
                    continue;
                };
                (a, b)
            };
            if end > first + 1 && b - a <= f64::from(capacity) + 0.02 {
                bands.push(first..end);
            }
        }
        bands.sort_by_key(|r| std::cmp::Reverse(r.start));
        bands
    }
    pub(super) fn draw(
        &self,
        out: &mut Writer,
        items: &[SheetDrawing],
        at: Coord,
        clip: [f32; 4],
        scale: f32,
    ) {
        if self.positions.is_empty() {
            return;
        }
        let x0 = self.xs[at.1];
        let y0 = self.row(at.0);
        for (d, [x, y, w, h]) in items.iter().zip(&self.positions) {
            let rect = [
                clip[0] + (x - x0) as f32 * scale,
                clip[1] + (y - y0) as f32 * scale,
                *w as f32 * scale,
                *h as f32 * scale,
            ];
            slides::draw_embedded(out, &d.object, rect, clip);
        }
    }
}
pub(super) fn before_graphic(bands: &[Range<usize>], first: usize, mut next: usize) -> usize {
    // Descending starts also handle adjacent overlapping graphics in one pass.
    for band in bands {
        if band.start > first && band.start < next && next < band.end {
            next = band.start;
        }
    }
    next
}
pub(super) fn standalone(out: &mut Writer, items: &[SheetDrawing], f: Frame) -> Result<()> {
    let d = items.first().context("独立图表页中没有可绘制的图表")?;
    let [w, h] = d.object.size();
    let k = (f.w / w).min(f.h / h);
    let rect = [
        f.x + (f.w - w * k) * 0.5,
        f.y + (f.h - h * k) * 0.5,
        w * k,
        h * k,
    ];
    slides::draw_embedded(out, &d.object, rect, rect);
    Ok(())
}
