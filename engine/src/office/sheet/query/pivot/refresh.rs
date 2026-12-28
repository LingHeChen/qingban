//! A summary owns only the values in its last A1-anchored rectangle. Refuse
//! to replace edited results, overwrite neighbours or clear an entire sheet.
use super::*;
use sha2::{Digest, Sha256};

/// Include the cell type and length. After a save, a literal such as '=A1
/// has lost its input escape but remains a string, not a live formula.
pub(super) fn fingerprint(sh: &Sheet, last: Coord, p: &Progress) -> Result<[u8; 32]> {
    ensure!(
        last.0 < ROWS && last.1 < COLS && (last.0 + 1) * (last.1 + 1) <= MAX_OUTPUT,
        "上次汇总区域无效，请另建汇总表"
    );
    let mut digest = Sha256::new();
    digest.update((last.0 as u32).to_le_bytes());
    digest.update((last.1 as u32).to_le_bytes());
    for r in 0..=last.0 {
        if r.is_multiple_of(64) {
            p.check()?;
        }
        for c in 0..=last.1 {
            let at = (r, c);
            let value = sh.input(at);
            if value.is_empty() {
                digest.update([0]);
            } else if sh.is_literal(at) {
                let text = sh.literal_text(at);
                digest.update([1]);
                digest.update((text.len() as u64).to_le_bytes());
                digest.update(text.as_bytes());
            } else if let Ok(n) = value.parse::<f64>() {
                digest.update([2]);
                digest.update(n.to_le_bytes());
            } else {
                anyhow::bail!("汇总区 {} 的内容已变更，请另建汇总表", address(at));
            }
        }
    }
    Ok(digest.finalize().into())
}

pub(super) fn validate(sh: &Sheet, link: PivotLink, p: &Progress) -> Result<()> {
    sh.finish_index(&p.stop)?;
    ensure!(!sh.readonly(), "汇总表受保护，无法刷新");
    ensure!(
        fingerprint(sh, link.last, p)? == link.digest,
        "上次汇总区域已被编辑，请另建汇总表以保留改动"
    );
    Ok(())
}

fn last_col(last: Coord, r: usize) -> usize {
    if r <= last.0 { last.1 } else { 0 }
}

fn contains(last: Coord, (r, c): Coord) -> bool {
    r <= last.0 && c <= last.1
}

pub(super) fn apply(
    sh: &mut Sheet,
    old: PivotLink,
    result: &Sheet,
    spec: Pivot,
    last: Coord,
    progress: &Progress,
) -> Result<()> {
    let digest = fingerprint(result, last, progress)?;
    // Iterate the union, not the bounding box. Tall-to-wide changes must
    // not visit or clear the unused rectangle below the new columns.
    for r in 0..=last.0.max(old.last.0) {
        if r.is_multiple_of(64) {
            progress.check()?;
        }
        let right = last_col(last, r).max(last_col(old.last, r));
        for c in 0..=right {
            let at = (r, c);
            let before = contains(old.last, at);
            let after = contains(last, at);
            ensure!(
                before || sh.input(at).is_empty(),
                "新汇总会覆盖 {} 的内容，请另建汇总表",
                address(at)
            );
            ensure!(
                !sh.locked(at) && sh.merged_bounds(at) == (at, at) && sh.validation(at).is_none(),
                "{} 受保护、已合并或有数据验证，请另建汇总表",
                address(at)
            );
            let value = result.edits.get(&at).cloned().unwrap_or_default();
            sh.set_input(at, value);
            // Keep custom cell formats, column widths and frozen panes. Only
            // move the built-in total styling when the table changes shape.
            let mut style = sh.style(at);
            let automatic = before
                && old.spec.totals
                && r > 0
                && (r == old.last.0 || old.spec.split.is_some() && c == old.last.1)
                && style.fill == Some(0xe2f3ee)
                && style.color == 0x125d50;
            let is_total = after
                && spec.totals
                && r > 0
                && (r == last.0 || spec.split.is_some() && c == last.1);
            let old_header = before
                && !after
                && r == 0
                && style.fill == Some(0x147963)
                && style.color == 0xffffff;
            if automatic && !is_total || old_header {
                style.bold = false;
                style.color = Format::default().color;
                style.fill = None;
                sh.set_style(at, style);
            } else if after
                && (!before || is_total && !automatic)
                && style.fill.is_none()
                && !style.bold
                && let Some((_, generated)) = result.formats.get(&at)
            {
                style.fill = generated.fill;
                style.color = generated.color;
                style.bold = generated.bold;
                style.align = style.align.or(generated.align);
                sh.set_style(at, style);
            }
        }
    }
    ensure!(
        fingerprint(sh, last, progress)? == digest,
        "无法完整更新汇总，请另建汇总表"
    );
    sh.set_pivot_link(PivotLink { spec, last, digest });
    Ok(())
}

impl Book {
    /// Refresh linked result sheets in dependency order. All edits live in the
    /// private snapshot until every table has validated. There is only one undo
    /// step in the caller, including when one summary is the source of another.
    pub fn refresh_all_pivots(mut self, p: &Progress) -> Result<(Self, usize)> {
        let active = self.active;
        let mut pending: Vec<_> = self
            .sheets
            .iter()
            .map(|sh| sh.pivot_link().filter(|_| !sh.hidden).map(|link| link.spec))
            .collect();
        let count = pending.iter().flatten().count();
        ensure!(count > 0, "没有可刷新的汇总表");
        let mut complete = 0;
        while complete < count {
            let previous = complete;
            for index in 0..pending.len() {
                p.check()?;
                let Some(spec) = pending[index] else { continue };
                if pending.get(spec.sheet).is_some_and(Option::is_some) {
                    continue;
                }
                let name = self.sheets[index].name.clone();
                let refreshed = self
                    .refresh_pivot(index, spec, p)
                    .with_context(|| format!("无法刷新「{name}」，所有汇总保持原样"))?;
                self = refreshed.book;
                pending[index] = None;
                complete += 1;
            }
            ensure!(
                previous != complete,
                "汇总来源存在循环引用，所有汇总保持原样"
            );
        }
        p.check()?;
        self.active = active;
        Ok((self, count))
    }
}
