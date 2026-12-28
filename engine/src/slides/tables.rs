//! Native DrawingML tables. A merged rectangle keeps its covered grid cells
//! so that a split, insertion or deletion is reversible in the editor.
use super::{
    graphics::{block, caption, path, rule},
    *,
};
mod clipboard;
mod read;
mod write;
pub(super) use read::read;
pub(super) use write::xml;

const MAX_CELLS: usize = 32_768;
const MAX_AXIS: usize = 2048;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableSpan {
    pub row: usize,
    pub col: usize,
    pub rows: usize,
    pub cols: usize,
}
impl TableSpan {
    pub fn contains(self, r: usize, c: usize) -> bool {
        r >= self.row && r - self.row < self.rows && c >= self.col && c - self.col < self.cols
    }
}
#[derive(Clone)]
pub struct TableCell {
    pub body: Shape,
    /// left, right, top, bottom, descending and ascending diagonals
    pub edges: [Option<Outline>; 6],
    pub anchor: Anchor,
    pub margins: [f32; 4],
    pub direction: TextDirection,
    origin: Option<(usize, usize)>,
}
impl TableCell {
    fn blank() -> Self {
        let mut body = block([0., 0., 1., 1.], None);
        body.style = Style {
            size: 16.,
            color: 0x24384a,
            ..Style::default()
        };
        Self {
            body,
            edges: [None; 6],
            anchor: Anchor::Center,
            margins: [7.2, 3.6, 7.2, 3.6],
            direction: TextDirection::Horizontal,
            origin: None,
        }
    }
    fn empty_like(&self) -> Self {
        let mut c = self.clone();
        c.origin = None;
        c.body.text.clear();
        c.body.image = None;
        Arc::make_mut(&mut c.body.design).text = None;
        c
    }
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.body.text = text.into();
        self.body.sync_text();
    }
    pub fn set_fill(&mut self, fill: Option<u32>) {
        self.body.fill = fill.map(|c| c & 0xffffff);
        self.body.image = None;
        Arc::make_mut(&mut self.body.design).paint = None;
    }
    pub fn set_border(&mut self, color: Option<u32>, width: f32) {
        self.edges[..4].fill(color.map(|c| rule(c & 0xffffff, width.clamp(0.1, 24.))));
    }
    fn shape(&self, [x, y, w, h]: [f32; 4]) -> Shape {
        let mut s = self.body.clone();
        s.x = x;
        s.y = y;
        s.w = w;
        s.h = h;
        s.inset = [self.margins[0], self.margins[1]];
        s.sync_text();
        if s.rich_text().is_none() && !s.text.is_empty() {
            let style = s.style;
            let label = s.text.clone();
            caption(&mut s, &label, style.size, style.color, style.align, "");
            s.style = style;
            s.sync_text();
        }
        if let Some(text) = &mut Arc::make_mut(&mut s.design).text {
            text.anchor = self.anchor;
            text.right = self.margins[2];
            text.bottom = self.margins[3];
            text.direction = self.direction;
            text.fit = true;
        }
        s
    }
}

#[derive(Clone)]
pub struct SlideTable {
    pub widths: Vec<f32>,
    pub heights: Vec<f32>,
    pub cells: Vec<Vec<TableCell>>,
    pub header: bool,
    pub banded: bool,
    pub accent: u32,
    pub rtl: bool,
    spans: Vec<TableSpan>,
    row_origins: Vec<Option<usize>>,
    col_origins: Vec<Option<usize>>,
}

fn dimensions(rows: usize, cols: usize) -> Result<()> {
    ensure!(
        (1..=MAX_AXIS).contains(&rows)
            && (1..=MAX_AXIS).contains(&cols)
            && rows * cols <= MAX_CELLS,
        "表格需要至少一行一列，单边最多 {MAX_AXIS} 格，总计最多 {MAX_CELLS} 格"
    );
    Ok(())
}

impl SlideTable {
    pub fn new(rows: usize, cols: usize) -> Result<Self> {
        dimensions(rows, cols)?;
        let mut table = Self {
            widths: vec![120.; cols],
            heights: vec![38.; rows],
            cells: vec![vec![TableCell::blank(); cols]; rows],
            header: true,
            banded: true,
            accent: 0x087c71,
            spans: Vec::new(),
            rtl: false,
            row_origins: vec![None; rows],
            col_origins: vec![None; cols],
        };
        table.apply_style(table.accent, true, true);
        Ok(table)
    }
    pub fn rows(&self) -> usize {
        self.heights.len()
    }
    pub fn cols(&self) -> usize {
        self.widths.len()
    }
    pub fn spans(&self) -> &[TableSpan] {
        &self.spans
    }
    pub fn span_at(&self, row: usize, col: usize) -> TableSpan {
        self.spans
            .iter()
            .copied()
            .find(|s| s.contains(row, col))
            .unwrap_or(TableSpan {
                row,
                col,
                rows: 1,
                cols: 1,
            })
    }
    pub fn apply_style(&mut self, accent: u32, header: bool, banded: bool) {
        self.accent = accent & 0xffffff;
        self.header = header;
        self.banded = banded;
        for (r, row) in self.cells.iter_mut().enumerate() {
            let head = header && r == 0;
            let stripe = banded && r % 2 == usize::from(header);
            let fill = if head {
                self.accent
            } else {
                blend(0xffffff, self.accent, if stripe { 0.13 } else { 0.035 })
            };
            for cell in row {
                cell.set_fill(Some(fill));
                cell.set_border(Some(0xffffff), 1.);
                cell.body.style.bold = head;
                cell.body.style.color = if head { contrast(fill) } else { 0x25364a };
                cell.body.sync_text();
            }
        }
    }
    pub fn merge(&mut self, span: TableSpan) -> Result<()> {
        let TableSpan {
            row,
            col,
            rows,
            cols,
        } = span;
        ensure!(
            row < self.rows()
                && col < self.cols()
                && rows > 0
                && cols > 0
                && rows <= self.rows() - row
                && cols <= self.cols() - col
                && (rows > 1 || cols > 1),
            "请选择表格内至少两个相邻单元格"
        );
        ensure!(
            self.spans.iter().all(|s| s.row + s.rows <= row
                || s.col + s.cols <= col
                || s.row >= row + rows
                || s.col >= col + cols),
            "合并区域重叠，请先拆分已有合并单元格"
        );
        let mut merged = String::new();
        for line in &mut self.cells[row..row + rows] {
            for c in &mut line[col..col + cols] {
                if !c.body.text.is_empty() {
                    if !merged.is_empty() {
                        merged.push('\n');
                    }
                    merged.push_str(&c.body.text);
                    c.set_text("");
                }
            }
        }
        self.cells[row][col].set_text(merged);
        self.spans.push(span);
        Ok(())
    }
    pub fn split(&mut self, row: usize, col: usize) -> bool {
        let before = self.spans.len();
        self.spans.retain(|s| !s.contains(row, col));
        self.spans.len() != before
    }
    pub fn insert_row(&mut self, at: usize) -> Result<()> {
        self.change_axis(at, true, true)
    }
    pub fn insert_column(&mut self, at: usize) -> Result<()> {
        self.change_axis(at, false, true)
    }
    pub fn remove_row(&mut self, at: usize) -> Result<()> {
        self.change_axis(at, true, false)
    }
    pub fn remove_column(&mut self, at: usize) -> Result<()> {
        self.change_axis(at, false, false)
    }
    fn change_axis(&mut self, at: usize, vertical: bool, insert: bool) -> Result<()> {
        let (rows, cols) = (self.rows(), self.cols());
        let count = if vertical { rows } else { cols };
        ensure!(at < count || insert && at == count, "行列位置无效");
        let target = if insert {
            count + 1
        } else {
            count.saturating_sub(1)
        };
        dimensions(
            if vertical { target } else { rows },
            if vertical { cols } else { target },
        )?;
        if !insert {
            // Removing a merge anchor promotes its neighbour. Imported files
            // may keep real content there that is visible only after a split.
            for span in &self.spans {
                let (row, col) = (span.row, span.col);
                if (vertical && row == at && span.rows > 1)
                    || (!vertical && col == at && span.cols > 1)
                {
                    let (r, c) = if vertical {
                        (row + 1, col)
                    } else {
                        (row, col + 1)
                    };
                    let next = &self.cells[r][c].body;
                    ensure!(
                        next.text.is_empty() && next.image.is_none(),
                        "合并单元格内还有隐藏内容，请先拆分再删除行列"
                    );
                }
            }
        }
        let from = at.min(count - 1);
        for span in &mut self.spans {
            let TableSpan { row, col, .. } = *span;
            let (start, len) = if vertical {
                (&mut span.row, &mut span.rows)
            } else {
                (&mut span.col, &mut span.cols)
            };
            if insert {
                if at <= *start {
                    *start += 1;
                } else if at < *start + *len {
                    *len += 1;
                }
            } else if at < *start {
                *start -= 1;
            } else if at < *start + *len {
                if at == *start && *len > 1 {
                    let top = self.cells[row][col].clone();
                    self.cells[row + usize::from(vertical)][col + usize::from(!vertical)] = top;
                }
                *len -= 1;
            }
        }
        self.spans.retain(|s| s.rows * s.cols > 1);
        let (sizes, origins) = if vertical {
            (&mut self.heights, &mut self.row_origins)
        } else {
            (&mut self.widths, &mut self.col_origins)
        };
        if insert {
            sizes.insert(at, sizes[from]);
            origins.insert(at, None);
            if vertical {
                self.cells.insert(
                    at,
                    self.cells[from].iter().map(TableCell::empty_like).collect(),
                );
            } else {
                for row in &mut self.cells {
                    row.insert(at, row[from].empty_like());
                }
            }
        } else {
            sizes.remove(at);
            origins.remove(at);
            if vertical {
                self.cells.remove(at);
            } else {
                for row in &mut self.cells {
                    row.remove(at);
                }
            }
        }
        Ok(())
    }
    /// Paste spreadsheet text starting at a cell, retaining formats and extending
    /// the grid if necessary. Reject partial writes through a merged range.
    pub fn paste(&mut self, row: usize, col: usize, text: &str) -> Result<()> {
        ensure!(row < self.rows() && col < self.cols(), "单元格不存在");
        ensure!(text.len() <= 4 * 1024 * 1024, "粘贴的数据过大");
        let mut fields = vec![];
        let (mut height, mut width) = (0, 0);
        sheet::read_tsv(text, |i, j, s| {
            ensure!(
                i < MAX_AXIS && j < MAX_AXIS && fields.len() < MAX_CELLS,
                "粘贴区域过大"
            );
            fields.push((i, j, s));
            height = height.max(i + 1);
            width = width.max(j + 1);
            Ok(())
        })?;
        dimensions(self.rows().max(row + height), self.cols().max(col + width))?;
        ensure!(
            self.spans.iter().all(|s| s.row + s.rows <= row
                || s.col + s.cols <= col
                || s.row >= row + height
                || s.col >= col + width),
            "粘贴范围包含合并单元格，请先拆分"
        );
        while self.cols() < col + width {
            self.insert_column(self.cols())?;
        }
        while self.rows() < row + height {
            self.insert_row(self.rows())?;
        }
        for (r, c, s) in fields {
            self.cells[row + r][col + c].set_text(s);
        }
        Ok(())
    }
    pub fn tsv(&self) -> String {
        self.selection_text(TableSpan {
            row: 0,
            col: 0,
            rows: self.rows(),
            cols: self.cols(),
        })
    }
    pub fn selection_text(&self, span: TableSpan) -> String {
        let mut text = String::new();
        for (r, row) in self.cells.iter().skip(span.row).take(span.rows).enumerate() {
            if r > 0 {
                text.push('\n');
            }
            for (c, cell) in row.iter().skip(span.col).take(span.cols).enumerate() {
                if c > 0 {
                    text.push('\t');
                }
                if span.cols == 1 && r > 0 && r == span.rows - 1 && cell.body.text.is_empty() {
                    text.push_str("\"\"");
                } else {
                    sheet::tsv_field(&mut text, &cell.body.text);
                }
            }
        }
        text
    }
    pub fn cell_at(&self, x: f32, y: f32) -> (usize, usize) {
        let at = |lengths: &[f32], fraction: f32| {
            let mut p = fraction * lengths.iter().sum::<f32>();
            lengths
                .iter()
                .position(|&w| {
                    p -= w;
                    p < 0.
                })
                .unwrap_or(lengths.len() - 1)
        };
        let s = self.span_at(
            at(&self.heights, y),
            at(&self.widths, if self.rtl { 1. - x } else { x }),
        );
        (s.row, s.col)
    }
    pub fn cell_bounds(&self, r: usize, c: usize) -> [f32; 4] {
        let span = self.span_at(r, c);
        let range = |sizes: &[f32], a: usize, n: usize| {
            let total = sizes.iter().sum::<f32>();
            (
                sizes[..a].iter().sum::<f32>() / total,
                sizes[a..a + n].iter().sum::<f32>() / total,
            )
        };
        let (x, w) = range(&self.widths, span.col, span.cols);
        let (y, h) = range(&self.heights, span.row, span.rows);
        [if self.rtl { 1. - x - w } else { x }, y, w, h]
    }
    fn map(&self) -> Result<Vec<Option<TableSpan>>> {
        let (rows, cols) = (self.rows(), self.cols());
        dimensions(rows, cols)?;
        ensure!(
            self.cells.len() == rows
                && self.cells.iter().all(|r| r.len() == cols)
                && self.row_origins.len() == rows
                && self.col_origins.len() == cols,
            "表格网格不完整"
        );
        ensure!(
            self.widths
                .iter()
                .chain(&self.heights)
                .all(|v| v.is_finite() && *v > 0. && *v <= 32000.),
            "行高或列宽无效"
        );
        let mut map = vec![None; rows * cols];
        for s in &self.spans {
            ensure!(
                s.row + s.rows <= rows && s.col + s.cols <= cols,
                "无效的合并区域"
            );
            for r in s.row..s.row + s.rows {
                for c in s.col..s.col + s.cols {
                    ensure!(map[r * cols + c].replace(*s).is_none(), "重叠的合并区域");
                }
            }
        }
        Ok(map)
    }

    pub(super) fn render(&self) -> Result<Group> {
        let map = self.map()?;
        let cols = self.cols();
        let offsets = |values: &[f32]| {
            let mut p = vec![0.];
            for v in values {
                p.push(p.last().unwrap() + v);
            }
            p
        };
        let x = offsets(&self.widths);
        let y = offsets(&self.heights);
        let width = x[cols];
        let height = y[self.rows()];
        let mut objects = Vec::new();
        // Resolve shared edges before painting. A neighboring fill must never
        // cover half of the rule; a merged cell must have no interior rules.
        let mut rules = BTreeMap::<(usize, usize, usize), Outline>::new();
        let mut diagonals = Vec::new();
        let flip = |a: f32| if self.rtl { width - a } else { a };
        for (r, row) in self.cells.iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                let s = map[r * cols + c].unwrap_or(TableSpan {
                    row: r,
                    col: c,
                    rows: 1,
                    cols: 1,
                });
                if (s.row, s.col) != (r, c) {
                    continue;
                }
                let (b, e) = (r + s.rows, c + s.cols);
                let (left, right, top, bottom) = (
                    flip(x[c]).min(flip(x[e])),
                    flip(x[c]).max(flip(x[e])),
                    y[r],
                    y[b],
                );
                objects.push(cell.shape([left, top, right - left, bottom - top]));
                let mut add = |key, edge: Option<Outline>| {
                    if let Some(line) = edge
                        && line.width > 0.
                        && line.alpha > 0.
                    {
                        let entry = rules.entry(key).or_insert(line);
                        if line.width >= entry.width {
                            *entry = line;
                        }
                    }
                };
                for j in r..b {
                    let l = usize::from(self.rtl);
                    add((0, j, c), self.cells[j][c].edges[l].or(cell.edges[l]));
                    add(
                        (0, j, e),
                        self.cells[j][e - 1].edges[1 - l].or(cell.edges[1 - l]),
                    );
                }
                for i in c..e {
                    add((1, r, i), self.cells[r][i].edges[2].or(cell.edges[2]));
                    add((1, b, i), self.cells[b - 1][i].edges[3].or(cell.edges[3]));
                }
                for (i, a, z) in [
                    (4, [left, top], [right, bottom]),
                    (5, [left, bottom], [right, top]),
                ] {
                    if let Some(edge) = cell.edges[i]
                        && let Some(diag) = path(vec![a, z], None, Some(edge), false)
                    {
                        diagonals.push(diag);
                    }
                }
            }
        }
        for ((axis, row, col), pen) in rules {
            let a = [flip(x[col]), y[row]];
            let b = if axis == 0 {
                [a[0], y[row + 1]]
            } else {
                [flip(x[col + 1]), a[1]]
            };
            if let Some(line) = path(vec![a, b], None, Some(pen), false) {
                objects.push(line);
            }
        }
        objects.extend(diagonals);
        Ok(Group {
            space: [0., 0., width, height],
            objects,
        })
    }
}

pub(super) fn contrast(rgb: u32) -> u32 {
    let [_, r, g, b] = rgb.to_be_bytes();
    if (r as u32) * 299 + (g as u32) * 587 + (b as u32) * 114 > 152_000 {
        0x1d3040
    } else {
        0xffffff
    }
}
