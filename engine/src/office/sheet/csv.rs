//! Compact CSV index. Keep the decoded source once and just four bytes per
//! field. Decode escaped quotes on demand, never construct an XLSX or inflate
//! the whole document into Cell/String objects.
#[path = "../../extension/csv_rows.rs"]
mod csv_rows;
use super::*;
use crate::text_file::{Encoding, newline};
use std::ops::Bound::Included;

#[derive(Default, Clone, Copy)]
struct Row {
    start: u32,
    first: u32,
}

pub(super) struct Csv {
    text: String,
    rows: Vec<Row>,
    ends: Vec<u32>,
    max_cols: usize,
    sep: u8,
    eol: &'static str,
}

// Count separators in complete records (not inside quoted data). Prefer a
// consistent multi-column layout, and comma in ambiguous cases.
fn delimiter(text: &str) -> u8 {
    let choices = *b",;\t";
    let mut records = Vec::new();
    let mut counts = [0usize; 3];
    let mut quoted = false;
    let mut start = true;
    for b in text.bytes().take(256 * 1024) {
        if b == b'"' && (quoted || start) {
            quoted = !quoted;
            start = !quoted;
            continue;
        }
        if quoted {
            continue;
        }
        if matches!(b, b'\n' | b'\r') {
            if counts != [0; 3] {
                records.push(counts);
            }
            counts = [0; 3];
            start = true;
            if records.len() >= 20 {
                break;
            }
        } else if let Some(i) = choices.iter().position(|&c| c == b) {
            counts[i] += 1;
            start = true;
        } else {
            start = false;
        }
    }
    if records.is_empty() {
        records.push(counts);
    }
    let score = |i: usize| {
        let first = records[0][i];
        (
            records.iter().filter(|r| r[i] > 0 && r[i] == first).count(),
            records.iter().filter(|r| r[i] > 0).count(),
            first,
        )
    };
    let mut best = 0;
    for i in 1..3 {
        if score(i) > score(best) {
            best = i;
        }
    }
    choices[best]
}
impl Csv {
    fn new(text: String, progress: &LoadProgress) -> Result<Self> {
        let sep = delimiter(&text);
        Self::index(text, sep, progress)
    }
    pub(super) fn index(text: String, sep: u8, progress: &LoadProgress) -> Result<Self> {
        ensure!(text.len() <= u32::MAX as usize, "CSV 数据过大");
        let bytes = text.as_bytes();
        let mut rows = Vec::new();
        let mut ends = Vec::new();
        let mut max_cols = 0;
        let mut pos = 0;
        let mut eol = newline(&text);
        while pos < bytes.len() {
            ensure!(rows.len() < ROWS, "CSV 超过 {ROWS} 行，无法完整载入");
            if rows.len() % 4096 == 0 {
                progress.report(10 + pos * 89 / bytes.len())?;
            }
            let first = ends.len();
            rows.push(Row {
                start: pos as u32,
                first: first as u32,
            });
            loop {
                ensure!(
                    ends.len() - first < COLS,
                    "CSV 第 {} 条记录超过 {COLS} 列",
                    rows.len()
                );
                if bytes.get(pos) == Some(&b'"') {
                    pos += 1;
                    loop {
                        let i = memchr::memchr(b'"', &bytes[pos..])
                            .with_context(|| format!("CSV 第 {} 条记录的引号未闭合", rows.len()))?;
                        pos += i + 1;
                        if bytes.get(pos) != Some(&b'"') {
                            break;
                        }
                        pos += 1;
                    }
                    ensure!(
                        pos == bytes.len()
                            || matches!(bytes[pos], b'\r' | b'\n')
                            || bytes[pos] == sep,
                        "CSV 第 {} 条记录的引号后缺少分隔符",
                        rows.len()
                    );
                } else {
                    pos += memchr::memchr3(sep, b'\n', b'\r', &bytes[pos..])
                        .unwrap_or(bytes.len() - pos);
                }
                ends.push(pos as u32);
                if bytes.get(pos) == Some(&sep) {
                    pos += 1;
                    continue;
                }
                if pos < bytes.len() {
                    if rows.len() == 1 {
                        eol = newline(&text[pos..]);
                    }
                    pos += if bytes[pos..].starts_with(b"\r\n") {
                        2
                    } else {
                        1
                    };
                }
                break;
            }
            max_cols = max_cols.max(ends.len() - first);
        }
        progress.report(100)?;
        Ok(Self {
            text,
            rows,
            ends,
            max_cols,
            sep,
            eol,
        })
    }
    pub(super) fn columns(&self, r: usize) -> usize {
        let Some(row) = self.rows.get(r) else {
            return 0;
        };
        self.rows
            .get(r + 1)
            .map_or(self.ends.len(), |x| x.first as usize)
            - row.first as usize
    }
    pub(super) fn extent(&self) -> Coord {
        (
            self.rows.len().saturating_sub(1),
            self.max_cols.saturating_sub(1),
        )
    }
    fn start(&self, r: usize, c: usize) -> usize {
        let row = self.rows[r];
        if c == 0 {
            row.start as usize
        } else {
            self.ends[row.first as usize + c - 1] as usize + 1
        }
    }
    fn raw(&self, (r, c): Coord) -> &str {
        if c >= self.columns(r) {
            return "";
        }
        &self.text[self.start(r, c)..self.ends[self.rows[r].first as usize + c] as usize]
    }
    pub(super) fn value(&self, at: Coord) -> Cow<'_, str> {
        let s = self.raw(at);
        if s.starts_with('"') {
            let unquoted = &s[1..s.len() - 1];
            if unquoted.contains('"') {
                unquoted.replace("\"\"", "\"").into()
            } else {
                unquoted.into()
            }
        } else {
            s.into()
        }
    }
    pub(super) fn coords(&self) -> impl Iterator<Item = Coord> + '_ {
        (0..self.rows.len()).flat_map(|r| (0..self.columns(r)).map(move |c| (r, c)))
    }
    pub(super) fn large(&self) -> bool {
        self.text.len() >= 2 * 1024 * 1024 || self.ends.len() > 100_000
    }

    fn write(&self, sheet: &Sheet, out: &mut (impl Write + ?Sized)) -> Result<()> {
        let enc = sheet.csv_encoding;
        out.write_all(enc.bom())?;
        if sheet.edits.is_empty() {
            return enc.write(out, &self.text);
        }
        let last = sheet
            .edits
            .last_key_value()
            .map(|(p, _)| p.0)
            .unwrap_or(0)
            .max(self.rows.len().saturating_sub(1));
        let mut line = String::new();
        for r in 0..=last {
            let orig_cols = self.columns(r);
            let changes = sheet
                .edits
                .range((Included((r, 0)), Included((r, COLS - 1))));
            let row_change = changes.last().map(|(p, _)| p.1 + 1);
            let end = self
                .rows
                .get(r + 1)
                .map_or(self.text.len(), |x| x.start as usize);
            let old_end = if orig_cols > 0 {
                self.ends[self.rows[r].first as usize + orig_cols - 1] as usize
            } else {
                end
            };
            if let Some(cols) = row_change {
                line.clear();
                for c in 0..cols.max(orig_cols) {
                    if c > 0 {
                        line.push(self.sep as char)
                    }
                    if let Some(val) = sheet.edits.get(&(r, c)) {
                        field(&mut line, val, self.sep);
                    } else {
                        line.push_str(self.raw((r, c)));
                    }
                }
                if r == last && line.is_empty() && old_end == end {
                    // An empty record at EOF has no terminator to distinguish
                    // it from a file that ended one record earlier.
                    line.push_str("\"\"");
                }
                enc.write(out, &line)?;
            } else if orig_cols > 0 {
                enc.write(out, &self.text[self.start(r, 0)..old_end])?;
            }
            if end > old_end {
                enc.write(out, &self.text[old_end..end])?;
            } else if r < last {
                enc.write(out, self.eol)?;
            }
        }
        Ok(())
    }
}
pub(super) fn field(line: &mut String, s: &str, sep: u8) {
    if s.contains([sep as char, '"', '\r', '\n']) || (sep != b'\t' && s.contains([',', ';', '\t']))
    {
        line.push('"');
        line.push_str(&s.replace('"', "\"\""));
        line.push('"');
    } else {
        line.push_str(s)
    }
}

impl Sheet {
    pub fn is_csv(&self) -> bool {
        self.csv.is_some()
    }
    pub fn encoding(&self) -> &'static str {
        self.csv_encoding.label()
    }
    pub fn set_utf8(&mut self) {
        self.csv_encoding = Encoding::Utf8Bom;
    }
}
impl Book {
    pub fn kind(&self) -> crate::Kind {
        if self.pkg.is_none() {
            crate::Kind::Csv
        } else {
            crate::Kind::Sheet
        }
    }
    pub fn csv(data: Vec<u8>, progress: &LoadProgress) -> Result<Self> {
        progress.check()?;
        let (encoding, text) = Encoding::read(data)?;
        let csv = Csv::new(text, progress)?;
        let sheet = Sheet {
            name: "CSV".into(),
            csv: Some(Arc::new(csv)),
            csv_encoding: encoding,
            ..Sheet::default()
        };
        Ok(Self {
            pkg: None,
            sheets: vec![sheet],
            active: 0,
        })
    }
    pub(super) fn write_csv(&self, out: &mut dyn Output) -> Result<()> {
        ensure!(self.sheets.len() == 1, "CSV 只能保存一个工作表");
        let sh = &self.sheets[0];
        sh.csv.as_ref().context("CSV 数据不可用")?.write(sh, out)
    }
}

impl Book {
    pub(super) fn shift_csv(&self, at: usize, action: Shift) -> Result<Self> {
        let sh = &self.sheets[0];
        let source = sh.csv.as_ref().context("CSV 数据不可用")?;
        // Retain the existing dialect even for ragged or single-column data.
        let progress = LoadProgress::default();
        let pending;
        let csv = if sh.edits.is_empty() {
            source.as_ref()
        } else {
            let (_, text) = Encoding::read(self.bytes()?)?;
            pending = Csv::index(text, source.sep, &progress)?;
            &pending
        };
        let mut text = String::with_capacity(csv.text.len());
        if action.row() {
            let start = csv.rows.get(at).context("请先添加数据")?.start as usize;
            let end = csv
                .rows
                .get(at + 1)
                .map_or(csv.text.len(), |r| r.start as usize);
            if action.delete() {
                let mut prev = &csv.text[..start];
                if at > 0 && at + 1 == csv.rows.len() && !csv.text.ends_with(['\r', '\n']) {
                    prev = prev
                        .strip_suffix("\r\n")
                        .or_else(|| prev.strip_suffix(['\r', '\n']))
                        .unwrap_or(prev);
                }
                text.push_str(prev);
                text.push_str(&csv.text[end..]);
            } else {
                ensure!(csv.rows.len() < ROWS, "插入后会超过工作表边界");
                text.push_str(&csv.text[..start]);
                text.extend(std::iter::repeat_n(
                    csv.sep as char,
                    csv.max_cols.saturating_sub(1),
                ));
                text.push_str(csv.eol);
                text.push_str(&csv.text[start..]);
            }
        } else {
            ensure!(csv.max_cols > 0, "请先添加数据");
            ensure!(
                action.delete() || csv.max_cols < COLS,
                "插入后会超过工作表边界"
            );
            for (r, row) in csv.rows.iter().enumerate() {
                let start = row.start as usize;
                let end = csv
                    .rows
                    .get(r + 1)
                    .map_or(csv.text.len(), |r| r.start as usize);
                let width = csv.columns(r);
                if at >= width {
                    text.push_str(&csv.text[start..end]);
                    continue;
                }
                let col = csv.start(r, at);
                if !action.delete() {
                    text.push_str(&csv.text[start..col]);
                    text.push(csv.sep as char);
                    text.push_str(&csv.text[col..end]);
                } else if at + 1 < width {
                    text.push_str(&csv.text[start..col]);
                    text.push_str(&csv.text[csv.start(r, at + 1)..end]);
                } else {
                    if at > 0 {
                        text.push_str(&csv.text[start..col - 1]);
                    }
                    let suffix = &csv.text[csv.ends[row.first as usize + at] as usize..end];
                    if suffix.is_empty() && (at == 0 || (at == 1 && csv.raw((r, 0)).is_empty())) {
                        text.push_str("\"\"");
                    }
                    text.push_str(suffix);
                }
            }
        }
        let mut next = sh.clone();
        next.csv = Some(Arc::new(Csv::index(text, csv.sep, &progress)?));
        next.edits.clear();
        next.resized.clear();
        Ok(Self {
            pkg: None,
            sheets: vec![next],
            active: 0,
        })
    }
}
