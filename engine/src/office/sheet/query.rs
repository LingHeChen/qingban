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
    /// Match any value in `Rule::values`. An empty string selects blanks.
    AnyOf,
    /// Match any value outside `Rule::values`.
    NotAnyOf,
}
impl Op {
    pub fn needs_value(self) -> bool {
        !matches!(
            self,
            Self::Empty
                | Self::NonEmpty
                | Self::Duplicate
                | Self::Different(_)
                | Self::AnyOf
                | Self::NotAnyOf
        )
    }
    pub fn is_set(self) -> bool {
        matches!(self, Self::AnyOf | Self::NotAnyOf)
    }
}
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Rule {
    pub col: usize,
    pub op: Op,
    pub value: String,
    /// Selected display values for `AnyOf` / `NotAnyOf`.
    pub values: Vec<String>,
}
#[derive(Clone, Default, Debug)]
pub struct Query {
    pub rules: Vec<Rule>,
    /// Column and direction (true = descending).
    pub sort: Option<(usize, bool)>,
    pub total: Option<usize>,
    /// Original row used as the header. Rows before it are outside the view.
    pub header: Option<usize>,
    /// When set, count distinct values of this column among rows that pass
    /// every rule except the rules on this column itself.
    pub group: Option<usize>,
    /// Only return group counts; skip collecting sorted/matched rows.
    pub stats_only: bool,
}
#[derive(Clone, Debug, Default)]
pub struct Group {
    /// First-seen display text; an empty string is the blank value.
    pub value: String,
    pub count: usize,
}
#[derive(Clone, Debug, Default)]
pub struct Groups {
    pub items: Vec<Group>,
    pub total: usize,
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
    pub groups: Groups,
    pub selection_index: Option<Arc<SelectionIndex>>,
}

/// Snapshot for applying a checklist to the same unmodified sheet. Only
/// rows passing the other columns' conditions are needed. Keep the actual
/// field, not just its display group: formatted numbers can share a label.
#[derive(Debug)]
pub struct SelectionIndex {
    col: usize,
    header: Option<usize>,
    rules: Vec<Rule>,
    rows: Vec<(usize, Field)>,
    scanned: usize,
    cached: bool,
}
impl SelectionIndex {
    pub fn buffer_bytes(&self) -> usize {
        self.rows.capacity() * size_of::<(usize, Field)>()
            + self.rows.iter().map(|(_, f)| f.value.capacity()).sum::<usize>()
            + self.rules.iter().map(|rule| rule.value.capacity() + size_of::<Rule>()
                + rule.values.capacity() * size_of::<String>()
                + rule.values.iter().map(String::capacity).sum::<usize>()).sum::<usize>()
    }

    pub fn apply(&self, q: &Query, progress: &Progress) -> Option<Result<Projection>> {
        if q.header != self.header || q.sort.is_some() || q.total.is_some()
            || q.group.is_some() || q.stats_only
            || q.rules.iter().filter(|r| r.col != self.col).ne(&self.rules)
        {
            return None;
        }
        let mut local = q.rules.iter().filter(|r| r.col == self.col);
        let rule = local.next()?;
        if !rule.op.is_set() || local.next().is_some() {
            return None;
        }
        let set = Set::new(&rule.values);
        let mut rows = Vec::new();
        for (i, (row, field)) in self.rows.iter().enumerate() {
            if i.is_multiple_of(512) && let Err(e) = progress.check() {
                return Some(Err(e));
            }
            if field.any(&set) == (rule.op == Op::AnyOf) {
                if rows.is_empty() {
                    rows.extend(self.header);
                }
                rows.push(*row);
            }
        }
        Some(Ok(Projection {
            rows: Arc::new(rows), scanned: self.scanned, cached: self.cached,
            ..Default::default()
        }))
    }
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
#[derive(Default, Clone, Debug)]
struct Field {
    value: String,
    number: Option<f64>,
    cached: bool,
}
#[derive(Default)]
struct Set {
    numbers: HashSet<u64>,
    texts: HashSet<String>,
}
impl Set {
    fn new(values: &[String]) -> Self {
        let mut set = Self::default();
        for value in values {
            if !padded(value)
                && let Ok(number) = value.parse::<f64>()
                && number.is_finite()
            {
                set.numbers.insert(number_key(number));
            }
            set.texts.insert(value.to_lowercase());
        }
        set
    }
}
// Only finite numbers are indexed. Both signs of zero compare equal.
fn number_key(value: f64) -> u64 {
    if value == 0. { 0 } else { value.to_bits() }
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
    fn any(&self, set: &Set) -> bool {
        if self.value.is_empty() {
            return set.texts.contains("");
        }
        if let Some(number) = self.number
            && set.numbers.contains(&number_key(number))
        {
            return true;
        }
        set.texts.contains(&self.value.to_lowercase())
    }
}
#[derive(Hash, PartialEq, Eq)]
enum Bucket {
    Number(u64),
    Text(String),
    Blank,
}
impl Bucket {
    fn from(field: &Field) -> Self {
        if let Some(number) = field.number {
            Self::Number(number_key(number))
        } else if field.value.is_empty() {
            Self::Blank
        } else {
            Self::Text(field.value.to_lowercase())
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
// Store display strings contiguously, without an allocation per cell. The
// high bits mark cached formulas and repeated text. Numeric storage is lazy.
struct PackedColumn {
    text: String,
    last_start: usize,
    ends: Vec<u32>,
    numbers: Vec<f64>,
}
const CACHED: u32 = 1 << 31;
const REPEAT: u32 = 1 << 30;
const OFFSET: u32 = !(CACHED | REPEAT);

/// Immutable snapshot of the leading columns, valid until the next edit.
pub struct FilterIndex {
    columns: Vec<PackedColumn>,
    sheet: usize,
}
impl FilterIndex {
    pub fn width(&self) -> usize {
        self.columns.len()
    }

    /// Retained buffer capacities, excluding allocator bookkeeping and scratch data.
    pub fn buffer_bytes(&self) -> usize {
        self.columns.capacity() * size_of::<PackedColumn>()
            + self.columns.iter().map(|c| {
                c.text.capacity() + 4 * c.ends.capacity() + 8 * c.numbers.capacity()
            }).sum::<usize>()
    }

    fn read(&self, cols: &[usize], progress: &Progress,
        mut visit: impl FnMut(usize, &[Field]) -> Result<()>) -> Result<()> {
        let mut values = vec![Field::default(); cols.len()];
        let rows = self.columns[0].ends.len() - 1;
        for r in 0..rows {
            if r.is_multiple_of(512) {
                progress.check()?;
                progress.rows.store(r, Relaxed);
            }
            for (field, &col) in values.iter_mut().zip(cols) {
                let c = &self.columns[col];
                let end = c.ends[r + 1];
                field.cached = end & CACHED != 0;
                if end & REPEAT == 0 {
                    let start = c.ends[r] & OFFSET;
                    field.value.clear();
                    field.value.push_str(&c.text[start as usize..(end & OFFSET) as usize]);
                }
                field.number = c.numbers.get(r).copied().filter(|n| n.is_finite());
            }
            visit(r, &values)?;
        }
        progress.rows.store(rows, Relaxed);
        progress.check()
    }
}

impl Book {
    pub fn preload_filter(&self, i: usize, progress: &Progress) -> Result<FilterIndex> {
        self.preload_filter_with_budget(i, progress, 64 * 1024 * 1024)
    }
    pub fn preload_filter_with_budget(&self, i: usize, progress: &Progress, budget: usize) -> Result<FilterIndex> {
        let sh = &self.sheets[i];
        progress.check()?;
        sh.finish_index(&progress.stop)?;
        progress.check()?;
        let (bottom, right) = sh.view_extent();
        let rows = bottom + 1;
        let budget = budget.min(64 * 1024 * 1024);
        let width = (right + 1).min(128).min(budget / (28 * rows + 4 + size_of::<PackedColumn>()));
        ensure!(width > 0, "工作表超出预加载范围");
        let mut remaining = budget - width * (4 * rows + 4 + size_of::<PackedColumn>());
        let mut columns: Vec<_> = (0..width).map(|_| {
            let mut ends = Vec::with_capacity(rows + 1);
            ends.push(0);
            PackedColumn { text: String::new(), last_start: 0, ends, numbers: Vec::new() }
        }).collect();
        let cols: Vec<_> = (0..width).collect();
        let mut calc = Calc::workbook(self, i).cancellable(&progress.stop);
        sh.stream_rows(&cols, progress, &mut calc, |r, fields| {
            for (c, f) in columns.iter_mut().zip(fields) {
                if f.number.is_some() && c.numbers.is_empty() {
                    ensure!(remaining >= rows * 8, "超出筛选预加载内存预算");
                    remaining -= rows * 8;
                    c.numbers = vec![f64::NAN; rows];
                }
                if let Some(n) = f.number {
                    c.numbers[r] = n;
                }
                let flag = if f.cached { CACHED } else { 0 };
                if r > 0 && c.text[c.last_start..] == f.value {
                    c.ends.push(c.text.len() as u32 | flag | REPEAT);
                    continue;
                }
                let needed = c.text.len() + f.value.len();
                if needed > c.text.capacity() {
                    let extra = (needed - c.text.capacity()).max(64 * 1024);
                    ensure!(remaining >= extra, "超出筛选预加载内存预算");
                    remaining -= extra;
                    c.text.reserve_exact(c.text.capacity() + extra - c.text.len());
                }
                c.last_start = c.text.len();
                c.text.push_str(&f.value);
                c.ends.push(c.text.len() as u32 | flag);
            }
            Ok(())
        })?;
        Ok(FilterIndex { columns, sheet: i })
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
        self.project_with(q, progress, Calc::new(self), None)
    }
    fn project_with(&self, q: &Query, progress: &Progress, mut calc: Calc, snapshot: Option<&FilterIndex>) -> Result<Projection> {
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
            .chain(q.group)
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
        let snapshot = snapshot.filter(|s| cols.last().unwrap() < &s.width());
        let mut scan = |columns: &[usize], visit: &mut dyn FnMut(usize, &[Field]) -> Result<()>| {
            match snapshot {
                Some(s) => s.read(columns, progress, visit),
                None => self.stream_rows(columns, progress, &mut calc, visit),
            }
        };
        let index = |col| cols.binary_search(&col).unwrap();
        struct Condition {
            slot: usize,
            col: usize,
            op: Op,
            target: String,
            set: Option<Set>,
        }
        let rules: Vec<_> = q
            .rules
            .iter()
            .map(|rule| Condition {
                slot: index(rule.col),
                col: rule.col,
                op: rule.op,
                target: rule.value.to_lowercase(),
                set: rule.op.is_set().then(|| Set::new(&rule.values)),
            })
            .collect();
        let sort = q.sort.map(|(c, desc)| (index(c), desc));
        let total = q.total.map(index);
        let mut duplicate = HashMap::new();
        for rule in &rules {
            if rule.op != Op::Duplicate || duplicate.contains_key(&rule.slot) {
                continue;
            }
            let mut seen = HashSet::new();
            let mut repeated = HashSet::new();
            scan(&[cols[rule.slot]], &mut |r, values| {
                if r >= first && !values[0].value.is_empty() {
                    let key = values[0].value.to_lowercase();
                    if !seen.insert(key.clone()) {
                        repeated.insert(key);
                    }
                }
                Ok(())
            })?;
            duplicate.insert(rule.slot, repeated);
        }
        let mut stats = Projection::default();
        let mut matches = Vec::new();
        let compare = rules.iter().find_map(|rule| match rule.op {
            Op::Different(col) => Some((rule.slot, index(col))),
            _ => None,
        });
        stats.difference = compare.map(|(a, b)| Difference {
            left: cols[a],
            right: cols[b],
            ..Default::default()
        });
        let group = q.group.map(|col| index(col));
        let mut budget = 16 * 1024 * 1024usize;
        let mut index_rows = (q.stats_only && group.is_some() && compare.is_none()
            && q.sort.is_none() && q.total.is_none()).then(Vec::new);
        let mut buckets: HashMap<Bucket, usize> = HashMap::new();
        let mut items: Vec<Group> = Vec::new();
        let mut group_total = 0usize;
        let mut compensation = 0.;
        let mut gap_error = 0.;
        scan(&cols, &mut |r, values| {
            if r < first {
                return Ok(());
            }
            stats.scanned += 1;
            stats.cached |= values.iter().any(|f| f.cached);
            let mut matched = true;
            let mut other = true;
            for rule in &rules {
                let ok = match rule.op {
                    Op::Duplicate => {
                        duplicate[&rule.slot].contains(&values[rule.slot].value.to_lowercase())
                    }
                    Op::Different(col) => values[rule.slot].differs(&values[index(col)]),
                    Op::AnyOf => values[rule.slot].any(rule.set.as_ref().unwrap()),
                    Op::NotAnyOf => !values[rule.slot].any(rule.set.as_ref().unwrap()),
                    _ => values[rule.slot].test(rule.op, &rule.target),
                };
                if !ok {
                    matched = false;
                    if q.group != Some(rule.col) {
                        other = false;
                    }
                }
            }
            if let Some(slot) = group
                && other
            {
                let field = &values[slot];
                if let Some(rows) = &mut index_rows {
                    let cost = size_of::<(usize, Field)>() + field.value.len();
                    if cost <= budget {
                        budget -= cost;
                        rows.push((r, field.clone()));
                    } else {
                        index_rows = None;
                    }
                }
                let bucket = Bucket::from(field);
                group_total += 1;
                match buckets.entry(bucket) {
                    std::collections::hash_map::Entry::Occupied(entry) => {
                        items[*entry.get()].count += 1;
                    }
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        entry.insert(items.len());
                        items.push(Group {
                            value: field.value.clone(),
                            count: 1,
                        });
                    }
                }
            }
            if !matched {
                return Ok(());
            }
            if q.stats_only {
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
            matches.push((r, sort.map(|(i, _)| Key::from(&values[i]))));
            Ok(())
        })?;
        progress.check()?;
        if let Some((_, desc)) = sort {
            matches.sort_by(|a, b| a.1.as_ref().unwrap().compare(b.1.as_ref().unwrap(), desc));
        }
        progress.check()?;
        if q.group.is_some() {
            items.sort_by_cached_key(|g| (std::cmp::Reverse(g.count), g.value.to_lowercase()));
            stats.groups = Groups {
                items,
                total: group_total,
            };
        }
        if q.stats_only {
            if let (Some(col), Some(rows)) = (q.group, index_rows) {
                stats.selection_index = Some(Arc::new(SelectionIndex {
                    col, header: q.header, rows, scanned: stats.scanned, cached: stats.cached,
                    rules: q.rules.iter().filter(|r| r.col != col).cloned().collect(),
                }));
            }
            return Ok(stats);
        }
        stats.rows = Arc::new(if matches.is_empty() {
            Vec::new()
        } else {
            q.header
                .into_iter()
                .chain(matches.into_iter().map(|m| m.0))
                .collect()
        });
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
        self.project_indexed(i, q, progress, None)
    }
    /// The caller must discard the snapshot on any workbook mutation.
    pub fn project_indexed(&self, i: usize, q: &Query, progress: &Progress, snapshot: Option<&FilterIndex>) -> Result<Projection> {
        self.sheets[i].project_with(
            q,
            progress,
            Calc::workbook(self, i).cancellable(&progress.stop),
            snapshot.filter(|s| s.sheet == i),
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
