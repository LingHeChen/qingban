//! Common Excel display formats. Always retain the underlying numeric value
//! and the source style for calculations and round trips.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumberStyle {
    General,
    Number,
    Grouped,
    Currency,
    Percent,
    Date,
    DateTime,
    Text,
}

impl Format {
    pub fn number_style(&self) -> NumberStyle {
        match self.num {
            NumberFormat::General => NumberStyle::General,
            NumberFormat::Fixed { percent: true, .. } => NumberStyle::Percent,
            NumberFormat::Fixed { grouped: true, .. } => NumberStyle::Grouped,
            NumberFormat::Fixed { .. } => NumberStyle::Number,
            NumberFormat::Currency(_) => NumberStyle::Currency,
            NumberFormat::Date => NumberStyle::Date,
            NumberFormat::DateTime { .. } => NumberStyle::DateTime,
            NumberFormat::Text => NumberStyle::Text,
        }
    }
    pub fn set_number_style(&mut self, style: NumberStyle) {
        self.num = match style {
            NumberStyle::General => NumberFormat::General,
            NumberStyle::Number => NumberFormat::builtin(2),
            NumberStyle::Grouped => NumberFormat::builtin(4),
            NumberStyle::Currency => NumberFormat::Currency(2),
            NumberStyle::Percent => NumberFormat::builtin(10),
            NumberStyle::Date => NumberFormat::Date,
            NumberStyle::DateTime => NumberFormat::builtin(22),
            NumberStyle::Text => NumberFormat::Text,
        }
    }
    pub fn decimal_places(&self) -> Option<usize> {
        match self.num {
            NumberFormat::Currency(n) | NumberFormat::Fixed { places: n, .. } => Some(n),
            _ => None,
        }
    }
    pub fn set_decimal_places(&mut self, n: usize) {
        let n = n.min(15);
        match &mut self.num {
            NumberFormat::Currency(p) | NumberFormat::Fixed { places: p, .. } => *p = n,
            NumberFormat::General => {
                self.num = NumberFormat::Fixed {
                    places: n,
                    grouped: false,
                    percent: false,
                }
            }
            _ => (),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum NumberFormat {
    General,
    Text,
    Currency(usize),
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
            49 => Self::Text,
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
        if code == "@" {
            return Self::Text;
        }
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
        let currency = code
            .strip_prefix(r#""¥""#)
            .or_else(|| code.strip_prefix('¥'));
        let percent = code.ends_with('%');
        let number = currency.or_else(|| code.strip_suffix('%')).unwrap_or(&code);
        let (whole, decimals) = number.split_once('.').unwrap_or((number, ""));
        if matches!(whole, "0" | "#,##0")
            && decimals.len() <= 15
            && decimals.bytes().all(|x| x == b'0')
        {
            if currency.is_some() {
                return Self::Currency(decimals.len());
            }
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
            Self::Currency(places) => {
                let amount = Self::Fixed {
                    places,
                    grouped: true,
                    percent: false,
                }
                .render(n.abs(), date1904)?;
                Some(format!("{}¥{amount}", if n < 0. { "-" } else { "" }))
            }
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

/// Existing numFmt records may be shared by many sheets. Append only the
/// distinct custom codes required by edited cells, never rewrite the originals.
pub(super) struct Formats<'a> {
    root: Node<'a, 'a>,
    used: BTreeSet<usize>,
    ids: HashMap<NumberFormat, usize>,
    extra: String,
    count: usize,
    next: usize,
}
impl<'a> Formats<'a> {
    pub(super) fn new(root: Node<'a, 'a>) -> Self {
        let mut table = Self {
            root,
            used: BTreeSet::new(),
            ids: HashMap::new(),
            extra: String::new(),
            count: 0,
            next: 164,
        };
        for n in root.descendants().filter(Node::is_element) {
            if tag(n, "numFmt") && n.parent().is_some_and(|p| tag(p, "numFmts")) {
                table.count += 1;
            }
            if let Some(id) = attr(n, "numFmtId").and_then(|s| s.parse().ok()) {
                table.used.insert(id);
            }
        }
        table
    }
    pub(super) fn id(&mut self, format: NumberFormat) -> Result<usize> {
        use NumberFormat::*;
        if let Some(&id) = self.ids.get(&format) {
            return Ok(id);
        }
        let code = match format {
            General => return Ok(0),
            Text => return Ok(49),
            Fixed {
                places,
                grouped,
                percent,
            } => {
                if matches!(places, 0 | 2) && !(grouped && percent) {
                    let start = if percent {
                        9
                    } else if grouped {
                        3
                    } else {
                        1
                    };
                    return Ok(start + usize::from(places == 2));
                }
                format!(
                    "{}{}{}",
                    if grouped { "#,##0" } else { "0" },
                    fractional(places),
                    if percent { "%" } else { "" }
                )
            }
            Currency(n) => format!("\"¥\"#,##0{}", fractional(n)),
            Date => "yyyy-mm-dd".into(),
            DateTime {
                seconds,
                milliseconds,
            } => format!(
                "yyyy-mm-dd hh:mm{}{}",
                if seconds { ":ss" } else { "" },
                if milliseconds { ".000" } else { "" }
            ),
        };
        if let Some(existing) = child(self.root, "numFmts")
            .and_then(|list| {
                list.children()
                    .find(|&n| tag(n, "numFmt") && attr(n, "formatCode") == Some(code.as_str()))
            })
            .and_then(|n| attr(n, "numFmtId")?.parse().ok())
        {
            self.ids.insert(format, existing);
            return Ok(existing);
        }
        while self.used.contains(&self.next) {
            self.next += 1;
        }
        ensure!(self.next <= 65535, "自定义数字格式数量已达上限");
        let id = self.next;
        self.next += 1;
        self.ids.insert(format, id);
        self.count += 1;
        let p = self.prefix();
        let entry = format!(
            r#"<{p}numFmt numFmtId="{id}" formatCode="{}"/>"#,
            esc(&code)
        );
        self.extra.push_str(&entry);
        Ok(id)
    }
    fn prefix(&self) -> &str {
        qname(self.root)
            .split_once(':')
            .map_or("", |(p, _)| &qname(self.root)[..p.len() + 1])
    }
    pub(super) fn finish(self, edits: &mut Vec<(std::ops::Range<usize>, String)>) {
        if self.extra.is_empty() {
            return;
        }
        let count = self.count;
        if let Some(n) = child(self.root, "numFmts") {
            let open = replace_attrs(n, &[("count", count.to_string())]);
            edits.push((
                n.range(),
                format!("{open}>{}{}</{}>", contents(n), self.extra, qname(n)),
            ));
        } else if let Some(first) = self.root.children().find(Node::is_element) {
            let at = first.range().start;
            let p = self.prefix();
            edits.push((
                at..at,
                format!(r#"<{p}numFmts count="{count}">{}</{p}numFmts>"#, self.extra),
            ));
        }
    }
}
fn fractional(places: usize) -> String {
    if places == 0 {
        String::new()
    } else {
        format!(".{}", "0".repeat(places))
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
