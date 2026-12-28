//! Append selected worksheets by header name to an independent values-only workbook.
use super::*;
mod output;
#[cfg(test)]
mod tests;

const MAX_CELLS: usize = 70_000_000;
const PREVIEW: usize = 30;

#[derive(Clone, Debug)]
pub struct Options {
    /// Source order, not sorted by tab position. All indices are zero based.
    pub sheets: Vec<usize>,
    pub header: usize,
    /// Hidden columns are always excluded, as in values-only exports.
    pub include_hidden: bool,
    pub source: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            sheets: Vec::new(),
            header: 0,
            include_hidden: false,
            source: true,
        }
    }
}

#[derive(Default, Debug)]
pub struct Report {
    pub rows: usize,
    /// Rows with no values in any visible column, after skipping hidden rows.
    pub skipped_blank: usize,
    pub skipped_hidden: usize,
    pub headers: Vec<String>,
    pub preview: Vec<Vec<String>>,
    pub per_sheet: Vec<(String, usize)>,
    pub formulas: FormulaReport,
}

struct Plan {
    sheet: usize,
    last: usize,
    columns: Vec<usize>,
    // (output index, source field slot), ordered for the worksheet XML.
    // Retain even blank headers so no populated columns disappear silently.
    mapping: Vec<(Option<usize>, usize)>,
}

fn validate(sh: &Sheet, at: Coord, f: &Field, report: &mut Report) -> Result<()> {
    ensure!(
        !f.unavailable,
        "「{}」{} 的公式无法计算且没有可用缓存，请先检查该单元格",
        sh.name,
        address(at)
    );
    report.formulas.record(sh, at, f.cached, f.unavailable);
    Ok(())
}

fn provenance(index: &HashMap<String, usize>, title: &str) -> String {
    if !index.contains_key(title) {
        return title.to_owned();
    }
    (2..)
        .map(|n| format!("{title} ({n})"))
        .find(|s| !index.contains_key(s))
        .unwrap()
}

impl Options {
    fn plan(&self, book: &Book, progress: &Progress, report: &mut Report) -> Result<Vec<Plan>> {
        ensure!(self.sheets.len() >= 2, "至少选择两张工作表");
        ensure!(self.header < ROWS, "表头行超出工作表范围");
        let mut inputs = HashSet::new();
        let mut labels = HashMap::new();
        let mut total = 0usize;
        let mut plans = Vec::new();
        if self.source {
            report.headers.resize(2, String::new());
        }
        for &sheet in &self.sheets {
            progress.check()?;
            let sh = book.sheets.get(sheet).context("所选工作表已不存在")?;
            ensure!(inputs.insert(sheet), "工作表「{}」被重复选择", sh.name);
            sh.finish_index(&progress.stop)?;
            progress.check()?;
            let (last, right) = sh.view_extent();
            ensure!(
                self.header <= last && last < ROWS && right < COLS,
                "「{}」的第 {} 行不在有效区域内，请检查表头行",
                sh.name,
                self.header + 1
            );
            let columns = (0..=right)
                .filter(|&c| !sh.column_hidden(c))
                .collect::<Vec<_>>();
            ensure!(!columns.is_empty(), "「{}」没有可见列", sh.name);
            total = total.saturating_add((last - self.header + 1).saturating_mul(columns.len()));
            ensure!(
                total <= MAX_CELLS,
                "合并区域超过 7000 万个单元格，请减少所选工作表"
            );
            let mut mapping = Vec::with_capacity(columns.len());
            let mut seen = HashMap::new();
            let mut calc = Calc::workbook(book, sheet).cancellable(&progress.stop);
            sh.stream_selected(
                &columns,
                progress,
                &mut calc,
                self.header..self.header + 1,
                &|_| true,
                |row, fields| {
                    for (slot, (&column, field)) in columns.iter().zip(fields).enumerate() {
                        validate(sh, (row, column), field, report)?;
                        let name = field.value.trim();
                        if name.is_empty() {
                            mapping.push((None, slot));
                            continue;
                        }
                        let target = match labels.get(name) {
                            Some(&dest) => dest,
                            None => {
                                let dest = report.headers.len();
                                ensure!(dest < COLS, "合并后的表头超过 XLSX 单表列数上限");
                                report.headers.push(name.to_owned());
                                labels.insert(name.to_owned(), dest);
                                dest
                            }
                        };
                        if let Some(previous) = seen.insert(target, column) {
                            bail!(
                                "「{}」表头“{}”重复，位于 {} 和 {}，请先改名",
                                sh.name,
                                name,
                                address((row, previous)),
                                address((row, column))
                            );
                        }
                        mapping.push((Some(target), slot));
                    }
                    Ok(())
                },
            )?;
            ensure!(
                !seen.is_empty(),
                "「{}」第 {} 行没有可见表头",
                sh.name,
                self.header + 1
            );
            mapping.sort_unstable();
            plans.push(Plan {
                sheet,
                last,
                columns,
                mapping,
            });
        }
        if self.source {
            report.headers[0] = provenance(&labels, "来源工作表");
            report.headers[1] = provenance(&labels, "原行号");
        }
        Ok(plans)
    }
}

impl Book {
    /// Build a fully independent snapshot. It contains no formulas, external
    /// links or original worksheet parts. Cached results are identified in
    /// the report, and unavailable results abort the entire operation.
    pub fn combine(&self, options: &Options, progress: &Progress) -> Result<(Book, Report)> {
        progress.check()?;
        progress.rows.store(0, Relaxed);
        let mut report = Report::default();
        let plans = options.plan(self, progress, &mut report)?;
        progress.rows.store(0, Relaxed);
        let result = output::book(self, options, &plans, &mut report, progress)?;
        Ok((result, report))
    }
}
