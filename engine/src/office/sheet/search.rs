use super::*;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

impl Book {
    /// Search visible sheets in workbook order. The caller can stream results
    /// straight to the UI and stop by returning false or setting the flag.
    pub fn find_cells(
        &self,
        query: &str,
        cancelled: &AtomicBool,
        mut emit: impl FnMut(usize, Coord) -> bool,
    ) -> Result<()> {
        if query.is_empty() || cancelled.load(Relaxed) {
            return Ok(());
        }
        let query = query.to_lowercase();
        let needle = memchr::memmem::Finder::new(&query);
        let case_sensitive = !query.chars().any(|ch| ch.is_lowercase());
        let matches = |value: &str| {
            if value.len() < query.len() && value.is_ascii() {
                return false;
            }
            if case_sensitive {
                needle.find(value.as_bytes()).is_some()
            } else {
                needle.find(value.to_lowercase().as_bytes()).is_some()
            }
        };
        let numbers = query.bytes().all(|c| b"0123456789 .-:,%".contains(&c));
        for (i, sheet) in self.sheets.iter().enumerate().filter(|(_, s)| !s.hidden) {
            if cancelled.load(Relaxed) {
                break;
            }
            if sheet.is_csv() {
                for pos in sheet.populated() {
                    if cancelled.load(Relaxed) || matches(&sheet.input(pos)) && !emit(i, pos) {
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
                let found = if let Some(cell) = base {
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
                !found || emit(i, at)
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
