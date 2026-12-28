//! Sparse differences over the immutable on-disk row/column metadata.
//! A drag updates only edited rows, even for million-row workbooks. Prefix
//! corrections include a count of default-height rows because the grid and
//! the printer may use different defaults for a file without a sheetFormatPr.
use super::*;

#[derive(Default, Clone, Copy)]
pub(super) struct RowEdit {
    height: Option<Option<f32>>,
    hidden: Option<bool>,
    points: f64,
    defaults: i32,
}

#[derive(Default, Clone)]
pub(super) struct Sizing {
    pub rows: BTreeMap<usize, RowEdit>,
    pub columns: BTreeMap<usize, bool>,
    hidden: Option<Arc<Vec<u32>>>,
}

impl Sizing {
    pub fn len(&self) -> usize {
        self.rows.len() + self.columns.len()
    }
    pub fn offset(&self, row: usize, default: f32) -> f64 {
        self.rows.range(..row).next_back().map_or(0., |(_, v)| {
            v.points + f64::from(v.defaults) * f64::from(default)
        })
    }
    pub fn render(&self, r: usize, original: Option<Node>, inner: &str) -> String {
        let edit = self.rows.get(&r).copied().unwrap_or_default();
        let mut open = original.map_or_else(
            || format!(r#"<row r="{}""#, r + 1),
            |row| opening(row).to_owned(),
        );
        // Remove only attributes we own, retaining namespaced extensions,
        // outline, style and row-specific metadata.
        if let Some(row) = original {
            let skip = row.range().start;
            for a in row.attributes().rev() {
                if a.namespace().is_none()
                    && match a.name() {
                        "ht" | "customHeight" => edit.height.is_some(),
                        "hidden" => edit.hidden.is_some(),
                        _ => false,
                    }
                {
                    let range = a.range();
                    open.replace_range(range.start - skip..range.end - skip, "");
                }
            }
            open.truncate(open.trim_end().len());
        }
        if let Some(Some(height)) = edit.height {
            open.push_str(&format!(r#" ht="{height}" customHeight="1""#));
        }
        if edit.hidden == Some(true) {
            open.push_str(r#" hidden="1""#);
        }
        let tag = original.map_or("row", qname);
        format!("{open}>{inner}</{tag}>")
    }
}

impl Sheet {
    pub(super) fn with_hidden<T>(&self, read: impl FnOnce(&[u32]) -> T) -> T {
        if let Some(hidden) = &self.sizing.hidden {
            read(hidden)
        } else {
            self.with_heights(|h| read(&h.hidden))
        }
    }
    pub(super) fn edited_height(&self, row: usize) -> Option<Option<f32>> {
        self.sizing.rows.get(&row)?.height
    }

    /// Row heights are in points. None restores automatic height.
    pub fn set_row_height(&mut self, row: usize, height: Option<f32>) -> bool {
        self.set_row_heights(row..row.saturating_add(1), height)
    }
    pub fn set_row_heights(&mut self, rows: Range<usize>, height: Option<f32>) -> bool {
        if rows.is_empty()
            || rows.end > ROWS
            || rows.len() > 100_000
            || height.is_some_and(|h| !h.is_finite() || h <= 0.)
            || self.readonly()
        {
            return false;
        }
        let height = height.map(|h| (h.clamp(0.75, 409.5) * 20.).round() / 20.);
        if rows
            .clone()
            .all(|row| self.custom_row_height(row) == height)
        {
            return false;
        }
        let mut sizing = std::mem::take(&mut self.sizing);
        let edits = Arc::make_mut(&mut sizing);
        self.with_heights(|base| {
            for row in rows {
                edits.rows.entry(row).or_default().height =
                    (height != base.get(row)).then_some(height);
            }
            edits.reindex(base, false);
        });
        self.sizing = sizing;
        true
    }

    pub fn set_rows_hidden(&mut self, rows: Range<usize>, hidden: bool) -> Result<bool> {
        ensure!(
            !rows.is_empty() && rows.end <= ROWS && rows.len() <= 100_000,
            "每次可调整 1 至 10 万行"
        );
        ensure!(!self.is_csv() && !self.readonly(), "当前工作表不支持隐藏行");
        ensure!(
            !rows.clone().any(|row| self.filtered_row(row)),
            "请先清除文件中原有的自动筛选条件"
        );
        if rows.clone().all(|row| self.row_hidden(row) == hidden) {
            return Ok(false);
        }
        if hidden {
            let total = self.with_hidden(|xs| {
                xs.len() + rows.len()
                    - (xs.partition_point(|&x| (x as usize) < rows.end)
                        - xs.partition_point(|&x| (x as usize) < rows.start))
            });
            ensure!(total < ROWS, "至少需要保留一行可见");
        }
        let mut sizing = std::mem::take(&mut self.sizing);
        let edits = Arc::make_mut(&mut sizing);
        self.with_heights(|base| {
            for row in rows {
                let original = base.hidden.binary_search(&(row as u32)).is_ok();
                edits.rows.entry(row).or_default().hidden = (hidden != original).then_some(hidden);
            }
            edits.reindex(base, true);
        });
        self.sizing = sizing;
        Ok(true)
    }
    pub fn set_columns_hidden(&mut self, cols: Range<usize>, hidden: bool) -> Result<bool> {
        ensure!(!cols.is_empty() && cols.end <= COLS, "请选择有效的列");
        ensure!(!self.is_csv() && !self.readonly(), "当前工作表不支持隐藏列");
        if cols.clone().all(|c| self.column_hidden(c) == hidden) {
            return Ok(false);
        }
        if hidden {
            ensure!(
                (0..COLS).any(|c| !cols.contains(&c) && !self.column_hidden(c)),
                "至少需要保留一列可见"
            );
        }
        let mut sizing = std::mem::take(&mut self.sizing);
        let edits = &mut Arc::make_mut(&mut sizing).columns;
        let base = &self.data().hidden_columns;
        for col in cols {
            if hidden == base.contains(&col) {
                edits.remove(&col);
            } else {
                edits.insert(col, hidden);
            }
        }
        self.sizing = sizing;
        Ok(true)
    }
}

impl Sizing {
    fn reindex(&mut self, base: &dimensions::RowHeights, visibility: bool) {
        let mut points = 0.;
        let mut defaults = 0;
        self.rows.retain(|&r, edit| {
            if edit.height.is_none() && edit.hidden.is_none() {
                return false;
            }
            let height = base.get(r);
            let hidden = base.hidden.binary_search(&(r as u32)).is_ok();
            let mut add = |height: Option<f32>, hidden: bool, sign: i32| {
                if !hidden {
                    if let Some(h) = height {
                        points += f64::from(h) * f64::from(sign);
                    } else {
                        defaults += sign;
                    }
                }
            };
            add(height, hidden, -1);
            add(
                edit.height.unwrap_or(height),
                edit.hidden.unwrap_or(hidden),
                1,
            );
            edit.points = points;
            edit.defaults = defaults;
            true
        });
        if visibility {
            self.hidden = self.rows.values().any(|e| e.hidden.is_some()).then(|| {
                let mut hidden = Vec::with_capacity(base.hidden.len());
                let mut next = 0;
                for (&r, change) in &self.rows {
                    let Some(hide) = change.hidden else {
                        continue;
                    };
                    let row = r as u32;
                    let before = base.hidden.partition_point(|&n| n < row);
                    hidden.extend_from_slice(&base.hidden[next..before]);
                    if hide {
                        hidden.push(row);
                    }
                    next = before + usize::from(base.hidden.get(before) == Some(&row));
                }
                hidden.extend_from_slice(&base.hidden[next..]);
                Arc::new(hidden)
            });
        }
    }
}
