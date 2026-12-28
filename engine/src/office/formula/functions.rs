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
                Err(Divide | Empty | Value | Num | Ref) => self.eval(i, fallback),
                result => result,
            },
            ("IFNA", [expr, fallback]) => match self.eval(i, expr) {
                Err(Empty) => self.eval(i, fallback),
                result => result,
            },
            ("IFS", _) if !args.is_empty() && args.len().is_multiple_of(2) => {
                for case in args.chunks_exact(2) {
                    if self.eval(i, &case[0])?.numeric()? != 0. {
                        return self.eval(i, &case[1]);
                    }
                }
                Err(Empty)
            }
            ("NOT", [expr]) => Ok(Scalar::Bool(self.eval(i, expr)?.numeric()? == 0.)),
            ("ISNUMBER" | "ISTEXT" | "ISBLANK" | "ISNA" | "ISERROR", [expr]) => {
                let result = self.eval(i, expr);
                if let Err(e) = result
                    && !matches!(e, Divide | Empty | Value | Ref | Num)
                {
                    return Err(e);
                }
                Ok(Scalar::Bool(match name {
                    "ISNUMBER" => matches!(result, Ok(Scalar::Number(_))),
                    "ISTEXT" => matches!(result, Ok(Scalar::Text(_))),
                    "ISBLANK" => matches!(result, Ok(Scalar::Blank)),
                    "ISNA" => result == Err(Empty),
                    _ => result.is_err(),
                }))
            }
            ("INDEX", [reference, row] | [reference, row, _]) => {
                let a = self.reference(i, reference)?;
                let r = self.eval(i, row)?.numeric()?.trunc();
                let (r, c) = match args.get(2) {
                    Some(col) => (r, self.eval(i, col)?.numeric()?.trunc()),
                    None if a.shape().0 == 1 => (1., r),
                    None if a.cols == 1 => (r, 1.),
                    _ => return Err(Unsupported),
                };
                if r == 0. || c == 0. {
                    return Err(Unsupported);
                } // array result
                if r < 1. || c < 1. || r > a.shape().0 as f64 || c > a.cols as f64 {
                    return Err(Ref);
                }
                self.read(a.sheet, (a.top + r as usize - 1, a.left + c as usize - 1))
            }
            ("MATCH", [_, _] | [_, _, _]) => self.match_position(i, args),
            ("ABS", [x]) => Scalar::num(self.eval(i, x)?.numeric()?.abs()),
            (
                "ROUND" | "ROUNDUP" | "ROUNDDOWN" | "INT" | "MOD" | "TRUNC" | "SQRT" | "POWER"
                | "LARGE" | "SMALL" | "MEDIAN" | "CEILING" | "FLOOR" | "MROUND" | "ODD" | "EVEN",
                _,
            ) => self.number_function(i, name, args),
            (
                "RANK" | "RANK.EQ" | "RANK.AVG" | "STDEV" | "STDEVP" | "STDEV.P" | "STDEV.S"
                | "VAR" | "VARP" | "VAR.P" | "VAR.S" | "PERCENTILE" | "PERCENTILE.INC"
                | "PERCENTILE.EXC" | "QUARTILE" | "QUARTILE.INC" | "QUARTILE.EXC" | "CORREL",
                _,
            ) => self.statistics_function(i, name, args),
            (
                "LEN" | "TRIM" | "CLEAN" | "LOWER" | "UPPER" | "VALUE" | "EXACT" | "LEFT" | "RIGHT"
                | "MID" | "SUBSTITUTE" | "REPLACE" | "FIND" | "SEARCH" | "CONCAT" | "CONCATENATE"
                | "TEXTJOIN" | "TEXT",
                _,
            ) => self.text_function(i, name, args),
            (
                "DATE" | "YEAR" | "MONTH" | "DAY" | "EDATE" | "EOMONTH" | "DAYS" | "WEEKDAY"
                | "TIME" | "HOUR" | "MINUTE" | "SECOND" | "ISOWEEKNUM" | "WEEKNUM" | "WORKDAY"
                | "NETWORKDAYS" | "WORKDAY.INTL" | "NETWORKDAYS.INTL" | "DATEDIF" | "DATEVALUE"
                | "TIMEVALUE",
                _,
            ) => self.date_function(i, name, args),
            ("COUNTBLANK", [arg]) => self.count_blank(i, arg),
            ("ROWS" | "COLUMNS" | "COUNTA", [Expr::Call(f, params)]) if f == "UNIQUE" => {
                self.count_unique(i, name, params)
            }
            ("ROWS" | "COLUMNS", [arg]) => self.range_size(i, name, arg),
            ("SUM" | "MIN" | "MAX" | "COUNT" | "COUNTA" | "AVERAGE" | "PRODUCT", _) => {
                self.aggregate(i, name, args, None)
            }
            ("SUMSQ", [_, ..]) => self.aggregate(i, name, args, None),
            ("SUBTOTAL", [code, _, ..]) => {
                let mode = self.eval(i, code)?.numeric()?;
                if !(1.0..=111.).contains(&mode)
                    || mode.fract() != 0.
                    || (12.0..101.0).contains(&mode)
                {
                    return Err(Value);
                }
                let op = match mode as u8 % 100 {
                    1 => "AVERAGE",
                    2 => "COUNT",
                    3 => "COUNTA",
                    4 => "MAX",
                    5 => "MIN",
                    6 => "PRODUCT",
                    7 => "STDEV.S",
                    8 => "STDEV.P",
                    9 => "SUM",
                    10 => "VAR.S",
                    11 => "VAR.P",
                    _ => return Err(Unsupported),
                };
                self.aggregate(i, op, &args[1..], Some(mode >= 101.))
            }
            ("SUMPRODUCT", [_, ..]) => self.sumproduct(i, args),
            (
                "SUMIF" | "SUMIFS" | "COUNTIF" | "COUNTIFS" | "AVERAGEIF" | "AVERAGEIFS" | "MAXIFS"
                | "MINIFS",
                _,
            ) => self.conditional(i, name, args),
            ("VLOOKUP" | "HLOOKUP" | "XLOOKUP" | "XMATCH", _) => self.lookup(i, name, args),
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
    pub(super) fn reference(&self, i: usize, expr: &Expr) -> Result<Area, CalcError> {
        let Expr::Reference(r) = expr else {
            return Err(Unsupported);
        };
        self.area(i, r)
    }
    fn sumproduct(&mut self, i: usize, args: &[Expr]) -> Eval {
        // Stream corresponding cells; even whole columns need only one area
        // descriptor per argument. Do not short-circuit errors in zero terms.
        let mut operands = Vec::with_capacity(args.len());
        let mut shape = None;
        let mut rows = 0;
        for arg in args {
            let area = match arg {
                Expr::Reference(r) => Some(self.area(i, r)?),
                _ => None,
            };
            let dims = area.map_or((1, 1), Area::shape);
            rows = rows.max(area.map_or(1, |a| a.rows));
            if shape.replace(dims).is_some_and(|d| d != dims) {
                return Err(Value);
            }
            operands.push((area, arg));
        }
        let (_, cols) = shape.ok_or(Value)?;
        let mut sum = Stats::default();
        for n in 0..rows * cols {
            let mut term = 1.;
            for &(area, expr) in &operands {
                let value = match area {
                    Some(a) => self.read(a.sheet, a.pos(n))?,
                    None => self.eval(i, expr)?,
                };
                term *= match value {
                    Scalar::Number(v) => v,
                    _ => 0.,
                };
            }
            sum.add(term);
        }
        Scalar::num(sum.sum)
    }
    fn aggregate(&mut self, i: usize, name: &str, args: &[Expr], subtotal: Option<bool>) -> Eval {
        let mut stats = Stats::default();
        let squares = name == "SUMSQ";
        let term = |n: f64| if squares { n * n } else { n };
        let mut spread = matches!(name, "STDEV.S" | "STDEV.P" | "VAR.S" | "VAR.P")
            .then(statistics::Spread::default);
        for arg in args {
            if let Expr::Reference(r) = arg {
                let a = self.area(i, r)?;
                for n in 0..a.len() {
                    let at = a.pos(n);
                    if let Some(skip_manual) = subtotal {
                        // Hidden rows and nested totals are ignored even if the
                        // underlying formula produces an error. Guard access first.
                        self.check_reference(a.sheet, at)?;
                        let sh = self.get(a.sheet);
                        if self.viewport && !sh.ready(at.0) {
                            return Err(Pending);
                        }
                        if !sh.ready(at.0) {
                            let no_cancel = std::sync::atomic::AtomicBool::new(false);
                            sh.prepare(at.0..at.0 + 1, self.cancel.unwrap_or(&no_cancel))
                                .map_err(|_| Unsupported)?;
                        }
                        if sh.row_hidden(at.0) && (skip_manual || sh.filtered_row(at.0)) {
                            continue;
                        }
                        if sh.is_formula(at) {
                            let input = sh.input(at);
                            let func = input[1..]
                                .trim_start()
                                .split_once('(')
                                .map(|(name, _)| name.trim());
                            if func.is_some_and(|name| name.eq_ignore_ascii_case("SUBTOTAL")) {
                                continue;
                            }
                        }
                    }
                    match self.read(a.sheet, at) {
                        Ok(Scalar::Blank) => (),
                        Ok(_) | Err(Divide | Value | Empty | Num | Ref) if name == "COUNTA" => {
                            stats.count += 1
                        }
                        Ok(Scalar::Number(v)) => match &mut spread {
                            Some(s) => s.add(v),
                            None => stats.add(term(v)),
                        },
                        Ok(_) => (),
                        Err(Divide | Value | Empty | Num | Ref) if name == "COUNT" || squares => (),
                        Err(err) => return Err(err),
                    }
                }
            } else if subtotal.is_some() {
                return Err(Unsupported);
            } else if name == "COUNTA" {
                match self.eval(i, arg) {
                    Ok(Scalar::Blank) => (),
                    Ok(_) | Err(Divide | Value | Empty | Num | Ref) => stats.count += 1,
                    Err(e) => return Err(e),
                }
            } else {
                let n = self.eval(i, arg)?.numeric()?;
                stats.add(term(n));
            }
        }
        if let Some(s) = spread {
            return s.finish(name);
        }
        Scalar::num(match name {
            "SUMSQ" if !stats.sum.is_finite() => return Err(Num),
            "COUNT" | "COUNTA" => stats.count as f64,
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
            ("SUMIF" | "AVERAGEIF", 2) => (Some(self.reference(i, &args[0])?), args),
            ("SUMIF" | "AVERAGEIF", 3) => (Some(self.reference(i, &args[2])?), &args[..2]),
            ("SUMIFS" | "AVERAGEIFS" | "MAXIFS" | "MINIFS", n) if n >= 3 && n % 2 == 1 => {
                (Some(self.reference(i, &args[0])?), &args[1..])
            }
            _ => return Err(Unsupported),
        };
        let first = self.reference(i, &pairs[0])?;
        let same = |a: Area| a.shape() == first.shape();
        if let Some(a) = sum
            && !same(a)
            && !matches!(name, "SUMIF" | "AVERAGEIF")
        {
            return Err(Value);
        }
        let mut tests = Vec::new();
        let mut rows = first.rows;
        if first.whole
            && let Some(a) = sum
        {
            rows = rows.max(a.rows);
        }
        for pair in pairs.chunks_exact(2) {
            let r = self.reference(i, &pair[0])?;
            if !same(r) {
                return Err(Value);
            }
            rows = rows.max(r.rows);
            tests.push((r, Criterion::new(self.eval(i, &pair[1])?)));
        }
        let mut total = Stats::default();
        'rows: for n in 0..rows * first.cols {
            for (range, test) in &tests {
                let value = self.read(range.sheet, range.pos(n))?;
                if !test.matches(self, &value)? {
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
        if sum.is_none() && rows < first.shape().0 {
            // The tail is implicit and all blank. Count it once instead of
            // touching a million empty cells for COUNTIF(A:A,"").
            let mut tail = (first.shape().0 - rows) * first.cols;
            for (_, test) in &tests {
                if !test.matches(self, &Scalar::Blank)? {
                    tail = 0;
                    break;
                }
            }
            total.sum += tail as f64;
        }
        Scalar::num(match name {
            "AVERAGEIF" | "AVERAGEIFS" if total.count == 0 => return Err(Divide),
            "AVERAGEIF" | "AVERAGEIFS" => total.sum / total.count as f64,
            "MAXIFS" => total.max,
            "MINIFS" => total.min,
            _ => total.sum,
        })
    }
    fn count_blank(&mut self, i: usize, arg: &Expr) -> Eval {
        let a = self.reference(i, arg)?;
        let mut count = a.shape().0.saturating_sub(a.rows) * a.cols;
        for n in 0..a.len() {
            match self.read(a.sheet, a.pos(n)) {
                Ok(Scalar::Blank) => count += 1,
                Ok(Scalar::Text(t)) if t.is_empty() => count += 1,
                Ok(_) | Err(Divide | Empty | Value | Ref | Num) => {}
                Err(e) => return Err(e),
            }
        }
        Scalar::num(count as f64)
    }
    fn match_position(&mut self, i: usize, args: &[Expr]) -> Eval {
        let needle = self.eval(i, &args[0])?;
        let keys = self.reference(i, &args[1])?;
        if keys.rows > 1 && keys.cols > 1 {
            return Err(Empty);
        }
        let mode = if let Some(x) = args.get(2) {
            self.eval(i, x)?.numeric()?
        } else {
            1.
        };
        if !matches!(mode, -1.0 | 0.0 | 1.0) {
            return Err(Value);
        }
        let pattern = match &needle {
            Scalar::Text(t) if mode == 0. && t.contains(['*', '?', '~']) => {
                Some(t.to_lowercase().chars().collect::<Vec<_>>())
            }
            _ => None,
        };
        let mut best = None;
        for n in 0..keys.len() {
            let key = self.read(keys.sheet, keys.pos(n))?;
            if matches!(key, Scalar::Blank)
                || std::mem::discriminant(&key) != std::mem::discriminant(&needle)
            {
                continue;
            }
            let cmp = key.cmp(&needle);
            if mode == 0. {
                let matched = match (&pattern, &key) {
                    (Some(p), Scalar::Text(s)) => self.wildcard(p, s)?,
                    _ => cmp.is_eq(),
                };
                if matched {
                    return Ok(Scalar::Number((n + 1) as f64));
                }
            } else if mode > 0. && cmp.is_le() || mode < 0. && cmp.is_ge() {
                best = Some(n + 1);
            }
        }
        best.map(|n| Scalar::Number(n as f64)).ok_or(Empty)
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
    fn matches(&self, calc: &mut Calc<'_>, v: &Scalar) -> Result<bool, CalcError> {
        if let Some(p) = &self.pattern {
            if !matches!(self.op, "=" | "<>") {
                return Err(Unsupported);
            }
            let yes = if let Scalar::Text(s) = v {
                calc.wildcard(p, s)?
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
impl Calc<'_> {
    pub(super) fn wildcard(&mut self, p: &[char], value: &str) -> Result<bool, CalcError> {
        if value.len() > 131_072 {
            return Err(Limit);
        }
        let chars: Vec<_> = value.chars().flat_map(char::to_lowercase).collect();
        let mut steps = 0;
        let result = text::glob(p, &chars, true, &mut steps)?;
        self.text_work(steps.max(value.len()))?;
        Ok(result)
    }
}
