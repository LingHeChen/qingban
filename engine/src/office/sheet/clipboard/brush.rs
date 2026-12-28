use super::*;
/// A workbook-local snapshot, independent of the system clipboard.
/// Keep the base XF index for theme fonts and unsupported number formats.
pub struct StyleBrush {
    table: Weak<Vec<Format>>,
    width: usize,
    cells: Vec<(usize, Format)>,
}
fn visible(
    sheet: &Sheet,
    lo: Coord,
    hi: Coord,
    projection: Option<&[usize]>,
) -> Result<(Vec<usize>, Vec<usize>)> {
    ensure!(
        lo.0 <= hi.0
            && lo.1 <= hi.1
            && hi.0 < ROWS
            && hi.1 < COLS
            && (hi.0 - lo.0 + 1) * (hi.1 - lo.1 + 1) <= 100_000,
        "一次最多处理 10 万格，请分批操作"
    );
    let mut rows = Vec::new();
    for i in lo.0..=hi.0 {
        let row = if let Some(p) = projection {
            *p.get(i).context("筛选结果已经改变")?
        } else {
            i
        };
        ensure!(row < ROWS, "行号越界");
        if !sheet.row_hidden(row) {
            rows.push(row);
        }
    }
    let cols = (lo.1..=hi.1)
        .filter(|&c| !sheet.column_hidden(c))
        .collect::<Vec<_>>();
    ensure!(!rows.is_empty() && !cols.is_empty(), "选区没有可见的单元格");
    Ok((rows, cols))
}
impl Sheet {
    pub fn style_brush(
        &self,
        lo: Coord,
        hi: Coord,
        projection: Option<&[usize]>,
    ) -> Result<StyleBrush> {
        ensure!(!self.is_csv() && self.complete(), "请先读取完整工作表");
        let (rows, cols) = visible(self, lo, hi, projection)?;
        let mut cells = Vec::with_capacity(rows.len() * cols.len());
        for row in rows {
            for &col in &cols {
                cells.push(self.clipboard_style((row, col)));
            }
        }
        Ok(StyleBrush {
            table: Arc::downgrade(&self.base.formats),
            width: cols.len(),
            cells,
        })
    }
    pub fn reset_style(&mut self, at: Coord) -> bool {
        if self.is_csv() || at.0 >= ROWS || at.1 >= COLS || self.locked(at) {
            return false;
        }
        let fmt = self.base.formats.first().copied().unwrap_or_default();
        if self.clipboard_style(at) == (0, fmt) {
            return false;
        }
        self.store_style_from(at, 0, fmt);
        true
    }
}
impl StyleBrush {
    /// Paint only selected cells, tiling the source pattern over a larger
    /// destination. A single target never writes to its neighbours.
    pub fn paint(
        &self,
        sheet: &mut Sheet,
        lo: Coord,
        hi: Coord,
        projection: Option<&[usize]>,
    ) -> Result<usize> {
        ensure!(
            self.table.ptr_eq(&Arc::downgrade(&sheet.base.formats))
                && !sheet.is_csv()
                && sheet.complete()
                && !sheet.readonly(),
            "工作表或样式已变化，请重新使用格式刷"
        );
        let (rows, cols) = visible(sheet, lo, hi, projection)?;
        for &r in &rows {
            for &c in &cols {
                ensure!(
                    !sheet.locked((r, c)),
                    "{} 受保护或属于合并区域，格式未修改",
                    address((r, c))
                );
            }
        }
        let mut changed = 0;
        for (i, &r) in rows.iter().enumerate() {
            for (j, &c) in cols.iter().enumerate() {
                let at = (r, c);
                let (base, fmt) = self.cells[(i * self.width + j % self.width) % self.cells.len()];
                if sheet.clipboard_style(at) != (base, fmt) {
                    sheet.store_style_from(at, base, fmt);
                    changed += 1;
                }
            }
        }
        Ok(changed)
    }
}
