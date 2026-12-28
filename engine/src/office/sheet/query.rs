//! Filtering and sorting never shuffle cells. The projection is a list of
//! physical row numbers, so a correction cannot detach a value from its order.
use super::super::formula::FormulaReport;
pub mod combine;
mod export;
mod order;
mod pivot;
pub mod reconcile;
mod values;
use super::*;
pub use pivot::{Aggregate, Pivot, PivotReport, Sort as PivotSort};
use std::{
    cmp::Ordering,
    collections::HashSet,
    io::{BufWriter, Seek, SeekFrom},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};
pub use values::ValueList;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Op {
    #[default]
    Contains,
    Excludes,
    Equal,
    NotEqual,
    Greater,
    AtLeast,
    Less,
    AtMost,
    Empty,
    NonEmpty,
    Duplicate,
    Different(usize),
    OneOf,
    Except,
}
impl Op {
    pub fn needs_value(self) -> bool {
        !matches!(
            self,
            Self::Empty
                | Self::NonEmpty
                | Self::Duplicate
                | Self::Different(_)
                | Self::OneOf
                | Self::Except
        )
    }
}
#[derive(Clone, Default, Debug)]
pub struct Rule {
    pub col: usize,
    pub op: Op,
    pub value: String,
}
#[derive(Clone, Default, Debug)]
pub struct Query {
    pub rules: Vec<Rule>,
    /// Keys in priority order. Each pair is (column, descending).
    pub sort: Vec<(usize, bool)>,
    pub total: Option<usize>,
    /// Original row used as the header. Rows before it are outside the view.
    pub header: Option<usize>,
}
#[derive(Default, Debug)]
pub struct Projection {
    pub rows: Arc<Vec<usize>>,
    pub scanned: usize,
    pub numbers: usize,
    pub sum: f64,
    pub cached: bool,
    /// Count failures in all queried columns, including formulas in filter
    /// criteria that could have excluded a row from the result.
    pub unavailable: usize,
    /// Signed difference for the first column comparison, over matched rows
    /// that contain two numeric values. Never coerce missing amounts to zero.
    pub difference: Option<Difference>,
}
#[derive(Default, Debug)]
pub struct Difference {
    pub left: usize,
    pub right: usize,
    pub numbers: usize,
    pub sum: f64,
}
fn accumulate(sum: &mut f64, error: &mut f64, n: f64) -> Result<()> {
    let y = n - *error;
    let t = *sum + y;
    ensure!(t.is_finite(), "数值过大，无法可靠合计");
    *error = (t - *sum) - y;
    *sum = t;
    Ok(())
}
#[derive(Default)]
pub struct Progress {
    pub stop: AtomicBool,
    pub rows: AtomicUsize,
}
impl Progress {
    fn check(&self) -> Result<()> {
        ensure!(!self.stop.load(Relaxed), "已取消");
        Ok(())
    }
}
#[derive(Default)]
struct Field {
    num: Option<NumberFormat>,
    value: String,
    number: Option<f64>,
    cached: bool,
    unavailable: bool,
}
impl Field {
    fn formula<const RAW: bool>(&mut self, calc: &mut Calc<'_>, at: Coord) {
        let result = calc.value(at);
        if RAW && let Ok(Scalar::Number(n)) = &result {
            self.value = n.to_string();
            self.cached = false;
        } else {
            (self.value, self.cached) = calc.formula_display(at, &result);
        }
        self.unavailable = result.is_err() && !self.cached;
        self.number = match result {
            Ok(Scalar::Number(n)) => Some(n),
            _ => None,
        };
    }
    fn raw(&mut self, raw: &str, literal: bool) {
        self.cached = false;
        self.unavailable = false;
        self.value.clear();
        self.num = None;
        self.value.push_str(raw);
        self.number = if literal {
            None
        } else {
            raw.parse::<f64>().ok().filter(|v| v.is_finite())
        };
    }
    fn differs(&self, other: &Self) -> bool {
        if let (Some(a), Some(b)) = (self.number, other.number) {
            // Ignore binary roundoff from calculations such as 0.1+0.2.
            (a - b).abs() > (f64::EPSILON * 4. * a.abs().max(b.abs())).min(1e-9)
        } else {
            self.value != other.value
        }
    }
    fn test(&self, op: Op, target: &str) -> bool {
        use Op::*;
        if op == Empty {
            return self.value.is_empty();
        }
        if op == NonEmpty {
            return !self.value.is_empty();
        }
        if op == Contains || op == Excludes {
            return self.value.to_lowercase().contains(target) == (op == Contains);
        }
        if self.value.is_empty() {
            return op == NotEqual;
        }
        // An equality filter for an ID such as 00042 must not pull in 42.
        let order = if let Some(n) = self.number
            && !(matches!(op, Equal | NotEqual) && padded(target))
            && let Ok(x) = target.parse::<f64>()
            && x.is_finite()
        {
            n.partial_cmp(&x).unwrap_or(Ordering::Equal)
        } else if !matches!(op, Equal | NotEqual) && target.parse::<f64>().is_ok() {
            return false;
        } else {
            self.value.to_lowercase().as_str().cmp(target)
        };
        match op {
            Equal => order.is_eq(),
            NotEqual => !order.is_eq(),
            Greater => order.is_gt(),
            AtLeast => order.is_ge(),
            Less => order.is_lt(),
            AtMost => order.is_le(),
            _ => false,
        }
    }
}
impl Sheet {
    /// Read only the requested columns. The paged path scans decompressed
    /// blocks in sequence without evicting the user's visible rows.
    fn stream_rows(
        &self,
        columns: &[usize],
        progress: &Progress,
        calc: &mut Calc,
        visit: impl FnMut(usize, &[Field]) -> Result<()>,
    ) -> Result<()> {
        self.stream_selected(columns, progress, calc, 0..ROWS, &|_| true, visit)
    }
    fn stream_selected(
        &self,
        columns: &[usize],
        progress: &Progress,
        calc: &mut Calc,
        bounds: Range<usize>,
        include: &dyn Fn(usize) -> bool,
        visit: impl FnMut(usize, &[Field]) -> Result<()>,
    ) -> Result<()> {
        self.stream_fields::<false, true>(columns, progress, calc, bounds, include, visit)
    }
    // RAW keeps the stored decimal spelling. Reconciliation skips numeric
    // parsing altogether. A combined workbook also needs the cell type but
    // must never reconstruct an identifier or a decimal from a rounded f64.
    fn stream_fields<const RAW: bool, const NUMBERS: bool>(
        &self,
        columns: &[usize],
        progress: &Progress,
        calc: &mut Calc,
        bounds: Range<usize>,
        include: &dyn Fn(usize) -> bool,
        mut visit: impl FnMut(usize, &[Field]) -> Result<()>,
    ) -> Result<()> {
        progress.check()?;
        self.finish_index(&progress.stop)?;
        progress.check()?;
        let (last, _) = self.view_extent();
        let bounds = bounds.start..bounds.end.min(last + 1);
        if bounds.is_empty() {
            return Ok(());
        }
        let mut lookup = vec![usize::MAX; COLS];
        for (i, &c) in columns.iter().enumerate() {
            ensure!(c < COLS, "列超出范围");
            lookup[c] = i;
        }
        let mut values: Vec<Field> = (0..columns.len()).map(|_| Field::default()).collect();
        let mut row = bounds.start;
        let previous = if !NUMBERS {
            progress.rows.load(Relaxed)
        } else {
            0
        };
        let update = |r| {
            progress.rows.store(
                if !NUMBERS {
                    previous + (r - bounds.start)
                } else {
                    r
                },
                Relaxed,
            );
        };
        let mut finish = |r: usize, values: &mut [Field], calc: &mut Calc<'_>| -> Result<()> {
            if r.is_multiple_of(512) {
                progress.check()?;
                update(r);
            }
            if !include(r) {
                return Ok(());
            }
            for (f, &col) in values.iter_mut().zip(columns) {
                let at = (r, col);
                if self.is_csv() {
                    let s = self.input(at);
                    f.raw(&s, !NUMBERS || !numeric(&s));
                } else if self.edits.contains_key(&at) {
                    let s = self.input(at);
                    if self.is_formula(at) {
                        f.formula::<RAW>(calc, at);
                        if NUMBERS {
                            f.num = Some(self.style(at).num);
                        }
                    } else if self.is_literal(at) {
                        f.raw(&self.literal_text(at), true);
                    } else {
                        f.raw(&s, !NUMBERS);
                        if let Some(n) = f.number {
                            let num = self.style(at).num;
                            f.num = Some(num);
                            if !RAW && let Some(display) = num.render(n, self.date1904) {
                                f.value = display;
                            }
                        }
                    }
                }
            }
            visit(r, values)?;
            for f in values {
                f.num = None;
                f.value.clear();
                f.number = None;
                f.cached = false;
                f.unavailable = false;
            }
            Ok(())
        };
        if !self.is_csv() {
            let data = self.load()?;
            let mut error = None;
            let mut cell = |(r, c): Coord, cell: &Cell| {
                let Some(&slot) = lookup.get(c) else {
                    return true;
                };
                if slot == usize::MAX || !include(r) {
                    return true;
                }
                while row < r {
                    if let Err(e) = finish(row, &mut values, calc) {
                        error = Some(e);
                        return false;
                    }
                    row += 1;
                }
                let f = &mut values[slot];
                let at = (r, c);
                let fmt = self
                    .formats
                    .get(&at)
                    .map(|(_, fmt)| fmt)
                    .or_else(|| self.base.formats.get(cell.style));
                if !cell.literal && cell.input.starts_with('=') {
                    f.formula::<RAW>(calc, at);
                    // Numeric-looking text caches are often IDs. Only use a
                    // numeric cache if the cell itself declares it as such.
                    if RAW && NUMBERS && f.cached && cell.numeric_cache {
                        f.number = f.value.parse::<f64>().ok().filter(|n| n.is_finite());
                    }
                } else {
                    f.raw(&cell.input, !NUMBERS || cell.literal);
                    if !RAW
                        && let Some(n) = f.number
                        && let Some(s) = fmt.and_then(|fmt| fmt.num.render(n, self.date1904))
                    {
                        f.value = s;
                    }
                }
                f.num = fmt.map(|f| f.num);
                true
            };
            if let Some(paged) = &data.paged {
                paged.visit_range(
                    bounds.clone(),
                    &progress.stop,
                    |c| lookup.get(c).is_some_and(|&i| i != usize::MAX),
                    include,
                    &mut cell,
                )?;
            } else {
                for (&pos, data) in data.cells.range((bounds.start, 0)..(bounds.end, 0)) {
                    if !cell(pos, data) {
                        break;
                    }
                }
            }
            if let Some(e) = error {
                return Err(e);
            }
        }
        progress.check()?;
        while row < bounds.end {
            finish(row, &mut values, calc)?;
            row += 1;
        }
        update(row);
        Ok(())
    }
    pub fn project(&self, q: &Query, progress: &Progress) -> Result<Projection> {
        self.project_with(
            q,
            progress,
            Calc::new(self).cancellable(&progress.stop),
            None,
        )
    }
    fn project_with(
        &self,
        q: &Query,
        progress: &Progress,
        mut calc: Calc,
        mut choices: Option<&mut values::Choices>,
    ) -> Result<Projection> {
        progress.check()?;
        self.finish_index(&progress.stop)?;
        progress.check()?;
        let hide_rows = self.has_hidden_rows();
        if let Some(header) = q.header {
            ensure!(header <= self.view_extent().0, "表头行超出数据范围");
            ensure!(!self.row_hidden(header), "表头行已隐藏，请选择可见的表头行");
        }
        let first = q.header.map_or(0, |r| r + 1);
        // Candidate counts use all other criteria, but no sort keys,
        // aggregates or the filter panel's empty starter condition.
        let listing = choices.is_some();
        let sort = if listing { &[][..] } else { q.sort.as_slice() };
        let skip_placeholder = listing || !sort.is_empty();
        let rules = q
            .rules
            .iter()
            .filter(|r| !(skip_placeholder && r.op == Op::Contains && r.value.is_empty()));
        let total = q.total.filter(|_| !listing);
        let mut cols: Vec<_> = rules
            .clone()
            .map(|rule| rule.col)
            .chain(sort.iter().map(|s| s.0))
            .chain(total)
            .chain(choices.as_ref().map(|c| c.col))
            .collect();
        for rule in rules.clone() {
            if let Op::Different(other) = rule.op {
                ensure!(other != rule.col, "两列对账需要选择不同的列");
                cols.push(other);
            }
        }
        cols.sort_unstable();
        cols.dedup();
        ensure!(!cols.is_empty(), "请选择筛选、排序或合计列");
        ensure!(cols.last().is_some_and(|&c| c < COLS), "列超出范围");
        let index = |col| cols.binary_search(&col).unwrap();
        let rules: Vec<_> = rules
            .map(|rule| Ok((index(rule.col), rule.op, values::Target::new(rule)?)))
            .collect::<Result<_>>()?;
        let mut order = order::Order::new(sort, index)?;
        let total = total.map(index);
        let choice_slot = choices.as_ref().map(|c| index(c.col));
        let mut duplicate = HashMap::new();
        for (slot, op, _) in &rules {
            if *op != Op::Duplicate || duplicate.contains_key(slot) {
                continue;
            }
            let mut seen = HashSet::new();
            let mut repeated = HashSet::new();
            self.stream_rows(&[cols[*slot]], progress, &mut calc, |r, values| {
                if r >= first && (!hide_rows || !self.row_hidden(r)) && !values[0].value.is_empty()
                {
                    let key = values[0].value.to_lowercase();
                    if !seen.insert(key.clone()) {
                        repeated.insert(key);
                    }
                }
                Ok(())
            })?;
            duplicate.insert(*slot, repeated);
        }
        let mut stats = Projection::default();
        let mut rows: Vec<_> = q.header.into_iter().collect();
        let header_len = rows.len();
        let compare = rules.iter().find_map(|&(i, op, _)| match op {
            Op::Different(col) if !listing => Some((i, index(col))),
            _ => None,
        });
        stats.difference = compare.map(|(a, b)| Difference {
            left: cols[a],
            right: cols[b],
            ..Default::default()
        });
        let mut compensation = 0.;
        let mut gap_error = 0.;
        self.stream_rows(&cols, progress, &mut calc, |r, values| {
            if r < first || (hide_rows && self.row_hidden(r)) {
                return Ok(());
            }
            stats.scanned += 1;
            stats.cached |= values.iter().any(|f| f.cached);
            stats.unavailable += values.iter().filter(|f| f.unavailable).count();
            for (i, op, target) in &rules {
                let ok = match op {
                    Op::Duplicate => duplicate[i].contains(&values[*i].value.to_lowercase()),
                    Op::Different(col) => values[*i].differs(&values[index(*col)]),
                    _ => target.matches(*op, &values[*i]),
                };
                if !ok {
                    return Ok(());
                }
            }
            if let (Some(i), Some(list)) = (choice_slot, choices.as_mut()) {
                list.record(&values[i].value);
                return Ok(());
            }
            if let Some(i) = total
                && let Some(n) = values[i].number
            {
                accumulate(&mut stats.sum, &mut compensation, n)?;
                stats.numbers += 1;
            }
            if let Some((a, b)) = compare
                && let Some(diff) = &mut stats.difference
                && let (Some(left), Some(right)) = (values[a].number, values[b].number)
            {
                accumulate(&mut diff.sum, &mut gap_error, left - right)?;
                diff.numbers += 1;
            }
            rows.push(order.record(r, values)?);
            Ok(())
        })?;
        progress.check()?;
        order.apply(&mut rows[header_len..]);
        progress.check()?;
        stats.rows = Arc::new(rows);
        Ok(stats)
    }
}

impl Sheet {
    /// Export the displayed values, never replace the workbook in place. For
    /// a nonsequential sort, spool records once instead of repeatedly seeking
    /// into a deflated XML stream. The spool vanishes when the handle closes.
    pub fn stage_csv(
        &self,
        path: &std::path::Path,
        rows: Option<&[usize]>,
    ) -> Result<tempfile::NamedTempFile> {
        self.stage_csv_with(path, rows, Calc::new(self), &mut FormulaReport::default())
    }
    fn stage_csv_with(
        &self,
        path: &std::path::Path,
        rows: Option<&[usize]>,
        mut calc: Calc,
        report: &mut FormulaReport,
    ) -> Result<tempfile::NamedTempFile> {
        let progress = Progress::default();
        self.finish_index(&progress.stop)?;
        let (last, col) = self.view_extent();
        let columns: Vec<_> = (0..=col).collect();
        ensure!(
            (last + 1) * (col + 1) <= 70_000_000,
            "导出区域过大，请先缩小工作表范围"
        );
        let selected = export::Rows::new(last, rows, None, 0..last + 1)?;
        crate::stage_file(path, false, |file| {
            let mut output = BufWriter::with_capacity(256 * 1024, file);
            output.write_all(b"\xef\xbb\xbf")?;
            selected.write(
                &mut output,
                self,
                &columns,
                &mut calc,
                report,
                |text, _, data| {
                    for (i, f) in data.iter().enumerate() {
                        if i > 0 {
                            text.push(',');
                        }
                        csv::field(text, &f.value, b',');
                    }
                    text.push_str("\r\n");
                    Ok(())
                },
            )?;
            output.flush()?;
            Ok(())
        })
    }
}

impl Book {
    pub fn project(&self, i: usize, q: &Query, progress: &Progress) -> Result<Projection> {
        self.sheets.get(i).context("工作表已关闭")?.project_with(
            q,
            progress,
            Calc::workbook(self, i).cancellable(&progress.stop),
            None,
        )
    }
    pub fn stage_csv(
        &self,
        i: usize,
        path: &std::path::Path,
        rows: Option<&[usize]>,
    ) -> Result<tempfile::NamedTempFile> {
        Ok(self.stage_csv_report(i, path, rows)?.0)
    }
    pub fn stage_csv_report(
        &self,
        i: usize,
        path: &std::path::Path,
        rows: Option<&[usize]>,
    ) -> Result<(tempfile::NamedTempFile, FormulaReport)> {
        let mut report = FormulaReport::default();
        let file =
            self.sheets[i].stage_csv_with(path, rows, Calc::workbook(self, i), &mut report)?;
        Ok((file, report))
    }
}
