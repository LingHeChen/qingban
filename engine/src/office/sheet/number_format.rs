//! Common Excel display formats. Always retain the underlying numeric value
//! and the source style for calculations and round trips.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum NumberFormat {
    General,
    Fixed {
        places: usize,
        grouped: bool,
        percent: bool,
    },
    Date,
    DateTime {
        seconds: bool,
        milliseconds: bool,
    },
}
impl NumberFormat {
    pub(super) fn builtin(id: usize) -> Self {
        match id {
            1..=4 | 9 | 10 => Self::Fixed {
                places: if matches!(id, 2 | 4 | 10) { 2 } else { 0 },
                grouped: matches!(id, 3 | 4),
                percent: matches!(id, 9 | 10),
            },
            14..=17 => Self::Date,
            22 => Self::DateTime {
                seconds: false,
                milliseconds: false,
            },
            _ => Self::General,
        }
    }
    pub(super) fn custom(code: &str) -> Self {
        let code = code.trim().to_ascii_lowercase();
        if code.contains('y') && code.contains('d') && code.contains('m') {
            return if code.contains('h') {
                Self::DateTime {
                    seconds: code.contains('s'),
                    milliseconds: code.contains("s.000"),
                }
            } else {
                Self::Date
            };
        }
        let percent = code.ends_with('%');
        let number = code.strip_suffix('%').unwrap_or(&code);
        let (whole, decimals) = number.split_once('.').unwrap_or((number, ""));
        if matches!(whole, "0" | "#,##0")
            && decimals.len() <= 15
            && decimals.bytes().all(|x| x == b'0')
        {
            return Self::Fixed {
                places: decimals.len(),
                grouped: whole.contains(','),
                percent,
            };
        }
        Self::General
    }
    pub(super) fn render(self, n: f64, date1904: bool) -> Option<String> {
        let offset = if date1904 { 1462 } else { 0 };
        match self {
            Self::Fixed {
                places,
                grouped,
                percent,
            } => {
                let value = if percent { n * 100. } else { n };
                let mut s = format!("{value:.places$}");
                if grouped {
                    let mut i = s.find('.').unwrap_or(s.len());
                    let sign = usize::from(s.starts_with('-'));
                    while i > sign + 3 {
                        i -= 3;
                        s.insert(i, ',');
                    }
                }
                if percent {
                    s.push('%');
                }
                Some(s)
            }
            Self::Date if (0.0..2958466.).contains(&n) => Some(excel_date(n as i64 + offset)),
            Self::DateTime {
                seconds,
                milliseconds,
            } if (0.0..2958466.).contains(&n) => {
                // Round to the displayed precision before splitting at midnight.
                let step = if milliseconds {
                    1
                } else if seconds {
                    1_000
                } else {
                    60_000
                };
                let ms = (n * (86_400_000 / step) as f64).round() as i64 * step;
                let date = excel_date(ms / 86_400_000 + offset);
                let mut s = format!("{date} {:02}:{:02}", ms / 3_600_000 % 24, ms / 60_000 % 60);
                if seconds {
                    s.push_str(&format!(":{:02}", ms / 1_000 % 60));
                }
                if milliseconds {
                    s.push_str(&format!(".{:03}", ms % 1_000));
                }
                Some(s)
            }
            _ => None,
        }
    }
}
fn excel_date(serial: i64) -> String {
    // Gregorian civil date from days, with Excel's fictitious 1900-02-29.
    if serial == 60 {
        return "1900-02-29".into();
    }
    let z = serial - 25569 + i64::from(serial < 60) + 719468;
    let era = z / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let day = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * day + 2) / 153;
    let d = day - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = era * 400 + yoe + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timestamps_round_and_roll_over_at_midnight() {
        let ms = NumberFormat::custom("yyyy-mm-dd hh:mm:ss.000");
        let day = 25569. + 45296123. / 86400000.;
        assert_eq!(
            ms.render(day, false).as_deref(),
            Some("1970-01-01 12:34:56.123")
        );
        assert_eq!(
            ms.render(0., true).as_deref(),
            Some("1904-01-01 00:00:00.000")
        );
        let sec = NumberFormat::custom("yyyy-mm-dd HH:MM:SS");
        assert_eq!(
            sec.render(25569.999999, false).as_deref(),
            Some("1970-01-02 00:00:00")
        );
        assert_eq!(
            NumberFormat::builtin(14).render(60., false).as_deref(),
            Some("1900-02-29")
        );
    }
    #[test]
    fn precision_and_thousands() {
        let show = |spec, value| NumberFormat::custom(spec).render(value, false).unwrap();
        assert_eq!(show("0.000000", 0.000017), "0.000017");
        assert_eq!(show("#,##0", -1234567.2), "-1,234,567");
        assert_eq!(show("#,##0.00", -123.4), "-123.40");
        assert_eq!(show("0.000", 1.), "1.000");
        assert_eq!(show("0.00%", 0.12345), "12.35%");
    }
}
