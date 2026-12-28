//! Dragging uses one physical rectangle. Skipping a hidden row as a regular
//! paste would do would change the geometry promised by the drop preview.
use super::*;
use std::sync::atomic::Ordering::Relaxed;
#[cfg(test)]
mod tests;

fn check(stop: &AtomicBool) -> Result<()> {
    ensure!(!stop.load(Relaxed), "已取消拖放");
    Ok(())
}

// Only the top-left cell of an array result has an <f>. Covered cells can
// look like editable numbers. Avoid reopening large data-only worksheets.
fn check_formula_ranges(
    sheet: &Sheet,
    ranges: &[(Coord, Coord); 2],
    stop: &AtomicBool,
) -> Result<()> {
    use quick_xml::{Reader, events::Event};
    let Some(source) = &sheet.base.pending else {
        return Ok(());
    };
    let last = ranges[0].1.0.max(ranges[1].1.0);
    let data = sheet.load()?;
    if let Some(paged) = &data.paged {
        let tail = paged.tail.get().context("工作表索引未完成")?;
        if tail.formula_rows.first().is_none_or(|&r| r as usize > last) {
            return Ok(());
        }
    } else if !data
        .cells
        .range(..=(last, COLS - 1))
        .any(|(_, cell)| cell.protected)
    {
        return Ok(());
    }
    let mut archive = source.pkg.archive();
    let mut xml = Reader::from_reader(std::io::BufReader::new(archive.by_name(&sheet.base.path)?));
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match xml.read_event_into(&mut buf)? {
            Event::Start(t) | Event::Empty(t) => match t.local_name().as_ref() {
                "row" => {
                    check(stop)?;
                    if let Some(n) = t.try_get_attribute("r")?
                        && n.value.parse::<usize>()? > last + 1
                    {
                        return Ok(());
                    }
                }
                "f" => {
                    if let Some(attr) = t.try_get_attribute("ref")? {
                        let name = attr.value.as_ref();
                        let area = validation::area(name).context("无法识别数组公式区域")?;
                        ensure!(
                            !ranges.iter().any(|&r| validation::overlaps(area, r)),
                            "选区或目标包含数组或共享公式区域 {name}，未执行拖放"
                        );
                    }
                }
                _ => {}
            },
            Event::Eof => return Ok(()),
            _ => {}
        }
    }
}

impl CellBlock {
    /// Return an isolated candidate for the editor's replacement prompt.
    /// No system clipboard, formula evaluation or displayed TSV is involved.
    pub fn dragged(
        mut sheets: Vec<Sheet>,
        index: usize,
        source: (Coord, Coord),
        to: Coord,
        copy: bool,
        stop: &AtomicBool,
    ) -> Result<(Vec<Sheet>, bool, Coord, usize)> {
        check(stop)?;
        let (a, b) = source;
        let lo = (a.0.min(b.0), a.1.min(b.1));
        let hi = (a.0.max(b.0), a.1.max(b.1));
        ensure!(hi.0 < ROWS && hi.1 < COLS, "拖动区域超出工作表边界");
        let height = hi.0 - lo.0 + 1;
        let width = hi.1 - lo.1 + 1;
        ensure!(
            height <= 100_000 / width,
            "一次最多拖动 10 万格，请分批操作"
        );
        ensure!(
            to.0 <= ROWS - height && to.1 <= COLS - width,
            "目标区域超出工作表边界"
        );
        let end = (to.0 + height - 1, to.1 + width - 1);
        let sheet = sheets.get(index).context("拖动工作表不存在")?;
        sheet.finish_index(stop)?;
        check(stop)?;
        ensure!(
            !sheet.hidden && !sheet.chart_sheet() && !sheet.readonly(),
            "隐藏、受保护或只读工作表不能拖放"
        );
        ensure!(
            !sheet.layout().invalid_merges,
            "工作表合并信息异常，无法安全拖放"
        );
        if lo == to {
            return Ok((sheets, false, end, 0));
        }
        let ranges = [(lo, hi), (to, end)];
        if !sheet.is_csv() {
            sheet.check_validation_areas(&ranges)?;
            check_formula_ranges(sheet, &ranges, stop)?;
        }
        for (first, last) in ranges {
            ensure!(
                !(first.1..=last.1).any(|c| sheet.column_hidden(c))
                    && !(first.0..=last.0).any(|r| sheet.row_hidden(r)),
                "选区或目标包含隐藏行列，请先取消隐藏"
            );
        }
        let mut block = Self {
            origin: Arc::downgrade(&sheet.base),
            formats: Arc::downgrade(&sheet.base.formats),
            width,
            cells: Vec::with_capacity(width * height),
        };
        let mut bytes = 0;
        for r in lo.0..=hi.0 {
            for c in lo.1..=hi.1 {
                if block.cells.len().is_multiple_of(512) {
                    check(stop)?;
                }
                let at = (r, c);
                ensure!(
                    !sheet.locked(at) && sheet.merged_bounds(at) == (at, at),
                    "{} 受保护或属于合并区域，不能拖放",
                    address(at)
                );
                let record = Record::capture(sheet, at);
                ensure!(
                    sheet.is_csv()
                        || record.raw.is_empty()
                        || record.formula
                        || record.literal
                        || numeric(&record.raw),
                    "{} 含无法无损保留类型的特殊值，未执行拖放",
                    address(at)
                );
                bytes += record.raw.len();
                ensure!(bytes <= 64 * 1024 * 1024, "拖动内容超过 64 MiB，请缩小选区");
                block.cells.push(record);
            }
        }
        let before = sheet.clone();
        let (sheets, changed, placed) = if copy {
            let (changed, placed) =
                block.place(&mut sheets[index], to, None, Paste::All, None, stop)?;
            (sheets, changed, placed)
        } else {
            block.moved(sheets, index, to, None, stop)?
        };
        check(stop)?;
        ensure!(placed == end, "目标位置已变化，未应用拖放");
        let after = &sheets[index];
        if let Some(csv) = after.csv.as_ref() {
            csv.check_edit_fields(after, stop)?;
        }
        let mut overwritten = 0;
        if changed {
            // Compare final formulas after relocation, not their displayed
            // values. Style-only changes and equal values need no warning.
            for r in to.0..=end.0 {
                for c in to.1..=end.1 {
                    if !copy && (lo.0..=hi.0).contains(&r) && (lo.1..=hi.1).contains(&c) {
                        continue;
                    }
                    let at = (r, c);
                    let text = before.literal_text(at);
                    if !text.is_empty()
                        && (text != after.literal_text(at)
                            || before.is_literal(at) != after.is_literal(at))
                    {
                        overwritten += 1;
                    }
                }
                check(stop)?;
            }
        }
        Ok((sheets, changed, end, overwritten))
    }
}
