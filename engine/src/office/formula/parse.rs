//! Parse before evaluating so unused IF branches (including broken lookups)
//! do not trigger errors or read large parts of an unrelated sheet.
use super::*;
#[derive(Debug)]
pub(super) enum Expr {
    Constant(Scalar),
    Error(CalcError),
    Reference(Reference),
    Unary(char, Box<Expr>),
    Binary(String, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}
#[derive(Debug)]
pub(super) struct Reference {
    pub sheet: Option<String>,
    pub start: Coord,
    pub end: Coord,
    pub whole: bool,
}
pub(crate) struct RefToken<'a> {
    pub sheet: Option<String>,
    pub first: &'a str,
    pub second: Option<&'a str>,
}
pub(crate) fn references(src: &str) -> Result<Vec<RefToken<'_>>, CalcError> {
    if src.len() > 65536 {
        return Err(Limit);
    }
    let mut p = Parser {
        src,
        tokens: 0,
        refs: Some(Vec::new()),
    };
    p.expr(0, 0)?;
    if !p.rest().is_empty() {
        return Err(Unsupported);
    }
    Ok(p.refs.unwrap())
}
struct Parser<'a> {
    src: &'a str,
    tokens: usize,
    refs: Option<Vec<RefToken<'a>>>,
}
pub(super) fn parse(src: &str) -> Result<Expr, CalcError> {
    if src.len() > 65536 {
        return Err(Limit);
    }
    let mut p = Parser {
        src,
        tokens: 0,
        refs: None,
    };
    let x = p.expr(0, 0)?;
    if !p.rest().is_empty() {
        return Err(Unsupported);
    }
    Ok(x)
}
impl<'a> Parser<'a> {
    fn rest(&mut self) -> &'a str {
        self.src = self.src.trim_start();
        self.src
    }
    fn take(&mut self, c: char) -> bool {
        if let Some(s) = self.rest().strip_prefix(c) {
            self.src = s;
            true
        } else {
            false
        }
    }
    fn token(&mut self, pred: impl Fn(char) -> bool) -> &'a str {
        let s = self.rest();
        let n = s.find(|ch| !pred(ch)).unwrap_or(s.len());
        self.src = &s[n..];
        &s[..n]
    }
    fn quoted(&mut self, ch: char) -> Result<String, CalcError> {
        if !self.take(ch) {
            return Err(Unsupported);
        }
        let mut value = String::new();
        loop {
            let n = self.src.find(ch).ok_or(Unsupported)?;
            value.push_str(&self.src[..n]);
            self.src = &self.src[n + 1..];
            if !self.src.starts_with(ch) {
                break;
            }
            self.src = &self.src[1..];
            value.push(ch);
        }
        Ok(value)
    }
    fn expr(&mut self, min: u8, depth: usize) -> Result<Expr, CalcError> {
        self.tokens += 1;
        if depth > 48 || self.tokens > 256 {
            return Err(Limit);
        }
        let mut a = self.atom(depth + 1)?;
        loop {
            let s = self.rest();
            let Some(first) = s.chars().next() else {
                break;
            };
            let prec = match first {
                '=' | '<' | '>' => 1,
                '&' => 2,
                '+' | '-' => 3,
                '*' | '/' => 4,
                '^' => 5,
                '%' => 6,
                _ => break,
            };
            if prec < min {
                break;
            }
            let n = if s.starts_with("<>") || s.starts_with("<=") || s.starts_with(">=") {
                2
            } else {
                1
            };
            self.src = &s[n..];
            if first == '%' {
                self.tokens += 1;
                if self.tokens > 256 {
                    return Err(Limit);
                }
                a = Expr::Unary('%', Box::new(a));
            } else {
                let b = self.expr(prec + 1, depth + 1)?;
                a = Expr::Binary(s[..n].into(), Box::new(a), Box::new(b));
            }
        }
        Ok(a)
    }
    fn atom(&mut self, depth: usize) -> Result<Expr, CalcError> {
        if self.take('-') {
            return Ok(Expr::Unary('-', Box::new(self.expr(7, depth)?)));
        }
        if self.take('+') {
            return Ok(Expr::Unary('+', Box::new(self.expr(7, depth)?)));
        }
        if self.take('(') {
            let e = self.expr(0, depth)?;
            return if self.take(')') {
                Ok(e)
            } else {
                Err(Unsupported)
            };
        }
        if self.rest().starts_with('"') {
            return Ok(Expr::Constant(Scalar::Text(self.quoted('"')?)));
        }
        if self.rest().starts_with('#') {
            for err in [Divide, Empty, Num, Ref, Value] {
                if let Some(rest) = self.src.strip_prefix(err.label()) {
                    self.src = rest;
                    return Ok(Expr::Error(err));
                }
            }
            return Err(Unsupported);
        }
        if self
            .rest()
            .starts_with(|c: char| c.is_ascii_digit() || c == '.')
        {
            let before = self.src;
            self.token(|c| c.is_ascii_digit() || c == '.');
            if self.src.starts_with(['e', 'E']) {
                self.src = &self.src[1..];
                if self.src.starts_with(['+', '-']) {
                    self.src = &self.src[1..];
                }
                self.token(|c| c.is_ascii_digit());
            }
            let n: f64 = before[..before.len() - self.src.len()]
                .parse()
                .map_err(|_| Unsupported)?;
            return Ok(Expr::Constant(Scalar::num(n)?));
        }
        let ident = |c: char| c.is_alphanumeric() || matches!(c, '$' | '_' | '.');
        let (sheet, first) = if self.rest().starts_with('\'') {
            let name = self.quoted('\'')?;
            if name.contains(['[', ']']) || !self.take('!') {
                return Err(Unsupported);
            }
            (Some(name), self.token(ident))
        } else {
            let token = self.token(ident);
            if token.is_empty() {
                return Err(Unsupported);
            }
            if self.take('(') {
                let name = token.to_ascii_uppercase();
                let name = name.strip_prefix("_XLFN.").unwrap_or(&name);
                let name = name.strip_prefix("_XLWS.").unwrap_or(name);
                let mut args = Vec::new();
                if !self.take(')') {
                    loop {
                        if self.rest().starts_with([',', ';', ')']) {
                            args.push(Expr::Constant(Scalar::Blank));
                        } else {
                            args.push(self.expr(0, depth)?);
                        }
                        if self.take(')') {
                            break;
                        }
                        if !self.take(',') && !self.take(';') {
                            return Err(Unsupported);
                        }
                        if args.len() > 128 {
                            return Err(Limit);
                        }
                    }
                }
                return Ok(Expr::Call(name.into(), args));
            }
            if self.take('!') {
                (Some(token.to_owned()), self.token(ident))
            } else if token.eq_ignore_ascii_case("true") || token.eq_ignore_ascii_case("false") {
                return Ok(Expr::Constant(Scalar::Bool(
                    token.eq_ignore_ascii_case("true"),
                )));
            } else {
                (None, token)
            }
        };
        let second = if self.take(':') {
            Some(self.token(ident))
        } else {
            None
        };
        let (start, end, whole) = if let Some(start) = parse_address(first) {
            let end = parse_address(second.unwrap_or(first)).ok_or(Unsupported)?;
            (start, end, false)
        } else {
            let column = |c: &str| {
                if c.trim_start_matches('$')
                    .chars()
                    .all(|ch| ch.is_ascii_alphabetic())
                {
                    parse_address(&format!("{c}1"))
                } else {
                    None
                }
            };
            (
                column(first).ok_or(Unsupported)?,
                column(second.ok_or(Unsupported)?).ok_or(Unsupported)?,
                true,
            )
        };
        if let Some(refs) = &mut self.refs {
            refs.push(RefToken {
                sheet: sheet.clone(),
                first,
                second,
            });
        }
        Ok(Expr::Reference(Reference {
            sheet,
            start,
            end,
            whole,
        }))
    }
}
