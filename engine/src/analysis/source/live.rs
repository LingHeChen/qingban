//! Desktop input. The host binds each input to an already open sheet or
//! a frozen rectangle of its visible rows. No file path comes from Luau.
use super::*;
pub(super) mod memory;
mod values;
use crate::office::sheet::{COLS, Coord, ROWS, Sheet, column};
use memory::{CachedQuery, Pending};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use values::ReadValue;
pub use values::{FormulaState, LiveValues, cell_value};

#[derive(Clone, Copy)]
pub struct Window<'a> {
    pub lo: Coord,
    pub hi: Coord,
    pub visible: Option<&'a [usize]>,
    /// An aligned multi-area view is allowed to read exactly these columns.
    pub columns: Option<&'a [usize]>,
}

impl Window<'_> {
    fn validate(self) -> Result<()> {
        ensure!(
            self.lo.0 <= self.hi.0
                && self.hi.0 < ROWS
                && self.lo.1 <= self.hi.1
                && self.hi.1 < COLS,
            "选区越界"
        );
        if let Some(cols) = self.columns {
            ensure!(
                !cols.is_empty()
                    && cols.iter().all(|c| (self.lo.1..=self.hi.1).contains(c))
                    && cols.windows(2).all(|w| w[0] < w[1]),
                "选区列不合法"
            );
        }
        if let Some(rows) = self.visible {
            ensure!(
                self.hi.0 < rows.len() && rows[self.lo.0..=self.hi.0].iter().all(|&r| r < ROWS),
                "视图已变化，请重新授权"
            );
        }
        Ok(())
    }
    fn row(self, r: usize) -> usize {
        self.visible.map_or(r, |rows| rows[r])
    }
}

fn push(
    f: &mut Field,
    cell: ReadValue<'_>,
    at: usize,
    row: usize,
    bytes_left: &mut usize,
) -> Result<()> {
    let value = cell.value.as_ref();
    *bytes_left = bytes_left
        .checked_sub(value.len())
        .context("分析数据过大，请减少列数或选区")?;
    f.raw_bytes += value.len();
    if cell.state != FormulaState::Plain {
        f.formulas.count += 1;
        f.formulas.missing += u32::from(cell.state == FormulaState::Unavailable);
        f.formulas.calculated += u32::from(cell.state == FormulaState::Calculated);
    }
    f.pad(at)?;
    f.push(value, row + 1)
}

#[derive(Clone, Copy)]
pub struct ViewInput<'a> {
    pub sheet: &'a Sheet,
    pub window: Option<Window<'a>>,
    pub source: &'a Source,
}

impl ViewInput<'_> {
    fn aligned(self, other: Self) -> bool {
        let (Some(a), Some(b)) = (self.window, other.window) else {
            return false;
        };
        std::ptr::eq(self.sheet, other.sheet)
            && a.lo.0 == b.lo.0
            && a.hi.0 == b.hi.0
            && self.source.header == other.source.header
            && self.source.explicit_header == other.source.explicit_header
            && match (a.visible, b.visible) {
                (None, None) => true,
                (Some(x), Some(y)) => std::ptr::eq(x, y),
                _ => false,
            }
    }
}

/// Resolve projections separately before combining the physical scans. Each
/// import can only see its own authorized columns, even when aliases overlap.
pub fn read_views(
    inputs: &[ViewInput<'_>],
    limit: Option<usize>,
    stop: &AtomicBool,
    bytes_left: &mut usize,
) -> Result<Vec<(Table, Load)>> {
    read_impl(inputs, limit, stop, bytes_left, &[], None)
}

pub fn inspect_views(
    inputs: &[ViewInput<'_>],
    limit: usize,
    stop: &AtomicBool,
    bytes_left: &mut usize,
    sheets: &[Sheet],
) -> Result<Vec<(Table, Load)>> {
    read_impl(inputs, Some(limit), stop, bytes_left, sheets, None)
}

fn read_impl(
    inputs: &[ViewInput<'_>],
    limit: Option<usize>,
    stop: &AtomicBool,
    bytes_left: &mut usize,
    sheets: &[Sheet],
    mut cache: Option<&mut CachedQuery<'_>>,
) -> Result<Vec<(Table, Load)>> {
    ensure!(inputs.len() <= 16, "单次最多读取 16 份输入");
    let mut groups: Vec<Vec<usize>> = vec![];
    for (i, &input) in inputs.iter().enumerate() {
        if let Some(group) = groups.iter_mut().find(|g| input.aligned(inputs[g[0]])) {
            group.push(i);
        } else {
            groups.push(vec![i]);
        }
    }
    let mut tables = Vec::with_capacity(inputs.len());
    for group in groups {
        let views = group.iter().map(|&i| inputs[i]).collect::<Vec<_>>();
        let loaded = scan(
            &views,
            limit,
            stop,
            bytes_left,
            sheets,
            cache.as_deref_mut(),
        )?;
        tables.extend(group.into_iter().zip(loaded));
    }
    tables.sort_unstable_by_key(|(i, _)| *i);
    Ok(tables.into_iter().map(|(_, table)| table).collect())
}

fn prepare<'a>(
    input: ViewInput<'a>,
    stop: &AtomicBool,
    reader: &mut LiveValues<'_>,
) -> Result<(Window<'a>, usize, Import)> {
    let ViewInput {
        sheet: sh,
        window,
        source: spec,
    } = input;
    ensure!(
        !spec.gbk && spec.delimiter == b',',
        "轻办使用工作表打开时的编码和分隔符"
    );
    ensure!(!stop.load(Relaxed), "授权已撤销");
    let range = if let Some(w) = window {
        ensure!(spec.sheet.is_none(), "选区授权不允许指定其他工作表");
        w
    } else {
        sh.prepare(0..1, stop)?;
        if !sh.has_dimension() {
            sh.finish_index(stop)?;
        }
        let mut hi = sh.view_extent();
        // For a paged input, scan up to the real end even if the XML
        // dimension is an underestimate. The visitor reports its actual end.
        if sh.paged() && sh.edit_count() == 0 && !sh.is_csv() {
            hi.0 = ROWS - 1;
        }
        Window {
            lo: (0, 0),
            hi,
            visible: None,
            columns: None,
        }
    };
    let (first, left) = range.lo;
    let (last, right) = range.hi;
    let cols = range
        .columns
        .map_or_else(|| (left..=right).collect::<Vec<_>>(), <[usize]>::to_vec);
    let has_header = window.is_none() || spec.explicit_header;
    let mut begin = first;
    let header = if has_header {
        ensure!(
            (1..=last + 1 - first).contains(&spec.header),
            "表头行号超出授权区域"
        );
        begin += spec.header;
        let row = range.row(begin - 1);
        sh.prepare(row..row + 1, stop)?;
        let mut header = Vec::with_capacity(cols.len());
        for &col in &cols {
            let value = reader.get((row, col))?.value;
            ensure!(value.len() <= 4096, "表头过长，请指定正确的表头行");
            header.push(value.into_owned());
        }
        while header.last().is_some_and(|s| s.trim().is_empty()) {
            header.pop();
        }
        ensure!(
            !header.is_empty(),
            "第 {} 行没有表头，请设置 header",
            spec.header
        );
        header
    } else {
        cols.iter().copied().map(column).collect()
    };
    let mut data = Import::new(spec, header, None)?;
    for f in &mut data.fields {
        f.index = cols[f.index];
    }
    Ok((range, begin, data))
}

fn scan(
    inputs: &[ViewInput<'_>],
    limit: Option<usize>,
    stop: &AtomicBool,
    bytes_left: &mut usize,
    sheets: &[Sheet],
    mut cache: Option<&mut CachedQuery<'_>>,
) -> Result<Vec<(Table, Load)>> {
    let start = Instant::now();
    let ViewInput {
        sheet: sh, window, ..
    } = inputs[0];
    let mut readers = inputs
        .iter()
        .map(|input| LiveValues::new(sh, input.window, sheets, stop))
        .collect::<Result<Vec<_>>>()?;
    let (range, begin, import) = prepare(inputs[0], stop, &mut readers[0])?;
    let mut imports = vec![import];
    for (&input, reader) in inputs[1..].iter().zip(&mut readers[1..]) {
        let (_, _, import) = prepare(input, stop, reader)?;
        imports.push(import);
    }
    let last = range.hi.0;
    let end = limit.map_or(last + 1, |n| begin.saturating_add(n).min(last + 1));
    let n = end - begin;
    // Resolve columns and validate grants/header/types before any lookup.
    let keys = inputs
        .iter()
        .map(|&input| {
            cache
                .as_ref()
                .map(|q| q.range(input, begin, end))
                .transpose()
        })
        .collect::<Result<Vec<_>>>()?;
    let mut cached_rows = None;
    let mut fields = vec![];
    let mut owners = vec![];
    for (owner, field) in imports
        .iter_mut()
        .enumerate()
        .flat_map(|(i, d)| d.fields.iter_mut().map(move |f| (i, f)))
    {
        if let (Some(q), Some(key)) = (cache.as_deref_mut(), &keys[owner])
            && let Some(rows) = q.restore(key, field, bytes_left)?
        {
            ensure!(cached_rows.is_none_or(|r| r == rows), "缓存列的行数不一致");
            cached_rows = Some(rows);
        } else {
            fields.push(field);
            owners.push(owner);
        }
    }
    let cols: Vec<_> = fields.iter().map(|f| f.index).collect();
    if fields.is_empty()
        && cached_rows.is_none()
        && window.is_none()
        && let (Some(q), Some(key)) = (cache.as_ref(), &keys[0])
    {
        cached_rows = q.row_count(key);
    }
    let mut count = cached_rows.unwrap_or(n);
    let mut order: Option<Vec<u32>> = None;
    let stream = sh.paged() && !sh.is_csv() && (window.is_none() || n >= 2048);
    // Bound allocations even when a selection is mostly empty. A full sheet
    // with a provisional end is checked again using the actual last record.
    let reserve = |rows: usize, budget: &mut usize| -> Result<()> {
        *budget = budget
            .checked_sub(rows.saturating_mul(cols.len()).saturating_mul(9))
            .context("分析的单元格过多，请只选取需要的列")?;
        Ok(())
    };
    if !stream || window.is_some() {
        reserve(n, bytes_left)?;
    }
    if stream && n > 0 && (!cols.is_empty() || window.is_none() || range.visible.is_some()) {
        let mut start = begin;
        let mut stop_row = end;
        // Rank only rows in this rectangle. Never forward a filtered-out
        // value to the import, type inference, or output.
        let ranks = if let Some(visible) = range.visible {
            let slice = &visible[begin..end];
            start = *slice.iter().min().unwrap();
            stop_row = *slice.iter().max().unwrap() + 1;
            let mut ranks = vec![u32::MAX; stop_row - start];
            for &r in slice {
                ranks[r - start] = 0;
            }
            let mut next = 0;
            for x in &mut ranks {
                if *x == 0 {
                    *x = next;
                    next += 1;
                }
            }
            ensure!(next as usize == n, "视图中存在重复行");
            order = Some(slice.iter().map(|&r| ranks[r - start]).collect());
            Some(ranks)
        } else {
            None
        };
        // Rebuild the logical row order above even for an all-hit sorted
        // view. A count-only workbook still needs its true physical end.
        if !cols.is_empty() || (window.is_none() && sh.edit_count() == 0 && cached_rows.is_none()) {
            let mut lookup = vec![Vec::new(); COLS];
            for (i, &c) in cols.iter().enumerate() {
                lookup[c].push(i);
            }
            let mut reserved = 0;
            let after =
                sh.visit_live_columns(start..stop_row, &cols, stop, |(r, c), value, formula| {
                    ensure!(!stop.load(Relaxed), "授权已撤销");
                    let idx = if let Some(ranks) = &ranks {
                        let rank = ranks[r - start];
                        if rank == u32::MAX {
                            return Ok(());
                        }
                        rank as usize
                    } else {
                        r - start
                    };
                    if window.is_none() && idx >= reserved {
                        reserve(idx + 1 - reserved, bytes_left)?;
                        reserved = idx + 1;
                    }
                    for &i in &lookup[c] {
                        let cell =
                            readers[owners[i]].resolve((r, c), Cow::Borrowed(value), formula);
                        push(fields[i], cell, idx, r, bytes_left)?;
                    }
                    Ok(())
                })?;
            if window.is_none() {
                // An edited sheet has an exact index, including appended rows
                // and changes in unselected columns. Keep its live extent.
                if sh.edit_count() == 0 {
                    count = after.min(end).saturating_sub(begin);
                }
                reserve(count.saturating_sub(reserved), bytes_left)?;
            }
            for f in &mut fields {
                f.pad(count)?;
            }
        }
    } else if !cols.is_empty() {
        for v in begin..end {
            ensure!(!stop.load(Relaxed), "授权已撤销");
            let r = range.row(v);
            if !sh.ready(r) {
                sh.prepare(r..r + 1, stop)?;
            }
            for ((f, &c), &owner) in fields.iter_mut().zip(&cols).zip(&owners) {
                push(f, readers[owner].get((r, c))?, v - begin, r, bytes_left)?;
            }
        }
    }
    ensure!(!stop.load(Relaxed), "授权已撤销");
    ensure!(
        cached_rows.is_none_or(|rows| rows == count),
        "工作表行数已变化，请重新授权"
    );
    let order = order.map(std::sync::Arc::new);
    inputs
        .iter()
        .zip(imports)
        .zip(keys)
        .map(|((input, mut data), key)| {
            let spec = input.source;
            if spec.count_only {
                data.count_only = Some(count);
            }
            let mut info = Load {
                shared_scan: (inputs.len() > 1).then_some(inputs.len()),
                input: spec.input.clone(),
                sheet: Some(sh.name.clone()),
                ..Default::default()
            };
            let pending = key.as_ref().map(|_| {
                data.fields
                    .iter()
                    .map(Pending::from_field)
                    .collect::<Vec<_>>()
            });
            let mut table = data.finish(begin + 1, &mut info)?;
            info.cached_formulas -= info.recalculated_formulas + info.missing_formula_values;
            if info.missing_formula_values > 0 {
                info.import_warning = format!(
                    "{} 个公式超出授权范围或无法重算，已按空值处理，请勿当作零。",
                    info.missing_formula_values
                );
            }
            if let (Some(q), Some(key), Some(pending)) = (cache.as_deref_mut(), key, pending) {
                for (item, col) in pending.into_iter().zip(&table.columns) {
                    if let Some(item) = item {
                        q.stage(&key, item, &col.data);
                    }
                }
            }
            if let Some(order) = &order {
                table = table.order_from_view(order.clone());
            }
            info.rows = table.len();
            info.columns = table.columns.len();
            info.load_ms = millis(start);
            Ok((table, info))
        })
        .collect()
}

#[cfg(test)]
mod tests;
