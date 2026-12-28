//! Gregorian calendar arithmetic directly on worksheet serial numbers. The
//! 1904 option shifts the epoch, while 1900 deliberately includes serial 60.
use super::*;

mod clock;
mod display;
pub(super) use display::formatted;
#[cfg(test)]
mod tests;
mod workdays;

const LAST: i64 = 2_958_465;

fn integer(value: Scalar) -> Result<i64, CalcError> {
    let n = value.numeric()?.trunc();
    if n.abs() > i32::MAX as f64 {
        return Err(Num);
    }
    Ok(n as i64)
}

fn split(day: i64) -> (i64, i64, i64) {
    if day == 0 {
        return (1900, 1, 0);
    }
    if day == 60 {
        return (1900, 2, 29);
    }
    crate::office::calendar_date(day - 25569 + i64::from(day < 60))
}

fn first(year: i64, month: i64) -> i64 {
    let y = year + (month - 1).div_euclid(12);
    let m = (month - 1).rem_euclid(12) + 1;
    let shifted = y - i64::from(m <= 2);
    let era = shifted.div_euclid(400);
    let yoe = shifted - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let days = era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + (153 * mp + 2) / 5;
    days - 719468 + 25569 - i64::from((y, m) < (1900, 3))
}

fn serial(day: i64, epoch: i64) -> Eval {
    if !(epoch..=LAST).contains(&day) {
        return Err(Num);
    }
    Scalar::num((day - epoch) as f64)
}

fn date_number(v: Scalar, epoch: i64) -> Result<f64, CalcError> {
    if let Ok(n) = v.numeric() {
        if n < 0. || n.trunc() > (LAST - epoch) as f64 {
            return Err(Num);
        }
        return Ok(n + epoch as f64);
    }
    let Scalar::Text(t) = v else {
        return Err(Value);
    };
    if t.contains(':') {
        let (date, seconds) = clock::clock_text(&t, epoch)?;
        Ok(date.unwrap_or(epoch) as f64 + seconds / 86400.)
    } else {
        Ok(calendar_text(&t, epoch)? as f64)
    }
}

// Full, explicit years keep recalculation independent of the machine clock.
// Prefer a leading year, also accept M/D/YYYY and the Excel D-MMM-YYYY form.
fn calendar_text(text: &str, epoch: i64) -> Result<i64, CalcError> {
    let text = text.trim();
    if text.len() > 96 {
        return Err(Value);
    }
    let mut parts = text
        .strip_suffix('日')
        .unwrap_or(text)
        .split(['-', '/', '.', '年', '月']);
    let mut next = || parts.next().map(str::trim).ok_or(Value);
    let (a, b, c) = (next()?, next()?, next()?);
    if parts.next().is_some() {
        return Err(Value);
    }
    let number = |s: &str| {
        if !s.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Value);
        }
        s.parse::<i32>().map(i64::from).map_err(|_| Value)
    };
    let (y, m, d) = if a.len() == 4 {
        (number(a)?, number(b)?, number(c)?)
    } else if c.len() == 4 {
        let months = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        if let Some(month) = months.iter().position(|m| b.eq_ignore_ascii_case(m)) {
            (number(c)?, month as i64 + 1, number(a)?)
        } else {
            (number(c)?, number(a)?, number(b)?)
        }
    } else {
        return Err(Value);
    };
    if !(1900..=9999).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return Err(Value);
    }
    let n = first(y, m) + d - 1;
    if n < epoch || split(n) != (y, m, d) {
        return Err(Value);
    }
    Ok(n)
}

fn text_serial(name: &str, value: Scalar, epoch: i64) -> Eval {
    let Scalar::Text(text) = value else {
        return Err(Value);
    };
    if text.len() > 256 {
        return Err(Value);
    }
    if name == "TIMEVALUE" {
        let (_, sec) = clock::clock_text(&text, epoch)?;
        Scalar::num(sec / 86400.)
    } else {
        let day = if text.contains(':') {
            clock::clock_text(&text, epoch)?.0.ok_or(Value)?
        } else {
            calendar_text(&text, epoch)?
        };
        serial(day, epoch)
    }
}

fn datedif(start: i64, end: i64, unit: &str) -> Eval {
    if end < start || unit.len() > 2 {
        return Err(Num);
    }
    let (sy, sm, sd) = split(start);
    let (ey, em, ed) = split(end);
    let months = (ey - sy) * 12 + em - sm - i64::from(ed < sd);
    let days = match unit.to_ascii_uppercase().as_str() {
        "D" => end - start,
        "M" => months,
        "Y" => months / 12,
        "YM" => months % 12,
        "YD" => end - (first(sy + months / 12, sm) + sd - 1),
        // Legacy MD borrows the length of the calendar month before the
        // end date, even for a shorter month, as in Excel's DATEDIF.
        "MD" if ed < sd => first(ey, em) - first(ey, em - 1) + ed - sd,
        "MD" => ed - sd,
        _ => return Err(Num),
    };
    Scalar::num(days as f64)
}

// Monday = 0. Like WEEKDAY, use the worksheet's continuous serial timeline
// including the fictitious leap day, even for workbooks using the 1904 epoch.
fn weekday(day: i64) -> i64 {
    (day + 5).rem_euclid(7)
}

fn week_start(mode: i64) -> Result<i64, CalcError> {
    match mode {
        1 => Ok(6),
        2 => Ok(0),
        11..=17 => Ok(mode - 11),
        _ => Err(Num),
    }
}

fn week_number(day: i64, mode: i64) -> Eval {
    if mode == 21 {
        // Every ISO week belongs to the year containing its Thursday.
        let thursday = day + 3 - weekday(day);
        let jan = first(split(thursday).0, 1);
        return Scalar::num(((thursday - jan) / 7 + 1) as f64);
    }
    let start = week_start(mode)?;
    let jan = first(split(day).0, 1);
    let offset = (weekday(jan) - start).rem_euclid(7);
    Scalar::num(((day - jan + offset) / 7 + 1) as f64)
}

impl Calc<'_> {
    pub(super) fn date_function(&mut self, i: usize, name: &str, args: &[Expr]) -> Eval {
        let epoch = if self.get(i).date1904 { 1462 } else { 0 };
        match (name, args) {
            ("DATEVALUE" | "TIMEVALUE", [arg]) => text_serial(name, self.eval(i, arg)?, epoch),
            ("DATEDIF", [start, end, unit]) => {
                let start = date_number(self.eval(i, start)?, epoch)? as i64;
                let end = date_number(self.eval(i, end)?, epoch)? as i64;
                datedif(start, end, &self.eval(i, unit)?.text())
            }
            ("TIME", [h, m, s]) => {
                clock::time(self.eval(i, h)?, self.eval(i, m)?, self.eval(i, s)?)
            }
            ("HOUR" | "MINUTE" | "SECOND", [arg]) => clock::part(name, self.eval(i, arg)?, epoch),
            ("ISOWEEKNUM", [arg]) | ("WEEKNUM", [arg] | [arg, _]) => {
                let day = date_number(self.eval(i, arg)?, epoch)? as i64;
                let mode = match args.get(1) {
                    Some(expr) => integer(self.eval(i, expr)?)?,
                    None if name == "ISOWEEKNUM" => 21,
                    None => 1,
                };
                week_number(day, mode)
            }
            ("WORKDAY" | "NETWORKDAYS" | "WORKDAY.INTL" | "NETWORKDAYS.INTL", _) => {
                self.workdays(i, name, args, epoch)
            }
            ("DATE", [year, month, day]) => {
                let mut y = integer(self.eval(i, year)?)?;
                let m = integer(self.eval(i, month)?)?;
                let d = integer(self.eval(i, day)?)?;
                if !(0..=9999).contains(&y) {
                    return Err(Num);
                }
                if y < 1900 {
                    y += 1900;
                }
                serial(first(y, m) + d - 1, epoch)
            }
            ("YEAR" | "MONTH" | "DAY", [arg]) => {
                let n = date_number(self.eval(i, arg)?, epoch)? as i64;
                let (y, m, d) = split(n);
                Scalar::num(match name {
                    "YEAR" => y,
                    "MONTH" => m,
                    _ => d,
                } as f64)
            }
            ("EDATE" | "EOMONTH", [arg, months]) => {
                let (y, m, d) = split(date_number(self.eval(i, arg)?, epoch)? as i64);
                let month = m + integer(self.eval(i, months)?)?;
                let end = first(y, month + 1) - 1;
                serial(
                    if name == "EOMONTH" {
                        end
                    } else {
                        (first(y, month) + d - 1).min(end)
                    },
                    epoch,
                )
            }
            ("DAYS", [end, start]) => {
                let a = date_number(self.eval(i, end)?, epoch)?;
                let b = date_number(self.eval(i, start)?, epoch)?;
                Scalar::num(a - b)
            }
            ("WEEKDAY", [arg] | [arg, _]) => {
                let day = date_number(self.eval(i, arg)?, epoch)? as i64;
                let mode = if args.len() > 1 {
                    integer(self.eval(i, &args[1])?)?
                } else {
                    1
                };
                let (start, base) = if mode == 3 {
                    (0, 0)
                } else {
                    (week_start(mode)?, 1)
                };
                Scalar::num(((weekday(day) - start).rem_euclid(7) + base) as f64)
            }
            _ => Err(Unsupported),
        }
    }
}
