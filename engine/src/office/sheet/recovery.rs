//! A value-only edit to a paged workbook must not trigger XML reserialization
//! of every row. The immutable source is stored once, separately from the set
//! of changed coordinates. Structural and formatting changes use normal saves.
use super::*;
use crate::text_file::Encoding;
use std::{io::BufRead, sync::Weak};

enum SourceKey {
    Archive(Weak<SourceZip>),
    Csv(Weak<csv::Csv>, Encoding),
}

/// A weak identity, never an on-disk filename or a pointer used after free.
/// Retaining this value must not pin a potentially very large workbook.
pub struct RecoveryBase(SourceKey);

impl RecoveryBase {
    pub fn same_as(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (SourceKey::Archive(a), SourceKey::Archive(b)) => a.ptr_eq(b),
            (SourceKey::Csv(a, ae), SourceKey::Csv(b, be)) => ae == be && a.ptr_eq(b),
            _ => false,
        }
    }
}

impl Book {
    pub fn recovery_base(&self) -> Option<RecoveryBase> {
        // CSV edits may contain characters the original byte encoding cannot
        // represent. Preserve them exactly in the UTF-8 journal, even for a
        // tiny file, while leaving the source encoding and delimiter intact.
        if self.pkg.is_some() && !self.is_large()
            || self.sheets.iter().any(|s| {
                s.edit_count() != s.edits.len()
                    || s.layer.changed()
                    || (!s.is_csv() && s.base.path.is_empty())
            })
        {
            return None;
        }
        let source = match &self.pkg {
            Some(pkg) => SourceKey::Archive(Arc::downgrade(&pkg.1)),
            None => {
                let s = self.sheets.first()?;
                SourceKey::Csv(Arc::downgrade(s.csv.as_ref()?), s.csv_encoding)
            }
        };
        Some(RecoveryBase(source))
    }

    pub fn write_recovery_base(&self, file: &mut std::fs::File) -> Result<()> {
        ensure!(self.recovery_base().is_some(), "此工作簿需要完整备份");
        if let Some(pkg) = &self.pkg {
            pkg.0.check()?;
            let bytes = std::io::copy(&mut pkg.0.cursor(), file)?;
            ensure!(bytes == pkg.0.len(), "备份底稿不完整");
            pkg.0.check()?;
        } else {
            let mut csv = self.clone();
            csv.sheets[0].edits = Default::default();
            csv.write_csv(file)?;
        }
        Ok(())
    }

    pub fn write_recovery_edits(&self, mut out: impl Write) -> Result<()> {
        ensure!(self.recovery_base().is_some(), "此工作簿需要完整备份");
        let names: Vec<_> = self.sheets.iter().map(|s| &s.name).collect();
        serde_json::to_writer(&mut out, &(1_u8, self.active, names))?;
        writeln!(out)?;
        for (index, sheet) in self.sheets.iter().enumerate() {
            for (&(row, col), value) in sheet.edits.iter() {
                serde_json::to_writer(&mut out, &(index, row, col, value))?;
                writeln!(out)?;
            }
        }
        out.flush()?;
        Ok(())
    }

    /// Consuming the newly read base ensures a failed decode can never leave
    /// a partially updated workbook in a live tab.
    pub fn with_recovery_edits(mut self, input: impl BufRead) -> Result<Self> {
        ensure!(
            self.uses_original_parts()
                || self.kind() == crate::Kind::Csv
                    && self.sheets.len() == 1
                    && self.sheets[0].edits.is_empty(),
            "需要未经修改的备份底稿"
        );
        let mut lines = input.lines();
        let first = lines.next().context("备份缺少工作表目录")??;
        let (version, active, names): (u8, usize, Vec<String>) = serde_json::from_str(&first)?;
        ensure!(
            version == 1
                && names.iter().eq(self.sheets.iter().map(|s| &s.name))
                && self.sheets.get(active).is_some_and(|s| !s.hidden),
            "备份中的工作表与底稿不匹配"
        );
        self.active = active;
        let mut previous = None;
        for line in lines {
            let (i, r, c, value): (usize, usize, usize, String) = serde_json::from_str(&line?)?;
            let sheet = self.sheets.get_mut(i).context("找不到备份中的工作表")?;
            ensure!(
                r < ROWS && c < COLS && previous.is_none_or(|prev| (i, r, c) > prev),
                "备份单元格坐标无效"
            );
            previous = Some((i, r, c));
            // These are the exact stored inputs, including escaped literals,
            // clears and formulas. Re-parsing them as user input loses types.
            if sheet.edits.is_empty() {
                sheet.layer.invalidate();
            }
            Arc::make_mut(&mut sheet.edits).insert((r, c), value);
        }
        Ok(self)
    }
}
