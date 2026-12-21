//! Spreadsheet cleaning is prepared against a snapshot. The caller can inspect
//! the counts and sample, cancel, or swap the prepared book in one undo step.
//! Any row numbers supplied by a projection retain the displayed order.
use crate::office::{
    formula::{Calc, Scalar},
    sheet::{Book, COLS, Coord, ROWS, Sheet, address},
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};

mod split;
pub use split::{Delimiter, Split};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operation {
    Split(Split),
    Deduplicate { keep_last: bool },
    Highlight { by_row: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub sheet: usize,
    /// The row coordinates index the visible projection, if supplied.
    pub from: Coord,
    pub to: Coord,
    pub visible: Option<Arc<Vec<usize>>>,
    /// Use the actual last row of a lazily indexed sheet.
    pub through_end: bool,
    pub header: bool,
    pub trim: bool,
    pub ignore_case: bool,
    /// Composite-key columns, in sheet coordinates. Ignored for cell matching.
    pub keys: Vec<usize>,
    pub operation: Operation,
}

#[derive(Default, Debug)]
pub struct Marks {
    // Sorted physical coordinates avoid storing a hash table for every match.
    positions: Vec<Coord>,
    row_span: Option<(usize, usize)>,
}
impl Marks {
    pub fn contains(&self, mut at: Coord) -> bool {
        if let Some((lo, hi)) = self.row_span {
            if !(lo..=hi).contains(&at.1) {
                return false;
            }
            at.1 = lo;
        }
        self.positions.binary_search(&at).is_ok()
    }
    pub fn first(&self) -> Option<Coord> {
        self.positions.first().copied()
    }
    /// The cursor uses view coordinates. Marks stay attached to original
    /// records across sorts and filters. Visit a composite match only once.
    pub fn next_after(&self, at: Coord, visible: Option<&[usize]>) -> Option<Coord> {
        let first = self.first()?;
        let Some(rows) = visible else {
            let n = self.positions.partition_point(|&pos| pos <= at);
            return Some(self.positions.get(n).copied().unwrap_or(first));
        };
        if rows.is_empty() {
            return None;
        }
        let cursor = at.0.min(rows.len() - 1);
        // On wrap, also inspect the portion before the cursor on its row.
        for offset in 0..=rows.len() {
            let i = (cursor + offset) % rows.len();
            let row = rows[i];
            let col = if offset == 0 {
                at.1.saturating_add(1)
            } else {
                0
            };
            let n = self.positions.partition_point(|&pos| pos < (row, col));
            if let Some(&(r, c)) = self.positions.get(n)
                && r == row
            {
                return Some((i, c));
            }
        }
        None
    }
}

#[derive(Debug)]
pub struct Example {
    pub at: Coord,
    pub matches: Option<Coord>,
    pub fields: Vec<String>,
}

#[derive(Default)]
pub struct Preview {
    pub rows: usize,
    pub groups: usize,
    /// Split or deleted rows, or highlighted items including the first.
    pub affected: usize,
    pub skipped_blank: usize,
    pub conflicts: usize,
    pub formulas: usize,
    pub first_conflict: Option<Coord>,
    pub examples: Vec<Example>,
    pub output: Option<Book>,
    pub marks: Marks,
    /// Inclusive column numbers in the result.
    pub target: (usize, usize),
    pub first_row: usize,
    pub last_row: usize,
}
impl Preview {
    pub fn needs_confirmation(&self) -> bool {
        self.conflicts > 0 || self.formulas > 0
    }
}

// Bound work on accidentally selected full-sheet rectangles. The limits also
// apply to entirely blank selections and to a large expansion from one column.
const MAX_CELLS: usize = 2_000_000;
const MAX_BYTES: usize = 96 * 1024 * 1024;
const SAMPLE: usize = 3;
fn check(stop: &AtomicBool) -> Result<()> {
    ensure!(!stop.load(Relaxed), "操作已取消");
    Ok(())
}

fn sample(s: &str) -> String {
    let mut it = s.chars();
    let mut text = it
        .by_ref()
        .take(80)
        .collect::<String>()
        .replace(['\n', '\r', '\t'], " ");
    if it.next().is_some() {
        text.push('…');
    }
    text
}

fn value(sheet: &Sheet, calc: &mut Calc<'_>, at: Coord) -> Result<String> {
    if sheet.is_csv() || !sheet.is_formula(at) {
        return Ok(sheet.literal_text(at).into_owned());
    }
    // Do not group unrelated formulas by a shared error message or a rounded
    // currency display. Cached values can be stale after an unsaved edit.
    Ok(match calc.value(at) {
        Ok(Scalar::Text(s)) => s,
        Ok(Scalar::Number(n)) => n.to_string(),
        Ok(Scalar::Blank) => String::new(),
        Ok(Scalar::Bool(b)) => if b { "TRUE" } else { "FALSE" }.to_owned(),
        Err(e) => bail!(
            "{} 的公式无法计算（{}），请先检查公式",
            address(at),
            e.label()
        ),
    })
}

impl Request {
    pub fn prepare(&self, book: Book, stop: &AtomicBool) -> Result<Preview> {
        check(stop)?;
        let sheet = book.sheets.get(self.sheet).context("找不到工作表")?;
        ensure!(
            self.from.0 <= self.to.0
                && self.from.1 <= self.to.1
                && self.to.0 < ROWS
                && self.to.1 < COLS,
            "选区超出工作表范围"
        );
        sheet.finish_index(stop)?;
        check(stop)?;
        if !matches!(self.operation, Operation::Highlight { .. }) {
            ensure!(!sheet.readonly(), "工作表受保护，无法修改数据");
        }
        let extent = sheet.view_extent();
        let last = if let Some(map) = &self.visible {
            map.len().checked_sub(1).context("当前筛选结果为空")?
        } else {
            extent.0
        };
        let end = if self.through_end {
            last
        } else {
            self.to.0.min(last)
        };
        let start = self.from.0 + usize::from(self.header);
        ensure!(
            start <= end && end < ROWS,
            "选区内没有数据，请检查选区和表头设置"
        );
        let rows: Vec<_> = if let Some(map) = &self.visible {
            let slice = &map[start..=end];
            let mut unique = std::collections::HashSet::with_capacity(slice.len());
            ensure!(
                slice
                    .iter()
                    .all(|&r| r <= extent.0 && r < ROWS && unique.insert(r)),
                "筛选结果已失效，请重新筛选"
            );
            slice.to_vec()
        } else {
            (start..=end).collect()
        };
        let preview = Preview {
            rows: rows.len(),
            first_row: rows[0],
            last_row: *rows.last().unwrap(),
            target: (self.from.1, self.to.1),
            ..Default::default()
        };
        match &self.operation {
            Operation::Split(options) => options.prepare(self, book, &rows, preview, stop),
            _ => self.duplicates(book, &rows, preview, stop),
        }
    }

    fn duplicates(
        &self,
        book: Book,
        rows: &[usize],
        mut preview: Preview,
        stop: &AtomicBool,
    ) -> Result<Preview> {
        use std::{collections::hash_map::Entry, fmt::Write};
        let sheet = &book.sheets[self.sheet];
        let mut calc = Calc::workbook(&book, self.sheet).cancellable(stop);
        let cells = matches!(self.operation, Operation::Highlight { by_row: false });
        let removing = matches!(self.operation, Operation::Deduplicate { .. });
        let reverse = matches!(self.operation, Operation::Deduplicate { keep_last: true });
        let (first, last) = preview.target;
        if !cells {
            ensure!(!self.keys.is_empty(), "请至少选择一列作为判断依据");
            ensure!(
                self.keys.iter().all(|c| (first..=last).contains(c)),
                "判断列不在选区内"
            );
            preview.marks.row_span = Some((first, last));
        }
        let count = if cells {
            last - first + 1
        } else {
            self.keys.len()
        };
        ensure!(
            count <= COLS && count * rows.len() <= MAX_CELLS,
            "一次最多比对 200 万个单元格，请缩小选区"
        );
        let mut bytes = 0;
        let mut seen = HashMap::<String, (Coord, bool)>::new();
        let mut removed = Vec::new();
        for n in 0..rows.len() {
            check(stop)?;
            let row = rows[if reverse { rows.len() - n - 1 } else { n }];
            for col in first..=if cells { last } else { first } {
                let mut key = String::new();
                let mut blank = true;
                let cols = if cells {
                    std::slice::from_ref(&col)
                } else {
                    &self.keys[..]
                };
                let mut fields = Vec::new();
                for &c in cols {
                    let at = (row, c);
                    let raw = value(sheet, &mut calc, at)?;
                    let part = if self.trim { raw.trim() } else { &raw };
                    if preview.examples.len() < SAMPLE && fields.len() < 5 {
                        fields.push(sample(part));
                    }
                    blank &= part.is_empty();
                    let folded;
                    let part = if self.ignore_case {
                        folded = part.to_lowercase();
                        &folded[..]
                    } else {
                        part
                    };
                    // A length prefix keeps ["a","b|c"] distinct from ["a|b","c"].
                    if cols.len() > 1 {
                        write!(key, "{}:", part.len())?;
                    }
                    key.push_str(part);
                    ensure!(key.len() <= MAX_BYTES, "单行内容过长，请减少判断列");
                }
                if blank {
                    preview.skipped_blank += 1;
                    continue;
                }
                let at = (row, col);
                match seen.entry(key) {
                    Entry::Vacant(slot) => {
                        bytes += slot.key().len();
                        ensure!(
                            bytes <= MAX_BYTES,
                            "不同项的文本总量超过 96 MiB，请缩小选区"
                        );
                        slot.insert((at, false));
                    }
                    Entry::Occupied(mut slot) => {
                        let (kept, repeated) = slot.get_mut();
                        if !*repeated {
                            *repeated = true;
                            preview.groups += 1;
                            if !removing {
                                preview.marks.positions.push(*kept);
                            }
                        }
                        if preview.examples.len() < SAMPLE {
                            preview.examples.push(Example {
                                at,
                                matches: Some(*kept),
                                fields,
                            });
                        }
                        if removing {
                            removed.push(row);
                        } else {
                            preview.marks.positions.push(at);
                        }
                    }
                }
            }
        }
        drop(seen);
        check(stop)?;
        if removing {
            preview.affected = removed.len();
            if !removed.is_empty() {
                removed.sort_unstable();
                preview.output = Some(if sheet.is_csv() {
                    book.remove_csv_rows(&removed, stop)?
                } else {
                    book.remove_xlsx_rows(self.sheet, &removed, stop)?
                });
            }
        } else {
            preview.marks.positions.sort_unstable();
            preview.affected = preview.marks.positions.len();
        }
        check(stop)?;
        Ok(preview)
    }
}
