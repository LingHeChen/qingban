use super::*;
impl Calc<'_> {
    pub(super) fn call(&mut self, i: usize, name: &str, args: &[Expr]) -> Eval {
        match (name, args) {
            ("IF", [test, yes, no]) => {
                let cond = self.eval(i, test)?.numeric()? != 0.;
                self.eval(i, if cond { yes } else { no })
            }
            ("IF", [test, yes]) => {
                if self.eval(i, test)?.numeric()? != 0. {
                    self.eval(i, yes)
                } else {
                    Ok(Scalar::Bool(false))
                }
            }
            ("IFERROR", [expr, fallback]) => match self.eval(i, expr) {
                Err(Divide | Empty | Value) => self.eval(i, fallback),
                result => result,
            },
            ("ABS", [x]) => Scalar::num(self.eval(i, x)?.numeric()?.abs()),
            ("ROUND", [x, digits]) => {
                let value = self.eval(i, x)?.numeric()?;
                let exp = self.eval(i, digits)?.numeric()?.trunc().clamp(-100., 100.) as i32;
                let scale = 10_f64.powi(exp);
                Scalar::num((value * scale).round() / scale)
            }
            ("SUM" | "MIN" | "MAX" | "COUNT" | "AVERAGE" | "PRODUCT", _) => {
                self.aggregate(i, name, args)
            }
            ("SUMIF" | "SUMIFS" | "COUNTIF" | "COUNTIFS", _) => self.conditional(i, name, args),
            ("VLOOKUP" | "XLOOKUP", _) => self.lookup(i, name, args),
            ("AND" | "OR", _) if !args.is_empty() => {
                let mut yes = name == "AND";
                for arg in args {
                    let next = self.eval(i, arg)?.numeric()? != 0.;
                    if name == "AND" {
                        yes &= next;
                    } else {
                        yes |= next;
                    }
                }
                Ok(Scalar::Bool(yes))
            }
            _ => Err(Unsupported),
        }
    }
    fn reference(&mut self, i: usize, expr: &Expr) -> Result<Area, CalcError> {
        let Expr::Reference(r) = expr else {
            return Err(Unsupported);
        };
        self.area(i, r)
    }
    fn aggregate(&mut self, i: usize, name: &str, args: &[Expr]) -> Eval {
        let mut stats = Stats::default();
        for arg in args {
            if let Expr::Reference(r) = arg {
                let a = self.resolve_area(i, r)?;
                if self.viewport && a.len() > self.budget {
                    return Err(Pending);
                }
                // Whole-column aggregates depend on future entries below today's extent.
                if r.whole
                    && a.sheet == 0
                    && let Some(trace) = &mut self.trace
                {
                    for col in a.left..a.left + a.cols {
                        trace.current.add(col, 0, super::super::sheet::ROWS - 1);
                    }
                }
                let numbers = if !self.viewport
                    && a.cols == 1
                    && (4096..=self.budget).contains(&a.rows)
                    && self.get(a.sheet).paged()
                {
                    self.cancel.and_then(|stop| {
                        self.get(a.sheet)
                            .aggregate_column(a.top..a.top + a.rows, a.left, stop)
                    })
                } else {
                    None
                };
                if numbers.is_some()
                    && !r.whole
                    && a.sheet == 0
                    && let Some(trace) = &mut self.trace
                {
                    trace.current.add(a.left, a.top, a.top + a.rows - 1);
                }
                for n in 0..a.len() {
                    if let Some(values) = &numbers
                        && !values[n].is_infinite()
                    {
                        self.spend()?;
                        if values[n].is_finite() {
                            stats.add(values[n]);
                        }
                        continue;
                    }
                    match self.read(a.sheet, a.pos(n)) {
                        Ok(Scalar::Number(v)) => stats.add(v),
                        Ok(_) => (),
                        Err(Divide | Value | Empty) if name == "COUNT" => (),
                        Err(err) => return Err(err),
                    }
                }
            } else {
                let n = self.eval(i, arg)?.numeric()?;
                stats.add(n);
            }
        }
        Scalar::num(match name {
            "COUNT" => stats.count as f64,
            "AVERAGE" if stats.count == 0 => return Err(Divide),
            "AVERAGE" => stats.sum / stats.count as f64,
            "MIN" => stats.min,
            "MAX" => stats.max,
            "PRODUCT" => stats.product,
            _ => stats.sum,
        })
    }
    fn conditional(&mut self, i: usize, name: &str, args: &[Expr]) -> Eval {
        let (sum, pairs) = match (name, args.len()) {
            ("COUNTIF", 2) => (None, args),
            ("COUNTIFS", n) if n >= 2 && n % 2 == 0 => (None, args),
            ("SUMIF", 2) => (Some(self.reference(i, &args[0])?), args),
            ("SUMIF", 3) => (Some(self.reference(i, &args[2])?), &args[..2]),
            ("SUMIFS", n) if n >= 3 && n % 2 == 1 => {
                (Some(self.reference(i, &args[0])?), &args[1..])
            }
            _ => return Err(Unsupported),
        };
        let first = self.reference(i, &pairs[0])?;
        let same = |a: Area| a.rows == first.rows && a.cols == first.cols;
        if let Some(a) = sum
            && !same(a)
            && name != "SUMIF"
        {
            return Err(Value);
        }
        let mut tests = Vec::new();
        for pair in pairs.chunks_exact(2) {
            let r = self.reference(i, &pair[0])?;
            if !same(r) {
                return Err(Value);
            }
            tests.push((r, Criterion::new(self.eval(i, &pair[1])?)));
        }
        let mut total = Stats::default();
        'rows: for n in 0..first.len() {
            for (range, test) in &tests {
                let value = self.read(range.sheet, range.pos(n))?;
                if !test.matches(&value)? {
                    continue 'rows;
                }
            }
            if let Some(mut a) = sum {
                a.cols = first.cols;
                let pos = a.pos(n);
                if pos.0 >= super::super::sheet::ROWS || pos.1 >= super::super::sheet::COLS {
                    return Err(Value);
                }
                if let Scalar::Number(num) = self.read(a.sheet, pos)? {
                    total.add(num);
                }
            } else {
                total.add(1.);
            }
        }
        Scalar::num(total.sum)
    }
    fn lookup(&mut self, i: usize, name: &str, args: &[Expr]) -> Eval {
        let h = args.len();
        if !(3..=6).contains(&h) {
            return Err(Unsupported);
        }
        let needle = self.eval(i, &args[0])?;
        let mut keys = self.reference(i, &args[1])?;
        let mut reverse = false;
        let mut approximate = false;
        let mut fallback = None;
        let output = if name == "VLOOKUP" {
            if h > 4 {
                return Err(Unsupported);
            }
            let col = self.eval(i, &args[2])?.numeric()?.trunc() as usize;
            if col == 0 || col > keys.cols {
                return Err(Value);
            }
            approximate = h == 3 || self.eval(i, &args[3])?.numeric()? != 0.;
            keys.cols = 1;
            Area {
                left: keys.left + col - 1,
                ..keys
            }
        } else {
            let output = self.reference(i, &args[2])?;
            if keys.len() != output.len() || (keys.rows > 1 && keys.cols > 1) {
                return Err(Value);
            }
            if h >= 4 && !matches!(args[3], Expr::Constant(Scalar::Blank)) {
                fallback = Some(&args[3]);
            }
            if h >= 5 && self.eval(i, &args[4])?.numeric()? != 0. {
                return Err(Unsupported);
            }
            if h == 6 {
                let mode = self.eval(i, &args[5])?.numeric()?;
                if mode.abs() != 1. {
                    return Err(Unsupported);
                }
                reverse = mode < 0.;
            }
            output
        };
        let mut found = None;
        for n in 0..keys.len() {
            let at = if reverse { keys.len() - n - 1 } else { n };
            let key = self.read(keys.sheet, keys.pos(at))?;
            let cmp = key.cmp(&needle);
            if cmp.is_eq() && !approximate {
                found = Some(at);
                break;
            }
            if approximate
                && cmp.is_le()
                && std::mem::discriminant(&key) == std::mem::discriminant(&needle)
            {
                found = Some(at)
            }
        }
        if let Some(at) = found {
            self.read(output.sheet, output.pos(at))
        } else if let Some(alt) = fallback {
            self.eval(i, alt)
        } else {
            Err(Empty)
        }
    }
}

#[derive(Default)]
struct Stats {
    sum: f64,
    error: f64,
    count: usize,
    min: f64,
    max: f64,
    product: f64,
}
impl Stats {
    fn add(&mut self, n: f64) {
        let y = n - self.error;
        let t = self.sum + y;
        self.error = (t - self.sum) - y;
        self.sum = t;
        if self.count == 0 {
            self.min = n;
            self.max = n;
            self.product = n;
        } else {
            self.min = self.min.min(n);
            self.max = self.max.max(n);
            self.product *= n;
        }
        self.count += 1;
    }
}
struct Criterion {
    op: &'static str,
    value: Scalar,
    pattern: Option<Vec<char>>,
}
impl Criterion {
    fn new(value: Scalar) -> Self {
        let mut op = "=";
        let mut pattern = None;
        let value = if let Scalar::Text(t) = value {
            let mut target = t.as_str();
            for prefix in ["<>", ">=", "<=", ">", "<", "="] {
                if let Some(rest) = t.strip_prefix(prefix) {
                    op = prefix;
                    target = rest;
                    break;
                }
            }
            if target.contains(['*', '?', '~']) {
                pattern = Some(target.to_lowercase().chars().collect());
            }
            if let Ok(n) = target.parse::<f64>()
                && n.is_finite()
                && !(target.starts_with('0')
                    && target.as_bytes().get(1).is_some_and(u8::is_ascii_digit))
            {
                Scalar::Number(n)
            } else {
                Scalar::Text(target.into())
            }
        } else {
            value
        };
        Self { op, value, pattern }
    }
    fn matches(&self, v: &Scalar) -> Result<bool, CalcError> {
        if let Some(p) = &self.pattern {
            if !matches!(self.op, "=" | "<>") {
                return Err(Unsupported);
            }
            let yes = if let Scalar::Text(s) = v {
                wildcard(p, s)?
            } else {
                false
            };
            return Ok(yes == (self.op == "="));
        }
        if let Scalar::Number(n) = &self.value
            && !matches!(v, Scalar::Number(_))
        {
            if let Scalar::Text(t) = v
                && matches!(self.op, "=" | "<>")
                && let Ok(m) = t.parse::<f64>()
            {
                return Ok((m == *n) == (self.op == "="));
            }
            return Ok(self.op == "<>");
        }
        Ok(compare(v.cmp(&self.value), self.op))
    }
}
fn wildcard(p: &[char], value: &str) -> Result<bool, CalcError> {
    let s: Vec<_> = value.to_lowercase().chars().collect();
    let (mut i, mut j, mut star) = (0, 0, None);
    let mut steps = 0;
    while j < s.len() {
        steps += 1;
        if steps > 1_000_000 {
            return Err(Limit);
        }
        match p.get(i) {
            Some('*') => {
                i += 1;
                star = Some((i, j));
            }
            Some('~') if p.get(i + 1) == Some(&s[j]) => {
                i += 2;
                j += 1;
            }
            Some('?') => {
                i += 1;
                j += 1;
            }
            Some(c) if *c == s[j] && *c != '~' => {
                i += 1;
                j += 1;
            }
            _ => {
                if let Some((a, b)) = star {
                    i = a;
                    j = b + 1;
                    star = Some((a, j))
                } else {
                    return Ok(false);
                }
            }
        }
    }
    Ok(p[i..].iter().all(|&ch| ch == '*'))
}
