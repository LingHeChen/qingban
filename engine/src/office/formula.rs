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
    fn area(&self, current: usize, reference: &Reference) -> Result<Area, CalcError> {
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
                return self.sheet.format(at, n, &raw);
            }
            return raw.into_owned();
        }
        match self.value(at) {
            Ok(Scalar::Number(n)) => self.sheet.format(at, n, &decimal(n)),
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
