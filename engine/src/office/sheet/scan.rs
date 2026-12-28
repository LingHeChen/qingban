//! A suspendable XML scanner. Stop only at complete row boundaries so a
//! cancelled jump can be resumed later with no partially visible rows.
use super::{
    member::{Member, MemberReader},
    *,
};
use quick_xml::{
    Reader,
    events::{BytesStart, Event},
};
use std::io::BufRead;

const MAX_ROW: u64 = 16 * 1024 * 1024;
const MAX_METADATA: u64 = 32 * 1024 * 1024;

#[derive(Clone, Copy)]
pub(super) struct Entry {
    pub number: u32,
    pub start: u32,
    pub end: u32,
}
pub(super) struct Tail {
    pub last_data_row: usize,
    pub data: Range<u64>,
    pub envelope: String,
    pub formula_rows: Vec<u32>,
    pub layout: Layout,
}
pub(super) struct Scanner {
    reader: Reader<MemberReader>,
    scratch: Vec<u8>,
    bom: u64,
    next: usize,
    last_data_row: usize,
    pub last_col: usize,
    pub heights: Vec<(usize, Option<f32>, bool)>,
    data_start: u64,
    data_end: Option<u64>,
    formulas: Vec<u32>,
    pub failure: Option<String>,
}
fn row_number(t: &BytesStart<'_>, next: usize) -> Result<usize> {
    if let Some(a) = t.try_get_attribute("r")? {
        return a
            .value
            .parse::<usize>()?
            .checked_sub(1)
            .context("无效的工作表行号");
    }
    Ok(next)
}
impl Scanner {
    pub fn new(file: &Member) -> Result<(Self, String)> {
        let mut buf = file.reader();
        let bom = if buf.fill_buf()?.starts_with(&[0xef, 0xbb, 0xbf]) {
            buf.consume(3);
            3
        } else {
            0
        };
        let mut reader = Reader::from_reader(buf);
        let mut scratch = Vec::new();
        let mut root = None;
        let (name, empty) = loop {
            scratch.clear();
            let event = reader.read_event_into(&mut scratch)?;
            ensure!(
                reader.buffer_position() <= MAX_METADATA,
                "工作表布局信息过大"
            );
            match &event {
                Event::Start(t) | Event::Empty(t) if t.local_name().as_ref() == "worksheet" => {
                    root = Some(t.name().as_ref().to_owned())
                }
                Event::Start(t) | Event::Empty(t) if t.local_name().as_ref() == "sheetData" => {
                    break (
                        t.name().as_ref().to_owned(),
                        matches!(event, Event::Empty(_)),
                    );
                }
                Event::DocType(_) => bail!("不支持包含 DTD 的工作表"),
                Event::Eof => bail!("缺少工作表数据区"),
                _ => (),
            }
        };
        let root = root.context("缺少工作表根节点")?;
        let data_start = reader.buffer_position() + bom;
        let mut prefix = vec![0; data_start as usize];
        file.read_exact_at(&mut prefix, 0)?;
        let mut header = String::from_utf8(prefix)?;
        if !empty {
            header.push_str(&format!("</{name}>"));
        }
        header.push_str(&format!("</{root}>"));
        Ok((
            Self {
                reader,
                scratch,
                bom,
                next: 0,
                last_data_row: 0,
                last_col: 0,
                heights: Vec::new(),
                data_start,
                data_end: empty.then_some(data_start),
                formulas: Vec::new(),
                failure: None,
            },
            header,
        ))
    }
    /// A separate cursor for a headless, one-pass scan. Flat exports hand out
    /// slices of the current decompression block. Noncanonical/split rows are
    /// indexed one at a time and decoded through the regular workbook reader.
    #[cfg(feature = "engine")]
    pub(super) fn project(
        &mut self,
        file: &Member,
        rows: Range<usize>,
        keep: &[bool],
        mut visit: impl FnMut(usize, Option<Entry>, &[plain::Value<'_>]) -> Result<()>,
    ) -> Result<usize> {
        let mut fallback = Vec::with_capacity(1);
        while self.next < rows.end || rows.end == ROWS {
            if self.data_end.is_none() {
                let mut stream = self.reader.stream();
                let block = stream.fill_buf()?;
                let mut used = 0;
                let mut values = Vec::new();
                while used < block.len() && self.next < rows.end {
                    values.clear();
                    let Some(row) = plain::projected(&block[used..], |v| {
                        if keep[v.col] {
                            values.push(v)
                        }
                    }) else {
                        break;
                    };
                    ensure!(
                        row.number >= self.next && row.number < ROWS,
                        "无效或乱序的工作表行号"
                    );
                    if rows.contains(&row.number) {
                        visit(row.number, None, &values)?;
                    }
                    self.next = row.number + 1;
                    self.last_data_row = row.number;
                    used += row.len;
                }
                if used > 0 {
                    stream.consume(used);
                    continue;
                }
            }
            fallback.clear();
            let tail = self.batch(file, self.next, &mut fallback)?;
            // Projection is a one-pass read. Only the paged index stores layout.
            self.heights.clear();
            for &entry in &fallback {
                let row = entry.number as usize;
                if rows.contains(&row) {
                    visit(row, Some(entry), &[])?;
                }
            }
            if tail.is_some() {
                break;
            }
        }
        Ok(self.next.min(rows.end))
    }
    pub fn batch(
        &mut self,
        file: &Member,
        target: usize,
        rows: &mut Vec<Entry>,
    ) -> Result<Option<Tail>> {
        let mut current = None;
        let mut col = 0;
        let mut raw_boundary = true;
        loop {
            let start = self.reader.buffer_position() + self.bom;
            if raw_boundary && current.is_none() && self.data_end.is_none() {
                let mut stream = self.reader.stream();
                if let Some(row) = plain::projected(stream.fill_buf()?, |_| {}) {
                    ensure!(
                        row.number >= self.next && row.number < ROWS,
                        "无效或乱序的工作表行号"
                    );
                    stream.consume(row.len);
                    self.next = row.number + 1;
                    self.last_data_row = row.number;
                    self.last_col = self.last_col.max(row.last_col);
                    rows.push(Entry {
                        number: row.number as u32,
                        start: start as u32,
                        end: (start + row.len as u64) as u32,
                    });
                    if rows.len() >= 128 || self.next > target {
                        return Ok(None);
                    }
                    continue;
                }
            }
            self.scratch.clear();
            let event = self.reader.read_event_into(&mut self.scratch)?;
            let end = self.reader.buffer_position() + self.bom;
            // After inter-row whitespace quick-xml is expecting markup.
            // Let it consume the pending tag before bypassing it for flat rows.
            raw_boundary = !matches!(event, Event::Text(_));
            match &event {
                Event::Start(t) | Event::Empty(t) => match t.local_name().as_ref() {
                    "row" if self.data_end.is_none() => {
                        let r = row_number(t, self.next)?;
                        ensure!(
                            r >= self.next && r < ROWS && current.is_none(),
                            "无效或乱序的工作表行号"
                        );
                        self.next = r + 1;
                        col = 0;
                        let hidden = t
                            .try_get_attribute("hidden")?
                            .is_some_and(|a| matches!(a.value.as_ref(), "1" | "true"));
                        let height = t
                            .try_get_attribute("ht")?
                            .and_then(|a| a.value.parse::<f32>().ok())
                            .filter(|&h| dimensions::valid_height(h));
                        if hidden || height.is_some() {
                            self.heights.push((r, height, hidden));
                        }
                        let e = Entry {
                            number: r as u32,
                            start: start as u32,
                            end: end as u32,
                        };
                        if matches!(event, Event::Empty(_)) {
                            rows.push(e)
                        } else {
                            current = Some(e)
                        }
                    }
                    "c" if current.is_some() => {
                        self.last_data_row = self.next - 1;
                        if let Some(a) = t.try_get_attribute("r")? {
                            let mut n = 0;
                            for ch in a.value.bytes().take_while(u8::is_ascii_alphabetic) {
                                n = n * 26 + (ch.to_ascii_uppercase() - b'A' + 1) as usize;
                                ensure!(n <= COLS, "工作表列数超过上限");
                            }
                            if n > 0 {
                                col = n - 1;
                            }
                        }
                        self.last_col = self.last_col.max(col);
                        col += 1;
                        ensure!(col <= COLS, "工作表列数超过上限");
                    }
                    "f" if current.is_some() => {
                        let n = (self.next - 1) as u32;
                        if self.formulas.last() != Some(&n) {
                            self.formulas.push(n)
                        }
                    }
                    _ => (),
                },
                Event::End(t) => match t.local_name().as_ref() {
                    "row" if current.is_some() => {
                        let mut e = current.take().unwrap();
                        ensure!(end - e.start as u64 <= MAX_ROW, "工作表单行超过 16 MiB");
                        e.end = end as u32;
                        rows.push(e);
                    }
                    "sheetData" => self.data_end = Some(start),
                    _ => (),
                },
                Event::DocType(_) => bail!("不支持包含 DTD 的工作表"),
                Event::Eof => {
                    ensure!(current.is_none(), "工作表行不完整");
                    return Ok(Some(self.finish(file)?));
                }
                _ => (),
            }
            if current.is_none() && (rows.len() >= 128 || self.next > target) {
                return Ok(None);
            }
        }
    }
    fn finish(&mut self, file: &Member) -> Result<Tail> {
        let data = self.data_start..self.data_end.context("工作表数据不完整")?;
        let size = file.len();
        ensure!(
            data.start <= data.end
                && data.end <= size
                && data.start + size - data.end <= MAX_METADATA,
            "工作表布局信息异常或过大"
        );
        let mut extra = vec![0; (data.start + size - data.end) as usize];
        file.read_exact_at(&mut extra[..data.start as usize], 0)?;
        file.read_exact_at(&mut extra[data.start as usize..], data.end)?;
        let envelope = String::from_utf8(extra)?;
        let doc = Document::parse(&envelope)?;
        let layout = Layout::read(doc.root_element());
        Ok(Tail {
            last_data_row: self.last_data_row,
            data,
            envelope,
            formula_rows: std::mem::take(&mut self.formulas),
            layout,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn build(data: &str, after: &str) -> Result<Paged> {
        let xml = format!(
            r#"<worksheet xmlns="urn:fixture"><dimension ref="A1"/><sheetData>{data}</sheetData>{after}</worksheet>"#
        );
        let mut z = ZipWriter::new(Cursor::new(Vec::new()));
        z.start_file("sheet", SimpleFileOptions::default())?;
        z.write_all(xml.as_bytes())?;
        let pkg = Package::workbook(z.finish()?.into_inner())?;
        Ok(Paged::open(Member::new(&pkg, "sheet")?, Arc::new(Strings::default()))?.0)
    }
    #[test]
    fn stale_bounds_and_malformed_rows() -> Result<()> {
        let run = AtomicBool::new(false);
        let p = build(
            r#"<row r="700001"><c r="XZ700001"><v>17</v></c></row><row r="900001" ht="55" customHeight="1"/>"#,
            "",
        )?;
        p.ensure(ROWS, &run)?;
        let at = parse_address("XZ700001").unwrap();
        assert_eq!(p.extent(), at);
        assert_eq!(p.row(at.0).unwrap().cell(at.1).unwrap().input, "17");
        for xml in [
            r#"<row r="2"/><row r="1"/>"#,
            r#"<row r="0"/>"#,
            r#"<row r="1"><c r="XFE1"/></row>"#,
        ] {
            let p = build(xml, "")?;
            assert!(p.ensure(ROWS, &run).is_err());
            assert!(p.ensure(ROWS, &run).is_err());
        }
        Ok(())
    }
    #[test]
    fn suspend_resume_and_read_protection() -> Result<()> {
        let p = build(
            r#"<row r="1"/><row r="11"/><row r="20"/>"#,
            r#"<sheetProtection sheet="1"/>"#,
        )?;
        p.ensure(1, &AtomicBool::new(true))?;
        assert_eq!(p.position(), 0);
        p.ensure(0, &AtomicBool::new(false))?;
        assert_eq!(p.position(), 1);
        assert!(p.tail.get().is_none());
        p.ensure(6, &AtomicBool::new(false))?;
        assert_eq!(p.position(), 11);
        assert!(p.ready(5));
        p.ensure(ROWS, &AtomicBool::new(false))?;
        assert!(p.tail.get().unwrap().layout.readonly);
        assert_eq!(p.position(), 20);
        Ok(())
    }
}
