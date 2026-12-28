//! A drag on a column separator transfers space only between its two
//! columns. Row heights are minima so narrower text never gets clipped.
use super::*;

const NO_GRID: &str = "缺少可靠的表格列宽，已保留原布局";
const STALE: &str = "表格已变化，请重新调整";
const ROW_FIELDS: &[&str] = &[
    "cnfStyle",
    "divId",
    "gridBefore",
    "gridAfter",
    "wBefore",
    "wAfter",
    "cantSplit",
    "trHeight",
    "tblHeader",
    "tblCellSpacing",
    "jc",
    "hidden",
    "ins",
    "del",
    "trPrChange",
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellSize {
    pub width: f32,
    /// In points. Zero restores automatic height.
    pub minimum_height: f32,
    pub border_height: f32,
    pub previous: bool,
    source: TableCell,
    initial: [f32; 2],
    bounds: [f32; 2],
    pair: f32,
    area: f32,
}
impl CellSize {
    pub fn width_range(self) -> [f32; 2] {
        self.bounds
    }
    pub const MAX_HEIGHT: f32 = 1584.;
}

impl Paragraph {
    /// Use the actual section/column width, including percentage-sized tables.
    pub fn cell_size(&self, area: f32) -> Option<CellSize> {
        if !self.regular_table() || !area.is_finite() || area <= 0. {
            return None;
        }
        let raw = self.raw_row_height()?;
        let row = self.table_row(area)?;
        let cell = self.cell?;
        let width = row.columns.get(cell.col)?.width;
        let previous = cell.col + 1 == cell.cols;
        let other = if previous {
            cell.col.checked_sub(1)
        } else {
            Some(cell.col + 1)
        };
        let neighbor = other.map_or(0., |j| row.columns[j].width);
        let pair = width + neighbor;
        let minimum = (pair * 0.25).min(10.);
        let bounds = if !self.can_resize_columns() || neighbor <= 0. || width <= 0. {
            [width, width]
        } else {
            [
                minimum.min(width),
                (pair - minimum.min(neighbor)).max(width),
            ]
        };
        Some(CellSize {
            width,
            source: cell,
            initial: [width, raw],
            minimum_height: raw,
            border_height: (row.minimum() - raw).max(0.),
            previous,
            bounds,
            pair,
            area,
        })
    }
}
fn row_edit(row: Node, points: f32) -> Result<(Range<usize>, String)> {
    ensure!(
        (0.0..=CellSize::MAX_HEIGHT).contains(&points),
        "行高超出可用范围"
    );
    let twips = (points * 20.).round() as usize;
    let value = if twips == 0 {
        r#"<w:trHeight w:val="0" w:hRule="auto"/>"#.to_owned()
    } else {
        format!(r#"<w:trHeight w:val="{twips}" w:hRule="atLeast"/>"#)
    };
    let prop = child(row, "trPr");
    ensure!(
        row.children().filter(|&n| tag(n, "trPr")).count() <= 1,
        "{COMPLEX}"
    );
    let new = appearance::merge(prop, "trPr", ROW_FIELDS, vec![("trHeight", value)])?;
    let range = if let Some(old) = prop {
        old.range()
    } else {
        let at = child(row, "tc").context(COMPLEX)?.range().start;
        at..at
    };
    Ok((range, new))
}

fn column_edits(
    table: Node,
    cell: TableCell,
    size: CellSize,
    edits: &mut Vec<(Range<usize>, String)>,
) -> Result<()> {
    let [lo, hi] = size.width_range();
    ensure!(
        lo < hi && (lo..=hi).contains(&size.width),
        "列宽超出相邻两列可调整的范围"
    );
    let grid = child(table, "tblGrid").context(NO_GRID)?;
    let nodes = grid
        .children()
        .filter(|&n| tag(n, "gridCol"))
        .collect::<Vec<_>>();
    ensure!(
        nodes.len() == cell.cols
            && nodes.iter().all(|&n| attr(n, "w")
                .and_then(|s| s.parse::<u32>().ok())
                .is_some_and(|w| (1..=31680).contains(&w))),
        "{NO_GRID}"
    );
    let mut widths = table::widths(table, cell.cols);
    let total = widths.iter().sum::<u32>();
    let c = cell.col;
    let other = if size.previous {
        c.checked_sub(1).context(NO_GRID)?
    } else {
        c + 1
    };
    let pair = widths[c] + widths[other];
    let next = (size.width / size.pair * pair as f32).round() as u32;
    ensure!(
        next > 0 && next < pair && next <= 31680 && pair - next <= 31680,
        "列宽超出可用范围"
    );
    if next == widths[c] {
        return Ok(());
    }
    widths[c] = next;
    widths[other] = pair - next;
    for j in [c, other] {
        let attr = nodes[j]
            .attributes()
            .find(|a| a.name() == "w" && a.namespace() == Some(W))
            .context(NO_GRID)?;
        edits.push((attr.range_value(), widths[j].to_string()));
    }
    let pct = child(table, "tblPr")
        .and_then(|p| child(p, "tblW"))
        .and_then(|n| attr(n, "type"))
        == Some("pct");
    for row in table.children().filter(|&n| tag(n, "tr")) {
        for (j, tc) in row.children().filter(|&n| tag(n, "tc")).enumerate() {
            if j != c && j != other {
                continue;
            }
            let kind = child(tc, "tcPr")
                .and_then(|pr| child(pr, "tcW"))
                .and_then(|n| attr(n, "type"));
            let percent = match kind {
                Some("pct") => true,
                Some("dxa") => false,
                Some("auto" | "nil") | None => pct,
                _ => bail!("{NO_GRID}"),
            };
            let width = widths[j];
            let value = if percent {
                let amount = (u64::from(width) * 5000 + u64::from(total / 2)) / u64::from(total);
                format!(r#"<w:tcW w:type="pct" w:w="{amount}"/>"#)
            } else {
                format!(r#"<w:tcW w:type="dxa" w:w="{width}"/>"#)
            };
            edits.push(appearance::property(tc, "tcW", value)?);
        }
    }
    Ok(())
}
impl Word {
    pub fn resize_cell(&mut self, at: usize, size: CellSize) -> Result<bool> {
        let p = self.lines.get(at).context(STALE)?;
        let old = p.cell_size(size.area).context(COMPLEX)?;
        ensure!(
            old == CellSize {
                width: old.width,
                minimum_height: old.minimum_height,
                ..size
            },
            "{STALE}"
        );
        let cell = p.cell.context(COMPLEX)?;
        let column = size.width != old.width;
        let height = size.minimum_height != old.minimum_height;
        if !column && !height {
            return Ok(false);
        }
        let range = self.cell_range(at, ChooseCells::Table)?;
        range.validate(self)?;
        let package = self.current_package()?;
        let xml = package.xml(PART)?;
        let doc = Document::parse(&xml)?;
        let body = child(doc.root_element(), "body").context(COMPLEX)?;
        let row = body_paragraphs(body)
            .nth(at)
            .and_then(|n| n.parent())
            .filter(|&n| tag(n, "tc"))
            .and_then(|n| n.parent())
            .filter(|&n| tag(n, "tr"))
            .context(COMPLEX)?;
        let table = row.parent().filter(|&n| tag(n, "tbl")).context(COMPLEX)?;
        ensure!(
            table::ordinary_grid(table) == Some(range.size())
                && row.lookup_namespace_uri(Some("w")) == Some(W),
            "{COMPLEX}"
        );
        let mut edits = vec![];
        if height {
            edits.push(row_edit(row, size.minimum_height)?);
        }
        if column {
            column_edits(table, cell, size, &mut edits)?;
        }
        if edits.is_empty() {
            return Ok(false);
        }
        let next = patch(&xml, edits)?;
        let draft =
            self.checked_body(&package, Changes::from([(PART.into(), next.into_bytes())]))?;
        range.validate(&draft)?;
        let read = draft.lines[at].cell_size(size.area).context(STALE)?;
        ensure!(
            (read.width - size.width).abs() < 0.5
                && (read.minimum_height - size.minimum_height).abs() < 0.06,
            "尺寸无法精确保留，已保留原表格"
        );
        *self = draft;
        Ok(true)
    }
}

#[test]
fn word_cells_dimensions_adjacent_width_and_row_height_persist_without_touching_others()
-> Result<()> {
    use crate::Kind;
    let mut d = Word::read(Package::new(Kind::Word.template().to_vec())?)?;
    let original = "A\tB\tC\nD\tE\tF";
    let table = d.insert_table_from_text(0, original)?;
    d.table(1, TableAction::RepeatHeader(true))?;
    let [a, b, c] = [1, 2, 3].map(|i| d.lines[i].cell_size(300.).unwrap());
    let mut changed = a;
    changed.width += 22.;
    changed.minimum_height = 35.5;
    assert!(d.resize_cell(1, changed)?);
    let mut d = Word::read(Package::new(d.bytes()?)?)?;
    assert!(d.lines[1].first_row_header().unwrap());
    let size = |i: usize| d.lines[i].cell_size(300.).unwrap();
    assert!((size(1).width - a.width - 22.).abs() < 0.05);
    assert!((size(5).width - b.width + 22.).abs() < 0.05);
    assert_eq!(size(6).width, c.width);
    assert_eq!(size(2).minimum_height, 35.5);
    assert_eq!(size(5).minimum_height, 0.);
    assert_eq!(d.copy_cells(table)?, original);
    assert!(d.resize_cell(1, changed).is_err());
    let mut last = d.lines[6].cell_size(300.).unwrap();
    let initial = d.lines[1].cell_size(300.).unwrap().width;
    last.width = 999.;
    assert!(d.resize_cell(6, last).is_err());
    last.width = 85.;
    assert!(d.resize_cell(6, last)?);
    assert!((d.lines[6].cell_size(300.).unwrap().width - 85.).abs() < 0.05);
    assert!((d.lines[1].cell_size(300.).unwrap().width - initial).abs() < 0.001);
    let mut first = d.lines[1].cell_size(300.).unwrap();
    first.minimum_height = 0.;
    assert!(d.resize_cell(1, first)?);
    let d = Word::read(Package::new(d.bytes()?)?)?;
    assert_eq!(d.lines[1].cell_size(300.).unwrap().minimum_height, 0.);
    assert_eq!(d.copy_cells(table)?, original);
    Ok(())
}
