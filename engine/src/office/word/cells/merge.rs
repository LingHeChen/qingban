//! Native rectangular merges keep the grid and move the original paragraphs,
//! including run formatting, in row order. Only the affected cells are replaced.
use super::*;

const UNSAFE: &str = "表格含有复杂结构或修订，无法安全合并或拆分，已保留原内容";
const TARGET: &str = "请选择相邻的普通单元格";
const SPLIT: &str = "请先选中要拆分的合并单元格";

struct Cell<'a> {
    node: Node<'a, 'a>,
    cols: Range<usize>,
    lines: Range<usize>,
    // None is a normal cell, Some(true) starts a native vertical merge.
    vertical: Option<bool>,
}
type Row<'a> = Vec<Cell<'a>>;

fn grid<'a>(table: Node<'a, 'a>, first: usize) -> Result<Vec<Row<'a>>> {
    ensure!(
        table::simple_structure(table, true)
            && table.lookup_namespace_uri(Some("w")) == Some(W)
            && !table.descendants().any(|n| n != table
                && n.is_element()
                && matches!(
                    n.tag_name().name(),
                    "bookmarkStart"
                        | "bookmarkEnd"
                        | "commentRangeStart"
                        | "commentRangeEnd"
                        | "fldChar"
                        | "sectPr"
                )),
        "{UNSAFE}"
    );
    let mut rows: Vec<Row<'_>> = vec![];
    let mut cursor = first;
    for tr in table.children().filter(|&n| tag(n, "tr")) {
        let mut col = 0;
        let mut row = vec![];
        for tc in tr.children().filter(|&n| tag(n, "tc")) {
            let pr = child(tc, "tcPr");
            let prop = |key| pr.and_then(|n| child(n, key));
            let width = match prop("gridSpan") {
                None => 1,
                Some(n) => attr(n, "val")
                    .and_then(|v| v.parse::<usize>().ok())
                    .context(UNSAFE)?,
            };
            ensure!((1..=63).contains(&width) && col + width <= 63, "{UNSAFE}");
            let vertical = match prop("vMerge").map(|v| attr(v, "val")) {
                None => None,
                Some(Some("restart")) => Some(true),
                Some(None | Some("continue")) => Some(false),
                _ => bail!("{UNSAFE}"),
            };
            let cols = col..col + width;
            if vertical == Some(false) {
                ensure!(
                    rows.last()
                        .is_some_and(|r| r.iter().any(|c| c.cols == cols && c.vertical.is_some())),
                    "{UNSAFE}"
                );
            }
            ensure!(
                tc.children()
                    .filter(Node::is_element)
                    .all(|n| tag(n, "tcPr") || tag(n, "p")),
                "{UNSAFE}"
            );
            let count = tc.children().filter(|&n| tag(n, "p")).count();
            ensure!(count > 0, "{UNSAFE}");
            row.push(Cell {
                node: tc,
                cols,
                lines: cursor..cursor + count,
                vertical,
            });
            col += width;
            cursor += count;
            ensure!(cursor - first <= MAX_CELLS, "{LARGE}");
        }
        ensure!(
            col > 0
                && rows
                    .first()
                    .is_none_or(|r| r.last().unwrap().cols.end == col),
            "{UNSAFE}"
        );
        rows.push(row);
    }
    Ok(rows)
}

fn target(
    rows: &[Row<'_>],
    at: usize,
    selection: Option<CellRange>,
) -> Result<(Range<usize>, Range<usize>)> {
    let r = rows.partition_point(|r| r.last().unwrap().lines.end <= at);
    let cell = rows
        .get(r)
        .and_then(|r| r.iter().find(|c| c.lines.contains(&at)))
        .context(UNSAFE)?;
    let x = cell.cols.start;
    if let Some(range) = selection {
        ensure!(range.rows * range.cols > 1, "{TARGET}");
        ensure!(range.rows <= 256, "请一次合并不超过 256 行");
        return Ok((r..r + range.rows, x..x + range.cols));
    }
    let above = |r: usize| {
        rows.get(r).is_some_and(|row| {
            row.iter()
                .any(|c| c.cols == cell.cols && c.vertical == Some(false))
        })
    };
    let mut top = r;
    while top > 0 && above(top) {
        top -= 1;
    }
    let mut end = r + 1;
    while above(end) {
        end += 1;
    }
    ensure!(end - top > 1 || cell.cols.len() > 1, "{SPLIT}");
    ensure!((end - top) * cell.cols.len() <= MAX_CELLS, "{LARGE}");
    Ok((top..end, cell.cols.clone()))
}

pub(super) fn merged_nodes<'a>(nodes: &[Node<'a, 'a>], at: usize) -> Result<Vec<Node<'a, 'a>>> {
    let table = nodes
        .get(at)
        .and_then(|p| p.ancestors().find(|&n| tag(n, "tbl")))
        .context(SPLIT)?;
    let first = nodes.partition_point(|n| n.range().start < table.range().start);
    let rows = grid(table, first)?;
    let (ys, xs) = target(&rows, at, None)?;
    rows[ys]
        .iter()
        .map(|row| {
            row.iter()
                .find(|c| c.cols == xs)
                .map(|c| c.node)
                .context(UNSAFE)
        })
        .collect()
}

fn properties(
    tc: Node,
    widths: &[u32],
    cols: Range<usize>,
    vertical: Option<bool>,
) -> Result<String> {
    let pr = child(tc, "tcPr");
    let sum = widths[cols.clone()].iter().sum::<u32>();
    let pct = pr
        .and_then(|p| child(p, "tcW"))
        .and_then(|n| attr(n, "type"))
        == Some("pct");
    let (width, kind) = if pct {
        let total = u64::from(widths.iter().sum::<u32>());
        ((u64::from(sum) * 5000 + total / 2) / total, "pct")
    } else {
        (u64::from(sum), "dxa")
    };
    let span = if cols.len() > 1 {
        format!(r#"<w:gridSpan w:val="{}"/>"#, cols.len())
    } else {
        String::new()
    };
    let v = match vertical {
        None => "",
        Some(true) => r#"<w:vMerge w:val="restart"/>"#,
        Some(false) => "<w:vMerge/>",
    };
    appearance::merge(
        pr,
        "tcPr",
        appearance::PROPERTIES,
        vec![
            ("tcW", format!(r#"<w:tcW w:w="{width}" w:type="{kind}"/>"#)),
            ("gridSpan", span),
            ("vMerge", v.to_owned()),
        ],
    )
}
impl Word {
    // Another area of the same table can still be selected after a merge.
    // Preserve the compact, constant-stride CellRange when each selected row
    // maps to consecutive single-paragraph cells on the same logical columns.
    pub(super) fn unmerged_range(&self, top: usize, bottom: usize) -> Result<CellRange> {
        let a = self.lines.get(top).context(TARGET)?;
        let b = self.lines.get(bottom).context(TARGET)?;
        ensure!(a.same_table(b), "{TARGET}");
        let x = a.plain_column().context(TARGET)?;
        let y = b.plain_column().context(TARGET)?;
        let cols = x.abs_diff(y) + 1;
        let back = x.saturating_sub(y);
        let first = top.checked_sub(back).context(TARGET)?;
        let end = bottom + back;
        ensure!(end - first < MAX_CELLS, "{LARGE}");
        let span = self.lines.get(first..=end).context(TARGET)?;
        ensure!(
            span[0].cell.map(|c| c.row) == a.cell.map(|c| c.row)
                && span.last().unwrap().cell.map(|c| c.row) == b.cell.map(|c| c.row),
            "{TARGET}"
        );
        let mut range = CellRange {
            first,
            rows: 0,
            cols,
            stride: cols,
        };
        let mut offset = first;
        let left = x.min(y);
        for row in span.chunk_by(|a, b| a.cell.map(|c| c.row) == b.cell.map(|c| c.row)) {
            let start = row
                .iter()
                .position(|p| p.plain_column() == Some(left))
                .context(TARGET)?;
            let row_start = offset + start;
            if range.rows == 1 {
                range.stride = row_start - first;
            }
            ensure!(
                range.stride >= cols && row_start == first + range.rows * range.stride,
                "{TARGET}"
            );
            for (j, p) in row
                .get(start..start + cols)
                .context(TARGET)?
                .iter()
                .enumerate()
            {
                let k = row_start + j;
                ensure!(
                    p.same_table(a)
                        && p.plain_column() == Some(left + j)
                        && (k == 0 || self.lines[k - 1].cell != p.cell)
                        && self.lines.get(k + 1).and_then(|v| v.cell) != p.cell,
                    "{TARGET}"
                );
            }
            range.rows += 1;
            offset += row.len();
        }
        ensure!(
            first + (range.rows - 1) * range.stride + cols - 1 == end,
            "{TARGET}"
        );
        Ok(range)
    }
    pub fn merge_cells(&mut self, range: CellRange) -> Result<usize> {
        range.check_editable(self)?;
        self.reshape_cells(range.first, Some(range))
    }
    pub fn split_cell(&mut self, at: usize) -> Result<usize> {
        self.reshape_cells(at, None)
    }
    fn reshape_cells(&mut self, at: usize, selection: Option<CellRange>) -> Result<usize> {
        let pkg = self.current_package()?;
        let xml = pkg.xml(PART)?;
        let doc = Document::parse(&xml)?;
        let body = child(doc.root_element(), "body").context(UNSAFE)?;
        let nodes = body_paragraphs(body).collect::<Vec<_>>();
        ensure!(nodes.len() == self.lines.len(), "{UNSAFE}");
        let table = nodes
            .get(at)
            .and_then(|p| p.ancestors().find(|&n| tag(n, "tbl")))
            .context(SPLIT)?;
        let start = nodes.partition_point(|n| n.range().start < table.range().start);
        let rows = grid(table, start)?;
        let (ys, xs) = target(&rows, at, selection)?;
        let cols = rows[0].last().unwrap().cols.end;
        ensure!(ys.end <= rows.len() && xs.end <= cols, "{TARGET}");
        let widths = table::widths(table, cols);
        let mut edits = vec![];
        if let Some(grid) = child(table, "tblGrid") {
            ensure!(
                grid.children().filter(|&n| tag(n, "gridCol")).count() == cols,
                "{UNSAFE}"
            );
        } else {
            let pos = child(table, "tr").context(UNSAFE)?.range().start;
            edits.push((pos..pos, table::grid(&widths)));
        }
        let mut sources = vec![];
        let mut paragraphs = vec![];
        let mut header = None;
        for (i, row) in rows[ys.clone()].iter().enumerate() {
            let left = row.partition_point(|c| c.cols.start < xs.start);
            let count = if selection.is_some() { xs.len() } else { 1 };
            let block = row.get(left..left + count).context(TARGET)?;
            ensure!(
                block[0].cols.start == xs.start && block.last().unwrap().cols.end == xs.end,
                "{TARGET}"
            );
            let is_header = block[0]
                .node
                .parent()
                .and_then(|r| child(r, "trPr"))
                .and_then(|p| child(p, "tblHeader"))
                .is_some_and(enabled);
            ensure!(
                *header.get_or_insert(is_header) == is_header,
                "请分开处理重复标题和正文行"
            );
            for (j, c) in block.iter().enumerate() {
                if let Some(r) = selection {
                    ensure!(
                        c.vertical.is_none()
                            && c.lines.len() == 1
                            && c.lines.start == r.first + i * r.stride + j,
                        "{TARGET}"
                    );
                }
                ensure!(
                    c.node.lookup_namespace_uri(Some("w")) == Some(W)
                        && c.node.children().filter(|&n| tag(n, "tcPr")).count() <= 1,
                    "{UNSAFE}"
                );
                for p in c.lines.clone() {
                    ensure!(
                        nodes.get(p).and_then(Node::parent) == Some(c.node)
                            && self.lines[p].editable_cell(),
                        "{UNSAFE}"
                    );
                    if selection.is_some() || i == 0 {
                        paragraphs.push(p);
                    } else {
                        ensure!(
                            c.lines.len() == 1
                                && self.lines[p].text.is_empty()
                                && !nodes[p].descendants().any(|n| tag(n, "sym")),
                            "合并区域内有隐藏内容，已保留原表格"
                        );
                    }
                }
            }
            sources.push(block);
        }
        if selection.is_some() {
            // Keep interior blanks for a round trip. A large empty selection
            // should not create hundreds of empty lines in the visible cell.
            while paragraphs.len() > 1
                && paragraphs.last().is_some_and(|&p| {
                    nodes[p].attributes().len() == 0 && !nodes[p].children().any(|n| n.is_element())
                })
            {
                paragraphs.pop();
            }
        }
        let focus = paragraphs[0];
        let mut expected = Vec::with_capacity(nodes.len());
        let mut cursor = 0;
        let mut content = paragraphs.into_iter().peekable();
        for (y, block) in sources.iter().enumerate() {
            let cell = &block[0];
            let last = block.last().unwrap();
            expected.extend((cursor..cell.lines.start).map(Some));
            cursor = last.lines.end;
            let mut replacement = String::new();
            let count = if selection.is_some() { 1 } else { xs.len() };
            for j in 0..count {
                let vertical = (selection.is_some() && ys.len() > 1).then_some(y == 0);
                let columns = if selection.is_some() {
                    xs.clone()
                } else {
                    xs.start + j..xs.start + j + 1
                };
                let mut value = properties(cell.node, &widths, columns, vertical)?;
                let take_rest = selection.is_some() || (y + 1 == ys.len() && j + 1 == count);
                if content.peek().is_none() {
                    expected.push(None);
                    value.push_str("<w:p/>");
                } else {
                    for p in content.by_ref() {
                        expected.push(Some(p));
                        value.push_str(raw(nodes[p]));
                        if !take_rest {
                            break;
                        }
                    }
                }
                if j == 0 {
                    replacement.push_str(&wrap(cell.node, &value));
                } else {
                    replacement.push_str(&format!("<w:tc>{value}</w:tc>"));
                }
                ensure!(replacement.len() <= MAX_BYTES, "{LARGE}");
            }
            edits.push((cell.node.range(), replacement));
            for c in &block[1..] {
                edits.push((c.node.range(), String::new()));
            }
        }
        expected.extend((cursor..nodes.len()).map(Some));
        let changed = patch(&xml, edits)?;
        let next = Self::read(Package::new(
            pkg.save(Changes::from([(PART.into(), changed.into_bytes())]))?,
        )?)?;
        ensure!(
            content.next().is_none()
                && expected.len() == next.lines.len()
                && next.lines[focus].merged_cell() == selection.is_some()
                && next
                    .lines
                    .iter()
                    .zip(expected)
                    .all(|(p, origin)| origin.map_or_else(
                        || p.text.is_empty() && p.cell.is_some(),
                        |i| self.lines[i].text == p.text
                            && self.lines[i].images.len() == p.images.len()
                            && self.lines[i].cell.is_some() == p.cell.is_some()
                    )),
            "调整会改变表格内容，已保留原表格"
        );
        *self = next;
        Ok(focus)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;

    #[test]
    fn word_cells_merged_native_reopen_split_restores_rectangles_and_formatted_paragraphs()
    -> Result<()> {
        let mut d = Word::read(Package::new(Kind::Word.template().to_vec())?)?;
        let data = "甲\t乙\t丙\n丁\t戊\t己\n庚\t辛\t壬";
        let table = d.insert_table_from_text(0, data)?;
        let block = d.cell_range(5, ChooseCells::Through(1))?;
        d.format_cells(block, CellFormat::Fill(Some(0x00c0d0)))?;
        d.lines[4].style.bold = true;
        assert_eq!(d.merge_cells(block)?, 1);
        let mut reopened = Word::read(Package::new(d.bytes()?)?)?;
        let xml = reopened.pkg.xml(PART)?;
        assert_eq!(xml.matches(r#"<w:gridSpan w:val="2"/>"#).count(), 2);
        assert!(xml.contains(r#"<w:vMerge w:val="restart"/>"#));
        assert!(xml.contains("<w:vMerge/>"));
        assert_eq!(
            reopened.lines[1..=5]
                .iter()
                .map(|p| p.text.as_str())
                .collect::<Vec<_>>(),
            ["甲", "乙", "丁", "戊", "丙"]
        );
        assert!(reopened.lines[3].style_at(0).bold);
        assert!(reopened.lines[3].merged_cell());
        let row = reopened.lines[1].table_row(300.).unwrap();
        assert_eq!(row.columns[0].fill, Some(0x00c0d0));
        assert!((row.columns[0].width - 200.).abs() < 0.1);
        assert_eq!(reopened.split_cell(3)?, 1);
        let reopened = Word::read(Package::new(reopened.bytes()?)?)?;
        assert_eq!(reopened.copy_cells(table)?, data);
        assert!(reopened.lines[4].style_at(0).bold);
        assert!(!reopened.lines[1].merged_cell());
        Ok(())
    }

    #[test]
    fn word_cells_disjoint_merges_and_alignment_are_independent() -> Result<()> {
        let mut d = Word::read(Package::new(Kind::Word.template().to_vec())?)?;
        let data = "A\tB\tC\tD\nE\tF\tG\tH\nI\tJ\tK\tL";
        let all = d.insert_table_from_text(0, data)?;
        d.merge_cells(d.cell_range(1, ChooseCells::Through(6))?)?;
        d.format_merged_cell(2, CellFormat::Fill(Some(0xFEDDCC)))?;
        assert_eq!(
            d.lines[1].table_row(320.).unwrap().columns[0].fill,
            Some(0xFEDDCC)
        );
        assert_eq!(
            d.lines[7].table_row(320.).unwrap().columns[0].fill,
            Some(0xFEDDCC)
        );
        assert!(d.cell_range(2, ChooseCells::Through(6)).is_err());
        let selection = d.cell_range(6, ChooseCells::Through(8))?;
        assert_eq!(d.copy_cells(selection)?, "C\tD\nG\tH");
        d.format_cells(selection, CellFormat::Middle)?;
        d.merge_cells(selection)?;
        let mut d = Word::read(Package::new(d.bytes()?)?)?;
        assert!(d.lines[1].merged_cell() && d.lines[5].merged_cell());
        d.split_cell(5)?;
        d.split_cell(1)?;
        assert_eq!(d.copy_cells(all)?, data);
        Ok(())
    }

    #[test]
    fn word_cells_merge_guards_headers_hidden_text_and_empty_cells() -> Result<()> {
        let mut d = Word::read(Package::new(Kind::Word.template().to_vec())?)?;
        let table = d.insert_table_from_text(0, "A\tB\nC\tD")?;
        d.table(1, TableAction::RepeatHeader(true))?;
        assert!(d.merge_cells(table).is_err());
        assert_eq!(d.copy_cells(table)?, "A\tB\nC\tD");
        d.table(1, TableAction::RepeatHeader(false))?;
        let vertical = d.cell_range(1, ChooseCells::Column)?;
        d.merge_cells(vertical)?;
        assert!(d.lines[4].text.is_empty());
        d.lines[4].text = "隐藏文本".into();
        assert!(d.split_cell(1).is_err());
        assert_eq!(d.lines[4].text, "隐藏文本");
        d.lines[4].text.clear();
        d.split_cell(4)?;
        let horizontal = d.cell_range(3, ChooseCells::Row)?;
        d.merge_cells(horizontal)?;
        assert!(d.lines[3].merged_cell());
        d.split_cell(3)?;
        assert_eq!(d.copy_cells(table)?, "A\tB\nC\tD");
        let mut blank = Word::read(Package::new(Kind::Word.template().to_vec())?)?;
        blank.table(0, TableAction::Insert { rows: 2, cols: 2 })?;
        let all = blank.cell_range(1, ChooseCells::Table)?;
        blank.merge_cells(all)?;
        assert_eq!(blank.lines.iter().filter(|p| p.cell.is_some()).count(), 2);
        blank.split_cell(1)?;
        assert_eq!(blank.copy_cells(all)?, "\t\n\t");
        Ok(())
    }
}
