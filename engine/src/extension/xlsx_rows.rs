//! Child module of office::sheet. One monotonic row map is used for cell
//! coordinates, formulas (including other sheets), merges and filter ranges.
//! Stream row fragments through the engine scanner, even on paged workbooks.
use super::*;
use super::{
    member::Member,
    scan::{Entry, Scanner, Tail},
};
use crate::office::formula;
use std::sync::atomic::Ordering::Relaxed;

fn running(stop: &AtomicBool) -> Result<()> {
    ensure!(!stop.load(Relaxed), "操作已取消");
    Ok(())
}

#[derive(Default)]
pub(crate) struct FillChecks(validation::Batch);

impl Sheet {
    /// Reuse the original validation sources, even if a fill also targets one
    /// of those cells. Never turn data copied from a cell into a new formula.
    pub(crate) fn fill_value(
        &mut self,
        original: &Sheet,
        at: Coord,
        value: &str,
        literal: bool,
        checks: &mut FillChecks,
    ) -> Result<()> {
        if self.is_csv() {
            self.set_split_csv(at, value.to_owned());
            return Ok(());
        }
        let escaped = value.starts_with(['=', '\'']) || (literal && numeric(value));
        let raw = if escaped {
            format!("'{value}")
        } else {
            value.to_owned()
        };
        original
            .validate_batch(at, &raw, &mut checks.0)
            .with_context(|| address(at))?;
        ensure!(self.set_checked(at, raw), "{} 未能写入", address(at));
        Ok(())
    }

    /// Bypass input type inference for new text, even when an edited cell had
    /// an original value identical to the escaped input (e.g. "'=SUM(...)").
    pub(crate) fn set_split_text(&mut self, at: Coord, value: String) {
        // Equal neighbouring cells were not counted as conflicts. Keep their
        // type and original XML, e.g. an amount used by SUM must stay numeric.
        if !self.is_formula(at) && self.literal_text(at) == value {
            return;
        }
        let stored = if numeric(&value) || value.starts_with(['=', '\'']) {
            format!("'{value}")
        } else {
            value
        };
        Arc::make_mut(&mut self.edits).insert(at, stored);
    }

    pub(crate) fn check_split_ranges(
        &self,
        start: usize,
        changes: &[(usize, Vec<String>)],
        stop: &AtomicBool,
    ) -> Result<()> {
        let mut ranges = BTreeMap::new();
        self.check_write_ranges(start, stop, |a, b, label, span| {
            if ranges.is_empty() {
                for (row, fields) in changes {
                    ranges.insert(*row, start + fields.len() - 1);
                }
            }
            if ranges.range(a.0..=b.0).any(|(_, last)| *last >= a.1) {
                bail!("分列结果会覆盖{label} {span}，请改为追加到末列");
            }
            Ok(())
        })
    }

    pub(crate) fn check_fill_ranges(
        &self,
        original: &Sheet,
        start: usize,
        stop: &AtomicBool,
    ) -> Result<()> {
        self.check_write_ranges(start, stop, |a, b, label, span| {
            for (at, value) in self.edits.range(a..=b) {
                running(stop)?;
                ensure!(
                    !(a.1..=b.1).contains(&at.1) || original.edits.get(at) == Some(value),
                    "填充结果会覆盖{label} {span}，请调整选区"
                );
            }
            Ok(())
        })
    }

    fn check_write_ranges(
        &self,
        start: usize,
        stop: &AtomicBool,
        mut check: impl FnMut(Coord, Coord, &str, &str) -> Result<()>,
    ) -> Result<()> {
        let Some(source) = self.base.pending.as_ref() else {
            return Ok(());
        };
        // An array result may be a plain cell without its own <f>. Check
        // the parent formula's entire output range as well as vertical merges.
        if let Some(index) = self.load()?.paged.as_ref() {
            let tail = index.tail.get().context("工作表未完整读取")?;
            if tail.formula_rows.is_empty() && !tail.envelope.contains("mergeCell") {
                return Ok(());
            }
        }
        use quick_xml::{Reader, events::Event};
        let mut zip = source.pkg.archive();
        let mut xml = Reader::from_reader(std::io::BufReader::new(zip.by_name(&self.base.path)?));
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match xml.read_event_into(&mut buf)? {
                Event::Start(t) | Event::Empty(t) => {
                    let label = match t.local_name().as_ref() {
                        "row" => {
                            running(stop)?;
                            continue;
                        }
                        "mergeCell" => "合并区域",
                        "f" => "公式区域",
                        _ => continue,
                    };
                    let Some(value) = t.try_get_attribute("ref")? else {
                        ensure!(t.local_name().as_ref() == "f", "合并区域缺少引用");
                        continue;
                    };
                    let span = value.value.as_ref();
                    let (a, b) = range(span)?;
                    if b.1 < start {
                        continue;
                    }
                    check(a, b, label, span)?;
                }
                Event::Eof => return Ok(()),
                _ => (),
            }
        }
    }
}

fn range(s: &str) -> Result<(Coord, Coord)> {
    let (a, b) = s.split_once(':').unwrap_or((s, s));
    let a = parse_address(a).context("无法解析区域起点")?;
    let b = parse_address(b).context("无法解析区域终点")?;
    ensure!(a.0 <= b.0 && a.1 <= b.1, "区域顺序错误");
    Ok((a, b))
}

fn check_formula(f: Node) -> Result<()> {
    ensure!(
        matches!(attr(f, "t"), None | Some("normal")) && f.attribute("ref").is_none(),
        "暂不支持移动共享公式或数组公式"
    );
    Ok(())
}

// Text addresses and computed offsets cannot be adjusted by the static A1
// reference parser. Ignore quoted text, including doubled quotes in strings.
fn dynamic_reference(src: &str) -> bool {
    src.split('"').step_by(2).any(|expr| {
        expr.match_indices('(').any(|(index, _)| {
            let function = expr[..index]
                .trim_end()
                .rsplit(|c: char| !c.is_alphanumeric() && c != '_')
                .next()
                .unwrap_or_default();
            function.eq_ignore_ascii_case("INDIRECT") || function.eq_ignore_ascii_case("OFFSET")
        })
    })
}

#[derive(Clone, Copy)]
struct Removed<'a> {
    rows: &'a [usize],
    sheet: &'a str,
}

impl Removed<'_> {
    fn before(self, row: usize) -> usize {
        self.rows.partition_point(|&r| r < row)
    }
    fn index(self, row: usize) -> Option<usize> {
        let n = self.before(row);
        (self.rows.get(n) != Some(&row)).then_some(row - n)
    }
    fn span(self, a: usize, b: usize) -> Result<(usize, usize)> {
        if b < a {
            let (x, y) = self.span(b, a)?;
            return Ok((y, x));
        }
        // A deleted first row maps to the next retained row. The upper bound
        // is exclusive until the final subtraction, even for reversed ranges.
        let lo = a - self.before(a);
        let after = b + 1 - self.before(b + 1);
        ensure!(
            lo < after,
            "第 {} 至 {} 行仍被直接引用，无法安全删除",
            a + 1,
            b + 1
        );
        Ok((lo, after - 1))
    }
    fn formula(self, src: &str, local: bool) -> Result<String> {
        ensure!(!dynamic_reference(src), "含有间接引用，无法安全调整行号");
        if !local && !src.contains('!') {
            return Ok(src.into());
        }
        let refs =
            formula::references(src).map_err(|_| anyhow::anyhow!("存在无法安全移动的公式"))?;
        let mut edits = Vec::new();
        for part in refs {
            if !part
                .sheet
                .as_ref()
                .map_or(local, |name| name.eq_ignore_ascii_case(self.sheet))
            {
                continue;
            }
            let Some(first) = parse_address(part.first) else {
                // Whole-column references remain valid when rows are deleted.
                ensure!(
                    part.second.is_some() && parse_address(&format!("{}1", part.first)).is_some(),
                    "无法移动引用"
                );
                continue;
            };
            let second =
                parse_address(part.second.unwrap_or(part.first)).context("无法解析公式区域")?;
            let (lo, hi) = self.span(first.0, second.0)?;
            for (piece, row) in [(Some(part.first), lo), (part.second, hi)] {
                if let Some(old) = piece {
                    let new = format!(
                        "{}{}",
                        old.trim_end_matches(|c: char| c.is_ascii_digit()),
                        row + 1
                    );
                    if new != old {
                        let idx = old.as_ptr() as usize - src.as_ptr() as usize;
                        edits.push((idx..idx + old.len(), new));
                    }
                }
            }
        }
        patch(src, edits)
    }
    fn workbook(self, pkg: &Package) -> Result<Changes> {
        let xml = pkg.xml(PART)?;
        let doc = Document::parse(&xml)?;
        let root = doc.root_element();
        ensure!(
            !child(root, "workbookProtection")
                .is_some_and(|p| matches!(attr(p, "lockStructure"), Some("1" | "true"))),
            "工作簿结构受保护，无法删除重复行"
        );
        ensure!(
            !pkg.archive()
                .file_names()
                .any(|p| p.starts_with("xl/charts/")
                    || p.starts_with("xl/pivotCache/")
                    || p.starts_with("xl/tables/")
                    || p.starts_with("xl/externalLinks/")),
            "工作簿含图表、数据透视表、结构化表或外部链接，无法安全调整引用"
        );
        let mut edits = vec![];
        for name in root.descendants().filter(|&n| tag(n, "definedName")) {
            let text = name.text().context("命名区域内容为空")?;
            ensure!(text.contains('!'), "无法安全更新命名区域");
            let next = self.formula(text, false).context("无法安全更新命名区域")?;
            if next != text {
                edits.push((name.range(), wrap(name, &esc(&next))));
            }
        }
        let mut changes = Changes::new();
        if !edits.is_empty() {
            changes.insert(PART.into(), patch(&xml, edits)?.into_bytes());
        }
        Ok(changes)
    }
    fn envelope(self, root: Node, extent: Coord) -> Result<Vec<(Range<usize>, String)>> {
        let mut edits = vec![];
        for n in root.children().filter(Node::is_element) {
            let name = n.tag_name().name();
            ensure!(
                matches!(
                    name,
                    "sheetPr"
                        | "dimension"
                        | "sheetViews"
                        | "sheetFormatPr"
                        | "cols"
                        | "sheetData"
                        | "pageMargins"
                        | "pageSetup"
                        | "printOptions"
                        | "headerFooter"
                        | "autoFilter"
                        | "mergeCells"
                        | "sheetCalcPr"
                ),
                "工作表含复杂结构（{name}），无法安全删除行"
            );
            if name == "autoFilter" {
                ensure!(
                    !n.children().any(|n| n.is_element()),
                    "请先清除工作簿中保存的筛选条件"
                );
            }
        }
        for n in root
            .descendants()
            .filter(|&n| tag(n, "autoFilter") || tag(n, "mergeCell"))
        {
            let attr = n.attribute_node("ref").context("区域缺少引用")?;
            let (a, b) = range(attr.value())?;
            if tag(n, "mergeCell") {
                ensure!(
                    self.before(a.0) == self.before(b.0 + 1),
                    "待删除行与合并区域 {} 相交",
                    attr.value()
                );
            } else {
                ensure!(self.index(a.0).is_some(), "不能删除筛选表头");
            }
            let (lo, hi) = self.span(a.0, b.0)?;
            edits.push((
                attr.range_value(),
                format!("{}:{}", address((lo, a.1)), address((hi, b.1))),
            ));
        }
        if let Some(d) = child(root, "dimension").and_then(|n| n.attribute_node("ref")) {
            edits.push((d.range_value(), format!("A1:{}", address(extent))));
        }
        Ok(edits)
    }
    fn row(self, node: Node, r: usize, out_r: usize, local: bool) -> Result<String> {
        let mut edits = vec![];
        if local && let Some(a) = node.attribute_node("r") {
            ensure!(a.value().parse::<usize>()? == r + 1, "工作表行号不一致");
            if out_r != r {
                edits.push((a.range_value(), (out_r + 1).to_string()));
            }
        }
        for c in node.children().filter(|&n| tag(n, "c")) {
            if local && let Some(a) = c.attribute_node("r") {
                let (old, col) = parse_address(a.value()).context("单元格地址无效")?;
                ensure!(old == r, "单元格地址与行号不一致");
                if out_r != r {
                    edits.push((a.range_value(), address((out_r, col))));
                }
            }
            if let Some(f) = child(c, "f") {
                check_formula(f)?;
                let raw = f.text().context("公式内容为空")?;
                let new = self.formula(raw, local).with_context(|| {
                    format!("无法更新 {} 的公式", attr(c, "r").unwrap_or("工作表"))
                })?;
                if raw != new {
                    edits.push((f.range(), wrap(f, &esc(&new))));
                }
                // Original caches can be invalid even for unchanged references
                // (whole-column sums, and indirect dependencies on another sheet).
                if let Some(cache) = child(c, "v") {
                    edits.push((cache.range(), String::new()));
                }
            }
        }
        let base = node.range().start;
        for (span, _) in &mut edits {
            span.start -= base;
            span.end -= base;
        }
        patch(raw(node), edits)
    }
}

struct Rows {
    source: Member,
    entries: Vec<Entry>,
    tail: Tail,
    last_col: usize,
}
impl Rows {
    fn open(pkg: &Package, path: &str, stop: &AtomicBool) -> Result<Self> {
        let source = Member::new(pkg, path)?;
        let (mut scan, _) = Scanner::new(&source)?;
        let mut entries = Vec::new();
        let tail = loop {
            running(stop)?;
            if let Some(tail) = scan.batch(&source, ROWS, &mut entries)? {
                break tail;
            }
        };
        Ok(Self {
            source,
            entries,
            tail,
            last_col: scan.last_col,
        })
    }

    fn stream(
        &self,
        output: &mut dyn Write,
        removed: Option<Removed<'_>>,
        mut rewrite: impl FnMut(Node, usize, usize) -> Result<String>,
        stop: &AtomicBool,
    ) -> Result<()> {
        let envelope = &self.tail.envelope;
        let doc = Document::parse(envelope)?;
        let root = doc.root_element();
        let data = child(root, "sheetData").context("工作表不完整")?;
        let cut = self.tail.data.start as usize;
        let mut head = vec![];
        let mut foot = vec![];
        if let Some(map) = removed {
            let last = self
                .entries
                .iter()
                .rev()
                .find_map(|e| map.index(e.number as usize))
                .unwrap_or_default();
            for (span, value) in map.envelope(root, (last, self.last_col))? {
                if span.end <= cut {
                    head.push((span, value));
                } else {
                    ensure!(span.start >= cut, "工作表布局异常");
                    foot.push((span.start - cut..span.end - cut, value));
                }
            }
        }
        output.write_all(patch(&envelope[..cut], head)?.as_bytes())?;
        let prefix = format!("{}>{}>", opening(root), opening(data));
        let suffix = format!("</{}></{}>", qname(data), qname(root));
        let mut buf = Vec::new();
        let mut pos = self.tail.data.start;
        for entry in &self.entries {
            running(stop)?;
            let r = entry.number as usize;
            let start = entry.start as u64;
            let end = entry.end as u64;
            ensure!(
                pos <= start && start <= end && end <= self.tail.data.end,
                "工作表行索引无效"
            );
            self.copy(pos, start, output, stop)?;
            pos = end;
            let next = removed.map_or(Some(r), |map| map.index(r));
            if (next.is_none() || next == Some(r))
                && self.tail.formula_rows.binary_search(&entry.number).is_err()
            {
                if next.is_some() {
                    self.copy(start, end, output, stop)?;
                }
                continue;
            }
            let len = (end - start) as usize;
            buf.clear();
            buf.extend_from_slice(prefix.as_bytes());
            buf.resize(prefix.len() + len, 0);
            self.source.read_exact_at(&mut buf[prefix.len()..], start)?;
            buf.extend_from_slice(suffix.as_bytes());
            let doc = Document::parse(std::str::from_utf8(&buf)?)?;
            let row = desc(doc.root_element(), "row").context("无法读取工作表行")?;
            if let Some(next) = next {
                output.write_all(rewrite(row, r, next)?.as_bytes())?;
            } else {
                // The removed row may own an array extending over kept rows.
                for f in row.descendants().filter(|&n| tag(n, "f")) {
                    check_formula(f)?;
                }
            }
        }
        self.copy(pos, self.tail.data.end, output, stop)?;
        output.write_all(patch(&envelope[cut..], foot)?.as_bytes())?;
        Ok(())
    }
    fn copy(&self, mut from: u64, to: u64, out: &mut dyn Write, stop: &AtomicBool) -> Result<()> {
        let mut bytes = [0; 8192];
        while from < to {
            running(stop)?;
            let len = ((to - from) as usize).min(bytes.len());
            self.source.read_exact_at(&mut bytes[..len], from)?;
            out.write_all(&bytes[..len])?;
            from += len as u64;
        }
        Ok(())
    }
}

fn recalculate(sheet: &Sheet, row: Node, r: usize, calc: &mut Calc<'_>) -> String {
    let mut columns = BTreeSet::new();
    let mut col = 0;
    for cell in row.children().filter(|&n| tag(n, "c")) {
        col = attr(cell, "r")
            .and_then(parse_address)
            .map_or(col, |at| at.1);
        if child(cell, "f").is_some() {
            columns.insert(col);
        }
        col += 1;
    }
    sheet.render_row(r, Some(row), &columns, &BTreeMap::new(), true, calc)
}

impl Book {
    /// Large pastes are materialized once off the UI thread. Further snapshots
    /// then share the edited worksheet's backing instead of cloning every edit.
    pub(crate) fn compact_split(self, index: usize, stop: &AtomicBool) -> Result<Self> {
        running(stop)?;
        let sheet = &self.sheets[index];
        if sheet.edits.len() < 4096 {
            return Ok(self);
        }
        if sheet.is_csv() {
            return self.compact_csv(stop);
        }
        let bytes = self.bytes()?;
        running(stop)?;
        let mut next = Self::read(Package::workbook(bytes)?)?;
        next.active = self.active;
        next.sheets[index].finish_index(stop)?;
        Ok(next)
    }

    pub(crate) fn remove_xlsx_rows(
        &self,
        index: usize,
        rows: &[usize],
        stop: &AtomicBool,
    ) -> Result<Self> {
        let target = &self.sheets[index];
        let map = Removed {
            rows,
            sheet: &target.name,
        };
        // Materialize pending cells, widths, styles and newly added sheets once.
        let snap;
        let source = if self
            .sheets
            .iter()
            .any(|s| s.edit_count() > 0 || s.base.path.is_empty())
        {
            snap = Book::read(Package::workbook(self.bytes()?)?)?;
            &snap
        } else {
            self
        };
        let pkg = source.pkg.as_ref().context("找不到工作簿")?;
        let changes = map.workbook(pkg)?;
        let mut streams = Streams::new();
        let mut formulas = vec![];
        for (i, s) in source.sheets.iter().enumerate() {
            let path = &s.base.path;
            let data = Rows::open(pkg, path, stop)?;
            let local = i == index;
            if !data.tail.formula_rows.is_empty() {
                formulas.push(i);
            } else if !local {
                continue;
            }
            ensure!(
                !data.tail.layout.readonly,
                "工作表「{}」受保护，无法更新行或公式",
                s.name
            );
            streams.insert(
                path.clone(),
                Box::new(move |out| {
                    data.stream(
                        out,
                        local.then_some(map),
                        |row, r, n| map.row(row, r, n, local),
                        stop,
                    )
                }),
            );
        }
        let mut bytes = Cursor::new(Vec::new());
        pkg.write_to(&mut bytes, changes, streams)?;
        running(stop)?;
        let mut next = Self::read(Package::workbook(bytes.into_inner())?)?;
        // The second pass is needed only for formula sheets. At this point
        // every formula sees the same final coordinates, including other tabs.
        if !formulas.is_empty() {
            let pkg = next.pkg.as_ref().context("找不到新工作簿")?;
            let mut refresh = Streams::new();
            for i in formulas {
                let s = &next.sheets[i];
                let data = Rows::open(pkg, &s.base.path, stop)?;
                if data.tail.formula_rows.is_empty() {
                    continue;
                }
                let mut calc = Calc::workbook(&next, i).cancellable(stop);
                refresh.insert(
                    s.base.path.clone(),
                    Box::new(move |out| {
                        data.stream(
                            out,
                            None,
                            |row, r, _| Ok(recalculate(s, row, r, &mut calc)),
                            stop,
                        )
                    }),
                );
            }
            let mut bytes = Cursor::new(Vec::new());
            pkg.write_to(&mut bytes, Changes::new(), refresh)?;
            next = Self::read(Package::workbook(bytes.into_inner())?)?;
        }
        next.sheets[index].finish_index(stop)?;
        running(stop)?;
        next.sheets[index].rebuild_cache = true;
        next.active = self.active;
        Ok(next)
    }
}
