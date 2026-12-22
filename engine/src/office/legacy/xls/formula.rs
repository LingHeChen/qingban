//! BIFF8 stores a postfix expression. A PtgExp cell reuses its master's
//! token array, evaluated at the *current* row/column (MS-XLS §2.5.198).
use super::*;

pub(super) fn error(code: u8) -> &'static str {
    match code {
        0 => "#NULL!",
        7 => "#DIV/0!",
        15 => "#VALUE!",
        23 => "#REF!",
        29 => "#NAME?",
        36 => "#NUM!",
        42 => "#N/A",
        43 => "#GETTING_DATA",
        _ => "#VALUE!",
    }
}

// Variable-arity calls carry their own argument count.
fn function(id: usize) -> Option<(&'static str, usize)> {
    Some(match id {
        0 => ("COUNT", 0),
        1 => ("IF", 2),
        2 => ("ISNA", 1),
        3 => ("ISERROR", 1),
        4 => ("SUM", 0),
        5 => ("AVERAGE", 1),
        6 => ("MIN", 1),
        7 => ("MAX", 1),
        8 => ("ROW", 0),
        9 => ("COLUMN", 0),
        10 => ("NA", 0),
        11 => ("NPV", 2),
        12 => ("STDEV", 1),
        13 => ("DOLLAR", 1),
        14 => ("FIXED", 2),
        15 => ("SIN", 1),
        16 => ("COS", 1),
        17 => ("TAN", 1),
        18 => ("ATAN", 1),
        19 => ("PI", 0),
        20 => ("SQRT", 1),
        21 => ("EXP", 1),
        22 => ("LN", 1),
        23 => ("LOG10", 1),
        24 => ("ABS", 1),
        25 => ("INT", 1),
        26 => ("SIGN", 1),
        27 => ("ROUND", 2),
        28 => ("LOOKUP", 2),
        29 => ("INDEX", 2),
        30 => ("REPT", 2),
        31 => ("MID", 3),
        32 => ("LEN", 1),
        33 => ("VALUE", 1),
        34 => ("TRUE", 0),
        35 => ("FALSE", 0),
        36 => ("AND", 1),
        37 => ("OR", 1),
        38 => ("NOT", 1),
        39 => ("MOD", 2),
        40 => ("DCOUNT", 3),
        41 => ("DSUM", 3),
        42 => ("DAVERAGE", 3),
        43 => ("DMIN", 3),
        44 => ("DMAX", 3),
        45 => ("DSTDEV", 3),
        46 => ("VAR", 1),
        47 => ("DVAR", 3),
        48 => ("TEXT", 2),
        56 => ("PV", 3),
        57 => ("FV", 3),
        58 => ("NPER", 3),
        59 => ("PMT", 3),
        60 => ("RATE", 3),
        61 => ("MIRR", 3),
        62 => ("IRR", 1),
        63 => ("RAND", 0),
        64 => ("MATCH", 2),
        65 => ("DATE", 3),
        66 => ("TIME", 3),
        67 => ("DAY", 1),
        68 => ("MONTH", 1),
        69 => ("YEAR", 1),
        70 => ("WEEKDAY", 1),
        71 => ("HOUR", 1),
        72 => ("MINUTE", 1),
        73 => ("SECOND", 1),
        74 => ("NOW", 0),
        75 => ("AREAS", 1),
        76 => ("ROWS", 1),
        77 => ("COLUMNS", 1),
        78 => ("OFFSET", 3),
        82 => ("SEARCH", 2),
        83 => ("TRANSPOSE", 1),
        86 => ("TYPE", 1),
        97 => ("ATAN2", 2),
        98 => ("ASIN", 1),
        99 => ("ACOS", 1),
        100 => ("CHOOSE", 2),
        101 => ("HLOOKUP", 3),
        102 => ("VLOOKUP", 3),
        105 => ("ISREF", 1),
        109 => ("LOG", 1),
        111 => ("CHAR", 1),
        112 => ("LOWER", 1),
        113 => ("UPPER", 1),
        114 => ("PROPER", 1),
        115 => ("LEFT", 1),
        116 => ("RIGHT", 1),
        117 => ("EXACT", 2),
        118 => ("TRIM", 1),
        119 => ("REPLACE", 4),
        120 => ("SUBSTITUTE", 3),
        121 => ("CODE", 1),
        124 => ("FIND", 2),
        125 => ("CELL", 1),
        126 => ("ISERR", 1),
        127 => ("ISTEXT", 1),
        128 => ("ISNUMBER", 1),
        129 => ("ISBLANK", 1),
        169 => ("COUNTA", 0),
        183 => ("PRODUCT", 0),
        184 => ("FACT", 1),
        190 => ("ISNONTEXT", 1),
        197 => ("TRUNC", 1),
        212 => ("ROUNDUP", 2),
        213 => ("ROUNDDOWN", 2),
        216 => ("RANK", 2),
        219 => ("ADDRESS", 2),
        220 => ("DAYS360", 2),
        221 => ("TODAY", 0),
        227 => ("MEDIAN", 1),
        228 => ("SUMPRODUCT", 1),
        285 => ("FLOOR", 2),
        288 => ("CEILING", 2),
        325 => ("LARGE", 2),
        326 => ("SMALL", 2),
        336 => ("CONCATENATE", 0),
        337 => ("POWER", 2),
        344 => ("SUBTOTAL", 2),
        345 => ("SUMIF", 2),
        346 => ("COUNTIF", 2),
        347 => ("COUNTBLANK", 1),
        _ => return None,
    })
}

fn reference(row: usize, flags: usize, base: Coord, offset: bool) -> String {
    let (relative_row, relative_col) = (flags & 0x8000 != 0, flags & 0x4000 != 0);
    let r = (row + if offset && relative_row { base.0 } else { 0 }) & 0xffff;
    let c = (flags + if offset && relative_col { base.1 } else { 0 }) & 0xff;
    let dollar = |rel| if rel { "" } else { "$" };
    format!(
        "{}{}{}{}",
        dollar(relative_col),
        column(c),
        dollar(relative_row),
        r + 1
    )
}

struct Expr(String, u8);
impl Expr {
    fn wrap(self, precedence: u8) -> String {
        if self.1 < precedence {
            format!("({})", self.0)
        } else {
            self.0
        }
    }
}
pub(super) fn decode(tokens: &[u8], at: Coord, links: &[Option<String>]) -> Option<String> {
    let mut stack: Vec<Expr> = Vec::new();
    let mut p = 0;
    // Bound both allocation and the cost of deeply nested expressions.
    if tokens.len() > 8192 {
        return None;
    }
    let mut work = 0;
    while p < tokens.len() {
        let raw = tokens[p];
        p += 1;
        let token = if raw >= 0x20 { (raw & 31) | 32 } else { raw };
        let mut take = |n: usize| {
            let b = tokens.get(p..p + n)?;
            p += n;
            Some(b)
        };
        let mut prec = 10;
        let text = match token {
            3..=17 => {
                let op = [
                    "+", "-", "*", "/", "^", "&", "<", "<=", "=", ">=", ">", "<>", " ", ",", ":",
                ][token as usize - 3];
                prec = match token {
                    3 | 4 => 3,
                    5 | 6 => 4,
                    7 => 5,
                    8 => 2,
                    9..=14 => 1,
                    15 => 8,
                    16 => 0,
                    _ => 9,
                };
                let rhs = stack.pop()?.wrap(prec + 1);
                let lhs = stack.pop()?.wrap(prec);
                format!("{lhs}{op}{rhs}")
            }
            0x12 | 0x13 => {
                prec = 7;
                format!(
                    "{}{}",
                    if token == 0x12 { "+" } else { "-" },
                    stack.pop()?.wrap(prec)
                )
            }
            0x14 => {
                prec = 6;
                format!("{}%", stack.pop()?.wrap(prec))
            }
            0x15 => format!("({})", stack.pop()?.0),
            0x16 => String::new(),
            0x17 => {
                let h = take(2)?;
                let wide_chars = h[1] & 1 != 0;
                let data = take(h[0] as usize * (if wide_chars { 2 } else { 1 }))?;
                let s = if wide_chars {
                    wide(data)
                } else {
                    compressed(data)
                };
                format!("\"{}\"", s.replace('"', "\"\""))
            }
            0x19 => {
                let attr = take(3)?;
                if attr[0] & 4 != 0 {
                    take((word(attr, 1).ok()? + 1) * 2)?;
                }
                if attr[0] & 0x10 == 0 {
                    continue;
                }
                format!("SUM({})", stack.pop()?.0)
            }
            0x1c => error(take(1)?[0]).to_owned(),
            0x1d => {
                if take(1)?[0] == 0 {
                    "FALSE".into()
                } else {
                    "TRUE".into()
                }
            }
            0x1e => word(take(2)?, 0).ok()?.to_string(),
            0x1f => number(take(8)?, 0).ok()?.to_string(),
            0x21 | 0x22 => {
                let argc = if token == 0x22 {
                    Some(take(1)?[0] as usize)
                } else {
                    None
                };
                let (name, n) = function(word(take(2)?, 0).ok()?)?;
                let split = stack.len().checked_sub(argc.unwrap_or(n))?;
                let args = stack
                    .drain(split..)
                    .map(|e| e.wrap(1))
                    .collect::<Vec<_>>()
                    .join(",");
                format!("{name}({args})")
            }
            0x24 | 0x25 | 0x2c | 0x2d | 0x3a | 0x3b => {
                let prefix = if token >= 0x3a {
                    links.get(word(take(2)?, 0).ok()?)?.as_deref()?
                } else {
                    ""
                };
                let relative = matches!(token, 0x2c | 0x2d);
                let mut addr = || word(take(2)?, 0).ok();
                let row = addr()?;
                if token & 1 != 0 {
                    let last = addr()?;
                    format!(
                        "{prefix}{}:{}",
                        reference(row, addr()?, at, relative),
                        reference(last, addr()?, at, relative)
                    )
                } else {
                    format!("{prefix}{}", reference(row, addr()?, at, relative))
                }
            }
            0x26..=0x28 => {
                take(6)?;
                continue;
            }
            0x29 => {
                take(2)?;
                continue;
            }
            0x2a | 0x2b => {
                take(if token == 0x2a { 4 } else { 8 })?;
                "#REF!".into()
            }
            _ => return None,
        };
        work += text.len();
        if text.len() > 8192 || work > 512 * 1024 || stack.len() > 256 {
            return None;
        }
        stack.push(Expr(text, prec));
    }
    stack
        .pop()
        .filter(|x| !x.0.is_empty() && stack.is_empty())
        .map(|x| x.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn relative_flags_are_not_column_bits() {
        assert_eq!(
            decode(
                &[0x25, 1, 0, 10, 0, 3, 192, 3, 192, 25, 16, 0, 0],
                (11, 3),
                &[]
            )
            .as_deref(),
            Some("SUM(D2:D11)")
        );
        let shared = [0x4c, 0, 0, 254, 192, 0x4c, 0, 0, 255, 192, 5];
        assert_eq!(decode(&shared, (10, 3), &[]).as_deref(), Some("B11*C11"));
        assert_eq!(reference(0xffff, 0x8003, (6, 7), true), "$D6");
        assert_eq!(reference(4, 0x40ff, (6, 7), true), "G$5");
        assert!(decode(&shared[0..7], (1, 2), &[]).is_none());
    }
}
