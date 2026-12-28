//! A bounded snapshot stays in the application. Only the display TSV and an
//! opaque identifier travel through the operating system clipboard.
use super::*;
use std::sync::Weak;
mod brush;
mod drag;
mod fill;
mod relocation;
#[cfg(test)]
mod special_tests;
pub use brush::StyleBrush;
pub use fill::FillMode;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Paste {
    #[default]
    All,
    Values,
    Formulas,
    Formats,
    Move,
}

#[derive(Clone, Copy, Default)]
pub struct PasteOptions {
    pub kind: Paste,
    pub transpose: bool,
    pub skip_blanks: bool,
}
impl From<Paste> for PasteOptions {
    fn from(kind: Paste) -> Self {
        Self {
            kind,
            ..Self::default()
        }
    }
}
impl PasteOptions {
    pub fn shape(self, (rows, cols): Coord) -> Coord {
        if self.transpose {
            (cols, rows)
        } else {
            (rows, cols)
        }
    }
}

struct Record {
    at: Coord,
    raw: String,
    literal: bool,
    formula: bool,
    value: Option<String>,
    style: (usize, Format),
}

impl Record {
    fn input(&self, csv: bool, dest: Coord, mode: Paste) -> Result<String> {
        if self.formula && (mode == Paste::Values || csv) {
            let value = self
                .value
                .as_deref()
                .with_context(|| format!("{} 的公式没有可用结果，已取消粘贴", address(self.at)))?;
            Ok(if csv {
                value.strip_prefix('\'').unwrap_or(value).to_owned()
            } else {
                value.to_owned()
            })
        } else if self.formula && mode != Paste::Move && self.at != dest {
            super::super::formula::translate(&self.raw, self.at, dest)
                .with_context(|| format!("{} 的公式无法平移，请尝试仅粘贴值", address(self.at)))
        } else if self.literal && !csv {
            Ok(text_input(&self.raw))
        } else {
            Ok(self.raw.clone())
        }
    }

    /// Internal placement needs the source spelling and type, not a rendered
    /// value. Only a system clipboard copy computes display and TSV data.
    fn capture(sheet: &Sheet, at: Coord) -> Self {
        let literal = sheet.is_literal(at);
        let raw = if literal {
            sheet.literal_text(at)
        } else {
            sheet.input(at)
        }
        .into_owned();
        Self {
            at,
            formula: !literal && !sheet.is_csv() && raw.starts_with('='),
            raw,
            literal,
            value: None,
            style: sheet.clipboard_style(at),
        }
    }
}

pub struct CellBlock {
    origin: Weak<Backing>,
    formats: Weak<Vec<Format>>,
    cells: Vec<Record>,
    width: usize,
}

fn text_input(text: &str) -> String {
    if text.starts_with(['=', '\'']) || numeric(text) {
        format!("'{text}")
    } else {
        text.to_owned()
    }
}

impl Sheet {
    pub(super) fn validate_paste(
        &self,
        at: Coord,
        input: &str,
        validation: &mut validation::Batch,
    ) -> Result<()> {
        ensure!(
            self.is_csv()
                || input
                    .strip_prefix('\'')
                    .unwrap_or(input)
                    .encode_utf16()
                    .count()
                    <= 32767,
            "{} 内容超过单元格长度限制",
            address(at)
        );
        self.validate_batch(at, input, validation)
    }

    fn clipboard_style(&self, at: Coord) -> (usize, Format) {
        self.formats
            .get(&at)
            .copied()
            .unwrap_or_else(|| (self.style_id(at), self.style(at)))
    }

    pub fn copy_block(
        &self,
        before: &[Sheet],
        after: &[Sheet],
        lo: Coord,
        hi: Coord,
        projection: Option<&[usize]>,
    ) -> Result<(CellBlock, String)> {
        ensure!(
            lo.0 <= hi.0
                && lo.1 <= hi.1
                && hi.0 < ROWS
                && hi.1 < COLS
                && (hi.0 - lo.0 + 1) * (hi.1 - lo.1 + 1) <= 100_000,
            "选区过大，请分批复制"
        );
        let last = if let Some(rows) = projection {
            *rows
                .get(lo.0..=hi.0)
                .and_then(|v| v.iter().max())
                .context("选区超出筛选结果")?
        } else {
            hi.0
        };
        ensure!(last < ROWS, "选区行号越界");
        self.index_layout(last, &AtomicBool::new(false))?;
        let mut calc = Calc::with_siblings(self, before, after);
        let mut block = CellBlock {
            origin: Arc::downgrade(&self.base),
            formats: Arc::downgrade(&self.base.formats),
            cells: Vec::new(),
            width: (lo.1..=hi.1).filter(|&c| !self.column_hidden(c)).count(),
        };
        ensure!(block.width > 0, "选区没有可见列");
        let mut tsv = String::new();
        let mut bytes = 0;
        for r in lo.0..=hi.0 {
            let row = match projection {
                Some(rows) => *rows.get(r).context("选区超出筛选结果")?,
                None => r,
            };
            ensure!(row < ROWS, "筛选行已变化，请重新选择");
            if self.row_hidden(row) {
                continue;
            }
            if !block.cells.is_empty() {
                tsv.push('\n');
            }
            let mut first = true;
            for c in lo.1..=hi.1 {
                if self.column_hidden(c) {
                    continue;
                }
                let at = (row, c);
                let mut record = Record::capture(self, at);
                let shown = calc.display(at);
                if !first {
                    tsv.push('\t');
                }
                first = false;
                if shown.is_empty() && block.width == 1 {
                    tsv.push_str("\"\"");
                } else {
                    csv::field(&mut tsv, &shown, b'\t');
                }
                record.value = if record.formula {
                    match calc.value(at) {
                        Ok(Scalar::Number(n)) => Some(n.to_string()),
                        Ok(Scalar::Text(text)) => Some(text_input(&text)),
                        Ok(_)
                        | Err(
                            CalcError::Divide
                            | CalcError::Empty
                            | CalcError::Value
                            | CalcError::Ref
                            | CalcError::Num,
                        ) => Some(shown),
                        Err(_) => calc.fallback(at).map(|s| {
                            if numeric(&s) {
                                s.into_owned()
                            } else {
                                text_input(&s)
                            }
                        }),
                    }
                } else {
                    None
                };
                bytes += record.raw.len() + record.value.as_ref().map_or(0, String::len);
                ensure!(
                    bytes + tsv.len() <= 64 * 1024 * 1024,
                    "复制内容超过 64 MiB，请缩小选区"
                );
                block.cells.push(record);
            }
        }
        ensure!(!block.cells.is_empty(), "选区没有可见行");
        ensure!(self.load_error().is_none(), "选区未能完整读取，已取消复制");
        Ok((block, tsv))
    }
}

impl CellBlock {
    pub fn same_sheet(&self, sheet: &Sheet) -> bool {
        self.origin.ptr_eq(&Arc::downgrade(&sheet.base))
    }
    pub fn size(&self) -> Coord {
        (self.cells.len() / self.width, self.width)
    }
    pub fn can_move(&self, sheet: &Sheet) -> bool {
        self.same_sheet(sheet)
            && self.cells.iter().all(|c| {
                !sheet.locked(c.at)
                    && sheet.merged_bounds(c.at) == (c.at, c.at)
                    && !sheet.cell_hidden(c.at)
                    && sheet.is_formula(c.at) == c.formula
                    && sheet.is_literal(c.at) == c.literal
                    && sheet.clipboard_style(c.at) == c.style
                    && if c.literal {
                        sheet.literal_text(c.at) == c.raw
                    } else {
                        sheet.input(c.at) == c.raw
                    }
            })
    }

    /// Validate the entire rectangle before changing either side. The result
    /// includes the last *view* coordinate for the pasted selection.
    pub fn paste(
        &self,
        sheet: &mut Sheet,
        start: Coord,
        projection: Option<&[usize]>,
        options: impl Into<PasteOptions>,
    ) -> Result<(bool, Coord)> {
        let options = options.into();
        if options.kind == Paste::Move {
            ensure!(
                !options.transpose && !options.skip_blanks,
                "移动单元格不支持转置或跳过空白"
            );
            let (mut sheets, changed, end) = self.moved(
                vec![sheet.clone()],
                0,
                start,
                projection,
                &AtomicBool::new(false),
            )?;
            *sheet = sheets.remove(0);
            return Ok((changed, end));
        }
        self.place(
            sheet,
            start,
            projection,
            options,
            None,
            &AtomicBool::new(false),
        )
    }

    /// Work on an owned snapshot. Check formulas on the other sheets before
    /// the editor can commit the move as one undoable change.
    pub fn moved(
        &self,
        mut sheets: Vec<Sheet>,
        index: usize,
        start: Coord,
        projection: Option<&[usize]>,
        stop: &AtomicBool,
    ) -> Result<(Vec<Sheet>, bool, Coord)> {
        let sheet = sheets.get_mut(index).context("剪切工作表不存在")?;
        sheet.finish_index(stop)?;
        ensure!(
            !stop.load(std::sync::atomic::Ordering::Relaxed),
            "已取消剪切"
        );
        let mut route = relocation::Route::default();
        let (changed, end) = self.place(
            sheet,
            start,
            projection,
            Paste::Move,
            Some(&mut route),
            stop,
        )?;
        if changed && !sheet.is_csv() {
            route.update(&mut sheets, index, stop)?;
        }
        Ok((sheets, changed, end))
    }

    fn place(
        &self,
        sheet: &mut Sheet,
        start: Coord,
        projection: Option<&[usize]>,
        options: impl Into<PasteOptions>,
        mut route: Option<&mut relocation::Route>,
        stop: &AtomicBool,
    ) -> Result<(bool, Coord)> {
        ensure!(!sheet.readonly(), "工作表不可编辑");
        let options = options.into();
        let mode = options.kind;
        ensure!(
            !sheet.is_csv() || !matches!(mode, Paste::Formulas | Paste::Formats),
            "CSV 不支持粘贴公式或格式"
        );
        if mode == Paste::Move {
            ensure!(
                self.can_move(sheet),
                "剪切来源已变化或不可移动，原内容已保留，请重新剪切"
            );
        }
        let (height, width) = options.shape(self.size());
        let mut cols = Vec::with_capacity(width);
        let mut col = start.1;
        for _ in 0..width {
            col = sheet
                .visible_column(col, false)
                .context("粘贴区域超出最右列")?;
            cols.push(col);
            col += 1;
        }
        let same_table = self.formats.ptr_eq(&Arc::downgrade(&sheet.base.formats));
        let mut style_ids = HashMap::new();
        let mut changes = Vec::with_capacity(self.cells.len());
        let mut validation = validation::Batch::default();
        let mut view_row = start.0;
        for r in 0..height {
            if r > 0 {
                view_row += 1;
            }
            let row = if let Some(rows) = projection {
                *rows
                    .get(view_row)
                    .context("粘贴内容超过筛选结果，请先恢复原表")?
            } else {
                view_row = sheet
                    .visible_row(view_row, false)
                    .context("粘贴区域超出最后一行")?;
                view_row
            };
            ensure!(row < ROWS && !sheet.row_hidden(row), "粘贴区域超出可见行");
            for (j, &col) in cols.iter().enumerate() {
                if (r * width + j).is_multiple_of(512) {
                    ensure!(
                        !stop.load(std::sync::atomic::Ordering::Relaxed),
                        "操作已取消"
                    );
                }
                let (source_row, source_col) = options.shape((r, j));
                let cell = &self.cells[source_row * self.width + source_col];
                if (options.skip_blanks && cell.raw.is_empty())
                    || (mode == Paste::Formulas && !cell.formula)
                {
                    continue;
                }
                let dest = (row, col);
                ensure!(
                    !sheet.locked(dest) && sheet.merged_bounds(dest) == (dest, dest),
                    "{} 受保护或属于合并区域，未粘贴任何内容",
                    address(dest)
                );
                if let Some(route) = &mut route {
                    route.record(cell.at, dest);
                }
                let raw = if mode == Paste::Formats {
                    None
                } else {
                    let input = cell.input(sheet.is_csv(), dest, mode)?;
                    sheet.validate_paste(dest, &input, &mut validation)?;
                    Some(input)
                };
                let style = if sheet.is_csv() || matches!(mode, Paste::Values | Paste::Formulas) {
                    None
                } else if same_table {
                    Some(cell.style)
                } else {
                    let fmt = cell.style.1;
                    let id = *style_ids.entry(cell.style.0).or_insert_with(|| {
                        sheet
                            .base
                            .formats
                            .iter()
                            .position(|&s| s == fmt)
                            .or_else(|| sheet.base.formats.iter().position(|s| s.num == fmt.num))
                            .unwrap_or(0)
                    });
                    Some((id, fmt))
                };
                changes.push((dest, raw, style));
            }
        }
        ensure!(sheet.load_error().is_none(), "粘贴目标读取失败，已取消粘贴");
        let mut changed = false;
        if mode == Paste::Move {
            let targets: BTreeSet<_> = changes.iter().map(|c| c.0).collect();
            ensure!(targets.len() == changes.len(), "目标行重复，已取消剪切");
            for cell in self.cells.iter().filter(|cell| !targets.contains(&cell.at)) {
                sheet.validate_input(cell.at, "")?;
            }
            for cell in &self.cells {
                if !targets.contains(&cell.at) {
                    changed |= sheet.set(cell.at, String::new());
                    if !sheet.is_csv() {
                        let normal = sheet.base.formats.first().copied().unwrap_or_default();
                        changed |= cell.style != (0, normal);
                        sheet.store_style_from(cell.at, 0, normal);
                    }
                }
            }
        }
        for (dest, value, style) in changes {
            if let Some(value) = value {
                changed |= sheet.set_input(dest, value);
            }
            if let Some((base, fmt)) = style
                && sheet.clipboard_style(dest) != (base, fmt)
            {
                sheet.store_style_from(dest, base, fmt);
                changed = true;
            }
        }
        Ok((changed, (view_row, cols[width - 1])))
    }
}
