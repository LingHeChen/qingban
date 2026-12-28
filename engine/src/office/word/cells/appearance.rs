//! Cell properties live outside the paragraph. Do not rewrite its runs, or
//! rebuild an entire table just to change the appearance of a selection.
use super::*;

#[derive(Clone, Copy, Debug)]
pub enum CellFormat {
    Fill(Option<u32>),
    Top,
    Middle,
    Bottom,
    Borders { outline: bool, rule: Option<Rule> },
    DistributeColumns,
}
pub(super) const PROPERTIES: &[&str] = &[
    "cnfStyle",
    "tcW",
    "gridSpan",
    "hMerge",
    "vMerge",
    "tcBorders",
    "shd",
    "noWrap",
    "tcMar",
    "textDirection",
    "tcFitText",
    "vAlign",
    "hideMark",
    "cellIns",
    "cellDel",
    "cellMerge",
    "tcPrChange",
];
const SIDES: &[&str] = &[
    "top", "left", "bottom", "right", "insideH", "insideV", "tl2br", "tr2bl",
];
fn side_name<'a>(n: Node<'a, 'a>) -> &'a str {
    match n.tag_name().name() {
        "start" => "left",
        "end" => "right",
        name => name,
    }
}
// Replace just the requested nodes and insert absent properties in schema
// order. Preserve the other original properties, extension XML and attributes.
pub(super) fn merge(
    parent: Option<Node>,
    name: &str,
    order: &[&str],
    values: Vec<(&str, String)>,
) -> Result<String> {
    let Some(parent) = parent else {
        let inner = values.into_iter().map(|(_, s)| s).collect::<String>();
        return Ok(format!("<w:{name}>{inner}</w:{name}>"));
    };
    if raw(parent).ends_with("/>") {
        return Ok(wrap(
            parent,
            &values.into_iter().map(|(_, s)| s).collect::<String>(),
        ));
    }
    let rank = |key: &str| order.iter().position(|n| *n == key);
    let base = parent.range().start;
    let mut edits = vec![];
    for (key, value) in values {
        let mut found = parent
            .children()
            .filter(|&n| n.is_element() && side_name(n) == key);
        let range = if let Some(old) = found.next() {
            ensure!(found.next().is_none(), "表格存在重复属性，已保留原格式");
            let r = old.range();
            r.start - base..r.end - base
        } else {
            let at = parent
                .children()
                .find(|&n| n.is_element() && rank(side_name(n)) > rank(key))
                .map_or_else(
                    || raw(parent).rfind("</").unwrap_or_default(),
                    |n| n.range().start - base,
                );
            at..at
        };
        edits.push((range, value));
    }
    patch(raw(parent), edits)
}
fn borders(
    pr: Option<Node>,
    range: CellRange,
    table: CellRange,
    i: usize,
    outline: bool,
    rule: Option<Rule>,
) -> Result<Option<String>> {
    let stride = table.stride;
    let col = (i - table.first) % stride;
    let adjacent = [
        i.checked_sub(stride).filter(|&n| table.contains(n)),
        (col > 0).then(|| i - 1),
        table.contains(i + stride).then_some(i + stride),
        (col + 1 < stride).then_some(i + 1),
    ];
    let mut changes = vec![];
    for (&name, other) in SIDES.iter().zip(adjacent) {
        // Both sides of a shared edge must agree. In particular an inherited
        // neighbour edge would otherwise repaint an explicitly cleared side.
        let inside = range.contains(i);
        let neighbor = other.is_some_and(|n| range.contains(n));
        if !inside && !neighbor || outline && inside && neighbor {
            continue;
        }
        let side = match rule {
            Some(line) => format!(
                r#"<w:{name} w:val="single" w:sz="{}" w:color="{:06X}"/>"#,
                (line.width * 8.).round().clamp(2., 96.) as u32,
                line.color & 0xffffff
            ),
            None => format!(r#"<w:{name} w:val="nil"/>"#),
        };
        changes.push((name, side));
    }
    if changes.is_empty() {
        return Ok(None);
    }
    merge(
        pr.and_then(|p| child(p, "tcBorders")),
        "tcBorders",
        SIDES,
        changes,
    )
    .map(Some)
}
pub(super) fn property(tc: Node, key: &str, value: String) -> Result<(Range<usize>, String)> {
    ensure!(
        tc.lookup_namespace_uri(Some("w")) == Some(W)
            && tc.children().filter(|&n| tag(n, "tcPr")).count() <= 1,
        "{COMPLEX}"
    );
    let pr = child(tc, "tcPr");
    let value = merge(pr, "tcPr", PROPERTIES, vec![(key, value)])?;
    let pos = if let Some(p) = pr {
        p.range()
    } else {
        let at = tc
            .children()
            .find(Node::is_element)
            .context(COMPLEX)?
            .range()
            .start;
        at..at
    };

    Ok((pos, value))
}
impl Word {
    // Alignment and fill only touch the selected XML cells. A native vertical
    // merge includes one continuation cell per row, even though the editor
    // shows its contents just once.
    pub fn format_merged_cell(&mut self, at: usize, style: CellFormat) -> Result<bool> {
        ensure!(
            self.lines.get(at).is_some_and(Paragraph::merged_cell),
            "{COMPLEX}"
        );
        self.decorate(at, None, style)
    }
    fn decorate(
        &mut self,
        at: usize,
        selection: Option<CellRange>,
        style: CellFormat,
    ) -> Result<bool> {
        use CellFormat::*;
        let (key, value) = match style {
            Fill(color) => {
                let fill =
                    color.map_or_else(|| "auto".to_owned(), |c| format!("{:06X}", c & 0xffffff));
                (
                    "shd",
                    format!(r#"<w:shd w:val="clear" w:color="auto" w:fill="{fill}"/>"#),
                )
            }
            Top | Middle | Bottom => {
                let align = match style {
                    Top => "top",
                    Middle => "center",
                    _ => "bottom",
                };
                ("vAlign", format!(r#"<w:vAlign w:val="{align}"/>"#))
            }

            _ => bail!("合并单元格仅支持调整底纹和垂直对齐"),
        };
        let pkg = self.current_package()?;
        let xml = pkg.xml(PART)?;
        let doc = Document::parse(&xml)?;
        let body = child(doc.root_element(), "body").context(COMPLEX)?;
        let nodes = body_paragraphs(body).collect::<Vec<_>>();
        ensure!(nodes.len() == self.lines.len(), "{COMPLEX}");
        let cells = if let Some(range) = selection {
            range
                .indices()
                .map(|i| nodes[i].parent().filter(|&n| tag(n, "tc")).context(COMPLEX))
                .collect::<Result<Vec<_>>>()?
        } else {
            super::merge::merged_nodes(&nodes, at)?
        };
        let edits = cells
            .into_iter()
            .map(|tc| property(tc, key, value.clone()))
            .collect::<Result<Vec<_>>>()?;
        let patched = patch(&xml, edits)?;
        if patched == xml {
            return Ok(false);
        }
        let draft =
            self.checked_body(&pkg, Changes::from([(PART.into(), patched.into_bytes())]))?;
        if let Some(range) = selection {
            range.validate(&draft)?;
        }
        *self = draft;
        Ok(true)
    }
    pub fn format_cells(&mut self, range: CellRange, style: CellFormat) -> Result<bool> {
        use CellFormat::*;
        range.check_editable(self)?;
        if matches!(style, Fill(_) | Top | Middle | Bottom) {
            return self.decorate(range.first, Some(range), style);
        }
        let table = self.cell_range(range.first, ChooseCells::Table)?;
        table.validate(self)?;
        let pkg = self.current_package()?;
        let xml = pkg.xml(PART)?;
        let doc = Document::parse(&xml)?;
        let body = child(doc.root_element(), "body").context(COMPLEX)?;
        let anchor = body_paragraphs(body).nth(table.first).context(COMPLEX)?;
        let node = anchor
            .ancestors()
            .find(|&n| tag(n, "tbl"))
            .context(COMPLEX)?;
        ensure!(
            table::ordinary_grid(node) == Some(table.size())
                && node.lookup_namespace_uri(Some("w")) == Some(W),
            "{COMPLEX}"
        );
        let mut edits = vec![];
        let mut even = vec![];
        if matches!(style, DistributeColumns) {
            ensure!(table.cols > 1, "至少需要两列才能均分列宽");
            let total = table::widths(node, table.cols).into_iter().sum::<u32>();
            let cols = table.cols as u32;
            even = (0..cols)
                .map(|i| total / cols + u32::from(i < total % cols))
                .collect();
            let grid = table::grid(&even);
            let pos = child(node, "tblGrid").map_or_else(
                || {
                    let at = child(node, "tr").unwrap().range().start;
                    at..at
                },
                |g| g.range(),
            );
            edits.push((pos, grid));
        }
        let cells = node
            .children()
            .filter(|&n| tag(n, "tr"))
            .flat_map(|r| r.children().filter(|&n| tag(n, "tc")));
        for (i, tc) in table.indices().zip(cells) {
            let pr = child(tc, "tcPr");
            let (key, value) = match style {
                Borders { outline, rule } => {
                    let Some(value) = borders(pr, range, table, i, outline, rule)? else {
                        continue;
                    };
                    ("tcBorders", value)
                }
                DistributeColumns => {
                    let col = (i - table.first) % table.cols;
                    let width = if pr
                        .and_then(|p| child(p, "tcW"))
                        .and_then(|n| attr(n, "type"))
                        == Some("pct")
                    {
                        format!(r#"<w:tcW w:w="{}" w:type="pct"/>"#, 5000 / table.cols)
                    } else {
                        format!(r#"<w:tcW w:w="{}" w:type="dxa"/>"#, even[col])
                    };
                    ("tcW", width)
                }
                _ => unreachable!(),
            };
            edits.push(property(tc, key, value)?);
        }
        let patched = patch(&xml, edits)?;
        if patched == xml {
            return Ok(false);
        }
        let draft =
            self.checked_body(&pkg, Changes::from([(PART.into(), patched.into_bytes())]))?;
        range.validate(&draft)?;
        *self = draft;
        Ok(true)
    }
}

#[test]
fn word_cells_appearance_roundtrip_keeps_text_and_shared_edges() -> Result<()> {
    use crate::Kind;
    let mut d = Word::read(Package::new(Kind::Word.template().to_vec())?)?;
    let all = d.insert_table_from_text(0, "A\tB\tC\nD\tE\tF")?;
    let middle = d.cell_range(2, ChooseCells::Column)?;
    d.format_cells(middle, CellFormat::Fill(Some(0x038876)))?;
    d.format_cells(middle, CellFormat::Middle)?;
    d.format_cells(
        middle,
        CellFormat::Borders {
            outline: false,
            rule: None,
        },
    )?;
    d.format_cells(middle, CellFormat::DistributeColumns)?;
    let mut d = Word::read(Package::new(d.bytes()?)?)?;
    assert_eq!(d.copy_cells(all)?, "A\tB\tC\nD\tE\tF");
    for n in [2, 5] {
        let columns = d.lines[n].table_row(300.).unwrap().columns;
        assert_eq!(columns[0].fill, None);
        assert_eq!(columns[1].fill, Some(0x038876));
        assert!(columns[1].rules(30.).next().is_none());
        assert_eq!(columns[0].rules(30.).count(), 3);
        assert_eq!(columns[2].rules(30.).count(), 3);
        assert!((columns[1].width - columns[0].width).abs() < 0.01);
    }
    let xml = d.pkg.xml(PART)?;
    assert_eq!(xml.matches("w:vAlign w:val=\"center\"").count(), 2);
    d.format_cells(
        middle,
        CellFormat::Borders {
            outline: true,
            rule: Some(Rule {
                color: 0x123456,
                width: 1.,
            }),
        },
    )?;
    assert_eq!(
        d.lines[2].table_row(300.).unwrap().columns[1]
            .rules(30.)
            .filter(|(_, c)| *c == 0x123456)
            .count(),
        3
    );
    Ok(())
}
