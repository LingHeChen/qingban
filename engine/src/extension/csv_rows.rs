//! Child module of office::sheet::csv. Keep the dialect and original records.
//! Physical lines are not records when a quoted field contains a newline.
use super::*;
use std::sync::atomic::Ordering::Relaxed;

impl Sheet {
    pub(crate) fn set_split_csv(&mut self, at: Coord, value: String) {
        // An explicit trailing empty field is part of the record. Sheet::set
        // treats missing cells and "" as equal, which would omit the separator.
        if value.is_empty() && self.csv.as_ref().is_some_and(|c| at.1 >= c.columns(at.0)) {
            self.edits.insert(at, value);
        } else {
            self.set(at, value);
        }
    }
}

impl Book {
    pub(crate) fn compact_csv(mut self, stop: &AtomicBool) -> Result<Self> {
        let (_, text) = Encoding::read(self.bytes()?)?;
        ensure!(!stop.load(Relaxed), "操作已取消");
        let sh = &mut self.sheets[0];
        let sep = sh.csv.as_ref().context("找不到 CSV 格式")?.sep;
        sh.csv = Some(Arc::new(Csv::index(text, sep, &LoadProgress::default())?));
        sh.edits.clear();
        Ok(self)
    }

    pub(crate) fn remove_csv_rows(&self, deleted: &[usize], stop: &AtomicBool) -> Result<Self> {
        let sheet = &self.sheets[0];
        let base = sheet.csv.as_ref().context("CSV 数据不可用")?;
        let progress = LoadProgress::default();
        let pending;
        let source = if sheet.edits.is_empty() {
            base.as_ref()
        } else {
            let (_, text) = Encoding::read(self.bytes()?)?;
            pending = Csv::index(text, base.sep, &progress)?;
            &pending
        };
        ensure!(
            deleted.last().is_none_or(|&r| r < source.rows.len()),
            "CSV 选区已失效"
        );
        let mut result = String::with_capacity(source.text.len());
        let mut skip = deleted.iter().copied().peekable();
        let mut last_empty = false;
        let mut last_terminator = 0;
        for (r, row) in source.rows.iter().enumerate() {
            ensure!(!stop.load(Relaxed), "操作已取消");
            if skip.next_if_eq(&r).is_some() {
                continue;
            }
            let end = source
                .rows
                .get(r + 1)
                .map_or(source.text.len(), |next| next.start as usize);
            let raw = &source.text[row.start as usize..end];
            let content = raw
                .strip_suffix("\r\n")
                .or_else(|| raw.strip_suffix(['\r', '\n']))
                .unwrap_or(raw);
            last_empty = content.is_empty();
            last_terminator = raw.len() - content.len();
            result.push_str(raw);
        }
        ensure!(skip.next().is_none(), "CSV 行号不连续");
        if last_terminator > 0 && !source.text.ends_with(['\r', '\n']) {
            result.truncate(result.len() - last_terminator);
            if last_empty {
                result.push_str("\"\"");
            }
        }
        let next = Csv::index(result, source.sep, &progress)?;
        ensure!(
            next.rows.len() + deleted.len() == source.rows.len(),
            "无法完整保留 CSV 记录"
        );
        let mut sheet = sheet.clone();
        sheet.csv = Some(Arc::new(next));
        sheet.edits.clear();
        Ok(Self {
            pkg: None,
            sheets: vec![sheet],
            active: 0,
        })
    }
}
