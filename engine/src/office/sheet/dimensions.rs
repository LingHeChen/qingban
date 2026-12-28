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
    pub(super) hidden: Vec<u32>,
}

impl RowHeights {
    pub fn push(&mut self, row: usize, height: Option<f32>, hidden: bool) {
        let height = height.map_or(0., |h| h.clamp(0.75, 409.5));
        if hidden {
            self.hidden.push(row as u32);
        }
        let sum = self.entries.last().map_or(0., |v| v.2);
        self.entries.push((
            row as u32,
            height,
            sum + if hidden { 0. } else { f64::from(height) },
        ));
    }
    pub(super) fn get(&self, row: usize) -> Option<f32> {
        self.entries
            .binary_search_by_key(&(row as u32), |v| v.0)
            .ok()
            .map(|i| self.entries[i].1)
            .filter(|h| *h > 0.)
    }
    fn top(&self, row: usize, default: f32) -> f64 {
        let n = self.entries.partition_point(|v| (v.0 as usize) < row);
        let fixed = if n == 0 { 0. } else { self.entries[n - 1].2 };
        fixed + (row - n) as f64 * f64::from(default)
    }
}

#[derive(Default)]
pub(super) struct Merges {
    pub(super) extent: Coord,
    horizontal: BTreeMap<Coord, usize>,
    // (start, end, maximum covered row up to here). A very tall merge
    // never expands into a million entries.
    vertical: Vec<(Coord, Coord, usize)>,
}
impl Merges {
    pub fn add(&mut self, start: Coord, end: Coord) {
        self.extent.0 = self.extent.0.max(end.0);
        self.extent.1 = self.extent.1.max(end.1);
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
    pub(super) fn ranges(&self) -> impl Iterator<Item = (Coord, Coord)> + '_ {
        self.horizontal
            .iter()
            .map(|(&a, &c)| (a, (a.0, c)))
            .chain(self.vertical.iter().map(|&(a, b, _)| (a, b)))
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
    pub(super) fn merges(&self) -> &Merges {
        self.merged
            .as_deref()
            .unwrap_or_else(|| &self.layout().merges)
    }
    pub fn merged_bounds(&self, at: Coord) -> (Coord, Coord) {
        self.merges().bounds(at)
    }
    pub(crate) fn vertical_merges(&self) -> impl Iterator<Item = (Coord, Coord)> + '_ {
        self.merges().vertical.iter().map(|&(a, b, _)| (a, b))
    }
    pub fn default_row_height(&self) -> Option<f32> {
        self.data().default_height
    }
    pub(super) fn with_heights<T>(&self, read: impl FnOnce(&RowHeights) -> T) -> T {
        let data = self.data();
        if let Some(p) = &data.paged
            && let Ok(h) = p.heights.read()
        {
            return read(&h);
        }
        read(&data.heights)
    }
    pub fn custom_row_height(&self, row: usize) -> Option<f32> {
        self.edited_height(row)
            .unwrap_or_else(|| self.with_heights(|h| h.get(row)))
    }
    /// Physical coordinates. Filtering and sorting never change these flags.
    pub fn row_hidden(&self, row: usize) -> bool {
        self.with_hidden(|hidden| hidden.binary_search(&(row as u32)).is_ok())
    }
    pub fn has_hidden_rows(&self) -> bool {
        self.with_hidden(|hidden| !hidden.is_empty())
    }
    /// An unfiltered selection spans physical coordinates, including any
    /// collapsed rows in the middle. Keep a single shared, ordered map for
    /// all its areas. A sheet without hidden rows needs no extra storage.
    #[cfg(feature = "mcp")]
    pub fn selection_rows(&self, last: usize, stop: &AtomicBool) -> Result<Option<Vec<usize>>> {
        ensure!(last < ROWS, "选区行号越界");
        self.index_layout(last, stop)?;
        Ok(self.with_hidden(|hidden| {
            let count = hidden.partition_point(|&x| (x as usize) <= last);
            if count == 0 {
                return None;
            }
            let mut rows = Vec::with_capacity(last + 1 - count);
            let mut start = 0;
            for &skip in &hidden[..count] {
                rows.extend(start..skip as usize);
                start = skip as usize + 1;
            }
            rows.extend(start..=last);
            Some(rows)
        }))
    }
    // Skip a whole run of collapsed rows in logarithmic time. Within one
    // consecutive run, hidden[i] - i is constant.
    pub fn visible_row(&self, row: usize, backwards: bool) -> Option<usize> {
        self.with_hidden(|rows| {
            let Ok(index) = rows.binary_search(&(row as u32)) else {
                return Some(row);
            };
            let key = row - index;
            let mut lo = if backwards { 0 } else { index + 1 };
            let mut hi = if backwards { index } else { rows.len() };
            while lo < hi {
                let mid = (lo + hi) / 2;
                if rows[mid] as usize - mid < key + usize::from(!backwards) {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            if backwards {
                (key + lo).checked_sub(1)
            } else {
                (key + lo < ROWS).then_some(key + lo)
            }
        })
    }
    pub fn visible_rows(
        &self,
        range: std::ops::Range<usize>,
    ) -> impl Iterator<Item = usize> + Clone + '_ {
        let hide = self.has_hidden_rows();
        let mut next = range.start;
        std::iter::from_fn(move || {
            if next >= range.end {
                return None;
            }
            let row = if hide {
                self.visible_row(next, false)?
            } else {
                next
            };
            next = row + 1;
            (row < range.end).then_some(row)
        })
    }
    pub fn column_hidden(&self, col: usize) -> bool {
        self.sizing
            .columns
            .get(&col)
            .copied()
            .unwrap_or_else(|| self.data().hidden_columns.contains(&col))
    }
    pub fn has_hidden_columns(&self) -> bool {
        self.sizing.columns.values().any(|&v| v)
            || self
                .data()
                .hidden_columns
                .iter()
                .any(|c| !self.sizing.columns.contains_key(c))
    }
    pub fn cell_hidden(&self, at: Coord) -> bool {
        self.column_hidden(at.1) || self.row_hidden(at.0)
    }
    pub fn visible_column(&self, mut col: usize, backwards: bool) -> Option<usize> {
        while self.column_hidden(col) {
            col = if backwards {
                col.checked_sub(1)?
            } else {
                col + 1
            };
        }
        (col < COLS).then_some(col)
    }
    pub fn prepare_visible(&self, range: std::ops::Range<usize>, stop: &AtomicBool) -> Result<()> {
        if range.is_empty() || stop.load(std::sync::atomic::Ordering::Relaxed) {
            return Ok(());
        }
        self.index_layout(range.end - 1, stop)?;
        if !self.has_hidden_rows() {
            return self.prepare(range, stop);
        }
        for r in self.visible_rows(range) {
            if stop.load(std::sync::atomic::Ordering::Relaxed) {
                break;
            }
            self.prepare(r..r + 1, stop)?;
        }
        Ok(())
    }
    /// Index row metadata without decoding the cells. This is called only by
    /// background consumers that need an exact layout through a given row.
    pub(crate) fn index_layout(&self, last: usize, stop: &AtomicBool) -> Result<()> {
        if let Some(p) = &self.load()?.paged {
            p.ensure(last, stop)?;
        }
        Ok(())
    }
    pub fn row_top(&self, row: usize, default: f32) -> f64 {
        self.with_heights(|h| h.top(row, default)) + self.sizing.offset(row, default)
    }
    pub fn has_custom_heights(&self) -> bool {
        !self.sizing.rows.is_empty() || self.with_heights(|h| !h.entries.is_empty())
    }
}
