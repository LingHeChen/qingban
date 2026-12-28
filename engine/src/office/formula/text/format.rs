//! Explicitly recognized Excel TEXT masks. Unsupported masks must not
//! silently produce the unformatted number.
use super::*;

pub(super) fn text(value: Scalar, mask: &str, epoch: i64) -> Result<String, CalcError> {
    let mask = mask.trim();
    if mask.len() > 4 * 255 || mask.chars().count() > 255 || mask.is_empty() {
        return Err(Value);
    }
    if mask == "@" || mask.eq_ignore_ascii_case("General") {
        return Ok(value.text());
    }
    if mask.starts_with(['y', 'Y', 'd', 'D', 'm', 'M', 'h', 'H', 's', 'S', '[']) {
        return dates::formatted(value, mask, epoch);
    }
    let (currency, mask) = if let Some(amount) = mask.strip_prefix(r#""¥""#) {
        ("¥", amount)
    } else if mask.starts_with(['¥', '￥', '$', '€', '£']) {
        mask.split_at(mask.chars().next().ok_or(Value)?.len_utf8())
    } else {
        ("", mask)
    };
    let percent = mask.ends_with('%');
    let mask = mask.strip_suffix('%').unwrap_or(mask);
    let (integer, decimals) = match mask.split_once('.') {
        Some((_, "")) => return Err(Value),
        Some(parts) => parts,
        None => (mask, ""),
    };
    let grouped = matches!(integer, "#,##0" | "#,###");
    let mandatory = decimals.trim_end_matches('#');
    if integer.is_empty()
        || (!grouped && !integer.trim_start_matches('#').bytes().all(|c| c == b'0'))
        || decimals.len() > 15
        || !mandatory.bytes().all(|c| c == b'0')
    {
        return Err(Value);
    }
    let n = match value {
        Scalar::Text(s) => number(&s)?.numeric()?,
        other => other.numeric()?,
    };
    let scaled = if percent { n * 100. } else { n };
    if !scaled.is_finite() {
        return Err(Num);
    }
    // Excel rounds half away from zero, including e.g. 1.005 and 0.125%.
    let n = numeric::round("ROUND", scaled, decimals.len() as f64)?.numeric()?;
    let mut digits =
        crate::office::sheet::format_number(n.abs(), decimals.len(), grouped).ok_or(Value)?;
    if decimals.len() > mandatory.len() {
        let mut optional = decimals.len() - mandatory.len();
        while optional > 0 && digits.ends_with('0') {
            digits.pop();
            optional -= 1;
        }
        if digits.ends_with('.') {
            digits.pop();
        }
    }
    let required = integer.bytes().filter(|c| *c == b'0').count();
    let used = digits.find('.').unwrap_or(digits.len());
    let mut out = String::with_capacity(digits.len() + required + 5);
    if n < 0. {
        out.push('-');
    }
    out.push_str(currency);
    for _ in used..required {
        out.push('0');
    }
    if required == 0 && digits.starts_with('0') {
        digits.remove(0);
    }
    out.push_str(&digits);
    if percent {
        out.push('%');
    }
    Ok(out)
}
