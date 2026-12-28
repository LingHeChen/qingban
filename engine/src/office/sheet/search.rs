use super::*;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

#[derive(Clone, Copy, PartialEq, Default)]
pub enum SearchIn {
    #[default]
    Both,
    Values,
    Formulas,
}
#[derive(Clone, Copy, Default)]
pub struct CellSearch {
    pub sheet: Option<usize>,
    pub field: SearchIn,
    pub sensitive: bool,
    pub whole: bool,
    pub visible_only: bool,
}

impl Book {
    /// Search visible sheets in workbook order. The caller can stream results
    /// straight to the UI and stop by returning false or setting the flag.
    pub fn find_cells(
        &self,
        query: &str,
        cancelled: &AtomicBool,
        emit: impl FnMut(usize, Coord) -> bool,
    ) -> Result<()> {
        self.search_cells(query, CellSearch::default(), cancelled, emit)
    }
    pub fn search_cells(
        &self,
        query: &str,
        options: CellSearch,
        cancelled: &AtomicBool,
        mut emit: impl FnMut(usize, Coord) -> bool,
    ) -> Result<()> {
        if query.is_empty() || cancelled.load(Relaxed) {
            return Ok(());
        }
        let lower = |s: &str| s.chars().flat_map(char::to_lowercase).collect::<String>();
        let query = if options.sensitive {
            query.to_owned()
        } else {
            lower(query)
        };
        let needle = memchr::memmem::Finder::new(&query);
        let exact_case = options.sensitive || !query.chars().any(|ch| ch.is_lowercase());
        let matches = |value: &str| {
            if value.is_empty() || value.len() < query.len() && value.is_ascii() {
                return false;
            }
            let folded;
            let s = if exact_case {
                value
            } else if value.is_ascii() {
                if options.whole {
                    return value.eq_ignore_ascii_case(&query);
                }
                folded = value.to_ascii_lowercase();
                &folded
            } else {
                folded = lower(value);
                &folded
            };
            if options.whole {
                s == query
            } else {
                needle.find(s.as_bytes()).is_some()
            }
        };
        let numbers = query.bytes().all(|c| b"0123456789 .-:,%".contains(&c));
        for (i, sheet) in self.sheets.iter().enumerate().filter(|(_, s)| !s.hidden) {
            if cancelled.load(Relaxed) {
                break;
            }
            if options.sheet.is_some_and(|wanted| wanted != i) {
                continue;
            }
            let mut found_at = |at| (options.visible_only && sheet.cell_hidden(at)) || emit(i, at);
            if sheet.is_csv() {
                if options.field == SearchIn::Formulas {
                    continue;
                }
                for pos in sheet.populated() {
                    if cancelled.load(Relaxed) || matches(&sheet.input(pos)) && !found_at(pos) {
                        return Ok(());
                    }
                }
                continue;
            }
            let data = sheet.load()?;
            let mut calc = Calc::workbook(self, i);
            let mut edits = sheet.edits.iter().peekable();
            let mut check = |at: Coord, base: Option<&Cell>| {
                if cancelled.load(Relaxed) {
                    return false;
                }
                let found = if options.field == SearchIn::Formulas {
                    if let Some(cell) = base {
                        cell.cache.is_some() && matches(&cell.input)
                    } else {
                        sheet.is_formula(at) && matches(&sheet.input(at))
                    }
                } else if options.field == SearchIn::Values
                    && base.map_or_else(|| sheet.is_formula(at), |cell| cell.cache.is_some())
                {
                    matches(&calc.display(at))
                } else if let Some(cell) = base {
                    let raw = &cell.input;
                    if raw.is_empty() {
                        return true;
                    }
                    if matches(raw) {
                        true
                    } else if cell.cache.is_some() {
                        matches(&calc.display(at))
                    } else if numbers && !cell.literal {
                        let fmt = sheet
                            .formats
                            .get(&at)
                            .map(|(_, fmt)| fmt)
                            .or_else(|| sheet.base.formats.get(cell.style))
                            .map_or(NumberFormat::General, |f| f.num);
                        fmt != NumberFormat::General
                            && raw
                                .parse::<f64>()
                                .ok()
                                .and_then(|x| fmt.render(x, sheet.date1904))
                                .is_some_and(|s| matches(&s))
                    } else {
                        false
                    }
                } else {
                    matches(&sheet.input(at)) || matches(&calc.display(at))
                };
                !found || found_at(at)
            };
            // Merge the editable overlay with the source in reading order.
            let mut visit = |at: Coord, cell: &Cell| {
                while let Some(&(&pos, _)) = edits.peek() {
                    if pos > at {
                        break;
                    }
                    edits.next();
                    if !check(pos, None) {
                        return false;
                    }
                    if pos == at {
                        return true;
                    }
                }
                check(at, Some(cell))
            };
            let complete = if let Some(data) = &data.paged {
                data.visit_cells(cancelled, visit)?
            } else {
                data.cells.iter().all(|(&at, cell)| visit(at, cell))
            };
            if !complete || !edits.all(|(&pos, _)| check(pos, None)) {
                break;
            }
        }
        Ok(())
    }
}
