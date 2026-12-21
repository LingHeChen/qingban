//! Structural edits are applied to a private package and reparsed before the
//! undoable replacement. No in-place editing of the source file is involved.
use super::*;
#[derive(Clone, Copy, Debug)]
pub enum TableAction {
    Insert { rows: usize, cols: usize },
    AddRow,
    AddColumn,
    DeleteRow,
    DeleteColumn,
    Remove,
}
fn grid(n: usize) -> String {
    let w = 9360 / n;
    format!(
        "<w:tblGrid>{}</w:tblGrid>",
        format!(r#"<w:gridCol w:w="{w}"/>"#).repeat(n)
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
        grid(cols),
        row(cols).repeat(rows)
    )
}

impl Word {
    pub fn table(&mut self, at: usize, action: TableAction) -> Result<usize> {
        use TableAction::*;
        let pkg = Package::new(self.bytes()?)?;
        let xml = pkg.xml(PART)?;
        let doc = Document::parse(&xml)?;
        let body = child(doc.root_element(), "body").context("没有正文")?;
        let paragraphs: Vec<_> = body.descendants().filter(|&n| paragraph(n)).collect();
        ensure!(
            paragraphs.len() == self.lines.len(),
            "文档含复杂段落，无法安全调整表格"
        );
        let current = *paragraphs.get(at).context("请选择插入位置")?;
        let mut changes = vec![];
        let focus;
        if let Insert { rows, cols } = action {
            ensure!(
                (1..=50).contains(&rows) && (1..=20).contains(&cols),
                "请选择 1–50 行和 1–20 列"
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
                !table.descendants().any(|n| n != table
                    && n.is_element()
                    && matches!(
                        n.tag_name().name(),
                        "gridSpan"
                            | "vMerge"
                            | "hMerge"
                            | "tbl"
                            | "gridBefore"
                            | "gridAfter"
                            | "sdt"
                            | "del"
                            | "ins"
                    ))
                    && rows
                        .iter()
                        .all(|row| row.children().filter(|&n| tag(n, "tc")).count() == count)
                    && table.descendants().filter(|&n| tag(n, "tc")).all(|n| n
                        .children()
                        .filter(|&n| paragraph(n))
                        .count()
                        == 1),
                "为保留原排版，合并、嵌套或多段落表格仅支持编辑文字"
            );
            match action {
                AddRow => {
                    let start = tr.range().end;
                    changes.push((start..start, row(count)));
                    focus = first + (r + 1) * count + c;
                }
                DeleteRow => {
                    ensure!(rows.len() > 1, "仅剩一行，请使用删除表格");
                    changes.push((tr.range(), String::new()));
                    focus = first + r.min(rows.len() - 2) * count + c;
                }
                AddColumn | DeleteColumn => {
                    let add = matches!(action, AddColumn);
                    ensure!(add || count > 1, "仅剩一列，请使用删除表格");
                    ensure!(!add || count < 63, "无法再增加列");
                    let n = if add { count + 1 } else { count - 1 };
                    for row in rows {
                        let target = row.children().filter(|&n| tag(n, "tc")).nth(c).unwrap();
                        if add {
                            let start = target.range().end;
                            changes.push((start..start, cell().into()));
                        } else {
                            changes.push((target.range(), String::new()));
                        }
                        for t in row.children().filter(|&n| tag(n, "tc")) {
                            if (add || t != target)
                                && let Some(w) = child(t, "tcPr").and_then(|p| child(p, "tcW"))
                            {
                                changes.push((
                                    w.range(),
                                    format!(r#"<w:tcW w:type="dxa" w:w="{}"/>"#, 9360 / n),
                                ));
                            }
                        }
                    }
                    if let Some(g) = child(table, "tblGrid") {
                        changes.push((g.range(), grid(n)));
                    }
                    focus = first + r * n + if add { c + 1 } else { c.min(n - 1) };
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
        *self = updated;
        Ok(focus)
    }
}
