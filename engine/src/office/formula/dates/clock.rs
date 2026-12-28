use super::*;

const DAY: i64 = 86_400;

pub(super) fn time(hour: Scalar, minute: Scalar, second: Scalar) -> Eval {
    let units = [integer(hour)?, integer(minute)?, integer(second)?];
    if units.iter().any(|n| i16::try_from(*n).is_err()) {
        return Err(Num);
    }
    // Excel permits borrowing a unit (e.g. 1 hour minus 30 minutes), but
    // rejects a negative elapsed time rather than wrapping it to yesterday.
    let total = units[0] * 3600 + units[1] * 60 + units[2];
    if total < 0 {
        return Err(Num);
    }
    Scalar::num((total % DAY) as f64 / DAY as f64)
}

// Read unambiguous HH:MM[:SS[.sss]] and AM/PM strings. A calendar prefix
// is validated against the same workbook date system as numeric inputs.
pub(super) fn clock_text(text: &str, epoch: i64) -> Result<(Option<i64>, f64), CalcError> {
    let mut text = text.trim();
    let am_pm = text
        .get(text.len().saturating_sub(2)..)
        .filter(|s| s.eq_ignore_ascii_case("AM") || s.eq_ignore_ascii_case("PM"));
    if am_pm.is_some() {
        text = text[..text.len() - 2].trim_end();
    }
    let mut day = None;
    if let Some((date, clock)) = text.rsplit_once([' ', 'T']) {
        day = Some(calendar_text(date, epoch)?);
        text = clock;
    }
    let number = |s: &str| {
        if s.len() > 2 || !s.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Value);
        }
        s.parse::<i64>().map_err(|_| Value)
    };
    let mut fields = text.split(':');
    let mut hour = number(fields.next().ok_or(Value)?)?;
    let minute = number(fields.next().ok_or(Value)?)?;
    let second = match fields.next() {
        None => 0.,
        Some(raw) => {
            let whole = raw.split_once('.').map_or(raw, |(s, _)| s);
            number(whole)?;
            if !raw.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
                return Err(Value);
            }
            raw.parse::<f64>().map_err(|_| Value)?
        }
    };
    if let Some(marker) = am_pm {
        if !(1..=12).contains(&hour) {
            return Err(Value);
        }
        hour = hour % 12 + 12 * i64::from(marker.eq_ignore_ascii_case("PM"));
    }
    if fields.next().is_some() || hour >= 24 || minute >= 60 || second >= 60. {
        return Err(Value);
    }
    Ok((day, (hour * 3600 + minute * 60) as f64 + second))
}

pub(super) fn part(name: &str, value: Scalar, epoch: i64) -> Eval {
    let seconds = match &value {
        Scalar::Text(s) if s.contains(':') => clock_text(s, epoch)?.1,
        _ => date_number(value, epoch)?.fract() * DAY as f64,
    };
    let total = seconds.round() as i64 % DAY;
    Scalar::num(match name {
        "HOUR" => total / 3600,
        "MINUTE" => total / 60 % 60,
        _ => total % 60,
    } as f64)
}
