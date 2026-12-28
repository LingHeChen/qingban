//! Materialize a bounded, editable cross-tab without expanding the source
//! workbook into rows of strings. Totals use the original observations.
use super::*;
use crate::Kind;
use std::collections::HashMap;

mod detail;
mod output;
mod refresh;
const MAX_GROUPS: usize = 50_000;
const MAX_COLUMNS: usize = 256;
const MAX_OUTPUT: usize = 250_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Aggregate {
    #[default]
    Sum,
    Mean,
    Count,
    CountNumbers,
    Min,
    Max,
}
impl Aggregate {
    pub fn caption(self) -> &'static str {
        match self {
            Self::Sum => "求和",
            Self::Mean => "平均值",
            Self::Count => "非空计数",
            Self::CountNumbers => "数字计数",
            Self::Min => "最小值",
            Self::Max => "最大值",
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Name,
    Descending,
    Ascending,
}
/// Coordinates are in visible row order, with absolute workbook column numbers.
/// A range ending at ROWS-1 includes the source's last indexed row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pivot {
    pub sheet: usize,
    pub range: (Coord, Coord),
    pub header: bool,
    pub group: usize,
    pub split: Option<usize>,
    pub value: usize,
    pub aggregate: Aggregate,
    pub sort: Sort,
    pub skip_blank: bool,
    pub totals: bool,
}
pub struct PivotReport {
    pub book: Book,
    pub separate: bool,
    pub records: usize,
    pub groups: usize,
    pub skipped: usize,
    pub non_numeric: usize,
    pub cached: bool,
    pub total: Option<f64>,
}

#[derive(Default)]
struct Stat {
    filled: usize,
    numbers: usize,
    acc: f64,
    err: f64,
}
impl Stat {
    fn push(&mut self, f: &Field, op: Aggregate) -> Result<()> {
        self.filled += usize::from(!f.value.is_empty() || f.number.is_some());
        if let Some(n) = f.number {
            match op {
                Aggregate::Count | Aggregate::CountNumbers => {}
                Aggregate::Sum | Aggregate::Mean => accumulate(&mut self.acc, &mut self.err, n)?,
                Aggregate::Min if self.numbers == 0 || n < self.acc => self.acc = n,
                Aggregate::Max if self.numbers == 0 || n > self.acc => self.acc = n,
                _ => (),
            }
            self.numbers += 1;
        }
        Ok(())
    }
    fn value(&self, op: Aggregate) -> Option<f64> {
        Some(match op {
            Aggregate::Count => self.filled as f64,
            Aggregate::CountNumbers => self.numbers as f64,
            _ if self.numbers == 0 => return None,
            Aggregate::Mean => self.acc / self.numbers as f64,
            _ => self.acc,
        })
    }
}

#[derive(Default)]
struct Axis {
    index: HashMap<String, usize>,
    totals: Vec<Stat>,
    text_bytes: usize,
}
impl Axis {
    fn group(&mut self, label: &str, limit: usize) -> Result<usize> {
        if let Some(&i) = self.index.get(label) {
            return Ok(i);
        }
        let i = self.index.len();
        ensure!(i < limit, "不同分组超过 {limit} 个，请更换字段或先筛选");
        self.text_bytes += label.len();
        ensure!(
            self.text_bytes <= 16 * 1024 * 1024 && label.len() <= 131_068,
            "分组文字过长，请缩小选区"
        );
        self.index.insert(label.to_owned(), i);
        self.totals.push(Stat::default());
        Ok(i)
    }
    fn sorted(&self, sort: Sort, op: Aggregate) -> Vec<(&str, usize)> {
        let mut out: Vec<_> = self
            .index
            .iter()
            .map(|(name, &i)| (name.as_str(), i))
            .collect();
        out.sort_unstable_by(|&(a, i), &(b, j)| {
            if sort != Sort::Name {
                let cmp = match (self.totals[i].value(op), self.totals[j].value(op)) {
                    (Some(x), Some(y)) => {
                        if sort == Sort::Descending {
                            y.total_cmp(&x)
                        } else {
                            x.total_cmp(&y)
                        }
                    }
                    (Some(_), None) => Ordering::Less,
                    (None, Some(_)) => Ordering::Greater,
                    _ => Ordering::Equal,
                };
                if !cmp.is_eq() {
                    return cmp;
                }
            }
            let cmp = match (a.parse::<f64>(), b.parse::<f64>()) {
                (Ok(x), Ok(y)) => x.total_cmp(&y),
                (Ok(_), _) => Ordering::Less,
                (_, Ok(_)) => Ordering::Greater,
                _ => a.is_empty().cmp(&b.is_empty()),
            };
            cmp.then_with(|| a.cmp(b))
        });
        out
    }
}
#[derive(Default)]
struct Table {
    rows: Axis,
    columns: Axis,
    cells: HashMap<(usize, usize), Stat>,
    total: Stat,
    records: usize,
    skipped: usize,
    cached: bool,
    group_name: String,
    value_name: String,
}
impl Table {
    fn last(&self, spec: Pivot) -> Coord {
        (
            self.rows.index.len() + usize::from(spec.totals),
            self.columns.index.len() + usize::from(spec.totals && spec.split.is_some()),
        )
    }

    fn collect(
        &mut self,
        spec: Pivot,
        key: &str,
        split: &str,
        value: &Field,
    ) -> Result<(usize, usize)> {
        let i = self.rows.group(key, MAX_GROUPS)?;
        let j = self.columns.group(split, MAX_COLUMNS)?;
        ensure!(
            (self.rows.index.len() + 2) * (self.columns.index.len() + 2) <= MAX_OUTPUT,
            "透视结果超过 {MAX_OUTPUT} 个单元格，请更换列字段或先筛选"
        );
        self.cells
            .entry((i, j))
            .or_default()
            .push(value, spec.aggregate)?;
        self.rows.totals[i].push(value, spec.aggregate)?;
        self.columns.totals[j].push(value, spec.aggregate)?;
        self.total.push(value, spec.aggregate)?;
        self.records += 1;
        Ok((i, j))
    }
}
impl Book {
    /// Consumes a cheap workbook snapshot. No existing sheet is written to.
    pub fn pivot_report(
        self,
        spec: Pivot,
        rows: Option<&[usize]>,
        progress: &Progress,
    ) -> Result<PivotReport> {
        self.summarize(spec, rows, None, progress)
    }

    /// Refresh the existing result in a private workbook snapshot. It only
    /// becomes visible after the user accepts the preview in the editor.
    pub fn refresh_pivot(
        self,
        target: usize,
        spec: Pivot,
        progress: &Progress,
    ) -> Result<PivotReport> {
        progress.check()?;
        let destination = self.sheets.get(target).context("找不到汇总工作表")?;
        let link = destination.pivot_link().context("该表没有可刷新的数据源")?;
        ensure!(
            target != spec.sheet
                && self.sheets.get(spec.sheet).is_some_and(|sh| !sh.hidden)
                && !destination.hidden
                && !destination.is_csv(),
            "汇总来源或结果工作表不可用"
        );
        let mut source = spec.sheet;
        let mut seen = HashSet::from([target]);
        loop {
            ensure!(
                seen.insert(source),
                "数据源会形成循环引用，请选择其他工作表"
            );
            let Some(next) = self
                .sheets
                .get(source)
                .context("汇总来源已失效")?
                .pivot_link()
            else {
                break;
            };
            source = next.spec.sheet;
        }
        refresh::validate(destination, link, progress)?;
        self.summarize(spec, None, Some((target, link)), progress)
    }

    fn scan_pivot(
        &self,
        spec: Pivot,
        rows: Option<&[usize]>,
        progress: &Progress,
        mut membership: Option<&mut Vec<detail::Membership>>,
    ) -> Result<(Table, Option<usize>)> {
        progress.check()?;
        let sh = self.sheets.get(spec.sheet).context("工作表已关闭")?;
        sh.finish_index(&progress.stop)?;
        progress.check()?;
        let ((r1, c1), (r2, c2)) = spec.range;
        ensure!(
            r1 <= r2 && r2 < ROWS && c1 <= c2 && c2 < COLS,
            "汇总范围无效"
        );
        ensure!(spec.split != Some(spec.group), "行字段和列字段不能相同");
        let mut source = vec![spec.group, spec.value];
        if let Some(c) = spec.split {
            source.push(c)
        }
        source.sort_unstable();
        source.dedup();
        for &col in &source {
            ensure!(
                (c1..=c2).contains(&col) && !sh.column_hidden(col),
                "字段不在可见选区内"
            );
        }
        let slot = |col| source.iter().position(|&x| x == col).unwrap();
        let (group, value, split) = (slot(spec.group), slot(spec.value), spec.split.map(slot));
        let last = sh.view_extent().0;
        let end = (r2 + 1).min(rows.map_or(last + 1, <[usize]>::len));
        ensure!(r1 + usize::from(spec.header) < end, "范围内没有数据行");
        let mut mask = rows.map(|_| vec![false; last + 1]);
        let mut head = None;
        let hidden = sh.has_hidden_rows();
        let mut first = usize::MAX;
        let mut final_row = 0;
        for k in r1..end {
            if k.is_multiple_of(4096) {
                progress.check()?;
            }
            let r = rows.map_or(k, |v| v[k]);
            ensure!(r <= last, "筛选行已变化，请重新筛选");
            if hidden && sh.row_hidden(r) {
                continue;
            }
            if let Some(selected) = &mut mask {
                ensure!(!selected[r], "筛选中含有重复的行");
                selected[r] = true;
            }
            head.get_or_insert(r);
            first = first.min(r);
            final_row = final_row.max(r);
        }
        ensure!(
            first < final_row || first == final_row && !spec.header,
            "范围内没有可见数据"
        );
        let mut t = Table {
            group_name: format!("{} 列", column(spec.group)),
            value_name: format!("{} 列", column(spec.value)),
            ..Default::default()
        };
        let mut calc = Calc::workbook(self, spec.sheet).cancellable(&progress.stop);
        let include = |r: usize| {
            (first..=final_row).contains(&r)
                && mask
                    .as_ref()
                    .map_or_else(|| !hidden || !sh.row_hidden(r), |a| a.get(r) == Some(&true))
        };
        sh.stream_selected(
            &source,
            progress,
            &mut calc,
            first..final_row + 1,
            &include,
            |r, data| {
                for (f, &c) in data.iter().zip(&source) {
                    ensure!(
                        !f.unavailable,
                        "{} 的公式无法计算，请核对后再汇总",
                        address((r, c))
                    );
                    t.cached |= f.cached;
                }
                if spec.header && Some(r) == head {
                    if !data[group].value.is_empty() {
                        t.group_name.clone_from(&data[group].value)
                    }
                    if !data[value].value.is_empty() {
                        t.value_name.clone_from(&data[value].value)
                    }
                    return Ok(());
                }
                let a = &data[group].value;
                let b = split.map_or("", |i| data[i].value.as_str());
                if data
                    .iter()
                    .all(|v| v.value.is_empty() && v.number.is_none())
                    || spec.skip_blank
                        && (a.trim().is_empty() || split.is_some() && b.trim().is_empty())
                {
                    t.skipped += 1;
                    return Ok(());
                }
                ensure!(
                    !data[value].cached || spec.aggregate == Aggregate::Count,
                    "{} 仅有公式缓存，无法安全参与数字汇总",
                    address((r, spec.value))
                );
                let (group, split) = t.collect(spec, a, b, &data[value])?;
                if let Some(map) = &mut membership {
                    map.push(detail::Membership::new(r, group, split));
                }
                Ok(())
            },
        )?;
        progress.check()?;
        ensure!(t.records > 0, "所选范围没有可以汇总的记录");
        ensure!(
            t.total.numbers > 0
                || matches!(spec.aggregate, Aggregate::Count | Aggregate::CountNumbers),
            "值字段中没有数字，可以改用非空计数"
        );
        Ok((t, head.filter(|_| spec.header)))
    }

    fn summarize(
        mut self,
        spec: Pivot,
        rows: Option<&[usize]>,
        existing: Option<(usize, PivotLink)>,
        progress: &Progress,
    ) -> Result<PivotReport> {
        let (t, _) = self.scan_pivot(spec, rows, progress, None)?;
        let separate = self.sheets[spec.sheet].is_csv();
        let last = t.last(spec);
        if let Some((target, link)) = existing {
            let mut result = Sheet::default();
            t.write(spec, &mut result, progress)?;
            self.active = target;
            refresh::apply(
                &mut self.sheets[target],
                link,
                &result,
                spec,
                last,
                progress,
            )?;
        } else {
            if separate {
                self = Book::read(Package::new(Kind::Sheet.template().to_vec())?)?;
            } else {
                self.check_add_sheet()?;
                self.active = self.add_sheet();
            }
            let mut name = "透视汇总".to_string();
            for n in 2.. {
                if !self.sheets.iter().any(|s| s.name == name) {
                    break;
                }
                name = format!("透视汇总 {n}");
            }
            let dst = &mut self.sheets[self.active];
            dst.name = name;
            t.write(spec, dst, progress)?;
            // A transient filtered projection is not a physical rectangle.
            // Never silently replace it with the unfiltered source on refresh.
            if !separate && rows.is_none() {
                let digest = refresh::fingerprint(dst, last, progress)?;
                dst.set_pivot_link(PivotLink { spec, last, digest });
            }
        }
        progress.check()?;
        Ok(PivotReport {
            book: self,
            separate,
            records: t.records,
            groups: t.rows.index.len(),
            skipped: t.skipped,
            non_numeric: t.total.filled - t.total.numbers,
            cached: t.cached,
            total: t.total.value(spec.aggregate),
        })
    }
}
