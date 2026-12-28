//! Structural commands operate on a snapshot and validate references before
//! exposing the result. Preserve the source archive when a feature is outside
//! this editor's supported A1/reference model.
use super::*;
use std::sync::atomic::Ordering::Relaxed;

mod ranges;
mod stream;

#[derive(Clone, Copy, Debug)]
pub enum Shift {
    InsertRow,
    DeleteRow,
    InsertCol,
    DeleteCol,
}
impl Shift {
    pub(super) fn row(self) -> bool {
        matches!(self, Self::InsertRow | Self::DeleteRow)
    }
    pub(super) fn delete(self) -> bool {
        matches!(self, Self::DeleteRow | Self::DeleteCol)
    }
}
#[derive(Clone, Copy)]
struct Move {
    action: Shift,
    at: usize,
    count: usize,
}
impl Move {
    fn index(self, n: usize) -> Result<Option<usize>> {
        if n < self.at {
            return Ok(Some(n));
        }
        if self.action.delete() {
            return Ok((n >= self.at + self.count).then(|| n - self.count));
        }
        ensure!(
            n + self.count < if self.action.row() { ROWS } else { COLS },
            "插入后会超过工作表边界"
        );
        Ok(Some(n + self.count))
    }
    fn span(self, a: usize, b: usize) -> Result<Option<(usize, usize)>> {
        if b < a {
            return self.span(b, a).map(|s| s.map(|(a, b)| (b, a)));
        }
        // Keep only the surviving portion of a reference. If the entire
        // reference disappears, the caller decides whether it can be removed.
        Ok(match (self.index(a)?, self.index(b)?) {
            (None, None) => None,
            (Some(left), None) => Some((left, self.at - 1)),
            (None, Some(right)) => Some((self.at, right)),
            (Some(left), Some(right)) => Some((left, right)),
        })
    }
    fn reference(self, first: &str, last: Option<&str>) -> Result<(String, Option<String>)> {
        let value = if let Some(end) = last {
            Cow::Owned(format!("{first}:{end}"))
        } else {
            Cow::Borrowed(first)
        };
        let next = self
            .area(&value)?
            .context("该行或列仍被公式直接引用，请先调整公式")?;
        match next.split_once(':') {
            Some((a, b)) => Ok((a.into(), Some(b.into()))),
            None => Ok((next, None)),
        }
    }
    fn formula(self, raw: &str, target: &str, current: bool) -> Result<String> {
        let refs = super::super::formula::references(raw)
            .map_err(|_| anyhow::anyhow!("存在无法安全移动的公式，行列未更改"))?;
        let mut edits = vec![];
        for t in refs {
            if !t
                .sheet
                .as_ref()
                .map_or(current, |n| n.eq_ignore_ascii_case(target))
            {
                continue;
            }
            let (a, b) = self.reference(t.first, t.second)?;
            for (source, new) in [(Some(t.first), Some(a)), (t.second, b)] {
                if let (Some(source), Some(new)) = (source, new)
                    && source != new
                {
                    let pos = source.as_ptr() as usize - raw.as_ptr() as usize;
                    edits.push((pos..pos + source.len(), new));
                }
            }
        }
        patch(raw, edits)
    }
    fn row(
        self,
        row: Node,
        target: &str,
        current: bool,
        extent: &mut Coord,
        edits: &mut Vec<(Range<usize>, String)>,
    ) -> Result<()> {
        if current {
            let a = row.attribute_node("r").context("工作表缺少行编号")?;
            let r = a
                .value()
                .parse::<usize>()?
                .checked_sub(1)
                .context("行号无效")?;
            if self.action.row() {
                let Some(index) = self.index(r)? else {
                    edits.push((row.range(), String::new()));
                    return Ok(());
                };
                if index != r {
                    edits.push((a.range_value(), (index + 1).to_string()));
                }
            } else if let Some(spans) = row.attribute_node("spans") {
                edits.push((spans.range(), String::new()));
            }
        }
        for cell in row.children().filter(|&n| tag(n, "c")) {
            if current {
                let a = cell.attribute_node("r").context("工作表缺少单元格地址")?;
                let (r, c) = parse_address(a.value()).context("单元格地址无效")?;
                let Some(n) = self.index(if self.action.row() { r } else { c })? else {
                    edits.push((cell.range(), String::new()));
                    continue;
                };
                let new = if self.action.row() { (n, c) } else { (r, n) };
                *extent = (extent.0.max(new.0), extent.1.max(new.1));
                if new != (r, c) {
                    edits.push((a.range_value(), address(new)));
                }
            }
            if let Some(f) = child(cell, "f") {
                ensure!(
                    matches!(attr(f, "t"), None | Some("normal")),
                    "共享或数组公式暂不支持调整行列"
                );
                let text = f.text().context("公式内容为空")?;
                let next = self.formula(text, target, current)?;
                if next != text {
                    edits.push((f.range(), wrap(f, &esc(&next))));
                }
            }
        }
        Ok(())
    }
    fn sheet(self, src: &str, target: &str, current: bool, mut extent: Coord) -> Result<String> {
        let doc = Document::parse(src)?;
        let root = doc.root_element();
        let mut edits = vec![];
        let data = child(root, "sheetData").context("工作表内容缺失")?;
        if current {
            for element in root.children().filter(Node::is_element) {
                let name = element.tag_name().name();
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
                            | "conditionalFormatting"
                            | "dataValidations"
                    ),
                    "工作表含复杂结构（{name}），无法安全增删行列"
                );
                if name == "autoFilter" && element.children().any(|c| c.is_element()) {
                    bail!("工作表含已保存的筛选规则，请先清除");
                }
                if name == "cols" && !self.action.row() {
                    for col in element.children().filter(|&c| tag(c, "col")) {
                        let n = |key| attr(col, key)?.parse::<usize>().ok()?.checked_sub(1);
                        let a = n("min").context("列宽信息无效")?;
                        let b = n("max").context("列宽信息无效")?;
                        if let Some((left, right)) = self.bounded_span(a, b)? {
                            let start = replace_attrs(
                                col,
                                &[
                                    ("min", (left + 1).to_string()),
                                    ("max", (right + 1).to_string()),
                                ],
                            );
                            edits.push((col.range(), format!("{start}/>")));
                        } else {
                            edits.push((col.range(), String::new()));
                        }
                    }
                }
            }
            for node in root
                .descendants()
                .filter(|&n| tag(n, "autoFilter") || tag(n, "mergeCell"))
            {
                let a = node.attribute_node("ref").context("区域缺少引用")?;
                let next = self
                    .area(a.value())?
                    .context("所选区域仍被合并或筛选区域引用")?;
                let (first, last) = next.split_once(':').context("不支持单格区域")?;
                let start = parse_address(first).context("合并或筛选区域起点无效")?;
                let end = parse_address(last).context("合并或筛选区域终点无效")?;
                ensure!(start != end, "移动后会破坏合并或筛选区域");
                if next != a.value() {
                    edits.push((a.range_value(), next));
                }
            }
        }
        self.rules(root, current, target, &mut edits)?;
        for row in data.children().filter(|&n| tag(n, "row")) {
            self.row(row, target, current, &mut extent, &mut edits)?;
        }
        if current && let Some(dim) = child(root, "dimension").and_then(|n| n.attribute_node("ref"))
        {
            edits.push((dim.range_value(), format!("A1:{}", address(extent))));
        }
        patch(src, edits)
    }
}

impl Book {
    /// Return a validated snapshot. No partial edit is committed when an
    /// unrelated sheet has an unsafe reference into the one being changed.
    pub fn shifted(&self, i: usize, pos: Coord, action: Shift) -> Result<Self> {
        self.shifted_with_cancel(i, pos, action, &AtomicBool::new(false))
    }

    pub fn shifted_with_cancel(
        &self,
        i: usize,
        pos: Coord,
        action: Shift,
        stop: &AtomicBool,
    ) -> Result<Self> {
        self.shifted_range(i, (pos, pos), action, stop)
    }

    /// A contiguous selection changes the sheet in one pass. Never repeat the
    /// single-row workflow or expose intermediate states to the undo history.
    pub fn shifted_range(
        &self,
        i: usize,
        range: (Coord, Coord),
        action: Shift,
        stop: &AtomicBool,
    ) -> Result<Self> {
        let check = || {
            ensure!(!stop.load(Relaxed), "已取消行列调整");
            Ok::<_, anyhow::Error>(())
        };
        check()?;
        let sh = self.sheets.get(i).context("找不到工作表")?;
        sh.finish_index(stop)?;
        check()?;
        ensure!(!sh.readonly(), "工作表受保护，无法修改");
        let end = sh.extent();
        let ((r1, c1), (r2, c2)) = range;
        let (a, b, last, limit) = if action.row() {
            (r1, r2, end.0, ROWS)
        } else {
            (c1, c2, end.1, COLS)
        };
        let at = a.min(b);
        ensure!(at <= last && a.max(b) < limit, "请先选中数据区域内的行或列");
        let count = a.abs_diff(b) + 1;
        ensure!(
            action.delete() || last + count < limit,
            "插入后会超过工作表边界"
        );
        if sh.is_csv() {
            return self.shift_csv(at, count, action, stop);
        }
        let mv = Move { action, at, count };
        let pkg = self.tab_source()?;
        check()?;
        // Reuse the immutable row index when no staged changes had to be flushed.
        let snapshot;
        let book = if self.uses_original_parts() {
            self
        } else {
            snapshot = Self::read_directory(pkg.clone(), &LoadProgress::default())?;
            &snapshot
        };
        let meta = pkg.xml(PART)?;
        let root = Document::parse(&meta)?;
        ensure!(
            !root.descendants().any(|n| tag(n, "workbookProtection")
                && matches!(attr(n, "lockStructure"), Some("1" | "true" | "on"))),
            "工作簿受保护，无法调整行列"
        );
        ensure!(
            !pkg.archive()
                .file_names()
                .any(|n| n.starts_with("xl/charts/") || n.starts_with("xl/pivotCache/")),
            "工作簿含图表或数据透视表，无法安全移动引用"
        );
        let mut changes = Changes::new();
        let names = mv.names(root.root_element(), &sh.name)?;
        if !names.is_empty() {
            changes.insert(PART.to_owned(), patch(&meta, names)?.into_bytes());
        }
        let mut streams = Streams::new();
        let mut refresh = BTreeSet::new();
        for (j, other) in book.sheets.iter().enumerate() {
            check()?;
            let path = &other.base.path;
            let current = i == j;
            if other.paged() {
                if !current && !tabs::needs_scan(&pkg, path, stop)? {
                    continue;
                }
                other.finish_index(stop)?;
                check()?;
                let page = other.load()?.paged.as_ref().context("无法读取分页索引")?;
                let tail = page.tail.get().context("工作表索引不完整")?;
                if !current && tail.formula_rows.is_empty() && !tail.envelope.contains(['!', '&']) {
                    continue;
                }
                if !tail.formula_rows.is_empty() {
                    refresh.insert(j);
                }
                let name = &sh.name;
                streams.insert(
                    path.clone(),
                    Box::new(move |w| {
                        mv.stream(page, name, current, stop, w)
                            .with_context(|| format!("无法调整工作表「{}」", other.name))
                    }),
                );
            } else {
                let src = pkg.xml(path)?;
                if current || src.contains('!') || src.contains("&#") {
                    let next = mv.sheet(&src, &sh.name, current, (0, 0))?;
                    if src != next {
                        ensure!(!other.readonly(), "引用此表的工作表受保护，无法同步修改");
                        changes.insert(path.clone(), next.into_bytes());
                        refresh.insert(j);
                    }
                }
            }
        }
        check()?;
        let mut file = tempfile::tempfile()?;
        pkg.write_to(&mut file, changes, streams)?;
        check()?;
        let mut result = Self::read(Package::workbook_snapshot(file)?)?;
        ensure!(
            result.sheets.len() == book.sheets.len(),
            "工作表数量校验失败，原工作簿已保留"
        );
        result.active = self.active;
        for (j, other) in result.sheets.iter_mut().enumerate() {
            if j == i || !other.paged() || refresh.contains(&j) {
                other.finish_index(stop)?;
                check()?;
                // A numeric/text-only page has no formula cache to refresh.
                // Keep its staged member available for a raw ZIP copy, even on
                // the next structural command. Deleted formulas still need to
                // invalidate the dependency chain, hence checking the source.
                let formulas = refresh.contains(&j)
                    || !other.paged()
                        && other
                            .data()
                            .cells
                            .values()
                            .any(|c| !c.literal && c.input.starts_with('='));
                other.rebuild_cache = formulas && !other.readonly();
            }
        }
        Ok(result)
    }
}
