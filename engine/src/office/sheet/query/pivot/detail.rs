//! Resolve the actual group IDs used by the aggregation. Looking up labels
//! from the result cells is ambiguous (e.g. a team literally named “总计”).
use super::*;

// Keep at most eight bytes per included source row, allocated only for drill-down.
pub(super) struct Membership {
    physical: u32,
    group: u16,
    split: u8,
}
impl Membership {
    pub(super) fn new(row: usize, group: usize, split: usize) -> Self {
        const {
            assert!(ROWS - 1 <= u32::MAX as usize);
            assert!(MAX_GROUPS - 1 <= u16::MAX as usize);
            assert!(MAX_COLUMNS - 1 <= u8::MAX as usize);
        }
        Self {
            physical: row as u32,
            group: group as u16,
            split: split as u8,
        }
    }
}

impl Book {
    /// Physical source rows, optionally prefixed with the first visible header.
    /// Recompute first: a stale amount must never silently lead to a different
    /// set of details. Include all group members, even non-numeric observations.
    pub fn pivot_detail_rows(
        &self,
        target: usize,
        at: Coord,
        progress: &Progress,
    ) -> Result<Vec<usize>> {
        progress.check()?;
        let sheet = self.sheets.get(target).context("找不到汇总表")?;
        let link = sheet
            .pivot_link()
            .context("只有关联本工作簿的透视汇总支持查看明细")?;
        let spec = link.spec;
        ensure!(
            spec.sheet != target && self.sheets.get(spec.sheet).is_some_and(|s| !s.hidden),
            "请先确认汇总来源工作表可见"
        );
        ensure!(
            at.0 > 0 && at.1 > 0 && at.0 <= link.last.0 && at.1 <= link.last.1,
            "请点选汇总区域内的数字或总计"
        );
        refresh::validate(sheet, link, progress)?;
        ensure!(!sheet.input(at).is_empty(), "当前汇总格没有明细");
        let mut map = Vec::new();
        let (t, header) = self.scan_pivot(spec, None, progress, Some(&mut map))?;
        let mut current = Sheet::default();
        t.write(spec, &mut current, progress)?;
        ensure!(
            t.last(spec) == link.last
                && refresh::fingerprint(&current, link.last, progress)? == link.digest,
            "来源数据已变化，请先刷新透视汇总"
        );
        let group = t
            .rows
            .sorted(spec.sort, spec.aggregate)
            .get(at.0 - 1)
            .map(|&(_, i)| i);
        let split = t
            .columns
            .sorted(Sort::Name, spec.aggregate)
            .get(at.1 - 1)
            .map(|&(_, i)| i);
        let mut rows: Vec<_> = header.into_iter().collect();
        for m in map {
            if group.is_none_or(|i| i == m.group as usize)
                && split.is_none_or(|i| i == m.split as usize)
            {
                rows.push(m.physical as usize);
            }
        }
        progress.check()?;
        ensure!(rows.len() > usize::from(spec.header), "当前汇总格没有明细");
        Ok(rows)
    }
}
