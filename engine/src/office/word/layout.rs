//! Word's table grid describes logical columns. A row can have fewer cells
//! (gridSpan) and each cell can contain multiple independently editable paragraphs.
//! All positions in this module are in points, relative to the text area.
use super::*;
use std::collections::VecDeque;
mod pagination;
pub use pagination::{Pagination, ParagraphMeasure};

#[derive(Clone, Copy, Debug)]
pub struct Rule {
    pub width: f32,
    pub color: u32,
}
impl Rule {
    pub(super) fn read(n: Node) -> Option<Self> {
        if matches!(attr(n, "val"), None | Some("nil" | "none")) {
            return None;
        }
        Some(Self {
            width: (number(n, "sz").unwrap_or(4.) / 8.).clamp(0.125, 12.),
            color: attr(n, "color").and_then(rgb).unwrap_or(0),
        })
    }
}
fn edge<'a>(parent: Node<'a, 'a>, index: usize) -> Option<Node<'a, 'a>> {
    child(
        parent,
        ["top", "right", "bottom", "left", "insideH", "insideV"][index],
    )
    .or_else(|| match index {
        1 => child(parent, "end"),
        3 => child(parent, "start"),
        _ => None,
    })
}
fn margins(pr: Option<Node>, name: &str, mut base: [f32; 4]) -> [f32; 4] {
    if let Some(m) = pr.and_then(|pr| child(pr, name)) {
        for (i, v) in base.iter_mut().enumerate() {
            if let Some(side) = edge(m, i) {
                *v = if attr(side, "type") == Some("nil") {
                    0.
                } else {
                    (number(side, "w").unwrap_or(0.) / 20.).clamp(0., 144.)
                };
            }
        }
    }
    base
}

#[derive(Clone, Copy)]
pub(super) struct TableStyle {
    padding: [f32; 4],
    edges: [Option<Rule>; 6],
    fill: Option<u32>,
}

impl Default for TableStyle {
    fn default() -> Self {
        Self {
            padding: [0., 5.4, 0., 5.4],
            edges: [None; 6],
            fill: None,
        }
    }
}
impl TableStyle {
    pub fn apply(&mut self, pr: Node) {
        self.padding = margins(Some(pr), "tblCellMar", self.padding);
        if let Some(shade) = child(pr, "shd") {
            self.fill = attr(shade, "fill").and_then(rgb);
        }
        if let Some(borders) = child(pr, "tblBorders") {
            for (i, spec) in self.edges.iter_mut().enumerate() {
                if let Some(side) = edge(borders, i) {
                    *spec = Rule::read(side);
                }
            }
        }
    }
}

#[derive(Clone)]
pub struct Column {
    pub x: f32,
    pub width: f32,
    pub padding: [f32; 4],
    pub fill: Option<u32>,
    edges: [Option<Rule>; 4],
    vertical: f32,
    grid_start: usize,
    merged: bool,
    to_next: bool,
    from_above: bool,
    pub covered: bool,
    pub extra: f32,
}
impl Column {
    pub fn inner_width(&self) -> f32 {
        (self.width - self.padding[1] - self.padding[3]).max(1.)
    }
    /// Centre a shared edge on its grid line so neighbours don't double its weight.
    pub fn rules(&self, height: f32) -> impl Iterator<Item = ([f32; 4], u32)> + '_ {
        self.edges.iter().enumerate().filter_map(move |(i, edge)| {
            let line = (*edge)?;
            let t = line.width;
            let x = self.x;
            let w = self.width;
            Some((
                match i {
                    0 => [x - t / 2., -t / 2., w + t, t],
                    1 => [x + w - t / 2., 0., t, height],
                    2 => [x - t / 2., height - t / 2., w + t, t],
                    _ => [x - t / 2., 0., t, height],
                },
                line.color,
            ))
        })
    }
}

#[derive(Clone)]
pub struct TableRow {
    pub columns: Vec<Column>,
    pub header: bool,
    min_height: f32,
    group_height: f32,
    no_split: bool,
    // Grid columns skipped by an incomplete row are not extra editable cells.
    leading: f32,
    trailing: f32,
}

#[derive(Clone, Copy, Default)]
enum Width {
    Points(f32),
    Ratio(f32),
    #[default]
    Auto,
}
impl Width {
    fn read(n: Option<Node>) -> Self {
        let Some(n) = n else { return Self::Auto };
        let Some(v) = number(n, "w").filter(|v| *v > 0.) else {
            return Self::Auto;
        };
        match attr(n, "type") {
            Some("pct") => Self::Ratio((v / 5000.).min(1.)),
            Some("dxa") | None => Self::Points((v / 20.).min(10000.)),
            _ => Self::Auto,
        }
    }
    fn resolve(self, full: f32) -> f32 {
        match self {
            Self::Points(w) => w.min(full),
            Self::Ratio(r) => full * r,
            Self::Auto => full,
        }
    }
}

#[derive(Default)]
pub(crate) struct TableFormat {
    pub(super) first_paragraph: usize,
    pub(super) ordinary: Option<[usize; 2]>,
    pub(super) mixed: bool,
    can_resize_columns: bool,
    width: Width,
    align: f32,
    indent: f32,
    first_row: usize,
    rows: HashMap<usize, TableRow>,
    cells: HashMap<usize, TableCell>,
}

impl TableFormat {
    pub(super) fn read(tbl: Node, styles: &Styles, first_paragraph: usize) -> Self {
        let pr = child(tbl, "tblPr");
        let property = |name| pr.and_then(|p| child(p, name));
        let grid: Vec<_> = child(tbl, "tblGrid")
            .into_iter()
            .flat_map(|n| n.children())
            .filter(|&n| tag(n, "gridCol"))
            .map(|n| number(n, "w").unwrap_or(0.).clamp(0., 1000000.) / 20.)
            .collect();
        let mut width = Width::read(property("tblW"));
        if matches!(width, Width::Auto) && !grid.is_empty() && grid.iter().all(|w| *w > 0.) {
            width = Width::Points(grid.iter().sum());
        }
        let align = match property("jc").and_then(|n| attr(n, "val")) {
            Some("center") => 0.5,
            Some("right" | "end") => 1.,
            _ => 0.,
        };
        let mut style = property("tblStyle")
            .and_then(|v| attr(v, "val"))
            .and_then(|id| styles.tables.get(id))
            .copied()
            .unwrap_or(styles.default_table);
        if let Some(pr) = pr {
            style.apply(pr);
        }
        let padding = style.padding;
        // Word 2007 and earlier measure tblInd to the first text position.
        let mut indent = property("tblInd")
            .and_then(|n| number(n, "w"))
            .unwrap_or(0.)
            / 20.;
        if styles.legacy_indent {
            indent -= padding[3]
        }
        let ordinary = table::ordinary_grid(tbl);
        let mut format = Self {
            first_paragraph,
            ordinary,
            mixed: ordinary.is_none() && table::simple_structure(tbl, true),
            can_resize_columns: ordinary.is_some_and(|[_, cols]| {
                cols > 1 && grid.len() == cols && grid.iter().all(|w| *w > 0. && *w <= 1584.)
            }),
            width,
            align,
            indent,
            ..Self::default()
        };
        let rows: Vec<_> = tbl.children().filter(|&n| tag(n, "tr")).collect();
        let mut header = true;
        let mut previous = None;
        for (r, &row) in rows.iter().enumerate() {
            let key = row.range().start;
            if r == 0 {
                format.first_row = key;
            }
            let tr = child(row, "trPr");
            let row_prop = |name| tr.and_then(|p| child(p, name));
            let cells: Vec<_> = row.children().filter(|&c| tag(c, "tc")).collect();
            let cols = cells.len();
            header &= row_prop("tblHeader").is_some_and(enabled);
            let height = row_prop("trHeight");
            let skipped = |name| {
                row_prop(name)
                    .and_then(|n| attr(n, "val"))
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(0)
                    .min(grid.len())
            };
            let mut at = skipped("gridBefore");
            let trailing = skipped("gridAfter");
            let mut result = TableRow {
                leading: grid[..at].iter().sum(),
                trailing: grid[grid.len() - trailing..].iter().sum(),
                columns: Vec::with_capacity(cols),
                header,
                group_height: 0.,
                min_height: (height.and_then(|n| number(n, "val")).unwrap_or(0.) / 20.)
                    .clamp(0., 2880.),
                no_split: row_prop("cantSplit").is_some_and(enabled)
                    || height.and_then(|n| attr(n, "hRule")) == Some("exact"),
            };
            for (col, tc) in cells.into_iter().enumerate() {
                format.cells.insert(
                    tc.range().start,
                    TableCell {
                        row: key,
                        col,
                        cols,
                    },
                );
                let cp = child(tc, "tcPr");
                let prop = |name| cp.and_then(|p| child(p, name));
                let span = prop("gridSpan")
                    .and_then(|n| attr(n, "val"))
                    .and_then(|n| n.parse::<usize>().ok())
                    .unwrap_or(1)
                    .clamp(1, 65535);
                let end = at.saturating_add(span);
                let mut weight = grid
                    .get(at..end)
                    .map(|a| a.iter().sum::<f32>())
                    .unwrap_or(0.);
                if weight <= 0. {
                    weight = match Width::read(prop("tcW")) {
                        Width::Points(w) => w,
                        Width::Ratio(r) => r * 500.,
                        _ => span as f32,
                    };
                }
                let cb = prop("tcBorders");
                let mut edges = std::array::from_fn(|i| {
                    let index = match i {
                        0 if r > 0 => 4,
                        2 if r + 1 < rows.len() => 4,
                        1 if col + 1 < cols => 5,
                        3 if col > 0 => 5,
                        _ => i,
                    };
                    // A cell can explicitly switch off a style edge using
                    // nil/none. Absence, on the other hand, inherits it.
                    match cb.and_then(|b| edge(b, i)) {
                        Some(border) => Rule::read(border),
                        None => style.edges[index],
                    }
                });
                let mut from_above = false;
                if prop("vMerge").is_some_and(|v| attr(v, "val") != Some("restart"))
                    && let Some(prev) = previous.and_then(|id| format.rows.get_mut(&id))
                    && let Some(above) = prev
                        .columns
                        .iter_mut()
                        .find(|c| c.x == at as f32 && c.width == weight)
                {
                    above.to_next = true;
                    from_above = true;
                    above.edges[2] = None;
                    edges[0] = None;
                }
                let vertical = match prop("vAlign").and_then(|v| attr(v, "val")) {
                    Some("center") => 0.5,
                    Some("bottom") => 1.,
                    _ => 0.,
                };
                result.columns.push(Column {
                    x: at as f32,
                    grid_start: at,
                    merged: span > 1 || prop("vMerge").is_some(),
                    from_above,
                    to_next: false,
                    covered: false,
                    extra: 0.,
                    width: weight,
                    padding: margins(cp, "tcMar", padding),
                    fill: prop("shd").map_or(style.fill, |n| attr(n, "fill").and_then(rgb)),
                    edges,
                    vertical,
                });
                at = end;
            }
            previous = Some(key);
            format.rows.insert(key, result);
        }
        format
    }
    pub(super) fn cell(&self, tc: Node) -> Option<TableCell> {
        self.cells.get(&tc.range().start).copied()
    }
}

impl Paragraph {
    pub(super) fn raw_row_height(&self) -> Option<f32> {
        let cell = self.cell?;
        Some(self.table_format.as_ref()?.rows.get(&cell.row)?.min_height)
    }
    pub fn can_resize_columns(&self) -> bool {
        self.table_format
            .as_ref()
            .is_some_and(|t| t.can_resize_columns)
    }
    pub fn regular_table(&self) -> bool {
        self.table_format
            .as_ref()
            .is_some_and(|t| t.ordinary.is_some())
    }
    pub(super) fn plain_column(&self) -> Option<usize> {
        self.cell_column()
            .filter(|col| !col.merged)
            .map(|col| col.grid_start)
    }
    pub fn merged_cell(&self) -> bool {
        self.cell_column().is_some_and(|col| col.merged)
    }
    fn cell_column(&self) -> Option<&Column> {
        let cell = self.cell?;
        self.table_format
            .as_ref()?
            .rows
            .get(&cell.row)?
            .columns
            .get(cell.col)
    }
    /// Row IDs are byte offsets in document.xml, not ordinal row indices.
    pub fn first_row_header(&self) -> Option<bool> {
        let table = self.table_format.as_ref()?;
        let row = self.cell?.row;
        if row != table.first_row {
            return None;
        }
        Some(table.rows.get(&row)?.header)
    }
    pub fn same_table(&self, other: &Self) -> bool {
        self.table_format
            .as_ref()
            .zip(other.table_format.as_ref())
            .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
    }
    pub fn table_row(&self, full: f32) -> Option<TableRow> {
        let cell = self.cell?;
        let (mut row, w, mut x) = if let Some(fmt) = self.table_format.as_deref()
            && let Some(row) = fmt.rows.get(&cell.row)
        {
            let width = fmt.width.resolve(full).clamp(1., full.max(1.));
            let x = if fmt.align > 0. {
                fmt.align * (full - width)
            } else {
                fmt.indent.clamp(-36., (full - width).max(0.))
            };
            (row.clone(), width, x)
        } else {
            let column = Column {
                x: 0.,
                width: 1.,
                padding: [5.; 4],
                fill: None,
                edges: [Some(Rule {
                    width: 0.5,
                    color: 0xb8c7c9,
                }); 4],
                vertical: 0.,
                grid_start: 0,
                merged: false,
                from_above: false,
                to_next: false,
                covered: false,
                extra: 0.,
            };
            (
                TableRow {
                    columns: vec![column; cell.cols],
                    min_height: 0.,
                    group_height: 0.,
                    header: false,
                    no_split: false,
                    leading: 0.,
                    trailing: 0.,
                },
                full,
                0.,
            )
        };
        // trHeight and cell margins describe the inner area. Each cell owns
        // half the width of its shared horizontal borders.
        let mut horizontal = 0_f32;
        for col in &mut row.columns {
            let top = col.edges[0].map_or(0., |v| v.width * 0.5);
            let bottom = col.edges[2].map_or(0., |v| v.width * 0.5);
            col.padding[0] += top;
            col.padding[2] += bottom;
            horizontal = horizontal.max(top + bottom);
        }
        row.min_height += horizontal;
        let total = row.leading + row.trailing + row.columns.iter().map(|c| c.width).sum::<f32>();
        let ratio = w / total.max(0.001);
        x += row.leading * ratio;
        for col in &mut row.columns {
            col.x = x;
            col.width *= ratio;
            x += col.width;
            for i in [1, 3] {
                col.padding[i] = col.padding[i].min(col.width * 0.4);
            }
        }
        Some(row)
    }
}

pub struct RowPart<T> {
    pub new_page: bool,
    pub height: f32,
    /// Top offset followed by the content on this page, per physical cell.
    pub cells: Vec<(f32, Vec<T>)>,
}

impl TableRow {
    pub(super) fn minimum(&self) -> f32 {
        self.min_height
    }
    /// A vertically merged cell occupies the total height of its rows,
    /// not its content height plus every following row. First measure cells
    /// that do not span rows. Charge any deficit to the last spanned row.
    /// Keep a fitting group together. For taller ones use normal line flow.
    pub fn group(
        lines: &[Paragraph],
        start: usize,
        width: f32,
        full: f32,
        mut height: impl FnMut(usize, &Column) -> f32,
    ) -> Vec<(Range<usize>, Self)> {
        let mut rows = Vec::new();
        let mut next = start;
        while let Some(p) = lines.get(next) {
            let Some(cell) = p.cell else { break };
            if !p.same_table(&lines[start]) && next != start {
                break;
            }
            let end = next
                + lines[next..]
                    .iter()
                    .take_while(|p| p.cell.is_some_and(|c| c.row == cell.row))
                    .count();
            let row = p.table_row(width).unwrap();
            let more = row.columns.iter().any(|c| c.to_next);
            rows.push((next..end, row));
            next = end;
            if !more || rows.len() >= 256 {
                break;
            }
        }
        if rows.len() < 2
            || rows.last().unwrap().1.columns.iter().any(|c| c.to_next)
            || rows.iter().any(|(range, row)| {
                row.header != rows[0].1.header
                    || lines[range.clone()].iter().any(|p| {
                        p.page_break
                            || !p.page_splits.is_empty()
                            || p.drawings
                                .iter()
                                .any(|d| matches!(d.content, Graphic::Reference(_)))
                            || row.columns[p.cell.unwrap().col].from_above
                                && (!p.text.is_empty()
                                    || !p.images.is_empty()
                                    || !p.drawings.is_empty())
                    })
            })
        {
            return rows;
        }
        let mut heights = vec![];
        let mut merges = vec![];
        for (i, (range, row)) in rows.iter().enumerate() {
            let mut h = row.min_height.max(0.5);
            let mut sizes = vec![0.; row.columns.len()];
            for j in range.clone() {
                let c = lines[j].cell.unwrap().col;
                if !row.columns[c].from_above {
                    sizes[c] += height(j, &row.columns[c]);
                }
            }
            for (c, col) in row.columns.iter().enumerate() {
                if col.from_above {
                    continue;
                }
                let required = sizes[c] + col.padding[0] + col.padding[2];
                if !col.to_next {
                    h = h.max(required);
                    continue;
                }
                let mut end = i;
                let mut bottom = col.padding[2];
                for (_, r) in &rows[i + 1..] {
                    let Some(cell) = r
                        .columns
                        .iter()
                        .find(|v| v.grid_start == col.grid_start && v.from_above)
                    else {
                        break;
                    };
                    end += 1;
                    bottom = cell.padding[2];
                    if !cell.to_next {
                        break;
                    }
                }
                merges.push((i, c, end, required + bottom - col.padding[2], bottom));
            }
            heights.push(h);
        }
        merges.sort_by_key(|m| m.2);
        for &(start, _, end, required, _) in &merges {
            let natural: f32 = heights[start..=end].iter().sum();
            heights[end] += (required - natural).max(0.);
        }
        let total: f32 = heights.iter().sum();
        if total > full || !total.is_finite() {
            return rows;
        }
        for (i, (_, row)) in rows.iter_mut().enumerate() {
            row.group_height = if i == 0 { total } else { heights[i] };
            row.min_height = heights[i];
            for c in &mut row.columns {
                if c.from_above {
                    c.covered = true;
                    c.fill = None;
                }
            }
        }
        for (i, c, end, _, bottom) in merges {
            let col = &mut rows[i].1.columns[c];
            col.extra = heights[i + 1..=end].iter().sum();
            col.padding[2] = bottom;
        }
        rows
    }

    /// Share the same pagination decision between the editor and print/export.
    /// Consume whole lines from each cell. Empty continuations still get a frame.
    pub fn take<T>(
        &self,
        cells: &mut [VecDeque<T>],
        first: bool,
        room: f32,
        full: f32,
        measure: impl Fn(&T) -> (f32, bool),
    ) -> RowPart<T> {
        let mut minimum = 0_f32;
        let mut natural = 0_f32;
        let mut force = false;
        for (col, cell) in self.columns.iter().zip(cells.iter()) {
            if col.covered || col.extra > 0. {
                continue;
            }
            let pad = col.padding[0] + col.padding[2];
            if let Some(item) = cell.front() {
                let (h, page) = measure(item);
                minimum = minimum.max(h + pad);
                force |= page;
            }
            if first {
                natural = natural.max(cell.iter().map(|t| measure(t).0).sum::<f32>() + pad);
            }
        }
        let keep = if first && self.no_split {
            natural
        } else {
            minimum
        };
        let required = if first {
            keep.max(self.min_height).max(self.group_height)
        } else {
            keep
        };
        let new_page = !first || force || (room + 0.01 < required && room + 0.01 < full);
        let available = if new_page { full } else { room };
        let mut height = if first {
            self.min_height.min(available.max(0.))
        } else {
            0.
        };
        let mut parts = Vec::with_capacity(cells.len());
        for (col, cell) in self.columns.iter().zip(cells.iter_mut()) {
            let pad = col.padding[0] + col.padding[2];
            let mut used = 0.;
            let mut items = Vec::new();
            while let Some(next) = cell.front() {
                let (h, force) = measure(next);
                if !items.is_empty() && (force || pad + used + h > available + 0.01) {
                    break;
                }
                used += h;
                items.push(cell.pop_front().unwrap());
            }
            if !col.covered {
                height = height.max(used + pad - col.extra);
            }
            parts.push((used, items));
        }
        let complete = first && cells.iter().all(VecDeque::is_empty);
        for (col, (offset, _)) in self.columns.iter().zip(parts.iter_mut()) {
            let extra = if complete {
                (height + col.extra - *offset - col.padding[0] - col.padding[2]).max(0.)
                    * col.vertical
            } else {
                0.
            };
            *offset = col.padding[0] + extra;
        }
        RowPart {
            new_page,
            height,
            cells: parts,
        }
    }
}
