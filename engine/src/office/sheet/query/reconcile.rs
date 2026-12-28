//! Compare two immutable worksheet snapshots by exact identifiers. Row and
//! column selections are zero based. Rows reported to people are one based.
use super::*;
use money::Money;

mod money;
mod output;
#[cfg(test)]
mod tests;

const MAX_TEXT: usize = 128 * 1024 * 1024;
const NONE: u32 = u32::MAX;
const PREVIEW: usize = 50;
pub const MAX_KEYS: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Side {
    pub sheet: usize,
    pub header: usize,
    pub key: usize,
    pub value: Option<usize>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Key,
    Amount,
    Text,
}

#[derive(Clone, Default, Debug)]
pub struct Options {
    pub mode: Mode,
    /// Additional pairs of zero-based columns in (left, right) order.
    pub extra_keys: Vec<(usize, usize)>,
    /// A non-negative absolute amount. Empty or zero means exact comparison.
    pub tolerance: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Matched,
    Within,
    Changed,
    LeftOnly,
    RightOnly,
    Duplicate,
    Blank,
    Invalid,
}

impl Status {
    pub const ALL: [Self; 8] = [
        Self::Matched,
        Self::Within,
        Self::Changed,
        Self::LeftOnly,
        Self::RightOnly,
        Self::Duplicate,
        Self::Blank,
        Self::Invalid,
    ];

    pub fn caption(self) -> &'static str {
        match self {
            Self::Matched => "一致",
            Self::Within => "容差内",
            Self::Changed => "不一致",
            Self::LeftOnly => "仅左表",
            Self::RightOnly => "仅右表",
            Self::Duplicate => "重复键",
            Self::Blank => "空键",
            Self::Invalid => "异常值",
        }
    }

    pub fn difference(self) -> bool {
        !matches!(self, Self::Matched | Self::Within)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    All,
    Differences,
    Only(Status),
}

impl Selection {
    fn includes(self, status: Status) -> bool {
        match self {
            Self::All => true,
            Self::Differences => status.difference(),
            Self::Only(wanted) => wanted == status,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Row {
    pub status: Status,
    pub key: String,
    pub left_row: Option<usize>,
    pub right_row: Option<usize>,
    pub left: String,
    pub right: String,
    pub diff: String,
}

#[derive(Default)]
pub struct Report {
    pub left_rows: usize,
    pub right_rows: usize,
    pub matched: usize,
    pub within: usize,
    pub changed: usize,
    pub left_only: usize,
    pub right_only: usize,
    pub duplicate: usize,
    pub blank: usize,
    pub invalid: usize,
    pub skipped: usize,
    /// Exact left minus right total over valid pairs in amount mode only.
    /// Absent if no pairs qualify or the checked sum exceeds precision.
    pub net: Option<String>,
    pub preview: Vec<Row>,
    pub formulas: FormulaReport,
    key_labels: Vec<String>,
    samples: [Vec<Row>; Status::ALL.len()],
    mode: Mode,
    tolerance: Money,
    text: String,
    // Relative UTF-8 offsets preserve component boundaries without delimiter
    // collisions, per-row allocations, or overhead for single-column keys.
    boundaries: Vec<u32>,
    entries: Vec<Entry>,
}

// Compact spans into a single UTF-8 arena rather than one allocation per
// cell. At most 2 * ROWS entries (48 MiB) and 8 MiB of temporary indices.
#[derive(Clone, Copy)]
struct Entry {
    begin: u32,
    middle: u32,
    end: u32,
    row: u32,
    partner: u32,
    status: Status,
    key_trusted: bool,
    value_trusted: bool,
}

impl Entry {
    fn key(self, text: &str) -> &str {
        &text[self.begin as usize..self.middle as usize]
    }
    fn value(self, text: &str) -> &str {
        &text[self.middle as usize..self.end as usize]
    }
    fn eligible(self) -> bool {
        self.key_trusted && self.status != Status::Blank
    }
}

impl Book {
    pub fn reconcile(
        &self,
        other: &Book,
        left: Side,
        right: Side,
        mode: Mode,
        progress: &Progress,
    ) -> Result<Report> {
        self.reconcile_with(
            other,
            left,
            right,
            &Options {
                mode,
                ..Options::default()
            },
            progress,
        )
    }

    pub fn reconcile_with(
        &self,
        other: &Book,
        left: Side,
        right: Side,
        options: &Options,
        progress: &Progress,
    ) -> Result<Report> {
        progress.check()?;
        progress.rows.store(0, Relaxed);
        let mode = options.mode;
        ensure!(
            options.extra_keys.len() < MAX_KEYS,
            "最多使用 {MAX_KEYS} 列共同匹配"
        );
        let tolerance = if mode == Mode::Amount {
            Money::tolerance(&options.tolerance).context("金额容差必须是非负数，例如 0.01")?
        } else {
            Money::default()
        };
        let mut report = Report {
            mode,
            tolerance,
            ..Report::default()
        };
        let mut a = vec![left.key];
        let mut b = vec![right.key];
        for &(l, r) in &options.extra_keys {
            a.push(l);
            b.push(r);
        }
        report.scan(self, left, a, Status::LeftOnly, progress)?;
        report.left_rows = report.entries.len();
        report.scan(other, right, b, Status::RightOnly, progress)?;
        report.right_rows = report.entries.len() - report.left_rows;
        ensure!(
            !report.entries.is_empty(),
            "所选列没有可对账的记录，请检查表头和列"
        );
        let net = report.pair(progress)?;
        report.summarize(progress)?;
        if mode == Mode::Amount && report.matched + report.within + report.changed > 0 {
            report.net = net.map(|sum| sum.to_string());
        }
        Ok(report)
    }
}

impl Report {
    pub fn key_count(&self) -> usize {
        self.key_labels.len()
    }

    pub fn count(&self, selection: Selection) -> usize {
        let total = self.matched
            + self.within
            + self.changed
            + self.left_only
            + self.right_only
            + self.duplicate
            + self.blank
            + self.invalid;
        match selection {
            Selection::All => total,
            Selection::Differences => total - self.matched - self.within,
            Selection::Only(status) => match status {
                Status::Matched => self.matched,
                Status::Within => self.within,
                Status::Changed => self.changed,
                Status::LeftOnly => self.left_only,
                Status::RightOnly => self.right_only,
                Status::Duplicate => self.duplicate,
                Status::Blank => self.blank,
                Status::Invalid => self.invalid,
            },
        }
    }

    pub fn samples(&self, filter: Option<Status>) -> &[Row] {
        filter.map_or(&self.preview, |status| &self.samples[status as usize])
    }

    fn scan(
        &mut self,
        book: &Book,
        side: Side,
        mut cols: Vec<usize>,
        only: Status,
        progress: &Progress,
    ) -> Result<()> {
        let sh = book.sheets.get(side.sheet).context("找不到对账来源表")?;
        ensure!(!sh.hidden, "请先确认对账来源工作表可见");
        sh.finish_index(&progress.stop)?;
        progress.check()?;
        let (last, right) = sh.view_extent();
        ensure!(
            side.header <= last && last < ROWS,
            "对账表头行超出工作表范围"
        );
        let n = cols.len();
        for (i, &c) in cols.iter().enumerate() {
            ensure!(c <= right && c < COLS, "匹配列超出工作表范围");
            ensure!(!cols[..i].contains(&c), "同一张表的匹配列不能重复");
        }
        if self.mode != Mode::Key {
            let value = side.value.context("请选择需要核对的列")?;
            ensure!(
                value <= right && value < COLS && !cols.contains(&value),
                "请选择匹配列以外的有效核对列"
            );
            cols.push(value);
        }
        if only == Status::LeftOnly {
            if n == 1 {
                self.key_labels.push("主键".into());
            } else {
                sh.prepare(side.header..side.header + 1, &progress.stop)?;
                for (i, &c) in cols[..n].iter().enumerate() {
                    let at = (side.header, c);
                    let label = if sh.is_formula(at) {
                        String::new()
                    } else {
                        sh.literal_text(at).trim().chars().take(48).collect()
                    };
                    self.key_labels
                        .push(if label.is_empty() || self.key_labels.contains(&label) {
                            format!("匹配列 {}（{}）", i + 1, column(c))
                        } else {
                            label
                        });
                }
            }
        }
        self.boundaries
            .try_reserve_exact((last - side.header) * (n - 1))
            .context("组合匹配列过多，内存不足")?;
        self.entries
            .try_reserve_exact(last - side.header)
            .context("对账行数过多，内存不足")?;
        let mut calc = Calc::workbook(book, side.sheet).cancellable(&progress.stop);
        sh.stream_fields::<true, false>(
            &cols,
            progress,
            &mut calc,
            side.header + 1..last + 1,
            &|_| true,
            |r, fields| {
                let keys = &fields[..n];
                let value = fields.get(n).map_or("", |f| f.value.as_str());
                let trusted = |f: &Field| !f.cached && !f.unavailable;
                let key_trusted = keys.iter().all(trusted);
                let value_trusted = fields.get(n).is_none_or(trusted);
                let empty = |f: &Field| f.value.trim().is_empty();
                if key_trusted && value_trusted && keys.iter().all(empty) && value.trim().is_empty()
                {
                    self.skipped += 1;
                    return Ok(());
                }
                for (&c, field) in cols.iter().zip(fields) {
                    self.formulas
                        .record(sh, (r, c), field.cached, field.unavailable);
                }
                let begin = self.text.len();
                let middle = begin + keys.iter().map(|f| f.value.len()).sum::<usize>();
                let end = middle + value.len();
                ensure!(
                    end <= MAX_TEXT,
                    "两表对账字段合计超过 128 MiB，请缩小数据范围"
                );
                if end > self.text.capacity() {
                    let next = end
                        .max(self.text.capacity().saturating_mul(2))
                        .clamp(4096, MAX_TEXT);
                    self.text
                        .try_reserve_exact(next - begin)
                        .context("对账字段过多，内存不足")?;
                }
                for (i, field) in keys.iter().enumerate() {
                    if i != 0 {
                        self.boundaries.push((self.text.len() - begin) as u32);
                    }
                    self.text.push_str(&field.value);
                }
                self.text.push_str(value);
                let status = if !key_trusted {
                    Status::Invalid
                } else if keys.iter().any(empty) {
                    Status::Blank
                } else if !value_trusted
                    || (self.mode == Mode::Amount && Money::parse(value).is_none())
                {
                    Status::Invalid
                } else {
                    only
                };
                self.entries.push(Entry {
                    begin: begin as u32,
                    middle: middle as u32,
                    end: end as u32,
                    row: (r + 1) as u32,
                    partner: NONE,
                    status,
                    key_trusted,
                    value_trusted,
                });
                Ok(())
            },
        )
    }

    fn classify(&self, a: Entry, b: Entry, net: &mut Option<Money>) -> Status {
        if a.status == Status::Invalid || b.status == Status::Invalid {
            return Status::Invalid;
        }
        let left = a.value(&self.text);
        let right = b.value(&self.text);
        let same = match self.mode {
            Mode::Key => true,
            Mode::Text => left == right,
            Mode::Amount => {
                let Some(d) = difference(left, right) else {
                    return Status::Invalid;
                };
                *net = net.and_then(|sum| sum.plus(d));
                if !d.zero() && d.within(self.tolerance) {
                    return Status::Within;
                }
                d.zero()
            }
        };
        if same {
            Status::Matched
        } else {
            Status::Changed
        }
    }

    fn key_at(&self, i: usize) -> (&str, &[u32]) {
        let n = self.key_labels.len() - 1;
        (
            self.entries[i].key(&self.text),
            &self.boundaries[i * n..(i + 1) * n],
        )
    }

    fn key_parts(&self, i: usize) -> impl Iterator<Item = &str> {
        let (text, splits) = self.key_at(i);
        let mut start = 0;
        splits
            .iter()
            .copied()
            .chain(std::iter::once(text.len() as u32))
            .map(move |end| {
                let part = &text[start..end as usize];
                start = end as usize;
                part
            })
    }

    fn pair(&mut self, progress: &Progress) -> Result<Option<Money>> {
        progress.check()?;
        let mut order = Vec::new();
        order
            .try_reserve_exact(self.entries.len())
            .context("对账索引过大，内存不足")?;
        for (i, entry) in self.entries.iter().enumerate() {
            if entry.eligible() {
                order.push(i as u32);
            }
        }
        let key = |i: u32| self.key_at(i as usize);
        let compare = |&a: &u32, &b: &u32| key(a).cmp(&key(b)).then(a.cmp(&b));
        #[cfg(feature = "engine")]
        {
            use rayon::slice::ParallelSliceMut;
            order.par_sort_unstable_by(compare);
        }
        #[cfg(not(feature = "engine"))]
        order.sort_unstable_by(compare);
        progress.check()?;
        let mut net = Some(Money::default());
        let mut next = 0;
        while next < order.len() {
            let first = order[next] as usize;
            let key = self.key_at(first);
            let from = next;
            next += 1;
            while next < order.len() && self.key_at(order[next] as usize) == key {
                next += 1;
            }
            if from / 1024 != next / 1024 {
                progress.check()?;
            }
            if next - from == 1 {
                continue;
            }
            let second = order[from + 1] as usize;
            if next - from == 2 && first < self.left_rows && second >= self.left_rows {
                let status = self.classify(self.entries[first], self.entries[second], &mut net);
                self.entries[first].status = status;
                self.entries[first].partner = second as u32;
                self.entries[second].partner = first as u32;
            } else {
                for &pos in &order[from..next] {
                    self.entries[pos as usize].status = Status::Duplicate;
                }
            }
        }
        Ok(net)
    }

    fn pair_at(&self, i: usize) -> (Option<Entry>, Option<Entry>) {
        let e = self.entries[i];
        if i < self.left_rows {
            (Some(e), self.entries.get(e.partner as usize).copied())
        } else {
            (None, Some(e))
        }
    }

    fn preview_row(&self, i: usize) -> Row {
        fn preview(text: &str) -> String {
            let mut chars = text.char_indices().skip(129);
            if let Some((end, _)) = chars.next()
                && chars.next().is_some()
            {
                return format!("{}…", &text[..end]);
            }
            text.to_owned()
        }
        let (a, b) = self.pair_at(i);
        let e = self.entries[i];
        let left = a.map_or("", |x| x.value(&self.text));
        let right = b.map_or("", |x| x.value(&self.text));
        let diff = if self.mode == Mode::Amount
            && matches!(e.status, Status::Matched | Status::Within | Status::Changed)
        {
            difference(left, right).map_or_else(String::new, |v| v.to_string())
        } else {
            String::new()
        };
        Row {
            status: e.status,
            key: self
                .key_parts(i)
                .map(preview)
                .collect::<Vec<_>>()
                .join("  ·  "),
            left_row: a.map(|x| x.row as usize),
            right_row: b.map(|x| x.row as usize),
            left: preview(left),
            right: preview(right),
            diff,
        }
    }

    fn summarize(&mut self, progress: &Progress) -> Result<()> {
        let mut matches = vec![];
        for (i, e) in self.entries.iter().enumerate() {
            if i.is_multiple_of(1024) {
                progress.check()?;
            }
            if i >= self.left_rows && e.partner != NONE {
                continue;
            }
            if self.samples[e.status as usize].len() < PREVIEW {
                let row = self.preview_row(i);
                self.samples[e.status as usize].push(row);
            }
            match e.status {
                Status::Matched | Status::Within => {
                    if e.status == Status::Within {
                        self.within += 1;
                    } else {
                        self.matched += 1;
                    }
                    if matches.len() < PREVIEW {
                        matches.push(i);
                    }
                    continue;
                }
                Status::Changed => self.changed += 1,
                Status::LeftOnly => self.left_only += 1,
                Status::RightOnly => self.right_only += 1,
                Status::Duplicate => self.duplicate += 1,
                Status::Blank => self.blank += 1,
                Status::Invalid => self.invalid += 1,
            }
            if self.preview.len() < PREVIEW {
                self.preview.push(self.preview_row(i));
            }
        }
        for i in matches.into_iter().take(PREVIEW - self.preview.len()) {
            self.preview.push(self.preview_row(i));
        }
        progress.check()
    }
}

fn difference(left: &str, right: &str) -> Option<Money> {
    Money::parse(left)?.minus(Money::parse(right)?)
}
