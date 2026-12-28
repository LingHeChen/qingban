//! Compact CSV index. Keep the decoded source once and just four bytes per
//! field. Decode escaped quotes on demand, never construct an XLSX or inflate
//! the whole document into Cell/String objects.
#[path = "../../extension/csv_rows.rs"]
mod csv_rows;
#[cfg(test)]
mod tests;
use super::*;
use crate::text_file::{Encoding, GbkStream, newline};
use std::ops::Bound::Included;
use std::sync::atomic::Ordering::Relaxed;

// Keep the field index within the same budget as the file. A file made of
// separators alone can otherwise require more than a GiB for field offsets.
const MAX_BYTES: usize = 256 * 1024 * 1024;
const MAX_FIELDS: usize = MAX_BYTES / size_of::<u32>();

fn check_fields(n: usize) -> Result<()> {
    ensure!(
        n <= MAX_FIELDS,
        "CSV 字段索引超过 256 MiB，请减少行列数量或拆分文件"
    );
    Ok(())
}

fn check_bytes(n: usize) -> Result<()> {
    ensure!(
        n <= MAX_BYTES,
        "CSV 将超过轻办的 256 MiB 打开上限，请减少数据量"
    );
    Ok(())
}

// Count the *on-disk* bytes, not the UTF-8 length of the decoded text.
fn encoded_size(s: &str, enc: Encoding) -> Result<usize> {
    Ok(match enc {
        Encoding::Utf8 | Encoding::Utf8Bom => s.len(),
        Encoding::Utf16Le | Encoding::Utf16Be => s.encode_utf16().count() * 2,
        Encoding::Gbk => gbk_size(s, false)?,
    })
}

// A deletion may remove the last byte that distinguished GBK from UTF-8.
// Keep the document unchanged if a subsequent open would change its values.
fn gbk_size(text: &str, check_reopen: bool) -> Result<usize> {
    if text.is_ascii() {
        return Ok(text.len());
    }
    let mut stream = GbkStream::default();
    stream.write(&mut std::io::sink(), text)?;
    let len = stream.written();
    if check_reopen {
        stream.finish()?;
    }
    Ok(len)
}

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
        Self::index_with_cancel(text, sep, progress, &progress.stop)
    }
    fn index_with_cancel(
        text: String,
        sep: u8,
        progress: &LoadProgress,
        stop: &AtomicBool,
    ) -> Result<Self> {
        ensure!(text.len() <= u32::MAX as usize, "CSV 数据过大");
        let bytes = text.as_bytes();
        let mut rows = Vec::new();
        let mut ends = Vec::new();
        let mut max_cols = 0;
        let mut pos = 0;
        let mut eol = newline(&text);
        while pos < bytes.len() {
            ensure!(rows.len() < ROWS, "CSV 超过 {ROWS} 行，无法完整载入");
            if rows.len().is_multiple_of(4096) || max_cols > 512 && rows.len().is_multiple_of(64) {
                ensure!(!stop.load(Relaxed), "操作已取消");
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
                check_fields(ends.len() + 1)?;
                if ends.len() == ends.capacity() {
                    ends.try_reserve(1)
                        .context("内存不足，无法为 CSV 建立索引")?;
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
        ensure!(!stop.load(Relaxed), "操作已取消");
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

    /// After deleting a header or delimiter, a decimal comma in a remaining
    /// value can look like a column separator. Protect only ambiguous fields.
    fn finish_shift(text: String, sep: u8, enc: Encoding, stop: &AtomicBool) -> Result<Self> {
        let progress = LoadProgress::default();
        let mut next = Self::index_with_cancel(text, sep, &progress, stop)?;
        let dialect_changed = delimiter(&next.text) != sep;
        let leading_bom = enc == Encoding::Utf8 && next.text.starts_with('\u{feff}');
        if dialect_changed || leading_bom {
            let mut output = String::new();
            let mut cursor = 0;
            for (r, c) in next.coords() {
                if c == 0 && r.is_multiple_of(1024) {
                    ensure!(!stop.load(Relaxed), "操作已取消");
                }
                let raw = next.raw((r, c));
                if (leading_bom && (r, c) == (0, 0))
                    || (dialect_changed && !raw.starts_with('"') && raw.contains([',', ';', '\t']))
                {
                    let start = next.start(r, c);
                    output.push_str(&next.text[cursor..start]);
                    output.push('"');
                    output.push_str(&raw.replace('"', "\"\""));
                    output.push('"');
                    cursor = start + raw.len();
                }
            }
            if cursor > 0 {
                output.push_str(&next.text[cursor..]);
                drop(next);
                next = Self::index_with_cancel(output, sep, &progress, stop)?;
            }
            ensure!(
                next.max_cols <= 1 || delimiter(&next.text) == sep,
                "操作后无法准确识别 CSV 分隔符，请保留表头"
            );
        }
        let bytes = if enc == Encoding::Gbk {
            gbk_size(&next.text, true)?
        } else {
            enc.bom().len() + encoded_size(&next.text, enc)?
        };
        check_bytes(bytes)?;
        Ok(next)
    }

    fn write(&self, sheet: &Sheet, out: &mut (impl Write + ?Sized)) -> Result<()> {
        let enc = sheet.csv_encoding;
        out.write_all(enc.bom())?;
        if sheet.edits.is_empty() {
            if matches!(enc, Encoding::Utf8 | Encoding::Utf8Bom) {
                check_bytes(enc.bom().len() + self.text.len())?;
            }
            return enc.write(out, &self.text);
        }
        if enc == Encoding::Gbk {
            let mut stream = GbkStream::default();
            self.emit(sheet, &AtomicBool::new(false), |s| {
                stream.write(out, s)?;
                check_bytes(stream.written())
            })?;
            return stream.finish();
        }
        let mut used = enc.bom().len();
        self.emit(sheet, &AtomicBool::new(false), |s| {
            used += encoded_size(s, enc)?;
            check_bytes(used)?;
            enc.write(out, s)
        })
    }

    /// Apply pending edits to the decoded text. Round-tripping through an
    /// auto-detected byte stream here could reinterpret GBK as UTF-8.
    fn staged(sheet: &Sheet, stop: &AtomicBool) -> Result<Arc<Self>> {
        let base = sheet.csv.as_ref().context("CSV 数据不可用")?;
        if sheet.edits.is_empty() {
            return Ok(base.clone());
        }
        let mut text = String::new();
        text.try_reserve_exact(base.text.len())?;
        let enc = sheet.csv_encoding;
        let mut used = enc.bom().len();
        base.emit(sheet, stop, |s| {
            used += encoded_size(s, enc)?;
            check_bytes(used)?;
            ensure!(!s.contains('\0'), "文本中包含空字符，请先移除");
            text.push_str(s);
            Ok(())
        })?;
        Ok(Arc::new(Self::index_with_cancel(
            text,
            base.sep,
            &LoadProgress::default(),
            stop,
        )?))
    }

    pub(super) fn check_edit_fields(&self, sheet: &Sheet, stop: &AtomicBool) -> Result<usize> {
        let last = sheet
            .edits
            .last_key_value()
            .map(|(p, _)| p.0)
            .unwrap_or(0)
            .max(self.rows.len().saturating_sub(1));
        // A sparse edit near XFD can implicitly add thousands of empty fields
        // in a single record. Count each changed row once before materialising.
        let mut fields = self.ends.len() + (last + 1).saturating_sub(self.rows.len());
        let mut prev = None;
        for (i, &(r, c)) in sheet.edits.keys().rev().enumerate() {
            if i.is_multiple_of(1024) {
                ensure!(!stop.load(Relaxed), "操作已取消");
            }
            if prev != Some(r) {
                fields += (c + 1).saturating_sub(self.columns(r).max(1));
                check_fields(fields)?;
                prev = Some(r);
            }
        }
        Ok(last)
    }

    fn emit(
        &self,
        sheet: &Sheet,
        stop: &AtomicBool,
        mut emit: impl FnMut(&str) -> Result<()>,
    ) -> Result<()> {
        let last = self.check_edit_fields(sheet, stop)?;
        let mut line = String::new();
        let mut previous_cr = false;
        for r in 0..=last {
            if r.is_multiple_of(1024) {
                ensure!(!stop.load(Relaxed), "操作已取消");
            }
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
            let suffix = if end > old_end {
                &self.text[old_end..end]
            } else if r < last {
                self.eol
            } else {
                ""
            };
            // Distinguish a last empty record from EOF and keep a bare CR
            // followed by a blank LF record from coalescing into CRLF.
            let quote_empty = suffix.is_empty() || (previous_cr && suffix == "\n");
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
                if line.is_empty() && quote_empty {
                    line.push_str("\"\"");
                }
                emit(&line)?;
            } else if orig_cols > 0 {
                emit(&self.text[self.start(r, 0)..old_end])?;
            } else if quote_empty {
                emit("\"\"")?;
            }
            if !suffix.is_empty() {
                emit(suffix)?;
            }
            previous_cr = suffix == "\r";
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
    pub(super) fn shift_csv(
        &self,
        at: usize,
        count: usize,
        action: Shift,
        stop: &AtomicBool,
    ) -> Result<Self> {
        let sh = &self.sheets[0];
        let csv = Csv::staged(sh, stop)?;
        let limit = at + count;
        let mut capacity = csv.text.len();
        let mut records = csv.rows.len();
        let mut fields = csv.ends.len();
        if !action.delete() {
            let (more_fields, more_bytes) = if action.row() {
                records += count;
                (csv.max_cols, csv.max_cols.saturating_sub(1) + csv.eol.len())
            } else {
                let affected = (0..csv.rows.len()).filter(|&r| csv.columns(r) > at).count();
                (affected, affected)
            };
            fields = fields.saturating_add(more_fields.saturating_mul(count));
            check_fields(fields)?;
            let extra = more_bytes.saturating_mul(count);
            let enc = sh.csv_encoding;
            let unit = if matches!(enc, Encoding::Utf16Le | Encoding::Utf16Be) {
                2
            } else {
                1
            };
            check_bytes(enc.bom().len() + encoded_size(&csv.text, enc)? + extra * unit)?;
            capacity += extra;
        }
        let mut text = String::new();
        text.try_reserve_exact(capacity + 2)?;
        if action.row() {
            let start = csv.rows.get(at).context("请先添加数据")?.start as usize;
            let end = csv
                .rows
                .get(limit)
                .map_or(csv.text.len(), |r| r.start as usize);
            if action.delete() {
                records -= limit.min(csv.rows.len()) - at;
                fields -= csv.rows.get(limit).map_or(fields, |r| r.first as usize)
                    - csv.rows[at].first as usize;
                let mut prev = &csv.text[..start];
                if at > 0 && limit >= csv.rows.len() && !csv.text.ends_with(['\r', '\n']) {
                    prev = prev
                        .strip_suffix("\r\n")
                        .or_else(|| prev.strip_suffix(['\r', '\n']))
                        .unwrap_or(prev);
                }
                text.push_str(prev);
                if (at > 0 && prev.len() == csv.rows[at - 1].start as usize)
                    || (prev.ends_with('\r') && csv.text[end..].starts_with('\n'))
                {
                    text.push_str("\"\"");
                }
                text.push_str(&csv.text[end..]);
            } else {
                ensure!(csv.rows.len() + count <= ROWS, "插入后会超过工作表边界");
                text.push_str(&csv.text[..start]);
                let mut blank = (csv.sep as char)
                    .to_string()
                    .repeat(csv.max_cols.saturating_sub(1));
                blank.push_str(csv.eol);
                for _ in 0..count {
                    ensure!(!stop.load(Relaxed), "已取消行列调整");
                    if text.ends_with('\r') && blank.starts_with('\n') {
                        text.push_str("\"\"");
                    }
                    text.push_str(&blank);
                }
                if text.ends_with('\r') && csv.text[start..].starts_with('\n') {
                    text.push_str("\"\"");
                }
                text.push_str(&csv.text[start..]);
            }
        } else {
            ensure!(csv.max_cols > 0, "请先添加数据");
            ensure!(
                action.delete() || csv.max_cols + count <= COLS,
                "插入后会超过工作表边界"
            );
            for (r, row) in csv.rows.iter().enumerate() {
                if r.is_multiple_of(1024) {
                    ensure!(!stop.load(Relaxed), "已取消行列调整");
                }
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
                    text.extend(std::iter::repeat_n(csv.sep as char, count));
                    text.push_str(&csv.text[col..end]);
                } else {
                    let removed = limit.min(width) - at;
                    fields -= removed.min(width - 1);
                    let before = text.len();
                    let tail = csv.ends[row.first as usize + width - 1] as usize;
                    if limit < width {
                        text.push_str(&csv.text[start..col]);
                        text.push_str(&csv.text[csv.start(r, limit)..tail]);
                    } else if at > 0 {
                        text.push_str(&csv.text[start..col - 1]);
                    }
                    let suffix = &csv.text[tail..end];
                    if text.len() == before
                        && (suffix.is_empty() || (text.ends_with('\r') && suffix == "\n"))
                    {
                        text.push_str("\"\"");
                    }
                    text.push_str(suffix);
                }
            }
        }
        let sep = csv.sep;
        drop(csv);
        let output = Csv::finish_shift(text, sep, sh.csv_encoding, stop)?;
        ensure!(
            output.rows.len() == records && output.ends.len() == fields,
            "无法完整保留 CSV 行列"
        );
        let mut next = sh.clone();
        next.csv = Some(Arc::new(output));
        next.edits = Default::default();
        next.resized.clear();
        next.sizing = Default::default();
        Ok(Self {
            pkg: None,
            sheets: vec![next],
            active: 0,
        })
    }
}
