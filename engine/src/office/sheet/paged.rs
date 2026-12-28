//! Gradually index only the requested prefix of a large worksheet. Search,
//! the viewport and save share the same monotonic index and bounded caches.
use super::*;
use super::{
    member::Member,
    scan::{Entry, Scanner, Tail},
};
use std::{
    collections::VecDeque,
    sync::{
        Mutex, OnceLock, RwLock,
        atomic::{
            AtomicBool, AtomicUsize,
            Ordering::{Acquire, Relaxed, Release},
        },
    },
};

pub(super) const THRESHOLD: u64 = 6 * 1024 * 1024;
const BATCH: usize = 256 * 1024;
const MAX_ROW: u64 = 16 * 1024 * 1024;
pub(super) struct Decoded {
    cells: Vec<(usize, Cell)>,
    bytes: usize,
    error: Option<Cell>,
}
impl plain::Value<'_> {
    fn cell(self, shared: &Strings) -> Result<Cell> {
        let input = if self.shared {
            shared.get(self.raw.parse()?)?
        } else {
            self.raw.to_owned()
        };
        Ok(Cell {
            input,
            style: self.style,
            literal: self.shared || self.inline,
            ..Default::default()
        })
    }
}
impl Decoded {
    fn parse(row: Node, shared: &Strings) -> Result<Self> {
        let mut next = 0;
        let mut cells = Vec::new();
        let mut bytes = 0;
        for n in row.children().filter(|&n| tag(n, "c")) {
            let col = attr(n, "r").and_then(parse_address).map_or(next, |x| x.1);
            ensure!(col < COLS && cells.len() < COLS, "单元格列号超出范围");
            next = col + 1;
            let cell = read_cell(n, shared)?;
            bytes += std::mem::size_of::<(usize, Cell)>()
                + cell.input.len()
                + cell.cache.as_ref().map_or(0, String::len);
            ensure!(bytes <= MAX_ROW as usize, "工作表单行过大");
            cells.push((col, cell));
        }
        if !cells.is_sorted_by_key(|x| x.0) {
            cells.sort_by_key(|x| x.0);
        }
        Ok(Self {
            cells,
            bytes,
            error: None,
        })
    }
    fn failed() -> Self {
        Self {
            cells: vec![],
            bytes: 0,
            error: Some(Cell {
                input: "#读取失败".into(),
                protected: true,
                ..Default::default()
            }),
        }
    }
    pub(super) fn cell(&self, c: usize) -> Option<&Cell> {
        if let Some(err) = &self.error {
            return Some(err);
        }
        self.cells
            .binary_search_by_key(&c, |x| x.0)
            .ok()
            .map(|i| &self.cells[i].1)
    }
}
#[derive(Default)]
struct Cache {
    rows: HashMap<usize, Arc<Decoded>>,
    order: VecDeque<usize>,
    bytes: usize,
}
impl Cache {
    fn insert(&mut self, number: usize, decoded: Arc<Decoded>) {
        if self.rows.contains_key(&number) {
            return;
        }
        while self.rows.len() >= 512 || self.bytes + decoded.bytes > 8 * 1024 * 1024 {
            let Some(id) = self.order.pop_front() else {
                break;
            };
            if let Some(row) = self.rows.remove(&id) {
                self.bytes -= row.bytes
            }
        }
        self.bytes += decoded.bytes;
        self.order.push_back(number);
        self.rows.insert(number, decoded);
    }
}

pub(super) struct Paged {
    file: Member,
    shared: Arc<Strings>,
    row_prefix: String,
    row_suffix: String,
    scanner: Mutex<Option<Scanner>>,
    rows: RwLock<Vec<Entry>>,
    pub(super) heights: RwLock<dimensions::RowHeights>,
    pub(super) tail: OnceLock<Tail>,
    pub(super) declared: Option<Coord>,
    position: AtomicUsize,
    last_col: AtomicUsize,
    cache: Mutex<Cache>,
}

impl Paged {
    pub(super) fn open(file: Member, shared: Arc<Strings>) -> Result<(Self, String)> {
        let (scanner, header) = Scanner::new(&file)?;
        let doc = Document::parse(&header)?;
        let root = doc.root_element();
        let sheet = child(root, "sheetData").context("缺少工作表数据区")?;
        let row_prefix = format!("{}>{}>", opening(root), opening(sheet));
        let row_suffix = format!("</{}></{}>", qname(sheet), qname(root));
        let declared = child(root, "dimension")
            .and_then(|d| attr(d, "ref"))
            .and_then(|a| parse_address(a.rsplit(':').next()?));
        Ok((
            Self {
                file,
                shared,
                row_prefix,
                row_suffix,
                scanner: Mutex::new(Some(scanner)),
                rows: Default::default(),
                heights: Default::default(),
                tail: OnceLock::new(),
                declared,
                position: AtomicUsize::default(),
                last_col: AtomicUsize::default(),
                cache: Mutex::default(),
            },
            header,
        ))
    }
    pub(super) fn position(&self) -> usize {
        self.position.load(Acquire)
    }
    pub(super) fn bytes_read(&self) -> u64 {
        self.file.reached()
    }
    pub(super) fn extent(&self) -> Coord {
        // A trailing row can exist solely to hold height/visibility. It
        // must not grow the data range used for printing or analysis.
        if let Some(tail) = self.tail.get() {
            return (tail.last_data_row, self.last_col.load(Relaxed));
        }
        let measured = (
            self.position().saturating_sub(1),
            self.last_col.load(Relaxed),
        );
        let hint = self.declared.unwrap_or_default();
        (measured.0.max(hint.0), measured.1.max(hint.1))
    }
    pub(super) fn ensure(&self, target: usize, stop: &AtomicBool) -> Result<()> {
        if self.position() > target || self.tail.get().is_some() {
            return Ok(());
        }
        let mut more = Vec::with_capacity(128);
        while self.position() <= target && self.tail.get().is_none() {
            if stop.load(Relaxed) {
                return Ok(());
            }
            let mut guard = self
                .scanner
                .lock()
                .map_err(|_| anyhow::anyhow!("工作表索引不可用"))?;
            let Some(scanner) = guard.as_mut() else { break };
            if self.position() > target {
                break;
            }
            if let Some(err) = &scanner.failure {
                bail!("{err}")
            }
            let done = match scanner.batch(&self.file, target, &mut more) {
                Ok(t) => t,
                Err(e) => {
                    scanner.failure = Some(e.to_string());
                    return Err(e);
                }
            };
            self.last_col.store(scanner.last_col, Relaxed);
            if !scanner.heights.is_empty() {
                let mut heights = self.heights.write().unwrap();
                for (r, height, hidden) in scanner.heights.drain(..) {
                    heights.push(r, height, hidden);
                }
            }
            if let Some(last) = more.last() {
                let next = last.number as usize + 1;
                self.rows.write().unwrap().append(&mut more);
                self.position.store(next, Release);
            }
            if let Some(tail) = done {
                let _ = self.tail.set(tail);
                *guard = None;
            }
        }
        Ok(())
    }
    fn entry(&self, r: usize) -> Option<Entry> {
        let rows = self.rows.read().ok()?;
        let i = rows.binary_search_by_key(&(r as u32), |x| x.number).ok()?;
        Some(rows[i])
    }
    pub(super) fn ready(&self, row: usize) -> bool {
        if self.position() <= row && self.tail.get().is_none() {
            return false;
        }
        self.cache.lock().is_ok_and(|x| x.rows.contains_key(&row)) || self.entry(row).is_none()
    }
    pub(super) fn prepare(&self, range: Range<usize>, stop: &AtomicBool) -> Result<()> {
        if range.is_empty() {
            return Ok(());
        }
        self.ensure(range.end - 1, stop)?;
        for r in range {
            if stop.load(Relaxed) {
                break;
            }
            if let Some(row) = self.row(r) {
                ensure!(row.error.is_none(), "第 {} 行读取失败", r + 1);
            }
        }
        Ok(())
    }

    fn wrapped(&self, e: Entry) -> Result<String> {
        let len = (e.end - e.start) as usize;
        let mut data = Vec::with_capacity(self.row_prefix.len() + len + self.row_suffix.len());
        data.extend_from_slice(self.row_prefix.as_bytes());
        data.resize(data.len() + len, 0);
        self.file
            .read_exact_at(&mut data[self.row_prefix.len()..], e.start as u64)?;
        data.extend_from_slice(self.row_suffix.as_bytes());
        Ok(String::from_utf8(data)?)
    }
    /// Replay a fully indexed sheet in bounded reads. Preserve XML gaps, including
    /// indentation and comments, and leave the original member immutable.
    pub(super) fn rewrite_rows(
        &self,
        envelope: &str,
        stop: &AtomicBool,
        out: &mut dyn Write,
        mut render: impl FnMut(usize, &[u8], (&str, &str), &mut dyn Write) -> Result<()>,
    ) -> Result<()> {
        let data = &self.tail.get().context("工作表索引不完整")?.data;
        let doc = Document::parse(envelope)?;
        let sheet = child(doc.root_element(), "sheetData").context("工作表内容缺失")?;
        if data.is_empty() {
            out.write_all(envelope.as_bytes())?;
            return Ok(());
        }
        let split = sheet.range().start + raw(sheet).rfind("</").context("工作表行区未闭合")?;
        let (before, after) = envelope.as_bytes().split_at(split);
        let mut output = std::io::BufWriter::with_capacity(BATCH, out);
        output.write_all(before)?;
        let table = self
            .rows
            .read()
            .map_err(|_| anyhow::anyhow!("工作表索引不可用"))?;
        let mut entries = table.iter().peekable();
        let mut block = Vec::with_capacity(BATCH);
        let mut pos = data.start;
        while pos < data.end {
            ensure!(!stop.load(Relaxed), "已取消行列调整");
            let mut end = (pos + BATCH as u64).min(data.end);
            if let Some(e) = entries.peek()
                && u64::from(e.start) == pos
            {
                ensure!(
                    e.start <= e.end
                        && u64::from(e.end) <= data.end
                        && u64::from(e.end - e.start) <= MAX_ROW,
                    "工作表行索引异常"
                );
                end = end.max(u64::from(e.end));
            }
            block.resize((end - pos) as usize, 0);
            self.file.read_exact_at(&mut block, pos)?;
            let mut used = 0;
            while let Some(&&e) = entries.peek() {
                ensure!(
                    u64::from(e.start) >= pos && e.start < e.end,
                    "工作表行顺序异常"
                );
                let start = (u64::from(e.start) - pos) as usize;
                let next = (u64::from(e.end) - pos) as usize;
                if next > block.len() {
                    break;
                }
                ensure!(start >= used, "工作表行内容重叠");
                output.write_all(&block[used..start])?;
                render(
                    e.number as usize,
                    &block[start..next],
                    (&self.row_prefix, &self.row_suffix),
                    &mut output,
                )?;
                used = next;
                entries.next();
            }
            let until = entries.peek().map_or(end, |e| end.min(u64::from(e.start)));
            ensure!(
                until > pos && (until - pos) as usize >= used,
                "工作表行索引异常"
            );
            output.write_all(&block[used..(until - pos) as usize])?;
            pos = until;
        }
        ensure!(entries.next().is_none(), "工作表行索引超出范围");
        output.write_all(after)?;
        output.flush()?;
        Ok(())
    }
    fn decode(&self, entry: Entry) -> Result<Decoded> {
        let text = self.wrapped(entry)?;
        let raw = &text.as_bytes()[self.row_prefix.len()..text.len() - self.row_suffix.len()];
        let mut values = Vec::new();
        if plain::read(raw, |v| values.push(v))
            .is_some_and(|r| r.number == entry.number as usize && r.len == raw.len())
        {
            let mut cells = Vec::with_capacity(values.len());
            let mut bytes = 0;
            for v in values {
                let cell = v.cell(&self.shared)?;
                bytes += std::mem::size_of::<(usize, Cell)>() + cell.input.len();
                ensure!(bytes <= MAX_ROW as usize, "工作表单行过大");
                cells.push((v.col, cell));
            }
            return Ok(Decoded {
                cells,
                bytes,
                error: None,
            });
        }
        let doc = Document::parse(&text)?;
        let row = desc(doc.root_element(), "row").context("无法读取工作表行")?;
        Decoded::parse(row, &self.shared)
    }
    pub(super) fn row(&self, r: usize) -> Option<Arc<Decoded>> {
        if let Some(row) = self.cache.lock().ok()?.rows.get(&r) {
            return Some(row.clone());
        }
        if self.ensure(r, &AtomicBool::new(false)).is_err() {
            return Some(Arc::new(Decoded::failed()));
        }
        let row = Arc::new(
            self.decode(self.entry(r)?)
                .unwrap_or_else(|_| Decoded::failed()),
        );
        self.cache.lock().ok()?.insert(r, row.clone());
        Some(row)
    }
    // Read independent ranges instead of seeking a shared cursor. Search
    // never takes the viewport cache's mutex or evicts the rows on screen.
    pub(super) fn visit_formula_rows(
        &self,
        stop: &AtomicBool,
        mut visit: impl FnMut(Coord, &Cell) -> Result<()>,
    ) -> Result<()> {
        let tail = self.tail.get().context("工作表数据区不完整")?;
        for &n in &tail.formula_rows {
            ensure!(!stop.load(Relaxed), "已取消剪切");
            let row = n as usize;
            let entry = self.entry(row).context("找不到公式所在行")?;
            for (col, cell) in self.decode(entry)?.cells {
                if !cell.literal && cell.input.starts_with('=') {
                    visit((row, col), &cell)?;
                }
            }
        }
        Ok(())
    }
    pub(super) fn visit_cells(
        &self,
        stop: &AtomicBool,
        mut visit: impl FnMut(Coord, &Cell) -> bool,
    ) -> Result<bool> {
        self.visit_columns(stop, |_| true, &mut visit)
    }
    #[cfg(feature = "engine")]
    pub(super) fn visit_saved(
        &self,
        rows: Range<usize>,
        keep: &[bool],
        stop: Option<&AtomicBool>,
        mut visit: impl FnMut(Coord, &str, bool) -> Result<()>,
    ) -> Result<usize> {
        let (mut scanner, _) = Scanner::new(&self.file)?;
        let count_only = !keep.iter().any(|&b| b);
        scanner.project(&self.file, rows, keep, |r, entry, values| {
            ensure!(!stop.is_some_and(|s| s.load(Relaxed)), "授权已撤销");
            if count_only {
                return Ok(());
            }
            if let Some(entry) = entry {
                for (c, cell) in self.decode(entry)?.cells {
                    if keep[c] {
                        visit(
                            (r, c),
                            cell.cache.as_deref().unwrap_or(&cell.input),
                            cell.cache.is_some(),
                        )?;
                    }
                }
            } else {
                for v in values {
                    if v.shared {
                        let text = self.shared.get(v.raw.parse()?)?;
                        visit((r, v.col), &text, false)?;
                    } else {
                        visit((r, v.col), v.raw, false)?;
                    }
                }
            }
            Ok(())
        })
    }
    pub(super) fn visit_columns(
        &self,
        stop: &AtomicBool,
        keep: impl Fn(usize) -> bool,
        visit: impl FnMut(Coord, &Cell) -> bool,
    ) -> Result<bool> {
        self.visit_range(0..ROWS, stop, keep, |_| true, visit)
    }
    pub(super) fn visit_range(
        &self,
        range: Range<usize>,
        stop: &AtomicBool,
        keep: impl Fn(usize) -> bool,
        include: impl Fn(usize) -> bool,
        mut visit: impl FnMut(Coord, &Cell) -> bool,
    ) -> Result<bool> {
        if range.is_empty() {
            return Ok(true);
        }
        if range.start > 0 {
            self.ensure(range.start, stop)?;
        }
        let mut i = self
            .rows
            .read()
            .unwrap()
            .partition_point(|e| (e.number as usize) < range.start);
        let mut block = Vec::with_capacity(BATCH);
        loop {
            if stop.load(Relaxed) {
                return Ok(false);
            }
            if self.rows.read().unwrap().len() <= i && self.tail.get().is_none() {
                self.ensure((self.position() + 127).min(ROWS), stop)?;
            }
            let entries = {
                let rows = self.rows.read().unwrap();
                let Some(first) = rows.get(i) else { break };
                if first.number as usize >= range.end {
                    break;
                }
                let limit = first.start.saturating_add(BATCH as u32);
                let n = rows[i..]
                    .partition_point(|e| e.end <= limit && (e.number as usize) < range.end)
                    .max(1);
                rows[i..i + n].to_vec()
            };
            let n = entries.len();
            i += n;
            let Some(first_selected) = entries.iter().position(|e| include(e.number as usize))
            else {
                continue;
            };
            let selected_end = entries
                .iter()
                .rposition(|e| include(e.number as usize))
                .unwrap_or(first_selected)
                + 1;
            let entries = &entries[first_selected..selected_end];
            let first = entries[0];
            let bytes = (entries[entries.len() - 1].end - first.start) as usize;
            block.resize(bytes, 0);
            self.file.read_exact_at(&mut block, first.start as u64)?;
            let mut values = Vec::new();
            for entry in entries {
                let r = entry.number as usize;
                if !include(r) {
                    continue;
                }
                let raw = &block
                    [(entry.start - first.start) as usize..(entry.end - first.start) as usize];
                values.clear();
                if plain::projected(raw, |v| {
                    if keep(v.col) {
                        values.push(v)
                    }
                })
                .is_some_and(|row| row.number == r && row.len == raw.len())
                {
                    for value in &values {
                        let cell = value.cell(&self.shared)?;
                        if !visit((r, value.col), &cell) {
                            return Ok(false);
                        }
                    }
                } else {
                    let text = format!(
                        "{}{}{}",
                        self.row_prefix,
                        std::str::from_utf8(raw)?,
                        self.row_suffix
                    );
                    let doc = Document::parse(&text)?;
                    let row = desc(doc.root_element(), "row").context("工作表行索引不完整")?;
                    let decoded = Decoded::parse(row, &self.shared)?;
                    for (col, cell) in decoded.cells {
                        if !keep(col) {
                            continue;
                        }
                        if !visit((r, col), &cell) {
                            return Ok(false);
                        }
                    }
                }
            }
        }
        Ok(true)
    }
    pub(super) fn coordinates(&self) -> impl Iterator<Item = Coord> + '_ {
        let mut slot = 0;
        std::iter::from_fn(move || {
            if self.rows.read().unwrap().len() <= slot {
                self.ensure((self.position() + 127).min(ROWS), &AtomicBool::new(false))
                    .ok()?;
            }
            let r = self.rows.read().unwrap().get(slot)?.number as usize;
            slot += 1;
            Some(r)
        })
        .flat_map(|i| {
            let row = self.row(i);
            let len = row.as_ref().map_or(0, |r| r.cells.len());
            (0..len).map(move |j| (i, row.as_ref().unwrap().cells[j].0))
        })
    }
}

impl Paged {
    /// Write only the changed XML fragments. Unmodified rows pass through
    /// unchanged in fixed-size blocks, including any vendor-specific fields.
    pub(super) fn write(
        &self,
        sheet: &Sheet,
        (ids, palette, selected): WriteStyles<'_>,
        output: &mut dyn Write,
        book: &Book,
        index: usize,
        drawing: Option<&str>,
    ) -> Result<()> {
        self.ensure(ROWS, &AtomicBool::new(false))?;
        let tail = self.tail.get().context("工作表数据区不完整")?;
        let rows = self.rows.read().unwrap();
        if tail.data.is_empty() {
            output.write_all(
                drawings::attach(
                    sheet.xml(&tail.envelope, (ids, palette, selected), book, index)?,
                    drawing,
                )?
                .as_bytes(),
            )?;
            return Ok(());
        }
        let doc = Document::parse(&tail.envelope)?;
        let root = doc.root_element();
        let data = child(root, "sheetData").context("没有工作表数据区")?;
        let mut edits = vec![];
        edits.extend(sheet.view.edit(root, data, selected));
        if !sheet.resized.is_empty() || !sheet.sizing.columns.is_empty() {
            edits.push(sheet.column_edit(root, data)?);
        }
        if let Some(dim) = child(root, "dimension") {
            let extent = sheet.extent();
            if extent != self.extent() {
                edits.push((
                    dim.range(),
                    format!(r#"<dimension ref="A1:{}"/>"#, address(extent)),
                ));
            }
        }
        let prefix = patch(&tail.envelope[..tail.data.start as usize], edits)?;
        output.write_all(prefix.as_bytes())?;
        let mut edits = sheet.changed_rows().into_iter().peekable();
        let refresh = if !sheet.values_changed() {
            &[][..]
        } else {
            tail.formula_rows.as_slice()
        };
        let mut formulas = refresh.iter().map(|&n| n as usize).peekable();
        let mut calc = Calc::workbook(book, index);
        let mut scratch = vec![0; BATCH];
        let mut pos = tail.data.start;
        let mut copy_until = |from: u64, end: u64, output: &mut dyn Write| -> Result<()> {
            let mut pos = from;
            ensure!(pos <= end && end <= tail.data.end, "工作表行索引异常");
            while pos < end {
                let n = ((end - pos) as usize).min(scratch.len());
                self.file.read_exact_at(&mut scratch[..n], pos)?;
                output.write_all(&scratch[..n])?;
                pos += n as u64;
            }
            Ok(())
        };
        // Merge formula rows and edited rows in order. Never build a second
        // in-memory map of all the formula cells in a large workbook.
        while edits.peek().is_some() || formulas.peek().is_some() {
            let edit = edits.peek().map_or(ROWS, |x| x.0);
            let formula = formulas.peek().copied().unwrap_or(ROWS);
            let r = edit.min(formula);
            let mut cols = if edit == r {
                edits.next().unwrap().1
            } else {
                BTreeSet::new()
            };
            if formula == r {
                formulas.next();
                let row = self.row(r).context("工作表公式行索引异常")?;
                ensure!(row.error.is_none(), "无法读取公式行");
                for (col, cell) in &row.cells {
                    let at = (r, *col);
                    if cell.cache.is_some() && !cell.protected && sheet.is_formula(at) {
                        cols.insert(*col);
                    }
                }
            }
            if cols.is_empty() && !sheet.sizing.rows.contains_key(&r) {
                continue;
            }
            let rendered = match rows.binary_search_by_key(&(r as u32), |x| x.number) {
                Ok(i) => {
                    let entry = rows[i];
                    copy_until(pos, entry.start as u64, output)?;
                    let text = self.wrapped(entry)?;
                    let doc = Document::parse(&text)?;
                    let row = desc(doc.root_element(), "row").context("行结构异常")?;
                    pos = entry.end as u64;
                    sheet.render_row(r, Some(row), &cols, ids, sheet.values_changed(), &mut calc)
                }
                Err(i) => {
                    let next = rows.get(i).map_or(tail.data.end, |e| e.start as u64);
                    copy_until(pos, next, output)?;
                    pos = next;
                    sheet.render_row(r, None, &cols, ids, sheet.values_changed(), &mut calc)
                }
            };
            let fragment = format!("{}{}{}", self.row_prefix, rendered, self.row_suffix);
            Document::parse(&fragment).context("生成工作表行失败")?;
            output.write_all(rendered.as_bytes())?;
        }
        copy_until(pos, tail.data.end, output)?;
        if drawing.is_some()
            || sheet.merged.is_some()
            || sheet.validations.is_some()
            || sheet.conditional.is_some()
        {
            let mut edits = Vec::new();
            edits.extend(sheet.merge_edit(root, data)?);
            edits.extend(sheet.conditional_edits(root, data, palette)?);
            edits.extend(sheet.validation_edit(root, data)?);
            let updated = patch(&tail.envelope, edits)?;
            let envelope = drawings::attach(updated, drawing)?;
            output.write_all(&envelope.as_bytes()[tail.data.start as usize..])?;
        } else {
            output.write_all(&tail.envelope.as_bytes()[tail.data.start as usize..])?;
        }
        Ok(())
    }
}
