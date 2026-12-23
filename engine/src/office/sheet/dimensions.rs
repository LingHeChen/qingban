//! Physical worksheet geometry. Heights are in points and column widths in
//! 96-dpi pixels. All ranges are inclusive, in original worksheet order.
use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Vertical {
    Top,
    Center,
    #[default]
    Bottom,
}

pub(super) fn digit_width(font: Option<Node>) -> f32 {
    // Excel measures the widest digit of the Normal style at 96 dpi. Keep
    // the conversion deterministic even when the workbook font is missing.
    let name = font
        .and_then(|f| attr(child(f, "name")?, "val"))
        .unwrap_or("");
    let size = font
        .and_then(|f| number(child(f, "sz")?, "val"))
        .filter(|s| s.is_finite())
        .unwrap_or(11.);
    let em = match name.to_ascii_lowercase().as_str() {
        "arial" | "helvetica" => 0.556,
        "courier new" | "consolas" | "微软雅黑" | "microsoft yahei" => 0.59,
        _ => 0.5,
    };
    (size * em * (96. / 72.)).round().clamp(3., 64.)
}

pub(super) fn pixels(width: f32, digit: f32) -> f32 {
    // ECMA-376 CT_Col.width already includes the padding and grid stroke.
    ((width + (128. / digit).floor() / 256.) * digit)
        .floor()
        .clamp(1., 4096.)
}

pub(super) fn valid_height(height: f32) -> bool {
    height.is_finite() && height > 0.
}

#[derive(Default)]
pub(super) struct RowHeights {
    // Store only row overrides. A cumulative sum keeps point-to-row queries
    // logarithmic without allocating for empty gaps or unindexed rows.
    entries: Vec<(u32, f32, f64)>,
}

impl RowHeights {
    pub fn push(&mut self, row: usize, height: f32) {
        let height = height.clamp(0.75, 409.5);
        let sum = self.entries.last().map_or(0., |v| v.2);
        self.entries
            .push((row as u32, height, sum + f64::from(height)));
    }
    fn get(&self, row: usize) -> Option<f32> {
        self.entries
            .binary_search_by_key(&(row as u32), |v| v.0)
            .ok()
            .map(|i| self.entries[i].1)
    }
    fn top(&self, row: usize, default: f32) -> f64 {
        let n = self.entries.partition_point(|v| (v.0 as usize) < row);
        let fixed = if n == 0 { 0. } else { self.entries[n - 1].2 };
        fixed + (row - n) as f64 * f64::from(default)
    }
}

#[derive(Default)]
pub(super) struct Merges {
    horizontal: BTreeMap<Coord, usize>,
    // (start, end, maximum covered row up to here). A very tall merge
    // never expands into a million entries.
    vertical: Vec<(Coord, Coord, usize)>,
}
impl Merges {
    pub fn add(&mut self, start: Coord, end: Coord) {
        if start.0 == end.0 {
            self.horizontal.insert(start, end.1);
        } else {
            self.vertical.push((start, end, 0));
        }
    }
    pub fn finish(&mut self) {
        self.vertical.sort_unstable();
        let mut last = 0;
        for (_, end, prefix) in &mut self.vertical {
            last = last.max(end.0);
            *prefix = last;
        }
    }
    fn bounds(&self, at: Coord) -> (Coord, Coord) {
        if let Some((&start, &last)) = self.horizontal.range(..=at).next_back()
            && at.0 == start.0
            && at.1 <= last
        {
            return (start, (at.0, last));
        }
        let end = self.vertical.partition_point(|&(start, _, _)| start <= at);
        for &(a, b, last) in self.vertical[..end].iter().rev() {
            if last < at.0 {
                break;
            }
            if at.0 <= b.0 && a.1 <= at.1 && at.1 <= b.1 {
                return (a, b);
            }
        }
        (at, at)
    }
}

impl Sheet {
    pub fn merged_bounds(&self, at: Coord) -> (Coord, Coord) {
        self.layout().merges.bounds(at)
    }
    pub(crate) fn vertical_merges(&self) -> impl Iterator<Item = (Coord, Coord)> + '_ {
        self.layout()
            .merges
            .vertical
            .iter()
            .map(|&(a, b, _)| (a, b))
    }
    pub fn default_row_height(&self) -> Option<f32> {
        self.data().default_height
    }
    fn with_heights<T>(&self, read: impl FnOnce(&RowHeights) -> T) -> T {
        let data = self.data();
        if let Some(p) = &data.paged
            && let Ok(h) = p.heights.read()
        {
            return read(&h);
        }
        read(&data.heights)
    }
    pub fn custom_row_height(&self, row: usize) -> Option<f32> {
        self.with_heights(|h| h.get(row))
    }
    pub fn row_top(&self, row: usize, default: f32) -> f64 {
        self.with_heights(|h| h.top(row, default))
    }
    pub fn has_custom_heights(&self) -> bool {
        self.with_heights(|h| !h.entries.is_empty())
    }
}
