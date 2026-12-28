//! Value filters compare the exact text painted in the sheet. In particular
//! "00042" is distinct from "42" and selecting a formatted percent also
//! matches formulas with the same displayed result.
use super::*;

#[cfg(test)]
mod tests;

const CHOICES: usize = 2_000;
const CHOICE_BYTES: usize = 4 * 1024 * 1024;
const PICKS: usize = 10_000;
const PICK_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Default)]
pub struct ValueList {
    pub items: Vec<(String, usize)>,
    pub truncated: bool,
    /// Visible data rows inspected, before applying the other conditions.
    pub scanned: usize,
    pub cached: bool,
    pub unavailable: usize,
}

fn check_size(count: usize, bytes: usize) -> Result<()> {
    ensure!(
        count <= PICKS,
        "最多勾选 10000 个不同的值，请改用排除或其他条件"
    );
    ensure!(bytes <= PICK_BYTES, "所选文字超过 8 MiB，请减少勾选项");
    Ok(())
}

impl Rule {
    /// Opaque length-prefixed UTF-8 permits blanks, newlines, quotes and
    /// delimiters without escaping or expanding the payload. Keep input order.
    pub fn picked(col: usize, values: Vec<String>, exclude: bool) -> Result<Self> {
        use std::fmt::Write;
        ensure!(col < COLS, "列超出范围");
        let mut seen = HashSet::new();
        let mut value = String::new();
        let mut bytes = 0;
        for s in &values {
            if seen.insert(s.as_str()) {
                bytes += s.len();
                check_size(seen.len(), bytes)?;
                write!(value, "{}:{s}", s.len())?;
            }
        }
        Ok(Self {
            col,
            op: if exclude { Op::Except } else { Op::OneOf },
            value,
        })
    }

    /// Borrow just the first few labels for an inspector without unpacking
    /// thousands of entries. Projection always validates the full list.
    pub fn preview_picks(&self, limit: usize) -> Result<Vec<&str>> {
        ensure!(
            matches!(self.op, Op::OneOf | Op::Except),
            "该条件没有勾选项"
        );
        let mut rest = self.value.as_str();
        let mut values = Vec::new();
        let mut bytes = 0;
        const INVALID: &str = "勾选条件无效，请重新选择";
        while !rest.is_empty() && values.len() < limit {
            let (prefix, data) = rest.split_once(':').context(INVALID)?;
            ensure!(
                prefix.len() <= 7 && prefix.bytes().all(|b| b.is_ascii_digit()),
                INVALID
            );
            let len = prefix.parse::<usize>().context(INVALID)?;
            bytes += len;
            check_size(values.len() + 1, bytes)?;
            let (s, tail) = data.split_at_checked(len).context(INVALID)?;
            values.push(s);
            rest = tail;
        }
        Ok(values)
    }

    fn picked_texts(&self) -> Result<Vec<&str>> {
        self.preview_picks(usize::MAX)
    }

    pub fn picks(&self) -> Result<Vec<String>> {
        Ok(self
            .picked_texts()?
            .into_iter()
            .map(str::to_owned)
            .collect())
    }
}

/// Compile once per scan. Picked strings borrow the rule itself, avoiding
/// both a second copy of a large checklist and any hashing setup per row.
pub(super) enum Target<'a> {
    Text(String),
    Picks(HashSet<&'a str>),
}
impl<'a> Target<'a> {
    pub(super) fn new(rule: &'a Rule) -> Result<Self> {
        Ok(match rule.op {
            Op::OneOf | Op::Except => Self::Picks(rule.picked_texts()?.into_iter().collect()),
            _ => Self::Text(rule.value.to_lowercase()),
        })
    }
    pub(super) fn matches(&self, op: Op, field: &Field) -> bool {
        match self {
            Self::Picks(set) => set.contains(field.value.as_str()) == (op == Op::OneOf),
            Self::Text(text) => field.test(op, text),
        }
    }
}

#[derive(Default)]
pub(super) struct Choices {
    pub(super) col: usize,
    counts: HashMap<String, usize>,
    needle: String,
    bytes: usize,
    truncated: bool,
}
impl Choices {
    pub(super) fn record(&mut self, value: &str) {
        // Count retained entries even after hitting a limit. High-cardinality
        // columns never need a set of all rejected keys or a row projection.
        if let Some(n) = self.counts.get_mut(value) {
            *n += 1;
            return;
        }
        if self.truncated && self.counts.len() == CHOICES {
            return;
        }
        if !self.needle.is_empty()
            && !value.contains(&self.needle)
            && !value.to_lowercase().contains(&self.needle)
        {
            return;
        }
        if self.counts.len() == CHOICES || self.bytes + value.len() > CHOICE_BYTES {
            self.truncated = true;
            return;
        }
        self.bytes += value.len();
        self.counts.insert(value.to_owned(), 1);
    }
}

impl Book {
    pub fn filter_values(
        &self,
        index: usize,
        col: usize,
        base: &Query,
        needle: &str,
        progress: &Progress,
    ) -> Result<ValueList> {
        progress.check()?;
        let sheet = self.sheets.get(index).context("工作表已关闭")?;
        ensure!(col < COLS, "列超出范围");
        let mut choices = Choices {
            col,
            needle: needle.to_lowercase(),
            ..Default::default()
        };
        let stats = sheet.project_with(
            base,
            progress,
            Calc::workbook(self, index).cancellable(&progress.stop),
            Some(&mut choices),
        )?;
        let mut items: Vec<_> = choices.counts.into_iter().collect();
        items.sort_unstable_by(|(a, _), (b, _)| {
            a.is_empty().cmp(&b.is_empty()).then_with(|| a.cmp(b))
        });
        progress.check()?;
        Ok(ValueList {
            items,
            truncated: choices.truncated,
            scanned: stats.scanned,
            cached: stats.cached,
            unavailable: stats.unavailable,
        })
    }
}
