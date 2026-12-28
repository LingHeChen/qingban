//! A bounded spreadsheet expression evaluator. It never calls external functions,
//! follows workbook links, or executes macros.
use super::sheet::{Coord, Sheet, parse_address};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalcError {
    Pending,
    Unsupported,
    Divide,
    Value,
    Num,
    Cycle,
    Limit,
    Empty,
    Ref,
}
impl CalcError {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pending => "#待计算",
            Self::Unsupported => "#未计算",
            Self::Divide => "#DIV/0!",
            Self::Cycle => "#循环!",
            Self::Limit => "#超限!",
            Self::Value => "#VALUE!",
            Self::Num => "#NUM!",
            Self::Empty => "#N/A",
            Self::Ref => "#REF!",
        }
    }
}
use CalcError::*;
#[derive(Clone, Debug)]
pub struct FormulaLocation {
    pub sheet: String,
    pub at: Coord,
}
impl std::fmt::Display for FormulaLocation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}!{}", self.sheet, super::sheet::address(self.at))
    }
}
/// Count occurrences in the actual output, not every cell in the workbook.
/// For example, a printed header may occur on more than one selected page.
#[derive(Clone, Debug, Default)]
pub struct FormulaReport {
    pub cached: usize,
    pub unavailable: usize,
    pub first: Option<FormulaLocation>,
}
impl FormulaReport {
    pub(crate) fn record(&mut self, sheet: &Sheet, at: Coord, cached: bool, unavailable: bool) {
        if !cached && !unavailable {
            return;
        }
        self.cached += usize::from(cached);
        self.unavailable += usize::from(unavailable);
        self.first.get_or_insert_with(|| FormulaLocation {
            sheet: sheet.name.clone(),
            at,
        });
    }
    pub(crate) fn append(&mut self, other: Self) {
        self.cached += other.cached;
        self.unavailable += other.unavailable;
        if self.first.is_none() {
            self.first = other.first;
        }
    }
    pub fn needs_review(&self) -> bool {
        self.cached != 0 || self.unavailable != 0
    }
}
pub fn decimal(n: f64) -> String {
    if n == 0. {
        return "0".into();
    }
    if n.abs() >= 1e14 || n != 0. && n.abs() < 1e-9 {
        return format!("{n:e}");
    }
    let s = format!("{n:.10}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Translate ordinary A1 references while respecting absolute axes, escaped
/// string literals, quoted sheet names, and names like LOG10. Refuse ranges
/// we cannot move safely instead of silently corrupting the result.
pub fn translate(src: &str, from: Coord, to: Coord) -> Option<String> {
    use super::sheet::{COLS, ROWS, column};
    let mut out = String::with_capacity(src.len());
    let mut copied = 0;
    for reference in parse::references(src.strip_prefix('=').unwrap_or(src)).ok()? {
        for name in [Some(reference.first), reference.second]
            .into_iter()
            .flatten()
        {
            let start = name.as_ptr() as usize - src.as_ptr() as usize;
            out.push_str(&src[copied..start]);
            copied = start + name.len();
            let whole = parse_address(name).is_none();
            let (r, c) = if whole {
                parse_address(&format!("{name}1"))?
            } else {
                parse_address(name)?
            };
            let abs_col = name.starts_with('$');
            let abs_row = name.trim_start_matches('$').contains('$');
            let col = if abs_col {
                c
            } else {
                c.checked_add_signed(to.1 as isize - from.1 as isize)?
            };
            if col >= COLS {
                return None;
            }
            if abs_col {
                out.push('$');
            }
            out.push_str(&column(col));
            if !whole {
                let row = if abs_row {
                    r
                } else {
                    r.checked_add_signed(to.0 as isize - from.0 as isize)?
                };
                if row >= ROWS {
                    return None;
                }
                if abs_row {
                    out.push('$');
                }
                out.push_str(&(row + 1).to_string());
            }
        }
    }
    out.push_str(&src[copied..]);
    Some(out)
}

mod future;
mod numeric;
pub(super) use future::{file_formula, input_formula};
mod parse;
mod statistics;
mod text;
pub(crate) use parse::references;
mod dates;
mod distinct;
mod functions;
mod lookup;
#[cfg(test)]
mod tests;
use super::sheet::Book;
use parse::{Expr, Reference};
use std::cmp::Ordering;

#[derive(Clone, Debug, PartialEq)]
pub enum Scalar {
    Number(f64),
    Text(String),
    Bool(bool),
    Blank,
}
type Eval = Result<Scalar, CalcError>;
impl Scalar {
    fn num(n: f64) -> Eval {
        if n.is_finite() {
            Ok(Self::Number(n))
        } else {
            Err(Value)
        }
    }
    fn numeric(&self) -> Result<f64, CalcError> {
        match self {
            Self::Number(n) => Ok(*n),
            Self::Blank => Ok(0.),
            Self::Bool(b) => Ok(f64::from(*b)),
            Self::Text(t) => t.parse::<f64>().ok().filter(|n| n.is_finite()).ok_or(Value),
        }
    }
    fn text(&self) -> String {
        match self {
            Self::Number(n) => decimal(*n),
            Self::Blank => String::new(),
            Self::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
            Self::Text(s) => s.clone(),
        }
    }
    pub(super) fn formatted(&self, sheet: &Sheet, at: Coord) -> String {
        match self {
            Self::Number(n) => sheet.format(at, *n, &decimal(*n)),
            _ => self.text(),
        }
    }
    fn cmp(&self, other: &Self) -> Ordering {
        use Scalar::*;
        match (self, other) {
            (Number(a), Number(b)) => a.partial_cmp(b).unwrap_or(Ordering::Equal),
            (Blank, Number(b)) => 0f64.partial_cmp(b).unwrap_or(Ordering::Equal),
            (Number(a), Blank) => a.partial_cmp(&0.).unwrap_or(Ordering::Equal),
            (Bool(a), Bool(b)) => a.cmp(b),
            (Bool(_), _) => Ordering::Greater,
            (_, Bool(_)) => Ordering::Less,
            (Number(_), Text(_)) => Ordering::Less,
            (Text(_), Number(_)) => Ordering::Greater,
            (Text(a), Text(b)) if a.is_ascii() && b.is_ascii() => a
                .bytes()
                .map(|c| c.to_ascii_lowercase())
                .cmp(b.bytes().map(|c| c.to_ascii_lowercase())),
            (Text(a), Text(b)) => a.to_lowercase().cmp(&b.to_lowercase()),
            (Text(a), Blank) => a.as_str().cmp(""),
            (Blank, Text(b)) => "".cmp(b.as_str()),
            (Blank, Blank) => Ordering::Equal,
        }
    }
}
#[derive(Clone, Copy)]
struct Area {
    sheet: usize,
    top: usize,
    left: usize,
    rows: usize,
    cols: usize,
    whole: bool,
}
impl Area {
    // Shape checks use the declared Excel dimensions. Iteration can still
    // stop at the last used row, which can differ for each referenced sheet.
    fn shape(self) -> (usize, usize) {
        (
            if self.whole {
                super::sheet::ROWS
            } else {
                self.rows
            },
            self.cols,
        )
    }
    fn len(self) -> usize {
        self.rows * self.cols
    }
    fn pos(self, index: usize) -> Coord {
        (self.top + index / self.cols, self.left + index % self.cols)
    }
}
pub type Results = HashMap<Coord, Result<Scalar, CalcError>>;
#[cfg(feature = "mcp")]
pub(crate) struct CalcScope<'a> {
    pub lo: Coord,
    pub hi: Coord,
    pub rows: Option<Vec<bool>>,
    pub columns: Option<&'a [usize]>,
}
pub struct Calc<'a> {
    sheet: &'a Sheet,
    before: &'a [Sheet],
    after: &'a [Sheet],
    cache: HashMap<(usize, Coord), Eval>,
    statistics: statistics::Cache,
    preview_at: Option<Coord>,
    stack: HashSet<(usize, Coord)>,
    budget: usize,
    nesting: usize,
    viewport: bool,
    computed: Option<&'a Results>,
    cancel: Option<&'a std::sync::atomic::AtomicBool>,
    #[cfg(feature = "mcp")]
    allowed: Option<CalcScope<'a>>,
}
impl<'a> Calc<'a> {
    pub fn new(sheet: &'a Sheet) -> Self {
        Self {
            sheet,
            before: &[],
            after: &[],
            cache: HashMap::new(),
            statistics: Default::default(),
            preview_at: None,
            stack: HashSet::new(),
            budget: 0,
            nesting: 0,
            viewport: false,
            computed: None,
            cancel: None,
            #[cfg(feature = "mcp")]
            allowed: None,
        }
    }
    pub fn with_siblings(sheet: &'a Sheet, before: &'a [Sheet], after: &'a [Sheet]) -> Self {
        Self {
            before,
            after,
            ..Self::new(sheet)
        }
    }
    pub fn workbook(book: &'a Book, i: usize) -> Self {
        Self {
            before: &book.sheets[..i],
            after: &book.sheets[i + 1..],
            ..Self::new(&book.sheets[i])
        }
    }
    pub fn for_view(sheet: &'a Sheet) -> Self {
        Self {
            viewport: true,
            ..Self::new(sheet)
        }
    }
    pub fn grid(
        sheet: &'a Sheet,
        before: &'a [Sheet],
        after: &'a [Sheet],
        computed: &'a Results,
    ) -> Self {
        Self {
            before,
            after,
            computed: Some(computed),
            ..Self::for_view(sheet)
        }
    }
    fn get(&self, i: usize) -> &'a Sheet {
        if i == 0 {
            self.sheet
        } else if i <= self.before.len() {
            &self.before[i - 1]
        } else {
            &self.after[i - 1 - self.before.len()]
        }
    }
    pub(super) fn named_sheet(&self, name: &str) -> Option<(usize, &'a Sheet)> {
        (0..=self.before.len() + self.after.len())
            .map(|i| (i, self.get(i)))
            .find(|(_, sheet)| sheet.name.eq_ignore_ascii_case(name))
    }
    fn area(&self, current: usize, reference: &Reference) -> Result<Area, CalcError> {
        let sheet = if let Some(name) = &reference.sheet {
            self.named_sheet(name).ok_or(Unsupported)?.0
        } else {
            current
        };
        let (r, c) = reference.start;
        let (b, d) = reference.end;
        let rows = if reference.whole {
            #[cfg(feature = "mcp")]
            if self.allowed.is_some() {
                return Err(Unsupported);
            }
            let sh = self.get(sheet);
            if self.viewport && !sh.complete() {
                return Err(Pending);
            }
            let end = sh.extent().0;
            // In a draft outside the used area, a whole-column reference
            // must still visit the draft itself and detect a cycle.
            match self.preview_at {
                Some((row, col)) if sheet == 0 && (c.min(d)..=c.max(d)).contains(&col) => {
                    end.max(row) + 1
                }
                _ => end + 1,
            }
        } else {
            r.abs_diff(b) + 1
        };
        Ok(Area {
            sheet,
            top: r.min(b),
            left: c.min(d),
            rows,
            cols: c.abs_diff(d) + 1,
            whole: reference.whole,
        })
    }
    pub fn cancellable(mut self, flag: &'a std::sync::atomic::AtomicBool) -> Self {
        self.cancel = Some(flag);
        self
    }
    #[cfg(feature = "mcp")]
    pub(crate) fn restricted(mut self, allowed: CalcScope<'a>) -> Self {
        // Cached formula values may depend on cells outside the new scope.
        self.cache.clear();
        self.computed = None;
        self.statistics = Default::default();
        self.allowed = Some(allowed);
        self
    }
    #[cfg(feature = "mcp")]
    pub(crate) fn permits(&self, (r, c): Coord) -> bool {
        self.allowed.as_ref().is_none_or(|w| {
            w.rows.as_ref().map_or_else(
                || (w.lo.0..=w.hi.0).contains(&r),
                |m| m.get(r) == Some(&true),
            ) && w.columns.map_or_else(
                || (w.lo.1..=w.hi.1).contains(&c),
                |cols| cols.binary_search(&c).is_ok(),
            )
        })
    }
    pub(crate) fn needs_recalc(&self) -> bool {
        self.sheet.values_changed()
            || self
                .before
                .iter()
                .chain(self.after)
                .any(Sheet::values_changed)
    }
    /// A saved result belongs to the original workbook, never a changed input.
    pub fn fallback(&self, at: Coord) -> Option<std::borrow::Cow<'a, str>> {
        if self.needs_recalc() {
            return None;
        }
        self.sheet.cached(at).filter(|s| !s.is_empty())
    }
    fn spend(&mut self) -> Result<(), CalcError> {
        if (self.budget.is_multiple_of(256) || self.budget == 10_000_000)
            && self
                .cancel
                .is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed))
        {
            return Err(Pending);
        }
        if self.budget == 0 {
            return Err(if self.viewport { Pending } else { Limit });
        }
        self.budget -= 1;
        Ok(())
    }
    // One ordinary read covers short strings. Longer scans also consume the
    // expression budget so pathological patterns cannot run once per row.
    fn text_work(&mut self, steps: usize) -> Result<(), CalcError> {
        let units = steps / 64;
        if units > self.budget {
            return Err(if self.viewport { Pending } else { Limit });
        }
        if units > 0 {
            self.budget -= units;
            if self
                .cancel
                .is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed))
            {
                return Err(Pending);
            }
        }
        Ok(())
    }
    fn check_reference(&mut self, i: usize, at: Coord) -> Result<(), CalcError> {
        self.spend()?;
        // Check every recursive reference before preparing rows or consulting
        // results. Unsupported cannot be swallowed by IFERROR or COUNT.
        #[cfg(feature = "mcp")]
        if self.allowed.is_some() && (i != 0 || !self.permits(at)) {
            return Err(Unsupported);
        }
        #[cfg(not(feature = "mcp"))]
        let _ = (i, at);
        Ok(())
    }
    fn read(&mut self, i: usize, at: Coord) -> Eval {
        self.check_reference(i, at)?;
        // A draft may refer back to a currently empty cell or a literal.
        if i == 0 && self.preview_at == Some(at) {
            return Err(Cycle);
        }
        if i == 0
            && let Some(result) = self.computed.and_then(|x| x.get(&at))
        {
            return result.clone();
        }
        if let Some(value) = self.cache.get(&(i, at)) {
            return value.clone();
        }
        let sheet = self.get(i);
        if self.viewport && !sheet.ready(at.0) {
            return Err(Pending);
        }
        if !self.viewport && (!sheet.initialized() || (self.cancel.is_some() && !sheet.ready(at.0)))
        {
            let uncancelled = std::sync::atomic::AtomicBool::new(false);
            let stop = self.cancel.unwrap_or(&uncancelled);
            sheet
                .prepare(at.0..at.0 + 1, stop)
                .map_err(|_| Unsupported)?;
            if stop.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(Pending);
            }
        }
        if sheet.load_error().is_some() {
            return Err(Unsupported);
        }
        let s = sheet.input(at);
        if s.is_empty() {
            return Ok(Scalar::Blank);
        }
        if sheet.is_literal(at) {
            return Ok(Scalar::Text(sheet.literal_text(at).into_owned()));
        }
        if !s.starts_with('=') {
            if let Ok(n) = s.parse::<f64>() {
                return Scalar::num(n);
            }
            return match &*s {
                "TRUE" => Ok(Scalar::Bool(true)),
                "FALSE" => Ok(Scalar::Bool(false)),
                "#DIV/0!" => Err(Divide),
                "#N/A" => Err(Empty),
                "#REF!" => Err(Ref),
                "#VALUE!" => Err(Value),
                "#NUM!" => Err(Num),
                _ => Ok(Scalar::Text(s.into_owned())),
            };
        }
        if self.stack.len() >= 40 {
            return Err(Limit);
        }
        if !self.stack.insert((i, at)) {
            return Err(Cycle);
        }
        let value = parse::parse(&s[1..])
            .and_then(|expr| self.eval(i, &expr))
            .map(|v| {
                if v == Scalar::Blank {
                    Scalar::Number(0.)
                } else {
                    v
                }
            });
        self.stack.remove(&(i, at));
        if self.cache.len() < 16_384
            && !matches!(value, Err(Pending | Limit))
            && !matches!(&value, Ok(Scalar::Text(t)) if t.len() > 1024)
        {
            self.cache.insert((i, at), value.clone());
        }
        value
    }
    pub fn value(&mut self, at: Coord) -> Eval {
        self.value_in(0, at)
    }
    /// The index comes from named_sheet, with the current sheet at zero.
    pub(super) fn value_in(&mut self, index: usize, at: Coord) -> Eval {
        if self.cache.len() >= 16_384 {
            self.cache.clear();
        }
        self.budget = if self.viewport { 4096 } else { 10_000_000 };
        self.read(index, at)
    }
    /// Existing results may depend on the draft cell. Ignore them for this
    /// call and restore both caches without changing permissions or the sheet.
    pub fn preview(&mut self, at: Coord, expression: &str) -> Eval {
        if at.0 >= super::sheet::ROWS || at.1 >= super::sheet::COLS {
            return Err(Ref);
        }
        self.budget = if self.viewport { 4096 } else { 10_000_000 };
        self.check_reference(0, at)?;
        let src = expression
            .trim_start()
            .strip_prefix('=')
            .ok_or(Unsupported)?;
        let expr = parse::parse(src)?;
        let cache = std::mem::take(&mut self.cache);
        let computed = self.computed.take();
        self.preview_at = Some(at);
        let result = self.eval(0, &expr);
        self.preview_at = None;
        self.computed = computed;
        self.cache = cache;
        match result {
            Ok(Scalar::Blank) => Ok(Scalar::Number(0.)),
            other => other,
        }
    }
    pub fn number(&mut self, at: Coord) -> Result<f64, CalcError> {
        match self.value(at)? {
            Scalar::Number(n) => Ok(n),
            Scalar::Blank => Err(Empty),
            _ => Err(Value),
        }
    }
    pub fn display(&mut self, at: Coord) -> String {
        self.display_with_report(at, None)
    }
    pub(crate) fn display_with_report(
        &mut self,
        at: Coord,
        report: Option<&mut FormulaReport>,
    ) -> String {
        if self.viewport && !self.sheet.ready(at.0) {
            return Pending.label().into();
        }
        if self.sheet.is_csv() {
            return self.sheet.input(at).into_owned();
        }
        if !self.sheet.is_formula(at) {
            if self.sheet.is_literal(at) {
                return self.sheet.literal_text(at).into_owned();
            }
            let raw = self.sheet.input(at);
            if let Ok(n) = raw.parse::<f64>()
                && n.is_finite()
            {
                return self.sheet.format(at, n, &raw);
            }
            return raw.into_owned();
        }
        let value = self.value(at);
        let (text, cached) = self.formula_display(at, &value);
        if let Some(report) = report {
            report.record(self.sheet, at, cached, value.is_err() && !cached);
        }
        text
    }
    /// Format an already evaluated formula. The flag is true only if this
    /// display actually used a saved value rather than a current result.
    pub(super) fn formula_display(&self, at: Coord, value: &Eval) -> (String, bool) {
        let text = match value {
            Ok(v) => v.formatted(self.sheet, at),
            Err(e @ (Pending | Unsupported | Limit)) => {
                if let Some(cache) = self.fallback(at) {
                    return (cache.into_owned(), true);
                }
                e.label().into()
            }
            Err(e) => e.label().into(),
        };
        (text, false)
    }
    fn eval(&mut self, i: usize, e: &Expr) -> Eval {
        // Bound nested ASTs and cross-cell chains together.
        if self.nesting >= 72 {
            return Err(Limit);
        }
        self.nesting += 1;
        let value = self.evaluate(i, e);
        self.nesting -= 1;
        value
    }
    fn evaluate(&mut self, i: usize, e: &Expr) -> Eval {
        self.spend()?;
        match e {
            Expr::Constant(value) => Ok(value.clone()),
            Expr::Error(e) => Err(*e),
            Expr::Reference(r) => {
                let range = self.area(i, r)?;
                if range.len() != 1 {
                    return Err(Unsupported);
                }
                self.read(range.sheet, range.pos(0))
            }
            Expr::Unary(op, e) => {
                let n = self.eval(i, e)?.numeric()?;
                Scalar::num(match op {
                    '-' => -n,
                    '%' => n / 100.,
                    _ => n,
                })
            }
            Expr::Binary(op, a, b) => {
                let x = self.eval(i, a)?;
                let y = self.eval(i, b)?;
                if op == "&" {
                    let mut s = x.text();
                    s.push_str(&y.text());
                    if s.len() > 131072 {
                        return Err(Limit);
                    }
                    return Ok(Scalar::Text(s));
                }
                if matches!(op.as_str(), "=" | "<>" | "<" | ">" | "<=" | ">=") {
                    return Ok(Scalar::Bool(compare(x.cmp(&y), op)));
                }
                let (x, y) = (x.numeric()?, y.numeric()?);
                Scalar::num(match op.as_str() {
                    "+" => x + y,
                    "-" => x - y,
                    "*" => x * y,
                    "/" if y == 0. => return Err(Divide),
                    "/" => x / y,
                    "^" => return numeric::power(x, y),
                    _ => return Err(Unsupported),
                })
            }
            Expr::Call(name, args) => self.call(i, name, args),
        }
    }
}
fn compare(ord: Ordering, op: &str) -> bool {
    match op {
        "<>" => ord.is_ne(),
        "<" => ord.is_lt(),
        ">" => ord.is_gt(),
        "<=" => ord.is_le(),
        ">=" => ord.is_ge(),
        _ => ord.is_eq(),
    }
}
