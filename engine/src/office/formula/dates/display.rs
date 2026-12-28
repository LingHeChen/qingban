//! Date and time masks used by TEXT. The worksheet serial, including the
//! 1900 leap-day convention, is never interpreted in local or UTC time.
use super::*;
use std::fmt::Write;

pub(in super::super) fn formatted(
    value: Scalar,
    mask: &str,
    epoch: i64,
) -> Result<String, CalcError> {
    let n = date_number(value, epoch)?;
    let original = mask;
    let mask = mask.to_ascii_lowercase();
    let am_pm = mask.ends_with("am/pm");
    let mut code = mask.strip_suffix("am/pm").unwrap_or(&mask);
    // Round to the visible time precision before computing the calendar
    // day. A date-only mask always discards the time instead.
    let ticks = if code.contains('s') {
        86400
    } else if code.contains('h') {
        1440
    } else {
        1
    };
    let seconds = if ticks == 1 {
        n.trunc() as i64 * 86400
    } else {
        (n * ticks as f64).round() as i64 * (86400 / ticks)
    };
    let serial = seconds / 86400;
    if serial > LAST {
        return Err(Value);
    }
    let (year, month, day) = split(serial);
    let hour = seconds / 3600 % 24;
    let mut last_field = None;
    let mut out = String::with_capacity(code.len() + 8);
    while let Some(c) = code.chars().next() {
        if let Some(tail) = code.strip_prefix("[h]") {
            let _ = write!(out, "{}", seconds / 3600 - epoch * 24);
            last_field = Some('h');
            code = tail;
            continue;
        }
        if let Some(quoted) = code.strip_prefix('"') {
            let (literal, tail) = quoted.split_once('"').ok_or(Value)?;
            // Case-insensitive field names do not change a quoted literal.
            let start = original.len() - quoted.len() - if am_pm { 5 } else { 0 };
            out.push_str(&original[start..start + literal.len()]);
            code = tail;
            continue;
        }
        if matches!(
            c,
            '-' | '/' | ':' | '：' | '.' | ' ' | '年' | '月' | '日' | '时' | '分' | '秒'
        ) {
            out.push(c);
            code = &code[c.len_utf8()..];
            continue;
        }
        let rest = code.trim_start_matches(c);
        let digits = code.len() - rest.len();
        let minute =
            last_field == Some('h') || rest.trim_start_matches([':', '：', ' ']).starts_with('s');
        let value = match (c, digits) {
            ('y', 4) => year,
            ('y', 2) => year % 100,
            ('m', 1 | 2) if minute => seconds / 60 % 60,
            ('m', 1 | 2) => month,
            ('d', 1 | 2) => day,
            ('h', 1 | 2) if am_pm => (hour + 11) % 12 + 1,
            ('h', 1 | 2) => hour,
            ('s', 1 | 2) => seconds % 60,
            _ => return Err(Value),
        };
        let _ = write!(out, "{value:0digits$}");
        last_field = Some(c);
        code = rest;
    }
    if am_pm {
        if !mask.contains('h') {
            return Err(Value);
        }
        out.push_str(if hour < 12 { "AM" } else { "PM" });
    }
    Ok(out)
}
