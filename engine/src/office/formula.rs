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
    Cycle,
    Limit,
    Empty,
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
            Self::Empty => "#N/A",
        }
    }
}
use CalcError::*;
pub fn decimal(n: f64) -> String {
    if n.abs() >= 1e14 || n != 0. && n.abs() < 1e-9 {
        return format!("{n:e}");
    }
    let s = format!("{n:.10}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// General display only. Keep the ten-place limit, but don't expose binary
/// rounding noise past 15 significant digits. Never round calculation inputs.
pub fn display_decimal(n: f64) -> String {
    if n == 0. {
        return "0".into();
    }
    if !n.is_finite() {
        return n.to_string();
    }
    if n.abs() >= 1e14 || n.abs() < 1e-9 {
        let text = format!("{n:.14e}");
        let (mantissa, exponent) = text.split_once('e').unwrap();
        return format!(
            "{}e{exponent}",
            mantissa.trim_end_matches('0').trim_end_matches('.')
        );
    }
    let integer_digits = (n.abs() as u64)
        .checked_ilog10()
        .map_or(0, |e| e as usize + 1);
    let places = (15 - integer_digits).min(10);
    let text = format!("{n:.places$}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

// Only shorten a stored decimal if it maps back to exactly the same number.
// Leave text, padded identifiers, explicit trailing zeros and precise inputs alone.
fn general_input(raw: &str, n: f64) -> &str {
    if raw.len() > 16 && raw.contains('.') && !raw.ends_with('0') && raw == decimal(n) {
        let compact = display_decimal(n);
        if raw.starts_with(&compact) && compact.parse::<f64>() == Ok(n) {
            return &raw[..compact.len()];
        }
    }
    raw
}

#[test]
fn general_display_limits_binary_noise() {
    assert_eq!(general_input("7825231.7000000002", 7825231.7), "7825231.7");
    for raw in [
        "7825231.70",
        "00000007825231.70",
        "123456789012345678",
        "7825231.123456789",
    ] {
        assert_eq!(general_input(raw, raw.parse().unwrap()), raw);
    }
    for (n, expected) in [
        (7825231.7, "7825231.7"),
        (-7825231.7, "-7825231.7"),
        (7825231.12345678, "7825231.12345678"),
        (1. / 3., "0.3333333333"),
        (0.1 + 0.2, "0.3"),
        (10000000000000., "10000000000000"),
        (1e14, "1e14"),
        (1e-12, "1e-12"),
        (-0., "0"),
    ] {
        assert_eq!(display_decimal(n), expected);
    }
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

mod parse;
pub(crate) use parse::references;
mod functions;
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
            _ => self.text().to_lowercase().cmp(&other.text().to_lowercase()),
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
}
impl Area {
    fn len(self) -> usize {
        self.rows * self.cols
    }
    fn pos(self, index: usize) -> Coord {
        (self.top + index / self.cols, self.left + index % self.cols)
    }
}
pub type Results = HashMap<Coord, Result<Scalar, CalcError>>;

/// Physical column spans read on the active sheet, including nested formulas.
/// Fragmented traces widen conservatively rather than dropping all dependencies.
#[derive(Clone, Default)]
pub struct Dependencies {
    spans: Vec<(usize, usize, usize)>,
    extent_row: Option<usize>,
    overflow: Option<(Coord, Coord)>,
    unknown: bool,
}
impl Dependencies {
    pub fn affected(&self, (r, c): Coord) -> bool {
        self.unknown
            || self.extent_row.is_some_and(|last| r >= last)
            || self.overflow.is_some_and(|((top, left), (bottom, right))| {
                (top..=bottom).contains(&r) && (left..=right).contains(&c)
            })
            || self
                .spans
                .iter()
                .any(|&(col, lo, hi)| col == c && lo <= r && r <= hi)
    }
    fn add(&mut self, c: usize, lo: usize, hi: usize) {
        if self.unknown {
            return;
        }
        for (col, start, end) in self.spans.iter_mut().rev().take(8) {
            if *col == c && lo <= *end + 1 && hi + 1 >= *start {
                *start = (*start).min(lo);
                *end = (*end).max(hi);
                return;
            }
        }
        if self.spans.len() == 132 {
            self.widen((lo, c), (hi, c));
        } else {
            self.spans.push((c, lo, hi));
        }
    }
    fn widen(&mut self, lo: Coord, hi: Coord) {
        let (a, b) = self.overflow.get_or_insert((lo, hi));
        *a = (a.0.min(lo.0), a.1.min(lo.1));
        *b = (b.0.max(hi.0), b.1.max(hi.1));
    }
    fn include(&mut self, other: &Self) {
        self.unknown |= other.unknown;
        if let Some((lo, hi)) = other.overflow {
            self.widen(lo, hi);
        }
        if let Some(last) = other.extent_row {
            self.extent_row = Some(last);
        }
        for &(c, lo, hi) in &other.spans {
            self.add(c, lo, hi);
        }
    }
}

#[derive(Default)]
struct Trace {
    current: Dependencies,
    previous: Dependencies,
    reused: bool,
}
pub struct Calc<'a> {
    sheet: &'a Sheet,
    before: &'a [Sheet],
    after: &'a [Sheet],
    cache: HashMap<(usize, Coord), Eval>,
    stack: HashSet<(usize, Coord)>,
    budget: usize,
    nesting: usize,
    viewport: bool,
    computed: Option<&'a Results>,
    trace: Option<Box<Trace>>,
    cancel: Option<&'a std::sync::atomic::AtomicBool>,
}
impl<'a> Calc<'a> {
    pub fn new(sheet: &'a Sheet) -> Self {
        Self {
            sheet,
            before: &[],
            after: &[],
            cache: HashMap::new(),
            stack: HashSet::new(),
            budget: 0,
            nesting: 0,
            viewport: false,
            computed: None,
            trace: None,
            cancel: None,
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
    pub fn with_results(mut self, results: &'a Results) -> Self {
        self.computed = Some(results);
        self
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
    fn area(&mut self, current: usize, reference: &Reference) -> Result<Area, CalcError> {
        // Shape-sensitive operations can change when another column extends the sheet.
        let area = self.resolve_area(current, reference)?;
        if reference.whole
            && area.sheet == 0
            && let Some(trace) = &mut self.trace
        {
            trace.current.extent_row = Some(area.rows - 1);
        }
        Ok(area)
    }
    fn resolve_area(&self, current: usize, reference: &Reference) -> Result<Area, CalcError> {
        let sheet = if let Some(name) = &reference.sheet {
            (0..=self.before.len() + self.after.len())
                .find(|&i| self.get(i).name.eq_ignore_ascii_case(name))
                .ok_or(Unsupported)?
        } else {
            current
        };
        let (r, c) = reference.start;
        let (b, d) = reference.end;
        let rows = if reference.whole {
            let sh = self.get(sheet);
            if self.viewport && !sh.complete() {
                return Err(Pending);
            }
            sh.extent().0 + 1
        } else {
            r.abs_diff(b) + 1
        };
        Ok(Area {
            sheet,
            top: r.min(b),
            left: c.min(d),
            rows,
            cols: c.abs_diff(d) + 1,
        })
    }
    pub fn cancellable(mut self, flag: &'a std::sync::atomic::AtomicBool) -> Self {
        self.cancel = Some(flag);
        self
    }
    fn spend(&mut self) -> Result<(), CalcError> {
        if self.budget.is_multiple_of(256)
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
    fn read(&mut self, i: usize, at: Coord) -> Eval {
        self.spend()?;
        if i == 0
            && let Some(trace) = &mut self.trace
        {
            trace.current.add(at.1, at.0, at.0);
        }
        if i == 0
            && let Some(result) = self.computed.and_then(|x| x.get(&at))
        {
            return result.clone();
        }
        if let Some(value) = self.cache.get(&(i, at)) {
            if let Some(trace) = &mut self.trace {
                trace.reused = true;
            }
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
                "#VALUE!" => Err(Value),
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
        if !matches!(value, Err(Pending | Limit)) {
            self.cache.insert((i, at), value.clone());
        }
        value
    }
    /// For background jobs on immutable workbook snapshots only. Reused memo
    /// entries can hide transitive reads, so include earlier reads in that batch.
    pub fn tracked_value(&mut self, at: Coord) -> (Result<Scalar, CalcError>, Dependencies) {
        if self.trace.is_none() {
            self.cache.clear();
            self.trace = Some(Box::default());
        }
        let result = self.value(at);
        let trace = self.trace.as_mut().unwrap();
        let mut deps = std::mem::take(&mut trace.current);
        if std::mem::take(&mut trace.reused) {
            deps.include(&trace.previous);
        }
        deps.unknown |= self.computed.is_some() || result.is_err();
        trace.previous.include(&deps);
        (result, deps)
    }
    pub fn value(&mut self, at: Coord) -> Eval {
        if self.cache.len() > 16_384 {
            self.cache.clear();
        }
        self.budget = if self.viewport { 4096 } else { 10_000_000 };
        self.read(0, at)
    }
    pub fn number(&mut self, at: Coord) -> Result<f64, CalcError> {
        match self.value(at)? {
            Scalar::Number(n) => Ok(n),
            Scalar::Blank => Err(Empty),
            _ => Err(Value),
        }
    }
    pub fn display(&mut self, at: Coord) -> String {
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
                return self.sheet.format(at, n, general_input(&raw, n));
            }
            return raw.into_owned();
        }
        let result = self.value(at);
        self.format_result(at, result)
    }
    // A viewport placeholder or stale file fallback must never become clipboard data.
    pub(super) fn clipboard_display(&mut self, at: Coord) -> Option<String> {
        if self
            .cancel
            .is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed))
            || (self.viewport && !self.sheet.ready(at.0))
        {
            return None;
        }
        if !self.sheet.is_csv() && self.sheet.is_formula(at) {
            let value = self.value(at);
            return (value != Err(Pending)).then(|| self.format_result(at, value));
        }
        Some(self.display(at))
    }
    fn format_result(&self, at: Coord, result: Eval) -> String {
        match result {
            Ok(Scalar::Number(n)) => self.sheet.format(at, n, &display_decimal(n)),
            Ok(v) => v.text(),
            Err(e @ (Pending | Unsupported | Limit)) => self
                .sheet
                .cached(at)
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(e.label())
                .to_owned(),
            Err(e) => e.label().into(),
        }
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
                    "^" => x.powf(y),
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
