//! Excel borders are part of the style, including for empty cells. No
//! per-cell allocation is needed for unedited rows of a paged sheet.
use super::*;
mod xml;
pub(super) use xml::{Table, read};
mod draw;
pub use draw::BorderLines;

/// Ordered by drawing priority when adjacent cells disagree on a shared rule.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BorderStyle {
    Hair,
    Dotted,
    Dashed,
    DashDot,
    DashDotDot,
    #[default]
    Thin,
    MediumDashed,
    MediumDashDot,
    MediumDashDotDot,
    SlantDashDot,
    Medium,
    Thick,
    Double,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Border {
    pub style: BorderStyle,
    pub color: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Borders {
    pub left: Option<Border>,
    pub right: Option<Border>,
    pub top: Option<Border>,
    pub bottom: Option<Border>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BorderPlacement {
    All,
    Outside,
    Inside,
    Horizontal,
    Vertical,
    Top,
    Bottom,
    Left,
    Right,
    Clear,
}

impl BorderPlacement {
    // A merged cell has no internal vertical lines. Apply its horizontal
    // strokes to the component cells as well, as expected by Excel readers.
    fn sides(self, first: bool, last: bool, top: bool, bottom: bool) -> [bool; 4] {
        match self {
            Self::All | Self::Clear => [true; 4],
            Self::Outside => [first, last, top, bottom],
            Self::Inside => [!first, !last, !top, !bottom],
            Self::Horizontal => [false, false, !top, !bottom],
            Self::Vertical => [!first, !last, false, false],
            Self::Top => [false, false, top, false],
            Self::Bottom => [false, false, false, bottom],
            Self::Left => [first, false, false, false],
            Self::Right => [false, last, false, false],
        }
    }
}

impl Sheet {
    /// Read the perimeter of a horizontal merge. Some producers store the
    /// trailing edge on the last (empty) cell, others on the anchor.
    pub fn display_style(&self, at: Coord) -> Format {
        let mut fmt = self.style(at);
        if let Some(&end) = self.layout().merges.get(&at) {
            let tail = self.style((at.0, end)).borders;
            let b = &mut fmt.borders;
            b.right = tail.right.or(b.right);
            b.top = b.top.or(tail.top);
            b.bottom = b.bottom.or(tail.bottom);
        }
        fmt
    }

    // A shared edge may be encoded on both cells. If an opposing stroke
    // already exists, keep it in sync so clearing a cell in a bordered
    // range really removes its outline. Do not create a new adjacent cell.
    fn sync_edge(
        &self,
        changes: &mut BTreeMap<Coord, Format>,
        at: Coord,
        side: fn(&mut Borders) -> &mut Option<Border>,
        line: Option<Border>,
    ) {
        let mut fmt = changes.get(&at).copied().unwrap_or_else(|| self.style(at));
        let other = side(&mut fmt.borders);
        if other.is_some() && *other != line {
            *other = line;
            changes.insert(at, fmt);
        }
    }

    /// Ranges are inclusive, in visible row order. Plan all changes before
    /// writing so protected cells and invalid selections leave no partial edit.
    pub fn apply_borders(
        &mut self,
        ranges: &[(Coord, Coord)],
        rows: Option<&[usize]>,
        placement: BorderPlacement,
        stroke: Border,
    ) -> Result<bool> {
        const LIMIT: usize = 100_000;
        ensure!(!self.is_csv(), "CSV 不保存边框");
        ensure!(!self.readonly(), "工作表不可编辑");
        let line = (placement != BorderPlacement::Clear).then_some(stroke);
        let mut changes = BTreeMap::new();
        let mut total = 0;
        for &((top, left), (bottom, right)) in ranges {
            ensure!(
                top <= bottom && left <= right && bottom < ROWS && right < COLS,
                "选区超出工作表范围"
            );
            for r in top..=bottom {
                let row = match rows {
                    Some(map) => *map
                        .get(r)
                        .filter(|&&n| n < ROWS)
                        .context("筛选选区已失效")?,
                    None => r,
                };
                let start = self.visible_span((row, left)).0;
                let end = self.visible_span((row, right)).1;
                total += end - start + 1;
                ensure!(total <= LIMIT, "选区过大，请分批设置边框");
                let mut col = start;
                while col <= end {
                    let last = self.visible_span((row, col)).1;
                    let [on_left, on_right, on_top, on_bottom] =
                        placement.sides(col == start, last == end, r == top, r == bottom);
                    if !on_left && !on_right && !on_top && !on_bottom {
                        col = last + 1;
                        continue;
                    }
                    if on_left && col == start && col > 0 {
                        let prev = (row, col - 1);
                        self.sync_edge(&mut changes, prev, |b| &mut b.right, line);
                        let anchor = self.visible_span(prev).0;
                        if anchor != prev.1 {
                            self.sync_edge(&mut changes, (row, anchor), |b| &mut b.right, line);
                        }
                    }
                    if on_right && last == end && end + 1 < COLS {
                        self.sync_edge(&mut changes, (row, end + 1), |b| &mut b.left, line);
                    }
                    for c in col..=last {
                        // Never cross into a hidden row or erase a wider merged heading.
                        let contained = |r| {
                            let (a, b) = self.visible_span((r, c));
                            a >= start && b <= end
                        };
                        if rows.is_none() && on_top && r == top && r > 0 && contained(r - 1) {
                            self.sync_edge(&mut changes, (r - 1, c), |b| &mut b.bottom, line);
                        }
                        if rows.is_none()
                            && on_bottom
                            && r == bottom
                            && r + 1 < ROWS
                            && contained(r + 1)
                        {
                            self.sync_edge(&mut changes, (r + 1, c), |b| &mut b.top, line);
                        }
                        let at = (row, c);
                        let fmt = changes.entry(at).or_insert_with(|| self.style(at));
                        let sides = &mut fmt.borders;
                        if on_left && c == col {
                            sides.left = line;
                        }
                        if on_right && (c == last || c == col) {
                            sides.right = line;
                        }
                        if on_top {
                            sides.top = line;
                        }
                        if on_bottom {
                            sides.bottom = line;
                        }
                        if line.is_none() {
                            *sides = Borders::default();
                        }
                    }
                    col = last + 1;
                }
            }
        }
        changes.retain(|&at, fmt| self.style(at) != *fmt);
        for &at in changes.keys() {
            ensure!(
                !self.base_cell(at, |c| c.protected).unwrap_or(false),
                "选区包含受保护的单元格，未更改边框"
            );
        }
        let changed = !changes.is_empty();
        for (at, fmt) in changes {
            self.store_style(at, fmt);
        }
        Ok(changed)
    }
}
