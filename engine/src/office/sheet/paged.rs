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
// Only immutable file inputs live here. NaN skips a blank/text input;
// infinity delegates formulas, errors and non-finite values to Calc::read.
const STRIPE: usize = 4096;
type Numbers = Arc<[[f64; 4]]>;
const MAX_ROW: u64 = 16 * 1024 * 1024;
pub(super) struct Decoded {
    cells: Vec<(usize, Cell)>,
    bytes: usize,
    error: Option<Cell>,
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
    visible: std::collections::HashSet<usize>,
    bytes: usize,
}
impl Cache {
    fn insert(&mut self, number: usize, decoded: Arc<Decoded>) {
        if self.rows.contains_key(&number) {
            return;
        }
        while self.rows.len() >= 512 || self.bytes + decoded.bytes > 8 * 1024 * 1024 {
            // Give viewport rows priority, not an exemption from the byte cap.
            for _ in 0..self.order.len() {
                if !self
                    .order
                    .front()
                    .is_some_and(|id| self.visible.contains(id))
                {
                    break;
                }
                self.order.rotate_left(1);
            }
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
    numbers: Mutex<VecDeque<(Coord, Numbers)>>,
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
                numbers: Mutex::default(),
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
        let measured = (
            self.position().saturating_sub(1),
            self.last_col.load(Relaxed),
        );
        let hint = if self.tail.get().is_some() {
            (0, 0)
        } else {
            self.declared.unwrap_or_default()
        };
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
                for (r, h) in scanner.heights.drain(..) {
                    heights.push(r, h);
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
    pub(super) fn prioritize(&self, rows: impl Iterator<Item = usize>) {
        if let Ok(mut cache) = self.cache.lock() {
            cache.visible.clear();
            cache.visible.extend(rows.take(256));
        }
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
    fn decode(&self, entry: Entry) -> Result<Decoded> {
        let text = self.wrapped(entry)?;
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
        self.visit_range(0..ROWS, stop, keep, visit)
    }
    pub(super) fn column_numbers(
        &self,
        rows: Range<usize>,
        col: usize,
        stop: &AtomicBool,
    ) -> Result<Vec<f64>> {
        let mut out = Vec::with_capacity(rows.len());
        let left = col / 4 * 4;
        for top in (rows.start / STRIPE * STRIPE..rows.end).step_by(STRIPE) {
            ensure!(!stop.load(Relaxed), "已取消");
            let key = (top, left);
            let cached = self
                .numbers
                .lock()
                .unwrap()
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.clone());
            let block = if let Some(block) = cached {
                block
            } else {
                let end = (top + STRIPE).min(ROWS);
                self.ensure(end - 1, stop)?;
                let mut values = vec![[f64::NAN; 4]; end - top];
                let done = self.visit_range(
                    top..end,
                    stop,
                    |c| (left..left + 4).contains(&c),
                    |(r, c), cell| {
                        if !cell.literal && !cell.input.is_empty() {
                            values[r - top][c - left] = cell
                                .input
                                .parse::<f64>()
                                .ok()
                                .filter(|n| n.is_finite())
                                .unwrap_or(f64::INFINITY);
                        }
                        true
                    },
                )?;
                ensure!(done && !stop.load(Relaxed), "已取消");
                let block = Numbers::from(values);
                let mut cache = self.numbers.lock().unwrap();
                // 64 stripes of four 4096-value columns: 8 MiB per paged sheet.
                if cache.len() == 64 {
                    cache.pop_front();
                }
                cache.push_back((key, block.clone()));
                block
            };
            let slice = &block[rows.start.saturating_sub(top)..(rows.end - top).min(block.len())];
            out.extend(slice.iter().map(|line| line[col - left]));
        }
        Ok(out)
    }
    fn visit_range(
        &self,
        range: Range<usize>,
        stop: &AtomicBool,
        keep: impl Fn(usize) -> bool,
        mut visit: impl FnMut(Coord, &Cell) -> bool,
    ) -> Result<bool> {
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
            if self.rows.read().unwrap().len() <= i
                && self.tail.get().is_none()
                && (range.end == ROWS || self.position() < range.end)
            {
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
            let first = entries[0];
            let bytes = (entries[n - 1].end - first.start) as usize;
            block.resize(bytes, 0);
            self.file.read_exact_at(&mut block, first.start as u64)?;
            let mut values = Vec::new();
            for entry in entries {
                let r = entry.number as usize;
                let raw = &block
                    [(entry.start - first.start) as usize..(entry.end - first.start) as usize];
                values.clear();
                if plain::read(raw, |v| values.push(v))
                    .is_some_and(|row| row.number == r && row.len == raw.len())
                {
                    for value in &values {
                        if !keep(value.col) {
                            continue;
                        }
                        let input = if value.shared {
                            self.shared.get(value.raw.parse()?)?
                        } else {
                            value.raw.to_owned()
                        };
                        let cell = Cell {
                            input,
                            style: value.style,
                            literal: value.shared,
                            ..Default::default()
                        };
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
            i += n;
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
        ids: &BTreeMap<Coord, usize>,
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
                drawings::attach(sheet.xml(&tail.envelope, ids, book, index)?, drawing)?.as_bytes(),
            )?;
            return Ok(());
        }
        let doc = Document::parse(&tail.envelope)?;
        let root = doc.root_element();
        let data = child(root, "sheetData").context("没有工作表数据区")?;
        let mut edits = vec![];
        if !sheet.resized.is_empty() {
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
        let refresh = if sheet.edits.is_empty() {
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
                    if cell.cache.is_some()
                        && !cell.protected
                        && sheet.is_formula(at)
                        && cache_value(&mut calc, at).is_some()
                    {
                        cols.insert(*col);
                    }
                }
            }
            if cols.is_empty() {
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
                    sheet.render_row(r, Some(row), &cols, ids, !sheet.edits.is_empty(), &mut calc)
                }
                Err(i) => {
                    let next = rows.get(i).map_or(tail.data.end, |e| e.start as u64);
                    copy_until(pos, next, output)?;
                    pos = next;
                    sheet.render_row(r, None, &cols, ids, !sheet.edits.is_empty(), &mut calc)
                }
            };
            let fragment = format!("{}{}{}", self.row_prefix, rendered, self.row_suffix);
            Document::parse(&fragment).context("生成工作表行失败")?;
            output.write_all(rendered.as_bytes())?;
        }
        copy_until(pos, tail.data.end, output)?;
        if drawing.is_some() {
            let envelope = drawings::attach(tail.envelope.clone(), drawing)?;
            output.write_all(&envelope.as_bytes()[tail.data.start as usize..])?;
        } else {
            output.write_all(&tail.envelope.as_bytes()[tail.data.start as usize..])?;
        }
        Ok(())
    }
}
