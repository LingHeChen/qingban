//! A DOC row terminator carries the geometry of the cells preceding it.
//! Gather row edges first, then express the union as one DOCX table grid.
use super::*;
use std::collections::BTreeSet;
use std::fmt::Write;

#[derive(Clone)]
pub(super) struct RowSpec {
    edges: Vec<i16>,
    height: i16,
    header: bool,
    keep: bool,
    padding: [usize; 4],
    borders: Option<[Border; 6]>,
}
#[derive(Clone, Copy, Default)]
struct Border {
    size: u8,
    color: [u8; 3],
}
impl Default for RowSpec {
    fn default() -> Self {
        Self {
            edges: vec![],
            height: 0,
            header: false,
            keep: false,
            padding: [0, 108, 0, 108],
            borders: None,
        }
    }
}
impl RowSpec {
    pub fn read(bytes: &[u8]) -> Result<Self> {
        let mut row = Self::default();
        format::sprms(bytes, |code, op| {
            match code {
                0xd608 => {
                    let n = byte(op, 0)? as usize;
                    ensure!((1..=63).contains(&n), "Word 表格列数无效");
                    let edges = slice(op, 1, 2 * (n + 1))?
                        .chunks_exact(2)
                        .map(|p| i16::from_le_bytes([p[0], p[1]]))
                        .collect::<Vec<_>>();
                    if edges.windows(2).all(|p| p[0] < p[1]) {
                        row.edges = edges;
                    }
                }
                0x9407 => row.height = word(op, 0)? as i16,
                0x3404 => row.header = byte(op, 0)? != 0,
                0x3403 | 0x3466 => row.keep = byte(op, 0)? != 0,
                0x9602 => {
                    let m = word(op, 0)?.min(2880);
                    row.padding[1] = m;
                    row.padding[3] = m;
                }
                0xd634 if op.len() == 6 && op[3] == 3 => {
                    for (i, mask) in [1, 8, 4, 2].iter().enumerate() {
                        if op[2] & mask != 0 {
                            row.padding[i] = word(op, 4)?.min(2880);
                        }
                    }
                }
                0xd605 | 0xd613 => {
                    let len = if code == 0xd605 { 4 } else { 8 };
                    let mut borders = [Border::default(); 6];
                    // DOC stores top, left, bottom, right, insideH, insideV.
                    for (b, spec) in slice(op, 0, len * 6)?.chunks_exact(len).zip(&mut borders) {
                        let start = if len == 8 { 4 } else { 0 };
                        if !matches!(b[start + 1], 0 | 255) {
                            spec.size = b[start].clamp(2, 96);
                            if len == 8 && b[3] != 255 {
                                spec.color = [b[0], b[1], b[2]];
                            }
                        }
                    }
                    row.borders = Some(borders);
                }
                _ => {}
            }
            Ok(())
        })?;
        Ok(row)
    }
}

#[derive(Default)]
pub(super) struct Table {
    rows: Vec<(RowSpec, Vec<String>)>,
    cells: Vec<String>,
    paragraphs: String,
    bytes: usize,
}
impl Table {
    pub fn size(&self) -> usize {
        self.bytes
    }
    pub fn push(&mut self, xml: &str) {
        self.bytes += xml.len();
        self.paragraphs.push_str(xml);
    }
    pub fn cell(&mut self) {
        if self.paragraphs.is_empty() {
            self.push("<w:p/>");
        }
        self.bytes += 96;
        self.cells.push(std::mem::take(&mut self.paragraphs));
    }
    pub fn row(&mut self, spec: RowSpec) {
        if !self.paragraphs.is_empty() {
            self.cell();
        }
        if !self.cells.is_empty() {
            self.rows.push((spec, std::mem::take(&mut self.cells)));
            self.bytes += 96;
        }
    }
    fn grid(&self) -> Option<Vec<i16>> {
        let mut grid = BTreeSet::new();
        for (r, cells) in &self.rows {
            if r.edges.len() != cells.len() + 1 {
                return None;
            }
            grid.extend(r.edges.iter().copied());
            if grid.len() > 1025 {
                return None;
            }
        }
        Some(grid.into_iter().collect())
    }
    pub fn flush(&mut self, xml: &mut String) {
        self.row(RowSpec::default());
        let Some((first, _)) = self.rows.first() else {
            return;
        };
        let grid = self.grid();
        let count = self.rows.iter().map(|(_, c)| c.len()).max().unwrap_or(1);
        xml.push_str("<w:tbl><w:tblPr>");
        if let Some(g) = &grid {
            let total = i32::from(g[g.len() - 1]) - i32::from(g[0]);
            // The template has compatibilityMode 14: its indentation points
            // to the first text position, not the centre of the border.
            let indent = i32::from(g[0]) + first.padding[3] as i32;
            write!(
                xml,
                r#"<w:tblW w:w="{total}" w:type="dxa"/><w:tblInd w:w="{indent}" w:type="dxa"/>"#
            )
            .unwrap();
        } else {
            xml.push_str(r#"<w:tblW w:w="5000" w:type="pct"/>"#);
        }
        xml.push_str("<w:tblBorders>");
        for (i, tag) in ["top", "left", "bottom", "right", "insideH", "insideV"]
            .iter()
            .enumerate()
        {
            let b = first.borders.map(|b| b[i]).unwrap_or(Border {
                size: 4,
                color: [191, 200, 206],
            });
            let [r, g, b2] = b.color;
            let kind = if b.size == 0 { "nil" } else { "single" };
            write!(
                xml,
                r#"<w:{tag} w:val="{kind}" w:sz="{}" w:color="{r:02X}{g:02X}{b2:02X}"/>"#,
                b.size
            )
            .unwrap();
        }
        xml.push_str("</w:tblBorders>");
        if grid.is_some() {
            xml.push_str(r#"<w:tblLayout w:type="fixed"/>"#);
        }
        xml.push_str("<w:tblCellMar>");
        for (tag, v) in ["top", "right", "bottom", "left"].iter().zip(first.padding) {
            write!(xml, r#"<w:{tag} w:w="{v}" w:type="dxa"/>"#).unwrap();
        }
        xml.push_str("</w:tblCellMar></w:tblPr><w:tblGrid>");
        if let Some(g) = &grid {
            for c in g.windows(2) {
                write!(xml, r#"<w:gridCol w:w="{}"/>"#, c[1].abs_diff(c[0])).unwrap();
            }
        } else {
            for _ in 0..count {
                write!(xml, r#"<w:gridCol w:w="{}"/>"#, (9000 / count).max(1)).unwrap();
            }
        }
        xml.push_str("</w:tblGrid>");
        for (row, cells) in self.rows.drain(..) {
            xml.push_str("<w:tr><w:trPr>");
            if row.keep {
                xml.push_str("<w:cantSplit/>");
            }
            if row.height != 0 {
                let rule = if row.height < 0 { "exact" } else { "atLeast" };
                write!(
                    xml,
                    r#"<w:trHeight w:val="{}" w:hRule="{rule}"/>"#,
                    row.height.unsigned_abs()
                )
                .unwrap();
            }
            if row.header {
                xml.push_str("<w:tblHeader/>");
            }
            xml.push_str("</w:trPr>");
            for (i, p) in cells.into_iter().enumerate() {
                xml.push_str("<w:tc>");
                if let Some(g) = &grid {
                    let a = row.edges[i];
                    let b = row.edges[i + 1];
                    let span = g.partition_point(|&x| x < b) - g.partition_point(|&x| x < a);
                    write!(
                        xml,
                        r#"<w:tcPr><w:tcW w:w="{}" w:type="dxa"/>"#,
                        a.abs_diff(b)
                    )
                    .unwrap();
                    if span > 1 {
                        write!(xml, r#"<w:gridSpan w:val="{span}"/>"#).unwrap();
                    }
                    xml.push_str("</w:tcPr>");
                }
                xml.push_str(&p);
                xml.push_str("</w:tc>");
            }
            xml.push_str("</w:tr>");
        }
        xml.push_str("</w:tbl>");
        self.bytes = 0;
    }
}
