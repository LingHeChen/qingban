//! Cell comparisons need just the current value. Range-wide rules use a
//! bounded, cancellable snapshot prepared once per worksheet revision.
use super::*;
use std::sync::atomic::Ordering::Relaxed;

#[derive(PartialEq, Eq, Hash)]
enum Key {
    Number(u64),
    Text(Box<str>),
    Bool(bool),
}
fn key(value: &Scalar) -> Option<Key> {
    Some(match value {
        Scalar::Text(s) if !s.is_empty() => Key::Text(s.to_lowercase().into_boxed_str()),
        Scalar::Number(n) => Key::Number(if *n == 0. { 0 } else { n.to_bits() }),
        Scalar::Bool(v) => Key::Bool(*v),
        _ => return None,
    })
}
struct Summary {
    bounds: Option<(f64, f64)>,
    repeated: HashMap<Key, bool>,
}
#[derive(Default)]
pub struct ConditionalStats {
    groups: HashMap<usize, Summary>,
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct ConditionalOutput {
    pub fill: Option<u32>,
    pub color: Option<u32>,
    pub bold: bool,
    /// ARGB-free RGB color, start and end fractions relative to the cell.
    pub bar: Option<(u32, f32, f32)>,
}

impl ConditionalOutput {
    /// Use the same effective cell style for on-screen layout and print.
    pub fn apply(self, format: &mut Format) -> Option<(u32, f32, f32)> {
        format.fill = self.fill.or(format.fill);
        format.color = self.color.unwrap_or(format.color);
        format.bold |= self.bold;
        self.bar
    }
    pub(crate) fn print_bar(self, fill: Option<u32>) -> Option<(u32, f32, f32)> {
        let (color, start, end) = self.bar?;
        Some((blend(fill.unwrap_or(0xffffff), color, 0.44), start, end))
    }
}

impl Summary {
    fn add(&mut self, value: &Scalar, duplicates: bool, bytes: &mut usize) -> Result<()> {
        if let Scalar::Number(n) = value {
            let range = self.bounds.get_or_insert((*n, *n));
            range.0 = range.0.min(*n);
            range.1 = range.1.max(*n);
        }
        if duplicates && let Some(k) = key(value) {
            if let Some(v) = self.repeated.get_mut(&k) {
                *v = true;
            } else {
                let cost = 48 + if let Key::Text(s) = &k { s.len() } else { 0 };
                *bytes = bytes
                    .checked_sub(cost)
                    .context("重复值统计超过内存限制，已保留原生规则")?;
                self.repeated.insert(k, false);
            }
        }
        Ok(())
    }
}

// Reuse the sequential reader for wide or deep paged selections. A scan must
// not replace the user's warm viewport with every row on its way to the end.
fn scan_paged(
    sheet: &Sheet,
    table: &Paged,
    group: &Group,
    calc: &mut Calc<'_>,
    stop: &AtomicBool,
    mut add: impl FnMut(&Scalar) -> Result<()>,
) -> Result<()> {
    let mut columns = vec![false; COLS];
    let mut last = 0;
    for &(a, b) in &group.areas {
        columns[a.1..=b.1].fill(true);
        last = last.max(b.0);
    }
    let mut result = Ok(());
    table.visit_columns(
        stop,
        |c| columns[c],
        |at, c| {
            if at.0 > last || stop.load(Relaxed) {
                return false;
            }
            if c.input.is_empty() || !group.contains(at) || sheet.edits.contains_key(&at) {
                return true;
            }
            let value = if c.literal {
                Scalar::Text(c.input.clone())
            } else if let Ok(n) = c.input.parse::<f64>()
                && n.is_finite()
            {
                Scalar::Number(n)
            } else if let Ok(value) = calc.value(at) {
                value
            } else {
                return true;
            };
            result = add(&value);
            result.is_ok()
        },
    )?;
    result?;
    for &at in sheet.edits.keys() {
        ensure!(!stop.load(Relaxed), "已取消");
        if group.contains(at)
            && let Ok(value) = calc.value(at)
        {
            add(&value)?;
        }
    }
    ensure!(!stop.load(Relaxed), "已取消");
    Ok(())
}

impl Book {
    pub fn conditional_statistics(
        &self,
        index: usize,
        stop: &AtomicBool,
    ) -> Result<ConditionalStats> {
        self.conditional_stats_limited(index, stop, &mut (64usize << 20))
    }
    pub(crate) fn conditional_stats_limited(
        &self,
        index: usize,
        stop: &AtomicBool,
        bytes: &mut usize,
    ) -> Result<ConditionalStats> {
        let sheet = self.sheets.get(index).context("工作表已切换")?;
        let mut calc = Calc::workbook(self, index).cancellable(stop);
        let mut result = ConditionalStats::default();
        sheet.finish_index(stop)?;
        let extent = sheet.view_extent();
        let mut remaining = 4 * ROWS;
        for (i, group) in sheet.conditions().groups.iter().enumerate() {
            if !group.aggregate() || group.unsupported {
                continue;
            }
            let duplicates = group
                .rules
                .iter()
                .any(|r| matches!(r.condition, Condition::Duplicate | Condition::Unique));
            let mut summary = Summary {
                bounds: None,
                repeated: HashMap::new(),
            };
            let mut size = 0usize;
            for &(a, b) in &group.areas {
                let count = (b.0.min(extent.0) + 1)
                    .saturating_sub(a.0)
                    .saturating_mul((b.1.min(extent.1) + 1).saturating_sub(a.1));
                size = size.saturating_add(count);
            }
            remaining = remaining
                .checked_sub(size)
                .context("条件格式统计区域较大，已保留原生规则")?;
            if size > 4096
                && let Some(table) = &sheet.data().paged
            {
                scan_paged(sheet, table, group, &mut calc, stop, |value| {
                    summary.add(value, duplicates, bytes)
                })?;
            } else {
                for (j, &(a, b)) in group.areas.iter().enumerate() {
                    let last = b.0.min(extent.0);
                    let right = b.1.min(extent.1);
                    if a.0 > last || a.1 > right {
                        continue;
                    }
                    for row in a.0..=last {
                        ensure!(!stop.load(Relaxed), "已取消");
                        for col in a.1..=right {
                            let at = (row, col);
                            if group.areas[..j].iter().any(|&a| overlaps(a, (at, at))) {
                                continue;
                            }
                            if let Ok(value) = calc.value(at) {
                                summary.add(&value, duplicates, bytes)?;
                            }
                        }
                    }
                }
            }
            summary.repeated.retain(|_, v| *v);
            summary.repeated.shrink_to_fit();
            result.groups.insert(i, summary);
        }
        Ok(result)
    }
}

fn ratio(n: f64, lo: f64, hi: f64) -> f32 {
    if lo == hi {
        return 0.5;
    }
    // Normalise first to avoid overflow with very large mixed-sign numbers.
    let s = lo.abs().max(hi.abs());
    (((n / s) - (lo / s)) / ((hi / s) - (lo / s))).clamp(0., 1.) as f32
}
fn blend(a: u32, b: u32, t: f32) -> u32 {
    let channel = |shift: u32| {
        let left = ((a >> shift) & 255) as f32;
        let right = ((b >> shift) & 255) as f32;
        ((left + (right - left) * t).round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

impl Sheet {
    pub fn conditional_output(
        &self,
        at: Coord,
        calc: &mut Calc<'_>,
        stats: &ConditionalStats,
    ) -> ConditionalOutput {
        let mut output = ConditionalOutput::default();
        let mut priority = u32::MAX;
        let mut current = None;
        for (i, g) in self.conditions().groups.iter().enumerate() {
            if g.unsupported || !g.contains(at) {
                continue;
            }
            let Ok(value) = current.get_or_insert_with(|| calc.value(at)) else {
                break;
            };
            let summary = stats.groups.get(&i);
            for rule in &g.rules {
                if rule.priority >= priority {
                    continue;
                }
                let matches = match rule.condition {
                    Condition::Value(op, a, b) => {
                        matches!(value,Scalar::Number(n) if op.matches(*n,a,b))
                    }
                    Condition::Duplicate | Condition::Unique => summary.is_some_and(|s| {
                        key(value).is_some_and(|k| {
                            s.repeated.contains_key(&k) == (rule.condition == Condition::Duplicate)
                        })
                    }),
                    _ => {
                        matches!(value, Scalar::Number(_))
                            && summary.is_some_and(|s| s.bounds.is_some())
                    }
                };
                if !matches {
                    continue;
                }
                let mut mark = ConditionalOutput::default();
                match rule.paint {
                    Paint::Existing(id) => {
                        let Some(style) = self.base.differentials.get(id) else {
                            continue;
                        };
                        mark.color = style.color;
                        mark.fill = style.fill;
                        mark.bold = style.bold;
                    }
                    Paint::New(a) => {
                        let (fill, color, _) = a.colors();
                        mark.color = Some(color);
                        mark.fill = Some(fill);
                    }
                    Paint::Scale(a, b) => {
                        if let (Scalar::Number(n), Some((lo, hi))) =
                            (&*value, summary.and_then(|s| s.bounds))
                        {
                            mark.fill = Some(blend(a, b, ratio(*n, lo, hi)));
                        }
                    }
                    Paint::Bar { color, low, high } => {
                        if let (Scalar::Number(n), Some((lo, hi))) =
                            (&*value, summary.and_then(|s| s.bounds))
                        {
                            let (lo, hi) = (lo.min(0.), hi.max(0.));
                            let start = ratio(0., lo, hi);
                            let end = ratio(*n, lo, hi);
                            let length = (end - start).abs();
                            if length > 0. {
                                let extent = (end - start).signum() * (low + (high - low) * length);
                                let edge = (start + extent).clamp(0., 1.);
                                mark.bar = Some((color, start.min(edge), start.max(edge)));
                            }
                        }
                    }
                }
                output = mark;
                priority = rule.priority;
            }
        }
        output
    }
}
