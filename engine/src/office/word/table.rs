//! Structural edits are applied to a private package and reparsed before the
//! undoable replacement. No in-place editing of the source file is involved.
use super::*;
#[derive(Clone, Copy, Debug)]
pub enum TableAction {
    Insert { rows: usize, cols: usize },
    AddRow,
    AddRowAbove,
    AddColumn,
    AddColumnLeft,
    RepeatHeader(bool),
    DeleteRow,
    DeleteColumn,
    Remove,
}
pub(super) fn simple_structure(table: Node, allow_native_merges: bool) -> bool {
    table.parent().is_some_and(|n| tag(n, "body"))
        && !table.descendants().any(|n| {
            n != table
                && n.is_element()
                && match n.tag_name().name() {
                    "gridSpan" | "vMerge" => !allow_native_merges,
                    "hMerge" | "tbl" | "gridBefore" | "gridAfter" | "sdt" | "tblGridChange"
                    | "tblPrChange" | "trPrChange" | "tcPrChange" | "del" | "ins" | "moveTo"
                    | "moveFrom" | "cellIns" | "cellDel" | "cellMerge" => true,
                    _ => false,
                }
        })
}
pub(super) fn ordinary_grid(table: Node) -> Option<[usize; 2]> {
    if !simple_structure(table, false) {
        return None;
    }
    let mut rows = 0;
    let mut width = 0;
    for row in table.children().filter(|&n| tag(n, "tr")) {
        let mut count = 0;
        for cell in row.children().filter(|&n| tag(n, "tc")) {
            if cell.children().filter(|&n| paragraph(n)).count() != 1 {
                return None;
            }
            count += 1;
        }
        if count == 0 || (rows > 0 && count != width) {
            return None;
        }
        rows += 1;
        width = count;
    }
    (rows > 0 && width <= 63).then_some([rows, width])
}
pub(super) fn grid(widths: &[u32]) -> String {
    let mut value = String::from("<w:tblGrid>");
    for w in widths {
        value.push_str(&format!(r#"<w:gridCol w:w="{w}"/>"#));
    }
    value.push_str("</w:tblGrid>");
    value
}
pub(super) fn widths(table: Node, count: usize) -> Vec<u32> {
    if let Some(g) = child(table, "tblGrid") {
        let widths = g
            .children()
            .filter(|&n| tag(n, "gridCol"))
            .map(|n| {
                attr(n, "w")
                    .and_then(|s| s.parse::<u32>().ok())
                    .filter(|n| (1..=31680).contains(n))
            })
            .collect::<Option<Vec<_>>>();
        if let Some(widths) = widths.filter(|v| v.len() == count) {
            return widths;
        }
    }
    vec![9360 / count as u32; count]
}
/// Inserting/deleting a column keeps the total width and the ratios of the
/// untouched columns. Do not replace a narrow numbering column with a wide one.
fn resize(widths: &mut Vec<u32>, column: usize, insert: Option<usize>) {
    let total = widths.iter().map(|&n| f64::from(n)).sum::<f64>();
    if let Some(c) = insert {
        widths.insert(c, widths[column]);
    } else {
        widths.remove(column);
    }
    let scale = total / widths.iter().map(|&n| f64::from(n)).sum::<f64>();
    let mut used = 0;
    let mut pos: f64 = 0.;
    for w in widths {
        pos += scale * f64::from(*w);
        *w = (pos.round() as u32).saturating_sub(used).max(1);
        used += *w;
    }
}
fn styled_cell(width: u32, p: &Paragraph) -> String {
    let align = if p.justified() {
        "both"
    } else {
        match p.style.align {
            Align::Left => "left",
            Align::Right => "right",
            Align::Center => "center",
        }
    };
    let props = run_props(
        None,
        p.style,
        p.style.font.is_some(),
        FontEffects::default(),
    );
    format!(
        r#"<w:tc><w:tcPr><w:tcW w:type="dxa" w:w="{width}"/></w:tcPr><w:p><w:pPr><w:jc w:val="{align}"/>{props}</w:pPr></w:p></w:tc>"#
    )
}
fn cell() -> &'static str {
    r#"<w:tc><w:tcPr><w:tcW w:w="0" w:type="auto"/></w:tcPr><w:p/></w:tc>"#
}
fn row(n: usize) -> String {
    format!("<w:tr>{}</w:tr>", cell().repeat(n))
}
fn blank(rows: usize, cols: usize) -> String {
    let borders = ["top", "bottom", "insideH", "insideV", "left", "right"]
        .into_iter()
        .map(|s| format!(r#"<w:{s} w:val="single" w:sz="5" w:color="B9C8CA"/>"#))
        .collect::<String>();
    format!(
        r#"<w:tbl xmlns:w="{W}"><w:tblPr><w:tblW w:w="5000" w:type="pct"/><w:tblBorders>{borders}</w:tblBorders></w:tblPr>{}{}</w:tbl>"#,
        grid(&vec![9360 / cols as u32; cols]),
        row(cols).repeat(rows)
    )
}

impl Word {
    pub fn table(&mut self, at: usize, action: TableAction) -> Result<usize> {
        let (draft, focus) = self.prepare_table(at, action)?;
        *self = draft;
        Ok(focus)
    }
    pub(super) fn prepare_table(&self, at: usize, action: TableAction) -> Result<(Self, usize)> {
        use TableAction::*;
        let pkg = self.current_package()?;
        let xml = pkg.xml(PART)?;
        let doc = Document::parse(&xml)?;
        let body = child(doc.root_element(), "body").context("没有正文")?;
        let paragraphs: Vec<_> = body_paragraphs(body).collect();
        ensure!(
            paragraphs.len() == self.lines.len(),
            "文档含复杂段落，无法安全调整表格"
        );
        let current = *paragraphs.get(at).context("请选择插入位置")?;
        ensure!(!self.lines[at].toc, "请在目录外编辑表格");
        let mut changes = vec![];
        let focus;
        if let Insert { rows, cols } = action {
            ensure!(
                (1..=2000).contains(&rows)
                    && (1..=63).contains(&cols)
                    && rows * cols <= cells::MAX_CELLS,
                "请分批插入，每张表最多 2,000 行、63 列、50,000 个单元格"
            );
            ensure!(
                current.parent() == Some(body),
                "请先在表格外的正文中放置光标"
            );
            let start = current.range().end;
            let mut new = blank(rows, cols);
            if at + 1 == paragraphs.len() {
                new.push_str("<w:p/>");
            }
            changes.push((start..start, new));
            focus = at + 1;
        } else {
            let tc = current
                .ancestors()
                .find(|&n| tag(n, "tc"))
                .context("请先选择一个单元格")?;
            let tr = tc
                .parent()
                .filter(|&n| tag(n, "tr"))
                .context("不支持嵌套单元格")?;
            let table = tr
                .parent()
                .filter(|&n| tag(n, "tbl"))
                .context("不支持嵌套表格")?;
            ensure!(table.parent() == Some(body), "仅支持正文中的普通表格");
            let first = paragraphs.partition_point(|n| n.range().start < table.range().start);
            let rows: Vec<_> = table.children().filter(|&n| tag(n, "tr")).collect();
            let r = rows.iter().position(|&n| n == tr).context("表格行号无效")?;
            let columns: Vec<_> = tr.children().filter(|&n| tag(n, "tc")).collect();
            let c = columns
                .iter()
                .position(|&n| n == tc)
                .context("表格列号无效")?;
            let count = columns.len();
            ensure!(
                ordinary_grid(table).is_some(),
                "为保留原排版，合并、嵌套或多段落表格仅支持编辑文字"
            );
            if matches!(action, DeleteRow | DeleteColumn | Remove) {
                ensure!(
                    !table.descendants().any(|n| matches!(
                        n.tag_name().name(),
                        "bookmarkStart"
                            | "bookmarkEnd"
                            | "commentRangeStart"
                            | "commentRangeEnd"
                            | "commentReference"
                            | "fldChar"
                            | "sectPr"
                    )),
                    "表格中含有书签、批注或分节标记，请先处理这些内容"
                );
            }
            match action {
                RepeatHeader(enabled) => {
                    ensure!(r == 0, "请在表格首行设置重复标题");
                    let flag = format!(r#"<w:tblHeader w:val="{}"/>"#, enabled as u8);
                    if let Some(pr) = child(tr, "trPr") {
                        if let Some(old) = child(pr, "tblHeader") {
                            changes.push((old.range(), flag));
                        } else {
                            changes
                                .push((pr.range(), wrap(pr, &format!("{}{flag}", contents(pr)))));
                        }
                    } else {
                        let start = columns[0].range().start;
                        changes.push((start..start, format!("<w:trPr>{flag}</w:trPr>")));
                    }
                    focus = at;
                }
                AddRow | AddRowAbove => {
                    let below = matches!(action, AddRow);
                    let start = if below {
                        tr.range().end
                    } else {
                        tr.range().start
                    };
                    let mut added = String::from("<w:tr>");
                    for (col, w) in widths(table, count).into_iter().enumerate() {
                        let src = self
                            .lines
                            .get(first + r * count + col)
                            .context("表格行号无效")?;
                        added.push_str(&styled_cell(w, src));
                    }
                    added.push_str("</w:tr>");
                    changes.push((start..start, added));
                    focus = first + (r + usize::from(below)) * count + c;
                }
                DeleteRow => {
                    ensure!(rows.len() > 1, "仅剩一行，请使用删除表格");
                    changes.push((tr.range(), String::new()));
                    focus = first + r.min(rows.len() - 2) * count + c;
                }
                AddColumn | AddColumnLeft | DeleteColumn => {
                    let insert = match action {
                        AddColumn => Some(c + 1),
                        AddColumnLeft => Some(c),
                        _ => None,
                    };
                    ensure!(insert.is_some() || count > 1, "仅剩一列，请使用删除表格");
                    ensure!(insert.is_none() || count < 63, "无法再增加列");
                    let mut sizes = widths(table, count);
                    resize(&mut sizes, c, insert);
                    let n = sizes.len();
                    let total = sizes.iter().map(|&w| u64::from(w)).sum::<u64>();
                    for (row_index, row) in rows.into_iter().enumerate() {
                        for (j, t) in row.children().filter(|&n| tag(n, "tc")).enumerate() {
                            if j == c {
                                if let Some(col) = insert {
                                    let start = if col == c {
                                        t.range().start
                                    } else {
                                        t.range().end
                                    };
                                    let src = self
                                        .lines
                                        .get(first + row_index * count + c)
                                        .context("表格列号无效")?;
                                    changes.push((start..start, styled_cell(sizes[col], src)));
                                } else {
                                    changes.push((t.range(), String::new()));
                                    continue;
                                }
                            }
                            let col = if let Some(col) = insert {
                                j + usize::from(j >= col)
                            } else {
                                j - usize::from(j > c)
                            };
                            if let Some(w) = child(t, "tcPr").and_then(|pr| child(pr, "tcW")) {
                                let width = sizes[col];
                                let value = match attr(w, "type") {
                                    Some("pct") => format!(
                                        r#"<w:tcW w:type="pct" w:w="{}"/>"#,
                                        u64::from(width) * 5000 / total
                                    ),
                                    Some("auto" | "nil") => continue,
                                    _ => format!(r#"<w:tcW w:type="dxa" w:w="{width}"/>"#),
                                };
                                changes.push((w.range(), value));
                            }
                        }
                    }
                    if let Some(g) = child(table, "tblGrid") {
                        changes.push((g.range(), grid(&sizes)));
                    }
                    focus = first + r * n + insert.unwrap_or(c.min(n - 1));
                }
                Remove => {
                    changes.push((table.range(), "<w:p/>".into()));
                    focus = first;
                }
                Insert { .. } => unreachable!(),
            }
        }
        let xml = patch(&xml, changes)?;
        let data = pkg.save(Changes::from([(PART.into(), xml.into_bytes())]))?;
        let updated = Self::read(Package::new(data)?)?;
        ensure!(focus < updated.lines.len(), "表格写入失败，已保留原文档");
        Ok((updated, focus))
    }
}
