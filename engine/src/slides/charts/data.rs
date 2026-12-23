//! Grid editing uses the same columns as TSV. Single keystrokes do not
//! serialize the rest of the chart or change untouched text and precision.
use super::*;
pub(super) fn numeric(txt: &str, row: usize, col: usize) -> Result<Option<f64>> {
    let txt = txt.trim();
    if txt.is_empty() {
        return Ok(None);
    }
    let raw = txt.strip_suffix('%').unwrap_or(txt);
    let invalid = || format!("{}{} 需要有限数值", sheet::column(col), row + 1);
    let n = if raw.contains(',') {
        let (whole, fraction) = raw.split_once('.').unwrap_or((raw, ""));
        let mut groups = whole.trim_start_matches(['+', '-']).split(',');
        let first = groups.next().unwrap_or_default();
        ensure!(
            (1..=3).contains(&first.len())
                && first.bytes().all(|b| b.is_ascii_digit())
                && groups.all(|s| s.len() == 3 && s.bytes().all(|b| b.is_ascii_digit()))
                && !fraction.contains(','),
            "{}",
            invalid()
        );
        raw.replace(',', "").parse::<f64>()
    } else {
        raw.parse::<f64>()
    };
    let value = n.ok().filter(|v| valid(*v)).with_context(invalid)?;
    Ok(Some(if raw.len() != txt.len() {
        value / 100.
    } else {
        value
    }))
}

impl Chart {
    /// Detach the worksheet references while retaining each cached value.
    /// Charts copied into a presentation own their embedded workbook.
    pub fn local_data(&mut self) {
        for s in &mut self.series {
            s.references = Default::default();
        }
    }
    /// Row zero contains the series names. Data rows are 1-based while
    /// columns are 0-based, matching the visible editor.
    pub fn with_cell(&self, row: usize, col: usize, value: &str) -> Result<Self> {
        ensure!(
            row <= self.points() && !value.contains(['\r', '\n', '\t']),
            "多格数据请使用整块粘贴"
        );
        let xy = self.kind.xy();
        let stride = if self.kind == ChartKind::Bubble {
            3
        } else if xy {
            2
        } else {
            1
        };
        let mut next = self.clone();
        let i = row.saturating_sub(1);
        if !xy && col == 0 {
            ensure!(row > 0, "类别表头不可修改");
            let mut labels = value
                .rsplitn(if self.kind.hierarchy() { 17 } else { 1 }, " › ")
                .collect::<Vec<_>>()
                .into_iter();
            ensure!(labels.len() <= 16, "图表层级过多");
            next.categories.resize_with(self.points(), String::new);
            next.categories[i] = labels.next().unwrap_or_default().to_owned();
            if self.kind.hierarchy() {
                next.levels
                    .resize_with(next.levels.len().max(labels.len()), Vec::new);
                for level in &mut next.levels {
                    level.resize_with(self.points(), String::new);
                    level[i] = labels.next().unwrap_or_default().to_owned();
                }
            }
        } else {
            let at = col - usize::from(!xy);
            let s = next.series.get_mut(at / stride).context("数据列不存在")?;
            let k = at % stride;
            if row == 0 {
                ensure!(k == usize::from(xy), "表头不可修改");
                s.name = value.to_owned();
            } else {
                let x = numeric(value, row, col)?;
                let values = if xy && k == 0 {
                    &mut s.x
                } else if k == 2 {
                    &mut s.sizes
                } else {
                    &mut s.values
                };
                if values.len() <= i {
                    values.resize(i + 1, None);
                }
                values[i] = x;
            }
        }
        if next != *self {
            next.local_data();
        }
        next.validate()?;
        Ok(next)
    }
    pub fn without_point(&self, i: usize) -> Result<Self> {
        ensure!(self.points() > 1 && i < self.points(), "至少保留一个数据点");
        fn shift<T>(m: &mut BTreeMap<usize, T>, at: usize) {
            let tail = m.split_off(&at);
            m.extend(
                tail.into_iter()
                    .filter(|(i, _)| *i > at)
                    .map(|(i, v)| (i - 1, v)),
            );
        }
        let mut next = self.clone();
        if i < next.categories.len() {
            next.categories.remove(i);
        }
        for l in &mut next.levels {
            if i < l.len() {
                l.remove(i);
            }
        }
        for s in &mut next.series {
            for v in [&mut s.x, &mut s.values, &mut s.sizes] {
                if i < v.len() {
                    v.remove(i);
                }
            }
            shift(&mut s.point_colors, i);
            shift(&mut s.point_labels, i);
        }
        next.subtotals.retain_mut(|v| {
            if *v == i {
                return false;
            }
            if *v > i {
                *v -= 1;
            }
            true
        });
        next.local_data();
        next.validate()?;
        Ok(next)
    }
}
