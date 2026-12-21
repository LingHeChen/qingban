//! Structural commands operate on a snapshot and validate references before
//! exposing the result. Preserve the source archive when a feature is outside
//! this editor's supported A1/reference model.
use super::*;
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
}
impl Move {
    fn index(self, n: usize) -> Result<Option<usize>> {
        if n < self.at {
            return Ok(Some(n));
        }
        if self.action.delete() {
            return Ok((n != self.at).then(|| n - 1));
        }
        ensure!(
            n + 1 < if self.action.row() { ROWS } else { COLS },
            "插入后会超过工作表边界"
        );
        Ok(Some(n + 1))
    }
    fn span(self, a: usize, b: usize) -> Result<Option<(usize, usize)>> {
        if b < a {
            return self.span(b, a).map(|s| s.map(|(a, b)| (b, a)));
        }
        if a == b {
            return Ok(self.index(a)?.map(|a| (a, a)));
        }
        let left = self.index(a)?.unwrap_or(a);
        let right = self.index(b)?.unwrap_or(b - 1);
        Ok(Some((left, right)))
    }
    fn reference(self, first: &str, last: Option<&str>) -> Result<(String, Option<String>)> {
        let whole = parse_address(first).is_none();
        if whole && self.action.row() {
            return Ok((first.to_owned(), last.map(String::from)));
        }
        let coord = |s: &str| {
            if whole {
                parse_address(&format!("{s}1"))
            } else {
                parse_address(s)
            }
        };
        let a = coord(first).context("不支持该引用格式")?;
        let b = coord(last.unwrap_or(first)).context("不支持该区域格式")?;
        let axis = |(r, c): Coord| if self.action.row() { r } else { c };
        let (l, r) = self
            .span(axis(a), axis(b))?
            .context("该行或列仍被公式直接引用，请先调整公式")?;
        let render = |s: &str, (row, col): Coord, k: usize| {
            let (row, col) = if self.action.row() {
                (k, col)
            } else {
                (row, k)
            };
            let prefix = if s.starts_with('$') { "$" } else { "" };
            let suffix = if s.trim_start_matches('$').contains('$') {
                "$"
            } else {
                ""
            };
            if whole {
                format!("{prefix}{}", column(col))
            } else {
                format!("{prefix}{}{suffix}{}", column(col), row + 1)
            }
        };
        Ok((render(first, a, l), last.map(|s| render(s, b, r))))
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
    fn sheet(self, src: &str, target: &str, current: bool) -> Result<String> {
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
                        if let Some((left, right)) = self.span(a, b)? {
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
                let (first, last) = a.value().split_once(':').context("不支持单格区域")?;
                let (left, right) = self.reference(first, Some(last))?;
                let right = right.unwrap();
                ensure!(left != right, "移动后会破坏合并或筛选区域");
                edits.push((a.range_value(), format!("{left}:{right}")));
            }
        }
        let mut extent = (0, 0);
        for row in data.children().filter(|&n| tag(n, "row")) {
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
                        continue;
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
                    extent = (extent.0.max(new.0), extent.1.max(new.1));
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
        let sh = self.sheets.get(i).context("找不到工作表")?;
        ensure!(
            sh.is_csv() || !self.is_large(),
            "分页工作簿暂不支持整行整列增删"
        );
        ensure!(!sh.readonly(), "工作表受保护，无法修改");
        let end = sh.extent();
        let (at, last) = if action.row() {
            (pos.0, end.0)
        } else {
            (pos.1, end.1)
        };
        ensure!(at <= last, "请先选中数据区域内的行或列");
        if sh.is_csv() {
            return self.shift_csv(at, action);
        }
        let mv = Move { action, at };
        let book = Self::read(Package::workbook(self.bytes()?)?)?;
        let pkg = book.pkg.as_ref().context("工作簿数据丢失")?;
        let meta = pkg.xml(PART)?;
        let root = Document::parse(&meta)?;
        ensure!(
            !root.descendants().any(|n| (tag(n, "workbookProtection")
                && matches!(attr(n, "lockStructure"), Some("1" | "true")))
                || tag(n, "definedName")),
            "工作簿受保护或含命名区域，暂不支持行列增删"
        );
        ensure!(
            !pkg.archive()
                .file_names()
                .any(|n| n.starts_with("xl/charts/") || n.starts_with("xl/pivotCache/")),
            "工作簿含图表或数据透视表，无法安全移动引用"
        );
        let mut changes = Changes::new();
        for (j, other) in book.sheets.iter().enumerate() {
            let path = &other.base.path;
            let src = pkg.xml(path)?;
            if i == j || src.contains('!') {
                let next = mv.sheet(&src, &sh.name, i == j)?;
                if src != next {
                    ensure!(!other.readonly(), "引用此表的工作表受保护，无法同步修改");
                    changes.insert(path.clone(), next.into_bytes());
                }
            }
        }
        let mut result = Self::read(Package::workbook(pkg.save(changes)?)?)?;
        for sh in &mut result.sheets {
            sh.rebuild_cache = !sh.readonly();
        }
        Ok(result)
    }
}
