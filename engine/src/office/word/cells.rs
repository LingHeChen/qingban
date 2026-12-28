//! Ordinary tables are contiguous in document order. A rectangle uses that
//! order and the original index of its first cell, never a byte offset as a row.
use super::*;
mod appearance;
mod dimensions;
pub use dimensions::CellSize;
mod merge;
pub use appearance::CellFormat;

const MAX_BYTES: usize = 8 << 20;
pub(super) const MAX_CELLS: usize = 50_000;
const COMPLEX: &str = "仅普通表格支持批量操作，请分开编辑合并、嵌套或多段落单元格";
const LARGE: &str = "表格内容较大，请分批操作";

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct CellRange {
    first: usize,
    rows: usize,
    cols: usize,
    stride: usize,
}
#[derive(Clone, Copy, Debug)]
pub enum ChooseCells {
    Row,
    Column,
    Table,
    Through(usize),
}

impl Paragraph {
    fn editable_cell(&self) -> bool {
        self.cell.is_some()
            && self.simple
            && self.marks.is_none()
            && self.images.is_empty()
            && self.drawings.is_empty()
            && self.floating.is_empty()
            && self.page_splits.is_empty()
    }
}
impl CellRange {
    pub fn first(self) -> usize {
        self.first
    }
    pub fn size(self) -> [usize; 2] {
        [self.rows, self.cols]
    }
    pub fn contains(self, i: usize) -> bool {
        i.checked_sub(self.first)
            .is_some_and(|n| n / self.stride < self.rows && n % self.stride < self.cols)
    }
    pub fn indices(self) -> impl Iterator<Item = usize> {
        (0..self.rows).flat_map(move |r| {
            let start = self.first + r * self.stride;
            start..start + self.cols
        })
    }
    pub fn check_editable(self, doc: &Word) -> Result<()> {
        self.validate(doc)?;
        // Preflight every destination before changing any text or formatting.
        for i in self.indices() {
            let p = &doc.lines[i];
            ensure!(
                p.editable_cell(),
                "选区含链接、批注、域或对象，已保留所有单元格"
            );
        }
        Ok(())
    }
    fn validate(self, d: &Word) -> Result<()> {
        let last = self.first + (self.rows - 1) * self.stride + self.cols - 1;
        ensure!(
            d.cell_range(self.first, ChooseCells::Through(last))? == self,
            "表格已变化，请重新选择"
        );
        ensure!(self.rows * self.cols <= MAX_CELLS, "{LARGE}");
        Ok(())
    }
}

impl Word {
    pub fn cell_range(&self, at: usize, choose: ChooseCells) -> Result<CellRange> {
        use ChooseCells::*;
        let p = self.lines.get(at).context(COMPLEX)?;
        let table = p.table_format.as_deref().context(COMPLEX)?;
        let Some([rows, stride]) = table.ordinary else {
            ensure!(table.mixed, "{COMPLEX}");
            let (a, b) = match choose {
                Through(end) => (at, end),
                Row => {
                    let c = p.cell.context(COMPLEX)?;
                    let first = at.checked_sub(c.col).context(COMPLEX)?;
                    let end = first + c.cols - 1;
                    ensure!(
                        self.lines
                            .get(first)
                            .and_then(|p| p.cell)
                            .is_some_and(|n| n.row == c.row && n.col == 0)
                            && self
                                .lines
                                .get(end)
                                .and_then(|p| p.cell)
                                .is_some_and(|n| n.row == c.row && n.col + 1 == c.cols),
                        "{COMPLEX}"
                    );
                    (first, end)
                }
                _ => bail!("{COMPLEX}"),
            };
            return self.unmerged_range(a.min(b), a.max(b));
        };
        let delta = p
            .origin
            .context(COMPLEX)?
            .checked_sub(table.first_paragraph)
            .context(COMPLEX)?;
        let start = at.checked_sub(delta).context(COMPLEX)?;
        let count = rows * stride;
        ensure!(
            delta < count
                && self
                    .lines
                    .get(start..start + count)
                    .is_some_and(|v| v[0].same_table(p) && v[count - 1].same_table(p)),
            "{COMPLEX}"
        );
        let (r, c) = (delta / stride, delta % stride);
        let (first, rows, cols) = match choose {
            Row => (start + r * stride, 1, stride),
            Column => (start + c, rows, 1),
            Table => (start, rows, stride),
            Through(end) => {
                ensure!((start..start + count).contains(&end), "请在同一张表中选择");
                let (er, ec) = ((end - start) / stride, (end - start) % stride);
                (
                    start + r.min(er) * stride + c.min(ec),
                    r.abs_diff(er) + 1,
                    c.abs_diff(ec) + 1,
                )
            }
        };
        Ok(CellRange {
            first,
            rows,
            cols,
            stride,
        })
    }
    pub fn copy_cells(&self, range: CellRange) -> Result<String> {
        range.validate(self)?;
        let mut text = String::new();
        for (n, i) in range.indices().enumerate() {
            if n > 0 {
                text.push(if n % range.cols == 0 { '\n' } else { '\t' });
            }
            let value = &self.lines[i].text;
            ensure!(text.len() + value.len() <= MAX_BYTES, "{LARGE}");
            sheet::tsv_field(&mut text, value);
        }
        // One trailing newline in a clipboard payload is a terminator, not
        // an extra row. Emit the terminator if the final row is blank.
        if range.cols == 1 && (text.is_empty() || text.ends_with('\n')) {
            text.push('\n');
        }
        ensure!(text.len() <= MAX_BYTES, "{LARGE}");
        Ok(text)
    }
    pub fn paste_cells(
        &mut self,
        at: usize,
        selected: Option<CellRange>,
        text: &str,
    ) -> Result<CellRange> {
        Matrix::read(text)?.apply(self, at, selected)
    }
    pub fn insert_table_from_text(&mut self, at: usize, text: &str) -> Result<CellRange> {
        let values = Matrix::read(text)?;
        let (mut draft, first) = self.prepare_table(
            at,
            TableAction::Insert {
                rows: values.rows,
                cols: values.cols,
            },
        )?;
        let range = values.apply(&mut draft, first, None)?;
        *self = draft;
        Ok(range)
    }
}

struct Matrix {
    values: Vec<String>,
    rows: usize,
    cols: usize,
}
impl Matrix {
    fn read(text: &str) -> Result<Self> {
        ensure!(text.len() <= MAX_BYTES, "{LARGE}");
        ensure!(!text.chars().any(|ch| matches!(ch, '\0'..='\x08' | '\x0b' | '\x0c' | '\x0e'..='\x1f' | '\u{fffe}' | '\u{ffff}')), "粘贴内容包含无效字符");
        let mut values = vec![];
        let (mut rows, mut cols) = (0, 0);
        sheet::read_tsv(text, |r, c, value| {
            ensure!(values.len() < MAX_CELLS, "{LARGE}");
            rows = rows.max(r + 1);
            cols = cols.max(c + 1);
            values.push(if value.contains('\r') {
                value.replace("\r\n", "\n").replace('\r', "\n")
            } else {
                value
            });
            Ok(())
        })?;
        if values.is_empty() {
            values.push(String::new());
            (rows, cols) = (1, 1);
        }
        ensure!(rows * cols == values.len(), "各行列数不同，请复制矩形区域");
        Ok(Self { values, rows, cols })
    }
    fn apply(self, doc: &mut Word, at: usize, selected: Option<CellRange>) -> Result<CellRange> {
        let range = if let Some(range) = selected {
            ensure!(range.contains(at), "表格已变化，请重新选择");
            ensure!(
                self.values.len() == 1 || range.size() == [self.rows, self.cols],
                "选区与粘贴内容的行列数不同，请单击起始单元格或选择相同大小的区域"
            );
            range
        } else {
            let table = doc.cell_range(at, ChooseCells::Table)?;
            let n = at - table.first;
            ensure!(
                n % table.stride + self.cols <= table.cols
                    && n / table.stride + self.rows <= table.rows,
                "粘贴内容超出表格，请先增加行或列"
            );
            CellRange {
                first: at,
                rows: self.rows,
                cols: self.cols,
                stride: table.stride,
            }
        };
        range.check_editable(doc)?;
        ensure!(
            self.values.len() != 1 || self.values[0].len() <= MAX_BYTES / (range.rows * range.cols),
            "{LARGE}"
        );
        for (i, value) in range.indices().zip(self.values.iter().cycle()) {
            let p = &mut doc.lines[i];
            if p.text != *value {
                let old = std::mem::replace(&mut p.text, value.clone());
                p.reflow(&old);
            }
        }
        Ok(range)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;
    #[test]
    fn word_cells_tsv_preserves_rectangles_and_rejects_partial_edits() -> Result<()> {
        let mut d = Word::read(Package::new(Kind::Word.template().to_vec())?)?;
        let data = "甲\t\"一\t二\"\t丙\n丁\t\"换\n行\"\t己\n庚\t\t壬";
        let table = d.insert_table_from_text(0, data)?;
        assert_eq!(d.copy_cells(table)?, data);
        let column = d.cell_range(5, ChooseCells::Column)?;
        let copied = d.copy_cells(column)?;
        assert_eq!(copied, "\"一\t二\"\n\"换\n行\"\n\n");
        d.paste_cells(2, Some(column), &copied)?;
        assert_eq!(d.copy_cells(table)?, data);
        assert!(d.paste_cells(9, None, "溢出\t错误").is_err());
        assert!(d.paste_cells(1, Some(table), "甲\t乙\n丙").is_err());
        assert!(d.paste_cells(2, Some(column), "甲\n乙").is_err());
        assert_eq!(d.copy_cells(table)?, data);
        let range = d.cell_range(8, ChooseCells::Through(4))?;
        d.paste_cells(4, Some(range), "填")?;
        let mut d = Word::read(Package::new(d.bytes()?)?)?;
        assert_eq!(d.copy_cells(range)?, "填\t填\n填\t填");
        assert_eq!(d.lines[6].text, "己");
        d.lines[8].simple = false;
        assert!(d.paste_cells(4, Some(range), "").is_err());
        assert_eq!(d.copy_cells(range)?, "填\t填\n填\t填");
        Ok(())
    }
}
