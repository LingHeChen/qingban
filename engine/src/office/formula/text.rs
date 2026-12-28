//! Scalar string functions use Unicode character positions, not UTF-8 offsets.
//! The 32,767 character worksheet limit also bounds joins and replacements
//! before a small input can expand into a large allocation.
use super::*;
mod format;

const MAX_CHARS: usize = 32_767;

fn push(out: &mut String, s: &str) -> Result<(), CalcError> {
    if out.len() + s.len() > MAX_CHARS * 4 {
        return Err(Value);
    }
    out.push_str(s);
    Ok(())
}

fn finish(value: String) -> Eval {
    if value.len() > MAX_CHARS && value.chars().count() > MAX_CHARS {
        return Err(Value);
    }
    Ok(Scalar::Text(value))
}

fn at(s: &str, n: usize) -> usize {
    s.char_indices().nth(n).map_or(s.len(), |(b, _)| b)
}

fn number(raw: &str) -> Eval {
    let mut s = raw.trim();
    let negative = s.starts_with('(') && s.ends_with(')');
    if negative {
        s = s[1..s.len() - 1].trim();
    }
    let percent = s.ends_with('%');
    if percent {
        s = s[..s.len() - 1].trim_end();
    }
    let signed = s.starts_with(['-', '+']);
    if signed && negative {
        return Err(Value);
    }
    let minus = negative || s.starts_with('-');
    if signed {
        s = &s[1..];
    }
    if let Some(rest) = s.strip_prefix(['$', '¥', '￥', '€', '£']) {
        s = rest.trim_start();
    }
    if s.starts_with(['-', '+']) {
        return Err(Value);
    }
    let normalized;
    if s.contains(',') {
        let whole = s.split(['.', 'e', 'E']).next().unwrap_or_default();
        if s[whole.len()..].contains(',') {
            return Err(Value);
        }
        for (i, chunk) in whole.split(',').enumerate() {
            if !chunk.bytes().all(|b| b.is_ascii_digit())
                || chunk.is_empty()
                || (if i == 0 {
                    chunk.len() > 3
                } else {
                    chunk.len() != 3
                })
            {
                return Err(Value);
            }
        }
        normalized = s.replace(',', "");
        s = &normalized;
    }
    let mut n = s
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
        .ok_or(Value)?;
    if percent {
        n /= 100.;
    }
    Scalar::num(if minus { -n } else { n })
}

impl Calc<'_> {
    fn position(
        &mut self,
        i: usize,
        expression: &Expr,
        one_based: bool,
    ) -> Result<usize, CalcError> {
        let v = self.eval(i, expression)?.numeric()?.trunc();
        let min = usize::from(one_based);
        if v < min as f64 {
            return Err(Value);
        }
        Ok((v as usize) - min)
    }

    fn string(&mut self, i: usize, expression: &Expr) -> Result<String, CalcError> {
        let val = self.eval(i, expression)?;
        let s = if let Scalar::Text(s) = val {
            s
        } else {
            val.text()
        };
        if s.len() > 131_072 {
            return Err(Limit);
        }
        self.text_work(s.len())?;
        Ok(s)
    }

    pub(super) fn text_function(&mut self, i: usize, name: &str, args: &[Expr]) -> Eval {
        match (name, args) {
            ("TEXT", [value, pattern]) => {
                let n = self.eval(i, value)?;
                let mask = self.string(i, pattern)?;
                if let Scalar::Text(s) = &n {
                    self.text_work(s.len())?;
                }
                let epoch = if self.get(i).date1904 { 1462 } else { 0 };
                finish(format::text(n, &mask, epoch)?)
            }
            ("LEN" | "TRIM" | "CLEAN" | "LOWER" | "UPPER" | "VALUE", [arg]) => {
                let s = self.string(i, arg)?;
                match name {
                    "LEN" => Scalar::num(s.chars().count() as f64),
                    "TRIM" => finish(
                        s.split(' ')
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                            .join(" "),
                    ),
                    "CLEAN" => finish(s.chars().filter(|&c| c >= ' ').collect()),
                    "LOWER" => finish(s.to_lowercase()),
                    "UPPER" => finish(s.to_uppercase()),
                    _ => number(&s),
                }
            }
            ("EXACT", [a, b]) => Ok(Scalar::Bool(self.string(i, a)? == self.string(i, b)?)),
            ("LEFT" | "RIGHT", [arg] | [arg, _]) => {
                let s = self.string(i, arg)?;
                let n = if args.len() == 2 {
                    self.position(i, &args[1], false)?
                } else {
                    1
                };
                let slice = if name == "LEFT" {
                    &s[..at(&s, n)]
                } else {
                    &s[at(&s, s.chars().count().saturating_sub(n))..]
                };
                finish(slice.to_owned())
            }
            ("MID", [arg, start, count]) | ("REPLACE", [arg, start, count, _]) => {
                let s = self.string(i, arg)?;
                let from = self.position(i, start, true)?;
                let n = self.position(i, count, false)?;
                let a = at(&s, from);
                let b = a + at(&s[a..], n);
                if name == "MID" {
                    return finish(s[a..b].to_owned());
                }
                let replacement = self.string(i, &args[3])?;
                finish(format!("{}{}{}", &s[..a], replacement, &s[b..]))
            }
            ("SUBSTITUTE", [src, old, new] | [src, old, new, _]) => {
                let s = self.string(i, src)?;
                let find = self.string(i, old)?;
                let insert = self.string(i, new)?;
                let nth = args.get(3).map(|n| self.position(i, n, true)).transpose()?;
                if find.is_empty() {
                    return finish(s);
                }
                let mut result = String::new();
                let mut start = 0;
                for (number, (index, _)) in s.match_indices(&find).enumerate() {
                    if nth.is_some_and(|n| n != number) {
                        continue;
                    }
                    push(&mut result, &s[start..index])?;
                    push(&mut result, &insert)?;
                    start = index + find.len();
                    if nth.is_some() {
                        break;
                    }
                }
                push(&mut result, &s[start..])?;
                finish(result)
            }
            ("FIND" | "SEARCH", [arg, src] | [arg, src, _]) => {
                let search = self.string(i, arg)?;
                let s = self.string(i, src)?;
                let from = if args.len() == 3 {
                    self.position(i, &args[2], true)?
                } else {
                    0
                };
                if from > s.chars().count() {
                    return Err(Value);
                }
                let part = &s[at(&s, from)..];
                let relative = if name == "FIND" {
                    let b = part.find(&search).ok_or(Value)?;
                    part[..b].chars().count()
                } else if !search.contains(['*', '?', '~']) {
                    let part = part.to_lowercase();
                    let b = part.find(&search.to_lowercase()).ok_or(Value)?;
                    part[..b].chars().count()
                } else {
                    let p: Vec<_> = search.to_lowercase().chars().collect();
                    let chars: Vec<_> = part.to_lowercase().chars().collect();
                    let mut steps = 0;
                    let mut found = None;
                    for n in 0..=chars.len() {
                        if glob(&p, &chars[n..], false, &mut steps)? {
                            found = Some(n);
                            break;
                        }
                    }
                    self.text_work(steps)?;
                    found.ok_or(Value)?
                };
                Scalar::num((from + relative + 1) as f64)
            }
            ("CONCAT" | "CONCATENATE", [_, ..]) => self.join(i, args, "", false, name == "CONCAT"),
            ("TEXTJOIN", [delimiter, ignore, _, ..]) => {
                let separator = self.string(i, delimiter)?;
                let ignore = self.eval(i, ignore)?.numeric()? != 0.;
                self.join(i, &args[2..], &separator, ignore, true)
            }
            _ => Err(Unsupported),
        }
    }

    fn join(
        &mut self,
        i: usize,
        args: &[Expr],
        separator: &str,
        skip_empty: bool,
        ranges: bool,
    ) -> Eval {
        let mut out = String::new();
        let mut first = true;
        let mut append = |v: Scalar| -> Result<(), CalcError> {
            let s = if let Scalar::Text(t) = v { t } else { v.text() };
            if skip_empty && s.is_empty() {
                return Ok(());
            }
            if !first {
                push(&mut out, separator)?;
            }
            first = false;
            push(&mut out, &s)
        };
        for expr in args {
            if ranges && let Expr::Reference(r) = expr {
                let area = self.area(i, r)?;
                for n in 0..area.len() {
                    append(self.read(area.sheet, area.pos(n))?)?;
                }
                if !skip_empty && !separator.is_empty() && area.whole {
                    let trailing = area.shape().0.saturating_sub(area.rows) * area.cols;
                    if trailing > MAX_CHARS {
                        return Err(Value);
                    }
                    for _ in 0..trailing {
                        append(Scalar::Blank)?;
                    }
                }
            } else {
                append(self.eval(i, expr)?)?;
            }
        }
        finish(out)
    }
}

// Greedy wildcard matching with a single backtrack point. SEARCH may stop
// before the end, while COUNTIF, MATCH and XLOOKUP require the full string.
pub(super) fn glob(
    p: &[char],
    s: &[char],
    whole: bool,
    steps: &mut usize,
) -> Result<bool, CalcError> {
    let (mut i, mut j, mut star) = (0, 0, None);
    while j < s.len() {
        *steps += 1;
        if *steps > 1_000_000 {
            return Err(Limit);
        }
        if !whole && i == p.len() {
            return Ok(true);
        }
        match p.get(i) {
            Some('*') => {
                i += 1;
                star = Some((i, j));
            }
            Some('~') if matches!(p.get(i + 1), Some('*' | '?' | '~')) && p[i + 1] == s[j] => {
                i += 2;
                j += 1;
            }
            Some('?') => {
                i += 1;
                j += 1;
            }
            Some(c)
                if *c == s[j] && (*c != '~' || !matches!(p.get(i + 1), Some('*' | '?' | '~'))) =>
            {
                i += 1;
                j += 1;
            }
            _ => {
                if let Some((a, b)) = star {
                    i = a;
                    j = b + 1;
                    star = Some((a, j));
                } else {
                    return Ok(false);
                }
            }
        }
    }
    Ok(p[i..].iter().all(|&ch| ch == '*'))
}
