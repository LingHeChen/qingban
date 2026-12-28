//! The page index contains row and column bands, never a matrix of cells or
//! one rendered image per page. A filtered row keeps its physical address.
use super::*;
mod drawings;
mod snapshot;
use crate::office::{
    formula::Calc,
    sheet::{
        BorderLines, Borders, COLS, ConditionalStats, Coord, ROWS, Sheet, Vertical, address,
        column, parse_address,
    },
};
use anyhow::{Context, bail};
pub use snapshot::{SheetSnapshot, sheet_snapshot};
use std::collections::HashSet;
use std::ops::Range;

const AUTO_CELLS: usize = 12_000;
const BASE_ROW: f32 = 20.0;
const PAD: f32 = 3.5;
const VERTICAL_PAD: f32 = 2.75;

#[derive(Clone, Debug, Default)]
pub struct SheetView {
    pub index: usize,
    /// Inclusive, in displayed row order.
    pub selection: Option<(Coord, Coord)>,
    pub filtered: Option<Arc<Vec<usize>>>,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Scope {
    #[default]
    Current,
    Selection,
    Filtered,
    Area,
    Workbook,
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Scale {
    #[default]
    Width,
    Actual,
    OnePage,
    Percent,
}
#[derive(Clone, Debug, PartialEq)]
pub struct GridOptions {
    pub scope: Scope,
    pub area: String,
    pub scale: Scale,
    pub percent: u16,
    pub grid_lines: bool,
    pub center: bool,
    pub wrap: bool,
    pub include_hidden: bool,
    /// One-based position within the chosen area, zero disables repetition.
    pub repeat: usize,
    /// Number of consecutive header rows starting at repeat.
    pub repeat_rows: usize,
    /// One-based row positions at which new pages start.
    pub breaks: String,
}
impl Default for GridOptions {
    fn default() -> Self {
        Self {
            scope: Scope::Current,
            area: String::new(),
            scale: Scale::Width,
            percent: 100,
            grid_lines: true,
            center: true,
            wrap: true,
            include_hidden: false,
            repeat: 0,
            repeat_rows: 1,
            breaks: String::new(),
        }
    }
}

fn parse_area(s: &str) -> Result<(Coord, Coord)> {
    let (a, b) = s.trim().split_once([':', '：']).unwrap_or((s, s));
    let parse = |p: &str| parse_address(p.trim()).context("请填写单元格范围，例如 A1:H40");
    let (a, b) = (parse(a)?, parse(b)?);
    Ok(((a.0.min(b.0), a.1.min(b.1)), (a.0.max(b.0), a.1.max(b.1))))
}

struct Area {
    first: Coord,
    cols: usize,
    rows: usize,
    mapped: Option<Arc<Vec<usize>>>,
    /// A clipboard selection is exact, unpaginated and has had every
    /// vertical merge checked against its displayed row order.
    snapshot: bool,
}
impl Area {
    fn new(sh: &Sheet, view: &SheetView, options: &GridOptions, stop: &AtomicBool) -> Result<Self> {
        if !sh.initialized() {
            sh.prepare(0..1, stop)?;
        }
        check(stop)?;
        if let Some(err) = sh.load_error() {
            bail!("工作表读取失败：{err}")
        }
        if !sh.has_dimension() && !matches!(options.scope, Scope::Area | Scope::Selection) {
            sh.finish_index(stop)?;
            check(stop)?;
        }
        if sh.chart_sheet() {
            return Ok(Self {
                first: (0, 0),
                cols: 1,
                rows: 1,
                mapped: None,
                snapshot: false,
            });
        }
        let (bottom, right) = sh.view_extent();
        let mapped = match options.scope {
            Scope::Filtered => Some(view.filtered.clone().context("请先应用筛选")?),
            Scope::Selection => view.filtered.clone(),
            _ => None,
        };
        let used = if let Some(rows) = &mapped {
            ensure!(!rows.is_empty(), "没有可打印的筛选结果");
            (rows.len() - 1, right)
        } else {
            drawings::extent(sh, (bottom, right))
        };
        let (first, mut last) = match options.scope {
            Scope::Area => parse_area(&options.area)?,
            Scope::Selection => view.selection.context("请先选择单元格")?,
            _ => ((0, 0), used),
        };
        ensure!(
            last.0 < ROWS && last.1 < COLS && first.0 <= last.0 && first.1 <= last.1,
            "打印区域无效"
        );
        // Whole row/column selections should not print empty spreadsheet space.
        if sh.has_dimension() || mapped.is_some() {
            last.0 = last.0.min(used.0);
            last.1 = last.1.min(used.1);
            ensure!(
                first.0 <= last.0 && first.1 <= last.1,
                "选区超出工作表的数据范围"
            );
        }
        Ok(Self {
            first,
            rows: last.0 - first.0 + 1,
            cols: last.1 - first.1 + 1,
            mapped,
            snapshot: false,
        })
    }
    fn row(&self, pos: usize) -> usize {
        let i = self.first.0 + pos;
        self.mapped.as_ref().map_or(i, |rows| rows[i])
    }
}

struct RowBand {
    data: Range<usize>,
    heading: Range<usize>,
}

pub(super) struct Table {
    sheet: usize,
    area: Area,
    scale: f32,
    widths: Vec<f32>,
    heights: Vec<f32>,
    default_height: f32,
    /// One left-aligned label can use the rest of an otherwise empty row.
    /// This is a display decision only. It never merges the source cells.
    labels: HashSet<usize>,
    columns: Vec<Range<usize>>,
    rows: Vec<RowBand>,
    fixed: bool,
    limited: bool,
    drawings: drawings::Regions,
    conditional: Option<ConditionalStats>,
    partial_rules: bool,
}

pub(super) fn paginate(
    book: &Book,
    view: &SheetView,
    frame: Frame,
    opt: &GridOptions,
    stop: &AtomicBool,
) -> Result<Vec<Table>> {
    let mut tables = vec![];
    // Share a single duplicate-value budget across a multi-sheet print job.
    let mut conditional_bytes = 64usize << 20;
    for (i, sh) in book.sheets.iter().enumerate() {
        if sh.hidden || (opt.scope != Scope::Workbook && i != view.index) {
            continue;
        }
        check(stop)?;
        let plan = Area::new(sh, view, opt, stop)
            .and_then(|area| Table::new(book, i, area, frame, opt, stop, &mut conditional_bytes))
            .with_context(|| format!("工作表「{}」", sh.name))?;
        tables.push(plan);
    }
    ensure!(!tables.is_empty(), "没有可打印的工作表");
    Ok(tables)
}

pub(super) fn lookup(mut tables: &[Table], mut index: usize) -> (&Table, usize) {
    while index >= tables[0].pages() {
        index -= tables[0].pages();
        tables = &tables[1..];
    }
    (&tables[0], index)
}

impl Table {
    fn new(
        book: &Book,
        sheet: usize,
        area: Area,
        f: Frame,
        opt: &GridOptions,
        stop: &AtomicBool,
        conditional_bytes: &mut usize,
    ) -> Result<Self> {
        let sh = &book.sheets[sheet];
        if !opt.include_hidden && sh.paged() {
            let last = if area.mapped.is_some() {
                (0..area.rows).map(|r| area.row(r)).max().unwrap_or(0)
            } else {
                area.first.0 + area.rows - 1
            };
            sh.index_layout(last, stop)?;
            check(stop)?;
        }
        let hide_rows = !opt.include_hidden && sh.has_hidden_rows();
        let widths = (area.first.1..area.first.1 + area.cols)
            .map(|c| {
                if !opt.include_hidden && sh.column_hidden(c) {
                    0.
                } else {
                    drawings::width(sh, c)
                }
            })
            .collect::<Vec<_>>();
        let full_width = widths.iter().sum::<f32>();
        ensure!(full_width > 0., "打印区域内的列均已隐藏");
        let fit_width = (f.w / full_width).min(1.);
        let mut scale = match opt.scale {
            Scale::Width | Scale::OnePage => fit_width,
            Scale::Actual => 1.,
            Scale::Percent => {
                ensure!(
                    (10..=200).contains(&opt.percent),
                    "缩放比例应在 10% 到 200% 之间"
                );
                opt.percent as f32 / 100.
            }
        };
        ensure!(
            scale >= 0.10,
            "列数过多，缩放后无法辨认。请选择实际大小或缩小列范围"
        );
        let fixed = !opt.wrap || area.rows * area.cols > AUTO_CELLS;
        let mut plan = Self {
            area,
            scale,
            widths,
            heights: vec![],
            default_height: sh.default_row_height().unwrap_or(BASE_ROW),
            labels: HashSet::new(),
            columns: vec![],
            rows: vec![],
            sheet,
            fixed,
            limited: false,
            drawings: Default::default(),
            conditional: None,
            partial_rules: false,
        };
        if sh.chart_sheet() {
            plan.columns.push(0..1);
            plan.rows.push(RowBand {
                data: 0..1,
                heading: 0..0,
            });
            return Ok(plan);
        }
        // Do not force a multi-million-cell source to finish indexing just to
        // preview its first rows. If its tail hasn't arrived, make this explicit.
        plan.partial_rules = !sh.complete() || sh.conditional_partial();
        if sh.has_conditional() {
            let stats = if sh.conditional_aggregates() {
                match book.conditional_stats_limited(sheet, stop, conditional_bytes) {
                    Ok(stats) => stats,
                    Err(_) => {
                        check(stop)?;
                        plan.partial_rules = true;
                        ConditionalStats::default()
                    }
                }
            } else {
                ConditionalStats::default()
            };
            plan.conditional = Some(stats);
        }
        if opt.scale != Scale::Width && opt.scale != Scale::OnePage {
            // A single oversize column must fit even in tiled mode.
            for width in &mut plan.widths {
                *width = width.min(f.w / scale)
            }
        }
        let mut header = 0..0;
        if opt.repeat > 0 && opt.scale != Scale::OnePage {
            let start = opt.repeat - 1;
            let end = start.saturating_add(opt.repeat_rows);
            if end <= plan.area.rows && start < end {
                header = start..end;
            } else if opt.scope != Scope::Workbook {
                bail!("重复表头的行号超过当前区域的行数")
            }
        }
        if !fixed {
            // Windows also records font glyphs during measurement.
            #[cfg_attr(target_os = "macos", allow(unused_mut))]
            let mut measure = Writer::new()?;
            let mut calc = Calc::workbook(book, sheet).cancellable(stop);
            let mut budget = snapshot::TextBudget::default();
            for r in 0..plan.area.rows {
                check(stop)?;
                let row = plan.area.row(r);
                if hide_rows && sh.row_hidden(row) {
                    plan.heights.push(0.);
                    continue;
                }
                sh.prepare(row..row + 1, stop)?;
                check(stop)?;
                if !sh.is_csv()
                    && plan.area.cols > 1
                    && plan.widths[0] > 0.
                    && matches!(opt.scale, Scale::Width | Scale::OnePage)
                {
                    let first = plan.area.first.1;
                    let at = (row, first);
                    let mut fmt = sh.style(at);
                    if let Some(stats) = &plan.conditional {
                        sh.conditional_output(at, &mut calc, stats).apply(&mut fmt);
                    }
                    if fmt.fill.is_none()
                        && !fmt.wrap
                        && fmt.borders == Borders::default()
                        && fmt.align.unwrap_or_default() == Align::Left
                        && sh.merged_bounds(at) == (at, at)
                        && sh.is_literal(at)
                    {
                        let text = sh.literal_text(at);
                        if !text.is_empty()
                            && measure.advance(bounded(&text), cell_style(fmt, &text, 1.))
                                > plan.widths[0] - 2. * PAD
                            && (first + 1..first + plan.area.cols).all(|c| {
                                plan.widths[c - first] == 0.
                                    || sh.input((row, c)).is_empty()
                                        && {
                                            let style = sh.style((row, c));
                                            style.fill.is_none()
                                                && style.borders == Borders::default()
                                        }
                                        && sh.visible_span((row, c)) == (c, c)
                            })
                        {
                            plan.labels.insert(row);
                        }
                    }
                }
                if let Some(h) = sh.custom_row_height(row) {
                    plan.heights.push(h);
                    continue;
                }
                let mut height = plan.default_height;
                let mut cropped = false;
                plan.cells_at(sh, row, 0..plan.area.cols, |c, width| {
                    if plan.area.snapshot && budget.done(stop) {
                        return;
                    }
                    let (a, b) = sh.merged_bounds((row, c));
                    if a.0 != b.0 && (plan.area.mapped.is_none() || plan.area.snapshot) {
                        return;
                    }
                    let mut fmt = sh.style((row, c));
                    if let Some(stats) = &plan.conditional {
                        sh.conditional_output((row, c), &mut calc, stats)
                            .apply(&mut fmt);
                    }
                    let text = calc.display((row, c));
                    if !text.is_empty() {
                        if plan.area.snapshot && !budget.accept(&text) {
                            return;
                        }
                        let style = cell_style(fmt, &text, scale);
                        let value = bounded(&text);
                        let h = if amount(value) {
                            style.size * 1.35 / scale
                        } else {
                            measure.text(
                                value,
                                [0., 0., (width - 2. * PAD).max(1.) * scale, 10000.],
                                style,
                                false,
                            ) / scale
                        };
                        height = height.max(h + 2. * VERTICAL_PAD);
                        if value.len() != text.len() {
                            cropped = true
                        }
                    }
                });
                if plan.area.snapshot {
                    budget.validate(stop)?;
                }
                plan.limited |= cropped;
                plan.heights.push(height);
            }
        } else if sh.has_custom_heights() {
            // Use only indexed geometry, without materializing cell data.
            for r in 0..plan.area.rows {
                if r % 1024 == 0 {
                    check(stop)?;
                }
                let row = plan.area.row(r);
                let h = if hide_rows && sh.row_hidden(row) {
                    0.
                } else {
                    sh.custom_row_height(row).unwrap_or(plan.default_height)
                };
                plan.heights.push(h);
            }
        }
        let heights = if plan.heights.is_empty() {
            plan.default_height * plan.area.rows as f32
        } else {
            plan.heights.iter().sum()
        };
        ensure!(heights > 0., "打印区域内的行均已隐藏");
        if opt.scale == Scale::OnePage {
            scale = scale.min(f.h / heights);
            ensure!(
                scale >= 0.1,
                "整表缩放后文字过小，请改用「所有列放在一页」或缩小区域"
            );
            plan.scale = scale;
        }
        let available = f.h / scale;
        let heading_height = header.clone().map(|n| plan.height(n)).sum::<f32>();
        let cap = available - heading_height;
        ensure!(
            heading_height <= available + 0.01
                && (header.end == plan.area.rows
                    || cap + 0.01 >= plan.default_height.min(BASE_ROW)),
            "重复表头太高，请减少行数、缩放比例或边距"
        );
        for (i, h) in plan.heights.iter_mut().enumerate() {
            let limit = if i >= header.end { cap } else { available };
            if *h > limit + 0.01 {
                *h = limit;
                plan.limited = true;
            }
        }
        plan.drawings = drawings::Regions::new(&plan, sh);
        let keep_columns = plan.drawings.protected_bands(false, f.w / scale);
        let mut keep_rows = plan.drawings.protected_bands(true, cap);
        if plan.area.mapped.is_none() {
            for (a, b) in sh.vertical_merges() {
                if a.0 < plan.area.first.0
                    || b.0 >= plan.area.first.0 + plan.area.rows
                    || a.1 < plan.area.first.1
                    || a.1 >= plan.area.first.1 + plan.area.cols
                {
                    continue;
                }
                let span = (a.0 - plan.area.first.0)..(b.0 + 1 - plan.area.first.0);
                if span.len() as f32 * 0.75 <= cap
                    && span.clone().map(|i| plan.height(i)).sum::<f32>() <= cap + 0.01
                {
                    keep_rows.push(span);
                }
            }
            keep_rows.sort_by_key(|r| std::cmp::Reverse(r.start));
        }
        let mut first = 0;
        let mut used = 0.;
        for (i, &w) in plan.widths.iter().enumerate() {
            if i > first && used + w > f.w / scale + 0.02 {
                let split = drawings::before_graphic(&keep_columns, first, i);
                // Two overlapping spans can collectively exceed one page.
                let carry = plan.widths[split..i].iter().sum::<f32>();
                if carry + w <= f.w / scale + 0.02 {
                    plan.columns.push(first..split);
                    first = split;
                    used = carry;
                } else {
                    plan.columns.push(first..i);
                    first = i;
                    used = 0.;
                }
            }
            used += w;
        }
        plan.columns.push(first..plan.widths.len());
        plan.columns
            .retain(|range| plan.widths[range.clone()].iter().any(|w| *w > 0.));
        let breaks = if opt.breaks.trim().is_empty()
            || opt.scope == Scope::Workbook
            || opt.scale == Scale::OnePage
        {
            Vec::new()
        } else {
            pages::numbers(&opt.breaks, plan.area.rows, 1000, "行号")?
        };
        ensure!(
            !breaks.iter().any(|&b| b > header.start && b < header.end),
            "分页行不能落在重复表头中间"
        );
        let mut breaks = breaks.into_iter().filter(|&n| n != 0).peekable();
        first = 0;
        while first < plan.area.rows {
            check(stop)?;
            let title = if first >= header.end {
                header.clone()
            } else {
                0..0
            };
            let space = if title.is_empty() { available } else { cap };
            let end = breaks.peek().copied().unwrap_or(plan.area.rows);
            let mut next = first;
            if plan.heights.is_empty() {
                next = end.min(first + (((space + 0.02) / plan.default_height) as usize).max(1));
            } else {
                let mut used = 0.;
                while next < end && used + plan.height(next) <= space + 0.02 {
                    used += plan.height(next);
                    next += 1;
                }
            }
            if next < end {
                let split = drawings::before_graphic(&keep_rows, first, next);
                if split >= header.end || split <= header.start {
                    next = split;
                }
            }
            if first < header.start && next > header.start && next < header.end {
                next = header.start;
            }
            ensure!(next > first, "页面可打印高度不足，请减小边距");
            if !hide_rows || (first..next).any(|r| plan.height(r) > 0.) {
                plan.rows.push(RowBand {
                    data: first..next,
                    heading: title,
                });
            }
            if next == end {
                breaks.next();
            }
            first = next;
        }
        Ok(plan)
    }
    fn height(&self, row: usize) -> f32 {
        self.heights
            .get(row)
            .copied()
            .unwrap_or(self.default_height)
    }
    pub(super) fn pages(&self) -> usize {
        self.columns.len() * self.rows.len()
    }
    pub(super) fn name<'a>(&self, book: &'a Book) -> &'a str {
        &book.sheets[self.sheet].name
    }
    fn band(&self, page: usize) -> (&RowBand, Range<usize>) {
        (
            &self.rows[page % self.rows.len()],
            self.columns[page / self.rows.len()].clone(),
        )
    }
    pub(super) fn cells(&self, n: usize) -> usize {
        let (row, cols) = self.band(n);
        (row.data.len() + row.heading.len()) * cols.len()
    }
    pub(super) fn seek_progress(&self, book: &Book, n: usize) -> Option<(usize, usize)> {
        let sh = &book.sheets[self.sheet];
        if !sh.paged() || sh.complete() {
            return None;
        }
        let (row, _) = self.band(n);
        let goal = row.data.clone().map(|i| self.area.row(i) + 1).max()?;
        let read = sh.indexed_through();
        (read < goal).then_some((read, goal))
    }
    pub(super) fn describe(&self, book: &Book, page: usize) -> String {
        let (row, cols) = self.band(page);
        if book.sheets[self.sheet].chart_sheet() {
            return format!("{}  ·  图表工作表", self.name(book));
        }
        let source = if self.area.mapped.is_some() {
            format!(
                "筛选结果 第 {}–{} 行 · {}–{} 列",
                self.area.first.0 + row.data.start + 1,
                self.area.first.0 + row.data.end,
                column(self.area.first.1 + cols.start),
                column(self.area.first.1 + cols.end - 1)
            )
        } else {
            format!(
                "{}:{}",
                address((
                    self.area.row(row.data.start),
                    self.area.first.1 + cols.start
                )),
                address((
                    self.area.row(row.data.end - 1),
                    self.area.first.1 + cols.end - 1
                ))
            )
        };
        format!(
            "{}  ·  {}  ·  {:.0}%",
            self.name(book),
            source,
            self.scale * 100.
        )
    }
    pub(super) fn hint(&self) -> Option<&'static str> {
        if self.partial_rules {
            Some("部分条件格式可能未显示，请核对预览")
        } else if self.limited {
            Some("部分单元格过高，内容可能截短")
        } else if self.fixed && self.area.rows * self.area.cols > AUTO_CELLS && self.scale < 0.55 {
            Some("大表按单行显示，文字较小。可改用实际大小或缩小选区")
        } else if self.scale < 0.55 {
            Some("文字较小，可改为实际大小或缩小选区")
        } else if self.fixed && self.area.rows * self.area.cols > AUTO_CELLS {
            Some("大表按需分页，单元格以单行显示")
        } else {
            None
        }
    }
    fn cells_at(
        &self,
        sh: &Sheet,
        row: usize,
        cols: Range<usize>,
        mut visit: impl FnMut(usize, f32),
    ) {
        let mut pos = cols.start;
        if pos == 0 && self.labels.contains(&row) {
            visit(self.area.first.1, self.widths[cols].iter().sum());
            return;
        }
        while pos < cols.end {
            if self.widths[pos] == 0. {
                pos += 1;
                continue;
            }
            let c = self.area.first.1 + pos;
            let (_, last) = sh.visible_span((row, c));
            let next = (last + 1 - self.area.first.1).min(cols.end);
            let width = self.widths[pos..next].iter().sum();
            visit(c, width);
            pos = next;
        }
    }
    pub(super) fn draw(
        &self,
        book: &Book,
        n: usize,
        out: &mut Writer,
        f: Frame,
        opt: &GridOptions,
        stop: &AtomicBool,
    ) -> Result<FormulaReport> {
        let mut report = FormulaReport::default();
        let (rows, cols) = self.band(n);
        let sh = &book.sheets[self.sheet];
        if sh.chart_sheet() {
            drawings::standalone(out, &book.drawings(self.sheet), f)?;
            return Ok(report);
        }
        let mut calc = Calc::workbook(book, self.sheet).cancellable(stop);
        let k = self.scale;
        let w = self.widths[cols.clone()].iter().sum::<f32>() * k;
        let x0 = if opt.center {
            f.x + (f.w - w) * 0.5
        } else {
            f.x
        };
        let mut y = f.y;
        let mut borders = BorderLines::default();
        let mut budget = snapshot::TextBudget::default();
        for i in rows.heading.clone().chain(rows.data.clone()) {
            check(stop)?;
            if self.height(i) == 0. {
                continue;
            }
            let row = self.area.row(i);
            sh.prepare(row..row + 1, stop)?;
            check(stop)?;
            let row_height = self.height(i) * k;
            let band = if rows.heading.contains(&i) {
                &rows.heading
            } else {
                &rows.data
            };
            let mut x = x0;
            self.cells_at(sh, row, cols.clone(), |col, width| {
                if self.area.snapshot && budget.done(stop) {
                    return;
                }
                let width = width * k;
                let at = (row, col);
                let (anchor, end) = sh.merged_bounds(at);
                let vertical =
                    (self.area.mapped.is_none() || self.area.snapshot) && anchor.0 != end.0;
                // A merge crossing a manual break gets a clipped perimeter on
                // each page. The anchor's text is only printed on its own page.
                if vertical && row != anchor.0 && i != band.start {
                    x += width;
                    return;
                }
                let h = if vertical {
                    let last = (i + (end.0 - row) + 1).min(band.end);
                    (i..last).map(|r| self.height(r)).sum::<f32>() * k
                } else {
                    row_height
                };
                let rect = [x, y, width, h];
                let mut fmt = if self.area.mapped.is_some() && anchor.0 != row {
                    sh.style(at)
                } else {
                    sh.display_style(at)
                };
                let bar = self.conditional.as_ref().and_then(|stats| {
                    let effect = sh.conditional_output(at, &mut calc, stats);
                    effect.apply(&mut fmt);
                    effect.print_bar(fmt.fill)
                });
                borders.add(rect, fmt.borders);
                if let Some(color) = fmt.fill {
                    out.geom(0, rect, color)
                }
                if let Some((color, from, to)) = bar
                    && width > 3. * k
                    && h > 4.5 * k
                    && to > from
                {
                    let span = width - 3. * k;
                    out.geom(
                        0,
                        [
                            x + 1.5 * k + from * span,
                            y + 2.25 * k,
                            (to - from) * span,
                            h - 4.5 * k,
                        ],
                        color,
                    );
                }
                if opt.grid_lines {
                    out.geom(4, rect, 0xcad5d8)
                }
                let text = calc.display_with_report(at, Some(&mut report));
                if !text.is_empty() {
                    if self.area.snapshot && !budget.accept(&text) {
                        return;
                    }
                    let p = (PAD * k).min(width * 0.2);
                    let mut st = cell_style(fmt, &text, k);
                    let room = (width - 2. * p).max(0.1);
                    let numeric = amount(&text);
                    let multiline = text.contains(['\n', '\r']) || fmt.wrap && opt.wrap;
                    if self.fixed && !multiline || numeric {
                        let flat = bounded(&text).replace(['\r', '\n'], " ");
                        let advance = out.advance(&flat, st);
                        if numeric && advance > room {
                            st.size = (st.size * room / advance).max(1.)
                        }
                        st.size = st.size.min((h - 2. * k) / 1.45).max(1.);
                        let shown = ellipsize(out, &flat, st, room, text.len() > flat.len());
                        let top = text_top(fmt.vertical, h, st.size * 1.28, k);
                        out.line(&shown, [x + p, y + top, room, h - top], st);
                    } else {
                        let value = bounded(&text).replace("\r\n", "\n").replace('\r', "\n");
                        let height = out.text(&value, [0., 0., room, 10000.], st, false);
                        let top = text_top(fmt.vertical, h, height, k);
                        out.text(&value, [x + p, y + top, room, h - top], st, true);
                    }
                }
                x += width;
            });
            if self.area.snapshot {
                budget.validate(stop)?;
            }
            y += row_height;
        }
        // User-defined rules print even when the optional gray grid is hidden.
        borders.paint([x0, f.y, w, y - f.y], 0.75 * k, |rect, color| {
            out.geom(0, rect, color)
        });
        let body_y = f.y
            + rows
                .heading
                .clone()
                .map(|r| self.height(r) * k)
                .sum::<f32>();
        self.drawings.draw(
            out,
            &book.drawings(self.sheet),
            (rows.data.start, cols.start),
            [x0, body_y, w, y - body_y],
            k,
        );
        Ok(report)
    }
}

fn text_top(align: Vertical, height: f32, text: f32, scale: f32) -> f32 {
    let remaining = (height - text).max(0.);
    let inset = (VERTICAL_PAD * scale).min(remaining * 0.5);
    match align {
        Vertical::Top => inset,
        Vertical::Center => remaining * 0.5,
        Vertical::Bottom => remaining - inset,
    }
}

fn amount(text: &str) -> bool {
    let n = text.trim().trim_end_matches('%');
    n.len() <= 96 && n.replace(',', "").parse::<f64>().is_ok()
}

fn cell_style(fmt: crate::office::sheet::Format, text: &str, scale: f32) -> Style {
    Style {
        font: fmt.font,
        size: (fmt.size.clamp(1., 409.) * scale).max(1.),
        color: fmt.color,
        bold: fmt.bold,
        italic: fmt.italic,
        underline: fmt.underline,
        effects: Default::default(),
        align: fmt.align.unwrap_or_else(|| {
            if amount(text) {
                Align::Right
            } else {
                Align::Left
            }
        }),
    }
}

fn bounded(s: &str) -> &str {
    &s[..s.floor_char_boundary(s.len().min(8192))]
}

fn ellipsize<'a>(
    out: &Writer,
    text: &'a str,
    style: Style,
    width: f32,
    force: bool,
) -> std::borrow::Cow<'a, str> {
    if !force && out.advance(text, style) <= width + 0.01 {
        return text.into();
    }
    let ellipsis = "…";
    let available = width - out.advance(ellipsis, style);
    let mut low = 0;
    let mut high = text.len();
    while low < high {
        let mid = text.ceil_char_boundary((low + high).div_ceil(2));
        if out.advance(&text[..mid], style) <= available {
            low = mid
        } else {
            high = text.floor_char_boundary(mid - 1)
        }
    }
    format!("{}{ellipsis}", &text[..low]).into()
}

#[cfg(test)]
#[test]
fn conditional_print_keeps_sheet_colors_and_bars_in_filtered_pdf() -> Result<()> {
    use crate::office::sheet::{Accent, Comparison, Condition};
    use crate::{Kind, native::Pdf};
    let mut body = Body::read(Kind::Sheet, Kind::Sheet.template().to_vec())?;
    let Body::Sheet(ref mut b) = body else {
        unreachable!()
    };
    let sh = &mut b.sheets[0];
    sh.paste((0, 0), "1\t2\n8\t10")?;
    sh.set_conditional(
        &[((0, 0), (1, 0))],
        Some((Condition::Value(Comparison::Greater, 5., 0.), Accent::Red)),
    )?;
    sh.set_conditional(
        &[((0, 1), (1, 1))],
        Some((Condition::DataBar, Accent::Blue)),
    )?;
    let view = SheetView {
        filtered: Some(Arc::new(vec![1])),
        ..Default::default()
    };
    let mut settings = Settings::for_body(&body);
    settings.grid.scope = Scope::Filtered;
    settings.grid.grid_lines = false;
    let stop = AtomicBool::new(false);
    let plan = Plan::create(
        Source::capture(&body, None, view)?,
        settings,
        "条件".into(),
        &stop,
    )?;
    let pdf = Pdf::read(&plan.render(&[0], &stop, |_| {})?)?;
    let (_, pixels) = pdf.pages[0].render(900)?;
    let has_color = |r: u8, g: u8, b: u8| {
        pixels
            .chunks_exact(4)
            .filter(|p| {
                p[1].abs_diff(g) < 10
                    && ((p[0].abs_diff(r) < 10 && p[2].abs_diff(b) < 10)
                        || (p[0].abs_diff(b) < 10 && p[2].abs_diff(r) < 10))
            })
            .take(50)
            .count()
            == 50
    };
    assert!(has_color(255, 199, 206), "threshold background");
    assert!(has_color(172, 201, 239), "data bar");
    assert!(pdf.pages[0].text().contains("10"));
    Ok(())
}
