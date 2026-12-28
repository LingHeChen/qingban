//! Cut follows the physical cells that moved, including $ references. Only
//! translate a range when it moved as a unit. A partial move must not resize
//! a SUM range, especially when the user cut a filtered selection.
use super::*;
use std::sync::atomic::Ordering::Relaxed;

#[derive(Default)]
struct Axis {
    // Source -> (destination, last source in the same contiguous run).
    spans: BTreeMap<usize, (usize, usize)>,
}
impl Axis {
    fn finish(&mut self) {
        let mut next = None;
        for (&from, (to, last)) in self.spans.iter_mut().rev() {
            if let Some((a, b, end)) = next
                && from + 1 == a
                && *to + 1 == b
            {
                *last = end;
            }
            next = Some((from, *to, *last));
        }
    }
    fn map(&self, a: usize, b: usize) -> Option<(usize, usize)> {
        let lo = a.min(b);
        let &(to, last) = self.spans.get(&lo)?;
        (last >= a.max(b)).then(|| (to + (a - lo), to + (b - lo)))
    }
}

#[derive(Default)]
pub(super) struct Route {
    rows: Axis,
    cols: Axis,
}
impl Route {
    pub(super) fn record(&mut self, from: Coord, to: Coord) {
        self.rows.spans.insert(from.0, (to.0, from.0));
        self.cols.spans.insert(from.1, (to.1, from.1));
    }

    fn rewrite(&self, raw: &str, target: &str, same_sheet: bool) -> Result<Option<String>> {
        if !same_sheet && !raw.contains('!') {
            return Ok(None);
        }
        let tokens = crate::office::formula::references(&raw[1..])
            .map_err(|_| anyhow::anyhow!("无法核对公式引用，请改用复制"))?;
        let mut edits = Vec::new();
        for t in tokens {
            if !t
                .sheet
                .as_ref()
                .map_or(same_sheet, |name| name.eq_ignore_ascii_case(target))
            {
                continue;
            }
            let Some(a) = parse_address(t.first) else {
                continue;
            }; // whole column
            let b = t.second.and_then(parse_address).unwrap_or(a);
            let Some((r1, r2)) = self.rows.map(a.0, b.0) else {
                continue;
            };
            let Some((c1, c2)) = self.cols.map(a.1, b.1) else {
                continue;
            };
            for (source, from, to) in [(Some(t.first), a, (r1, c1)), (t.second, b, (r2, c2))] {
                if let Some(src) = source
                    && from != to
                {
                    let col = if src.starts_with('$') { "$" } else { "" };
                    let row = if src.trim_start_matches('$').contains('$') {
                        "$"
                    } else {
                        ""
                    };
                    let text = format!("{col}{}{row}{}", column(to.1), to.0 + 1);
                    let offset = src.as_ptr() as usize - raw.as_ptr() as usize;
                    edits.push((offset..offset + src.len(), text));
                }
            }
        }
        if edits.is_empty() {
            return Ok(None);
        }
        let result = patch(raw, edits)?;
        ensure!(result.encode_utf16().count() <= 32767, "移动后的公式过长");
        Ok(Some(result))
    }

    pub(super) fn update(
        mut self,
        sheets: &mut [Sheet],
        index: usize,
        stop: &AtomicBool,
    ) -> Result<()> {
        self.rows.finish();
        self.cols.finish();
        let target = sheets[index].name.clone();
        let mut count = 0;
        let mut bytes = 0;
        for (i, sheet) in sheets.iter_mut().enumerate() {
            ensure!(!stop.load(Relaxed), "已取消剪切");
            sheet.finish_index(stop)?;
            let mut changes = Vec::new();
            let mut check = |at, raw: &str| -> Result<()> {
                ensure!(!stop.load(Relaxed), "已取消剪切");
                if let Some(text) = self
                    .rewrite(raw, &target, i == index)
                    .with_context(|| format!("{}!{}", sheet.name, address(at)))?
                {
                    count += 1;
                    bytes += text.len();
                    ensure!(
                        count <= 100_000 && bytes <= 64 * 1024 * 1024,
                        "受影响公式过多，请分批移动"
                    );
                    changes.push((at, text));
                }
                Ok(())
            };
            let data = sheet.load()?;
            let mut base = |at, cell: &Cell| {
                if !sheet.edits.contains_key(&at) {
                    check(at, &cell.input)?;
                }
                Ok(())
            };
            if let Some(paged) = &data.paged {
                paged.visit_formula_rows(stop, base)?;
            } else {
                for (&at, cell) in &data.cells {
                    ensure!(!stop.load(Relaxed), "已取消剪切");
                    if !cell.literal && cell.input.starts_with('=') {
                        base(at, cell)?;
                    }
                }
            }
            for (&at, raw) in sheet.edits.iter() {
                if raw.starts_with('=') && raw.len() > 1 {
                    check(at, raw)?;
                }
            }
            for (at, raw) in changes {
                ensure!(!stop.load(Relaxed), "已取消剪切");
                ensure!(
                    sheet.set_input(at, raw),
                    "{}!{} 的公式无法修改，原内容已保留",
                    sheet.name,
                    address(at)
                );
            }
        }
        Ok(())
    }
}
