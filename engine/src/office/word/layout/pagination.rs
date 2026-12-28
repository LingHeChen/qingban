//! Page-start decisions shared by the editor and vector output. Renderers
//! measure text with their own fonts. All measurements here are in points,
//! without paragraph spacing, which is collapsed exactly once below.
use super::*;

#[derive(Clone, Copy, Default)]
pub struct ParagraphMeasure {
    lines: usize,
    first: f32,
    pair: f32,
    total: f32,
    forced: bool,
}

impl ParagraphMeasure {
    pub fn read(items: impl IntoIterator<Item = (f32, bool)>) -> Self {
        let mut m = Self::default();
        for (h, manual_break) in items {
            if manual_break {
                m.forced = true;
                break;
            }
            m.lines += 1;
            m.total += h;
            if m.lines == 1 {
                m.first = h;
            }
            if m.lines <= 2 {
                m.pair = m.total;
            }
        }
        m
    }
    fn minimum(self, p: &Paragraph, space: f32) -> f32 {
        // Splitting a three-line paragraph after two lines creates a widow.
        // Moving just the second line then leaves an orphan. Move all three.
        if (p.keep_lines() || p.widow_control() && self.lines <= 3) && self.total <= space + 0.01 {
            self.total
        } else if p.widow_control() && self.pair <= space + 0.01 {
            self.pair
        } else {
            self.first
        }
    }
}

/// One cache per section. Consecutive headings only measure each following
/// paragraph once, and a manual page break always wins over automatic grouping.
#[derive(Default)]
pub struct Pagination {
    pending: VecDeque<(usize, ParagraphMeasure)>,
}
impl Pagination {
    fn preview(
        &mut self,
        i: usize,
        width: f32,
        measure: &mut impl FnMut(usize, f32) -> Option<ParagraphMeasure>,
    ) -> Option<ParagraphMeasure> {
        if let Some((start, _)) = self.pending.front()
            && let Some((_, m)) = self.pending.get(i.checked_sub(*start)?)
        {
            return Some(*m);
        }
        let result = measure(i, width)?;
        self.pending.push_back((i, result));
        Some(result)
    }
    pub fn required(
        &mut self,
        lines: &[Paragraph],
        i: usize,
        [width, full]: [f32; 2],
        current: ParagraphMeasure,
        mut measure: impl FnMut(usize, f32) -> Option<ParagraphMeasure>,
    ) -> f32 {
        while self.pending.front().is_some_and(|(j, _)| *j <= i) {
            self.pending.pop_front();
        }
        let mut required = 0.;
        let mut prefix = 0.;
        // Bound work for documents with keepNext on every paragraph.
        for (j, p) in lines.iter().enumerate().skip(i).take(64) {
            if j != i && p.page_break {
                break;
            }
            if p.cell.is_some() {
                if let Some(h) = table_start(lines, j, width, full, &mut measure)
                    && prefix + h <= full + 0.01
                {
                    required = prefix + h;
                }
                break;
            }
            let m = if j == i {
                current
            } else if let Some(m) = self.preview(j, width, &mut measure) {
                m
            } else {
                break;
            };
            if m.lines == 0 {
                break;
            }
            let (before, after) = Paragraph::spacing_at(lines, j);
            let minimum = before + m.minimum(p, full - before);
            if prefix + minimum > full + 0.01 {
                break;
            }
            required = prefix + minimum;
            if !p.keep_next() || p.break_after() || m.forced {
                break;
            }
            prefix += before + m.total + after;
            if prefix >= full {
                break;
            }
        }
        required
    }
    pub fn move_pair(remaining: f32, full: f32, first: f32, last: f32) -> bool {
        first + last > remaining + 0.01 && first + last <= full + 0.01
    }
}

// A title can be attached to a table. Match TableRow::take's first-line,
// padding and minimum-height constraints without laying out the whole table.
fn table_start(
    lines: &[Paragraph],
    start: usize,
    width: f32,
    full: f32,
    measure: &mut impl FnMut(usize, f32) -> Option<ParagraphMeasure>,
) -> Option<f32> {
    let id = lines[start].cell?.row;
    let row = lines[start].table_row(width)?;
    if row.columns.len() > 63 {
        return None;
    }
    let mut minimum = row.min_height;
    let mut natural = minimum;
    let mut seen = None;
    let mut height = 0.;
    for (i, p) in lines.iter().enumerate().skip(start).take(256) {
        let Some(cell) = p.cell.filter(|c| c.row == id) else {
            break;
        };
        let column = row.columns.get(cell.col)?;
        let new = seen != Some(cell.col);
        if !new && !row.no_split {
            continue;
        }
        let m = measure(i, column.inner_width())?;
        if p.page_break || m.lines == 0 {
            return None;
        }
        let (before, after) = Paragraph::spacing_at(lines, i);
        if new {
            seen = Some(cell.col);
            height = column.padding[0] + column.padding[2];
            minimum =
                minimum.max(height + before + m.first + if m.lines == 1 { after } else { 0. });
        }
        height += before + m.total + after;
        natural = natural.max(height);
    }
    Some(if row.no_split && natural <= full {
        natural
    } else {
        minimum
    })
}
