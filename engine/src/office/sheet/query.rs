//! Filtering and sorting never shuffle cells. The projection is a list of
//! physical row numbers, so a correction cannot detach a value from its order.
use super::*;
use std::{
    cmp::Ordering,
    collections::HashSet,
    io::{BufWriter, Seek, SeekFrom},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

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
}
impl Op {
    pub fn needs_value(self) -> bool {
        !matches!(
            self,
            Self::Empty | Self::NonEmpty | Self::Duplicate | Self::Different(_)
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
    /// Column and direction (true = descending).
    pub sort: Option<(usize, bool)>,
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
    value: String,
    number: Option<f64>,
    cached: bool,
}
impl Field {
    fn raw(&mut self, raw: &str, literal: bool) {
        self.cached = false;
        self.value.clear();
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
#[derive(Debug)]
enum Key {
    Number(f64),
    Text(String),
    Blank,
}
impl Key {
    fn from(field: &Field) -> Self {
        if let Some(n) = field.number {
            Self::Number(n)
        } else if field.value.is_empty() {
            Self::Blank
        } else {
            Self::Text(field.value.to_lowercase())
        }
    }
    fn compare(&self, other: &Self, desc: bool) -> Ordering {
        use Key::*;
        let ord = match (self, other) {
            (Blank, Blank) => return Ordering::Equal,
            (Blank, _) => return Ordering::Greater,
            (_, Blank) => return Ordering::Less,
            (Number(a), Number(b)) => a.partial_cmp(b).unwrap_or(Ordering::Equal),
            (Text(a), Text(b)) => a.cmp(b),
            (Number(_), _) => Ordering::Less,
            _ => Ordering::Greater,
        };
        if desc { ord.reverse() } else { ord }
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
        mut visit: impl FnMut(usize, &[Field]) -> Result<()>,
    ) -> Result<()> {
        progress.check()?;
        self.finish_index(&progress.stop)?;
        progress.check()?;
        let (last, _) = self.view_extent();
        let mut lookup = vec![usize::MAX; COLS];
        for (i, &c) in columns.iter().enumerate() {
            ensure!(c < COLS, "列超出范围");
            lookup[c] = i;
        }
        let mut values: Vec<Field> = (0..columns.len()).map(|_| Field::default()).collect();
        let mut row = 0;
        let mut finish = |r: usize, values: &mut [Field], calc: &mut Calc<'_>| -> Result<()> {
            if r.is_multiple_of(512) {
                progress.check()?;
                progress.rows.store(r, Relaxed);
            }
            for (f, &col) in values.iter_mut().zip(columns) {
                let at = (r, col);
                if self.is_csv() {
                    let s = self.input(at);
                    f.raw(&s, !numeric(&s));
                } else if self.edits.contains_key(&at) {
                    let s = self.input(at);
                    if self.is_formula(at) {
                        f.number = calc.number(at).ok();
                        f.value = calc.display(at);
                        f.cached = matches!(
                            calc.number(at),
                            Err(CalcError::Pending | CalcError::Unsupported | CalcError::Limit)
                        );
                    } else if self.is_literal(at) {
                        f.raw(&self.literal_text(at), true);
                    } else {
                        f.raw(&s, false);
                        if let Some(n) = f.number {
                            f.value = self.format(at, n, &s);
                        }
                    }
                }
            }
            visit(r, values)?;
            for f in values {
                f.value.clear();
                f.number = None;
                f.cached = false;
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
                if slot == usize::MAX {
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
                if !cell.literal && cell.input.starts_with('=') {
                    let number = calc.number(at);
                    f.value = calc.display(at);
                    f.number = number.ok();
                    f.cached = matches!(
                        number,
                        Err(CalcError::Pending | CalcError::Unsupported | CalcError::Limit)
                    );
                } else {
                    f.raw(&cell.input, cell.literal);
                    if let Some(n) = f.number {
                        let fmt = self
                            .formats
                            .get(&at)
                            .or_else(|| self.base.formats.get(cell.style));
                        if let Some(s) = fmt.and_then(|fmt| fmt.num.render(n, self.date1904)) {
                            f.value = s;
                        }
                    }
                }
                true
            };
            if let Some(paged) = &data.paged {
                paged.visit_columns(
                    &progress.stop,
                    |c| lookup.get(c).is_some_and(|&i| i != usize::MAX),
                    &mut cell,
                )?;
            } else {
                for (&pos, data) in &data.cells {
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
        while row <= last {
            finish(row, &mut values, calc)?;
            row += 1;
        }
        progress.rows.store(row, Relaxed);
        Ok(())
    }
    pub fn project(&self, q: &Query, progress: &Progress) -> Result<Projection> {
        self.project_with(q, progress, Calc::new(self))
    }
    fn project_with(&self, q: &Query, progress: &Progress, mut calc: Calc) -> Result<Projection> {
        if let Some(header) = q.header {
            self.finish_index(&progress.stop)?;
            progress.check()?;
            ensure!(header <= self.view_extent().0, "表头行超出数据范围");
        }
        let first = q.header.map_or(0, |r| r + 1);
        let mut cols: Vec<_> = q
            .rules
            .iter()
            .map(|rule| rule.col)
            .chain(q.sort.map(|s| s.0))
            .chain(q.total)
            .collect();
        for rule in &q.rules {
            if let Op::Different(other) = rule.op {
                ensure!(other != rule.col, "两列对账需要选择不同的列");
                cols.push(other);
            }
        }
        cols.sort_unstable();
        cols.dedup();
        ensure!(!cols.is_empty(), "请选择筛选、排序或合计列");
        let index = |col| cols.binary_search(&col).unwrap();
        let rules: Vec<_> = q
            .rules
            .iter()
            .map(|rule| (index(rule.col), rule.op, rule.value.to_lowercase()))
            .collect();
        let sort = q.sort.map(|(c, desc)| (index(c), desc));
        let total = q.total.map(index);
        let mut duplicate = HashMap::new();
        for (slot, op, _) in &rules {
            if *op != Op::Duplicate || duplicate.contains_key(slot) {
                continue;
            }
            let mut seen = HashSet::new();
            let mut repeated = HashSet::new();
            self.stream_rows(&[cols[*slot]], progress, &mut calc, |r, values| {
                if r >= first && !values[0].value.is_empty() {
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
        let mut matches = Vec::new();
        let compare = rules.iter().find_map(|&(i, op, _)| match op {
            Op::Different(col) => Some((i, index(col))),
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
            if r < first {
                return Ok(());
            }
            stats.scanned += 1;
            stats.cached |= values.iter().any(|f| f.cached);
            for (i, op, target) in &rules {
                let ok = match op {
                    Op::Duplicate => duplicate[i].contains(&values[*i].value.to_lowercase()),
                    Op::Different(col) => values[*i].differs(&values[index(*col)]),
                    _ => values[*i].test(*op, target),
                };
                if !ok {
                    return Ok(());
                }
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
            matches.push((r, sort.map(|(i, _)| Key::from(&values[i]))));
            Ok(())
        })?;
        progress.check()?;
        if let Some((_, desc)) = sort {
            matches.sort_by(|a, b| a.1.as_ref().unwrap().compare(b.1.as_ref().unwrap(), desc));
        }
        progress.check()?;
        stats.rows = Arc::new(
            q.header
                .into_iter()
                .chain(matches.into_iter().map(|m| m.0))
                .collect(),
        );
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
        self.stage_csv_with(path, rows, Calc::new(self))
    }
    fn stage_csv_with(
        &self,
        path: &std::path::Path,
        rows: Option<&[usize]>,
        mut calc: Calc,
    ) -> Result<tempfile::NamedTempFile> {
        let progress = Progress::default();
        self.finish_index(&progress.stop)?;
        let (last, col) = self.view_extent();
        let columns: Vec<_> = (0..=col).collect();
        ensure!(
            (last + 1) * (col + 1) <= 70_000_000,
            "导出区域过大，请先缩小工作表范围"
        );
        let mut selected = vec![rows.is_none(); last + 1];
        if let Some(rows) = rows {
            ensure!(!rows.is_empty(), "没有可导出的数据");
            for &r in rows {
                ensure!(r <= last && !selected[r], "筛选行已变化，请重新筛选");
                selected[r] = true;
            }
        }
        let sort = rows.is_some_and(|rows| !rows.is_sorted());
        crate::stage_file(path, false, |file| {
            let mut output = BufWriter::with_capacity(256 * 1024, file);
            output.write_all(b"\xef\xbb\xbf")?;
            let mut spool = if sort {
                Some(BufWriter::with_capacity(256 * 1024, tempfile::tempfile()?))
            } else {
                None
            };
            let mut positions = if sort {
                vec![(0u64, 0usize); last + 1]
            } else {
                vec![]
            };
            let mut offset = 0u64;
            let mut text = String::new();
            self.stream_rows(&columns, &progress, &mut calc, |r, data| {
                if !selected[r] {
                    return Ok(());
                }
                text.clear();
                for (i, f) in data.iter().enumerate() {
                    if i > 0 {
                        text.push(',');
                    }
                    csv::field(&mut text, &f.value, b',');
                }
                text.push_str("\r\n");
                if let Some(s) = &mut spool {
                    positions[r] = (offset, text.len());
                    offset += text.len() as u64;
                    s.write_all(text.as_bytes())?;
                } else {
                    output.write_all(text.as_bytes())?;
                }
                Ok(())
            })?;
            if let Some(spool) = spool {
                let mut file = spool.into_inner()?;
                let mut buffer = Vec::new();
                for &row in rows.unwrap() {
                    let (pos, len) = positions[row];
                    file.seek(SeekFrom::Start(pos))?;
                    buffer.resize(len, 0);
                    file.read_exact(&mut buffer)?;
                    output.write_all(&buffer)?;
                }
            }
            output.flush()?;
            Ok(())
        })
    }
}

impl Book {
    pub fn project(&self, i: usize, q: &Query, progress: &Progress) -> Result<Projection> {
        self.sheets[i].project_with(
            q,
            progress,
            Calc::workbook(self, i).cancellable(&progress.stop),
        )
    }
    pub fn stage_csv(
        &self,
        i: usize,
        path: &std::path::Path,
        rows: Option<&[usize]>,
    ) -> Result<tempfile::NamedTempFile> {
        self.sheets[i].stage_csv_with(path, rows, Calc::workbook(self, i))
    }
}
