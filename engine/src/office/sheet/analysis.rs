//! Read-only adapter for the headless processor. Stream stored values instead of
//! formatting cells for the viewport or populating its row cache.
use super::*;

impl Book {
    /// A selection never carries sibling data, even if another sheet changed.
    #[cfg(feature = "mcp")]
    pub fn selection_snapshot(&self, index: usize) -> Sheet {
        let mut sheet = self.sheets[index].clone();
        sheet.rebuild_cache |= self.sheets.iter().any(Sheet::values_changed);
        sheet
    }
    /// No viewport is prepared. A read-only job can consume stored archives
    /// up to the existing 4 GiB uncompressed package ceiling.
    pub fn open_for_analysis(path: &std::path::Path) -> Result<Self> {
        Ok(Self::open_for_analysis_with_warning(path)?.0)
    }
    pub(crate) fn open_for_analysis_with_warning(path: &std::path::Path) -> Result<(Self, String)> {
        if legacy::target(path) == Some(crate::Kind::Sheet) {
            let import = legacy::import(path, &Default::default())?;
            let pkg = Package::workbook(import.bytes)?;
            return Ok((
                Self::read_directory(pkg, &Default::default())?,
                import.warning,
            ));
        }
        let file = Source::open_bounded(path, 4096)?;
        let pkg = Package::with_limit(file, 4 * 1024 * 1024 * 1024)?;
        Ok((
            Self::read_directory(pkg, &LoadProgress::default())?,
            String::new(),
        ))
    }
}

fn projection(rows: &Range<usize>, columns: &[usize]) -> Result<Vec<bool>> {
    ensure!(
        rows.start <= rows.end && rows.end <= ROWS,
        "读取行号超出范围"
    );
    let mut keep = vec![false; COLS];
    for &col in columns {
        ensure!(col < COLS, "读取列号超出范围");
        keep[col] = true;
    }
    Ok(keep)
}

impl Sheet {
    /// Row and column numbers are zero-based. Formulas use the saved Excel
    /// result (including an empty cache), never the formula text. Returns the
    /// exclusive end row, including gaps before the last physical row.
    pub fn visit_saved_columns(
        &self,
        rows: Range<usize>,
        columns: &[usize],
        mut visit: impl FnMut(Coord, &str, bool) -> Result<()>,
    ) -> Result<usize> {
        ensure!(
            !self.is_csv() && self.edit_count() == 0,
            "仅可读取未编辑的 XLSX 工作表"
        );
        let keep = projection(&rows, columns)?;
        let data = self.load()?;
        if let Some(paged) = &data.paged {
            paged.visit_saved(rows, &keep, None, visit)
        } else {
            for (&pos, cell) in data.cells.range((rows.start, 0)..(rows.end, 0)) {
                if keep[pos.1] {
                    visit(
                        pos,
                        cell.cache.as_deref().unwrap_or(&cell.input),
                        cell.cache.is_some(),
                    )?;
                }
            }
            Ok(rows.end.min(data.extent.0 + 1))
        }
    }
}

#[cfg(feature = "mcp")]
impl Sheet {
    /// Row reads and streamed patches use the same literal/formula policy.
    pub(crate) fn analysis_value(&self, at: Coord) -> (Cow<'_, str>, bool) {
        if self.is_csv() {
            return (self.input(at), false);
        }
        if let Some(value) = self.cached(at) {
            return (value, true);
        }
        let value = self.input(at);
        if value.starts_with('=') && self.is_formula(at) {
            (Cow::Borrowed(""), true)
        } else if value.starts_with('\'') {
            (self.literal_text(at), false)
        } else {
            (value, false)
        }
    }

    /// Merge ordered edits into the paged XML scan. Both sources are sorted
    /// by (row, column). A patch can replace, clear, or insert a missing cell.
    /// The return value is the stored extent; the live extent can be larger.
    pub(crate) fn visit_live_columns(
        &self,
        rows: Range<usize>,
        columns: &[usize],
        stop: &AtomicBool,
        mut visit: impl FnMut(Coord, &str, bool) -> Result<()>,
    ) -> Result<usize> {
        let keep = projection(&rows, columns)?;
        let paged = self.load()?.paged.as_ref().context("需要分页工作表")?;
        let mut edits = self
            .edits
            .range((rows.start, 0)..(rows.end, 0))
            .filter_map(|(&pos, _)| keep[pos.1].then_some(pos))
            .peekable();
        if edits.peek().is_none() {
            return paged.visit_saved(rows, &keep, Some(stop), visit);
        }
        let after = paged.visit_saved(rows, &keep, Some(stop), |at, value, formula| {
            while let Some(p) = edits.next_if(|&p| p <= at) {
                let (text, is_formula) = self.analysis_value(p);
                visit(p, &text, is_formula)?;
                if p == at {
                    return Ok(());
                }
            }
            visit(at, value, formula)
        })?;
        for p in edits {
            let (text, is_formula) = self.analysis_value(p);
            visit(p, &text, is_formula)?;
        }
        Ok(after)
    }
}
