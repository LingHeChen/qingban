use super::*;

pub(super) enum Series {
    Number(f64, f64),
    Code(String, String, usize, i64, i64),
    Date(char, usize, usize, i64, i64),
    Cycle(&'static [&'static str], i64, i64),
}
const CYCLES: &[&[&str]] = &[
    &[
        "星期一",
        "星期二",
        "星期三",
        "星期四",
        "星期五",
        "星期六",
        "星期日",
    ],
    &["周一", "周二", "周三", "周四", "周五", "周六", "周日"],
    &["第一季度", "第二季度", "第三季度", "第四季度"],
    &[
        "1月", "2月", "3月", "4月", "5月", "6月", "7月", "8月", "9月", "10月", "11月", "12月",
    ],
];

fn step(values: &[i64]) -> Option<i64> {
    let d = values.get(1).map_or(1, |x| x - values[0]);
    values.windows(2).all(|p| p[1] - p[0] == d).then_some(d)
}

impl Series {
    pub(super) fn infer(sh: &Sheet, cells: &[Coord]) -> Option<Self> {
        if cells.iter().any(|&at| sh.is_formula(at)) {
            return None;
        }
        let first = cells[0];
        let date = sh.date_format(first);
        let samples: Vec<_> = cells.iter().map(|&at| sh.literal_text(at)).collect();
        let values: Vec<_> = samples.iter().map(|s| s.as_ref()).collect();
        if cells
            .iter()
            .all(|&at| !sh.is_literal(at) && sh.date_format(at) == date)
            && (date || cells.len() > 1)
            && values
                .iter()
                .all(|s| s.bytes().filter(u8::is_ascii_digit).count() <= 10)
            && let Some(nums) = values
                .iter()
                .map(|s| s.parse::<f64>().ok())
                .collect::<Option<Vec<_>>>()
        {
            let d = nums.get(1).map_or(1., |x| x - nums[0]);
            if nums
                .iter()
                .enumerate()
                .all(|(i, n)| (*n - (nums[0] + d * i as f64)).abs() < 1e-10)
            {
                return Some(Self::Number(nums[0], d));
            }
        }
        Self::text(&values)
    }
    fn text(values: &[&str]) -> Option<Self> {
        let first = values[0];
        for &cycle in CYCLES {
            if let Some(nums) = values
                .iter()
                .map(|s| cycle.iter().position(|v| v == s).map(|i| i as i64))
                .collect::<Option<Vec<_>>>()
            {
                let len = cycle.len() as i64;
                let d = nums.get(1).map_or(1, |x| (x - nums[0]).rem_euclid(len));
                if nums.windows(2).all(|p| (p[1] - p[0]).rem_euclid(len) == d) {
                    return Some(Self::Cycle(cycle, nums[0], d));
                }
            }
        }
        if let Some(sep) = first.chars().nth(4).filter(|c| matches!(c, '-' | '/'))
            && let Some(days) = values
                .iter()
                .map(|s| date(s, sep))
                .collect::<Option<Vec<_>>>()
        {
            let parts: Vec<_> = first.split(sep).collect();
            return Some(Self::Date(
                sep,
                parts[1].len(),
                parts[2].len(),
                days[0],
                step(&days)?,
            ));
        }
        if values.len() < 2 {
            return None;
        }
        let start = first.find(|c: char| c.is_ascii_digit())?;
        let width = first[start..]
            .bytes()
            .take_while(u8::is_ascii_digit)
            .count();
        let (prefix, suffix) = (&first[..start], &first[start + width..]);
        if !prefix
            .chars()
            .chain(suffix.chars())
            .any(char::is_alphabetic)
            || suffix.bytes().any(|b| b.is_ascii_digit())
        {
            return None;
        }
        let nums = values
            .iter()
            .map(|s| {
                let num = s.strip_prefix(prefix)?.strip_suffix(suffix)?;
                if num.len() > 10 || !num.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                num.parse::<i64>().ok()
            })
            .collect::<Option<Vec<_>>>()?;
        let pad = if first[start..].starts_with('0') {
            width
        } else {
            0
        };
        Some(Self::Code(
            prefix.into(),
            suffix.into(),
            pad,
            nums[0],
            step(&nums)?,
        ))
    }
    pub(super) fn value(&self, i: i64) -> Option<String> {
        Some(match self {
            Self::Number(a, d) => {
                let x = a + d * i as f64;
                if !x.is_finite() {
                    return None;
                }
                decimal(x)
            }
            Self::Code(prefix, suffix, width, a, d) => {
                let n = a + d * i;
                if n < 0 {
                    return None;
                }
                format!("{prefix}{n:0width$}{suffix}")
            }
            Self::Cycle(values, a, d) => {
                values[(a + d * i).rem_euclid(values.len() as i64) as usize].into()
            }
            Self::Date(sep, mw, dw, a, d) => {
                let (y, m, day) = civil(a + d * i)?;
                format!("{y:04}{sep}{m:0mw$}{sep}{day:0dw$}")
            }
        })
    }
}

// Gregorian ordinals, with January and February at the end of the previous year.
fn date(s: &str, sep: char) -> Option<i64> {
    let mut parts = s.split(sep);
    let mut part = |min, max| {
        let p = parts.next()?;
        if !(min..=max).contains(&p.len()) || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        p.parse::<i64>().ok()
    };
    let (y, m, d) = (part(4, 4)?, part(1, 2)?, part(1, 2)?);
    if parts.next().is_some() || !(1..=12).contains(&m) || y < 1 {
        return None;
    }
    let yr = y - i64::from(m <= 2);
    let n = 365 * yr + yr / 4 - yr / 100 + yr / 400 + (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    (civil(n)? == (y, m, d)).then_some(n)
}
fn civil(n: i64) -> Option<(i64, i64, i64)> {
    let era = n.div_euclid(146097);
    let day = n.rem_euclid(146097);
    let yr = (day - day / 1460 + day / 36524 - day / 146096) / 365;
    let doy = day - (365 * yr + yr / 4 - yr / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = (mp + 2) % 12 + 1;
    let y = era * 400 + yr + i64::from(m <= 2);
    (1..=9999).contains(&y).then_some((y, m, d))
}

#[test]
fn smart_fill_patterns() {
    for (samples, i, expected) in [
        (vec!["GD008", "GD009"], 2, "GD010"),
        (vec!["第3组", "第5组"], -1, "第1组"),
        (vec!["2024-02-28"], 1, "2024-02-29"),
        (vec!["2026/12/31"], 1, "2027/01/01"),
        (vec!["2026/1/1", "2026/1/3"], -1, "2025/12/30"),
        (vec!["星期日"], 1, "星期一"),
        (vec!["12月"], 1, "1月"),
        (vec!["第四季度"], 1, "第一季度"),
    ] {
        assert_eq!(Series::text(&samples).unwrap().value(i).unwrap(), expected);
    }
    for samples in [
        vec!["2025-02-29"],
        vec!["13812345678", "13812345679"],
        vec!["A1", "A3", "A4"],
        vec!["12345678901234567X", "12345678901234568X"],
    ] {
        assert!(Series::text(&samples).is_none());
    }
}
