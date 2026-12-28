//! A cancellable preview is tied to the visible row projection and document
//! revision. Only the explicit commit moves a result into the workspace.
use super::*;
use qingban::office::sheet::query::{Aggregate, Pivot, PivotReport, PivotSort, Progress};
use std::{
    sync::{Arc, atomic::Ordering::Relaxed},
    thread::JoinHandle,
};
pub(super) mod detail;
mod dialog;
mod source;

pub(super) struct Dialog {
    request: Pivot,
    target: Option<usize>,
    new_copy: bool,
    fixed_end: usize,
    source: Option<source::Pick>,
    columns: Vec<usize>,
    projection: Option<Arc<Vec<usize>>>,
    version: Option<(u64, usize)>,
    debounce: Option<Instant>,
    task: Option<Task>,
    ready: Option<Result<PivotReport>>,
}
struct Task {
    progress: Arc<Progress>,
    handle: Option<JoinHandle<Result<PivotReport>>>,
}
impl Drop for Task {
    fn drop(&mut self) {
        self.progress.stop.store(true, Relaxed);
    }
}
impl Dialog {
    fn invalidate(&mut self) {
        self.ready = None;
        self.task = None;
        self.debounce = Some(Instant::now() + Duration::from_millis(240));
    }
    fn start(&self, ctx: &CanvasContext, book: &Book) -> Result<Task> {
        let progress = Arc::new(Progress::default());
        let worker = progress.clone();
        let source = book.clone();
        let spec = self.request;
        let rows = self.projection.clone();
        let target = self.target.filter(|_| !self.new_copy);
        let wake = ctx.waker();
        let handle = std::thread::Builder::new()
            .name("summary".to_owned())
            .spawn(move || {
                let report = match target {
                    Some(i) => source.refresh_pivot(i, spec, &worker),
                    None => source.pivot_report(spec, rows.as_deref().map(Vec::as_slice), &worker),
                };
                if !worker.stop.load(Relaxed) {
                    wake.request_repaint();
                }
                report
            })?;
        Ok(Task {
            progress,
            handle: Some(handle),
        })
    }
    fn refresh(&mut self, ctx: &CanvasContext, b: &Book) {
        if self.ready.is_some() {
            return;
        }
        if let Some(wait) = self
            .debounce
            .and_then(|t| t.checked_duration_since(Instant::now()))
        {
            ctx.request_repaint_after(wait);
            return;
        }
        if self.task.is_none() {
            match self.start(ctx, b) {
                Ok(task) => self.task = Some(task),
                Err(e) => {
                    self.ready = Some(Err(e));
                    return;
                }
            }
        }
        if let Some(t) = &mut self.task
            && t.handle.as_ref().is_some_and(JoinHandle::is_finished)
        {
            let h = t.handle.take().unwrap();
            self.ready = Some(
                h.join()
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("汇总任务意外结束，未写入结果"))),
            );
            self.task = None;
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(65));
        }
    }
    #[cfg(test)]
    pub(in crate::editor) fn finished(&self) -> bool {
        self.ready.is_some()
    }
}

pub(super) fn menu(u: &mut Pane, v: &mut View, book: &Book) {
    let sh = &book.sheets[v.index];
    let valid = !v.grid.multiple()
        && !v.grid.empty_projection()
        && !v.grid.filter.busy()
        && !v.grid.preparing()
        && !v.grid.editing_cell();
    if let Some(link) = sh.pivot_link() {
        let source = book.sheets.get(link.spec.sheet).filter(|s| !s.hidden);
        let can_refresh = valid && source.is_some() && !v.grid.projected();
        let at = v.grid.physical(v.grid.at);
        let can_view = valid && source.is_some() && detail::eligible(at, sh);
        let show = u.add_enabled(can_view, Button::new("查看汇总明细…"));
        if !can_view {
            show.on_disabled_hover_text("请在汇总区域中选择一个数值或总计");
        } else if show.clicked() {
            u.close();
            u.memory_mut(|m| m.stop_text_input());
            detail::open(v, book, at);
        }
        let refresh = u.add_enabled(can_refresh, Button::new("刷新透视汇总…"));
        if !can_refresh {
            refresh.on_disabled_hover_text("请结束编辑和筛选，并确认来源工作表可见");
        } else if refresh.clicked()
            && let Some(src) = source
        {
            u.close();
            u.memory_mut(|m| m.stop_text_input());
            let spec = link.spec;
            let (lo, hi) = spec.range;
            v.find.pause();
            v.grid.reset();
            v.grid.pivot = Some(Box::new(Dialog {
                request: spec,
                target: Some(v.index),
                new_copy: false,
                source: None,
                fixed_end: if hi.0 == ROWS - 1 {
                    src.view_extent().0.max(lo.0)
                } else {
                    hi.0
                },
                columns: (lo.1..=hi.1).filter(|&c| !src.column_hidden(c)).collect(),
                projection: None,
                version: None,
                debounce: None,
                task: None,
                ready: None,
            }));
        }
        if u.add_enabled(valid && source.is_some(), Button::new("定位汇总数据源"))
            .clicked()
        {
            u.close();
            u.memory_mut(|m| m.stop_text_input());
            v.sheet_places.insert(v.index, v.grid.physical(v.grid.at));
            v.goto(link.spec.sheet);
            v.find.pause();
            v.find.stale = true;
            v.grid = Default::default();
            v.grid.select(link.spec.range.0);
            u.ctx().request_repaint();
        }
    }
    let linked = book
        .sheets
        .iter()
        .filter(|s| !s.hidden && s.pivot_link().is_some())
        .take(2)
        .count();
    if (linked > 1 || linked == 1 && sh.pivot_link().is_none())
        && u.add_enabled(valid && !v.grid.projected(), Button::new("刷新全部汇总"))
            .on_hover_text("更新当前工作簿中可见的关联汇总表。任一张无法刷新时全部保留原样。")
            .clicked()
    {
        u.close();
        u.memory_mut(|m| m.stop_text_input());
        if let Err(e) = prepare::refresh_summaries(v, book) {
            v.message(e.to_string());
        }
    }
    let hit = u.add_enabled(valid, Button::new("透视汇总…"));
    if !valid {
        hit.on_disabled_hover_text("请完成编辑或筛选，再选择一个连续区域");
    } else if hit.clicked() {
        u.close();
        match open(v, sh) {
            Ok(()) => u.memory_mut(|m| m.stop_text_input()),
            Err(e) => v.message(e.to_string()),
        }
    }
}

pub(super) fn open(v: &mut View, sh: &Sheet) -> Result<()> {
    ensure!(
        !v.grid.multiple() && !v.grid.empty_projection(),
        "请先选择一个连续的数据区域"
    );
    let (mut lo, mut hi) = v.grid.region();
    let (last, end) = sh.view_extent();
    let through = v.grid.last(last);
    let whole = lo == hi;
    if whole {
        lo = (0, 0);
        hi = (through, end);
    }
    if !sh.complete() && (whole || lo.0 == 0 && hi.0 == through) {
        hi.0 = ROWS - 1;
    }
    hi.1 = hi.1.min(end);
    let columns: Vec<_> = (lo.1..=hi.1).filter(|&c| !sh.column_hidden(c)).collect();
    let &first = columns.first().context("所选范围没有可见列")?;
    let projection = v.grid.rows();
    let physical = |r| filter::mapped(projection.as_deref().map(Vec::as_slice), (r, 0)).0;
    let header = lo.0 < hi.0
        && if projection.is_some() {
            lo.0 == 0 && v.grid.projected_header()
        } else {
            // Prefer a textual first row. Use only already available rows here.
            let r = lo.0;
            !sh.ready(r)
                || columns.iter().take(12).any(|&c| {
                    let cell = sh.input((r, c));
                    !cell.trim().is_empty()
                        && cell.trim().parse::<f64>().is_err()
                        && !sh.is_formula((r, c))
                })
        };
    let sample = physical(lo.0 + usize::from(header));
    let is_number = |c| {
        sh.ready(sample)
            && (sh.is_formula((sample, c))
                || sh
                    .input((sample, c))
                    .trim()
                    .parse::<f64>()
                    .is_ok_and(f64::is_finite))
    };
    let current = v.grid.at.1;
    let group = if columns.contains(&current) && !is_number(current) {
        current
    } else {
        columns
            .iter()
            .copied()
            .take(32)
            .find(|&c| !is_number(c))
            .unwrap_or(first)
    };
    let value = if current != group && columns.contains(&current) && is_number(current) {
        Some(current)
    } else {
        columns
            .iter()
            .copied()
            .take(64)
            .filter(|&c| c != group && is_number(c))
            .max_by_key(|&c| {
                let label = if header && sh.ready(physical(lo.0)) {
                    sh.input((physical(lo.0), c)).to_lowercase()
                } else {
                    String::new()
                };
                [
                    "金额", "合计", "收入", "支出", "数量", "amount", "total", "price", "cost",
                    "value", "qty", "sales",
                ]
                .iter()
                .any(|s| label.contains(s))
            })
    };
    let fixed_end = hi.0.min(through);
    if whole && projection.is_none() && !sh.is_csv() {
        hi.0 = ROWS - 1;
    }
    let request = Pivot {
        sheet: v.index,
        range: (lo, hi),
        header,
        group,
        split: None,
        value: value.unwrap_or(group),
        aggregate: if value.is_some() {
            Aggregate::Sum
        } else {
            Aggregate::Count
        },
        sort: PivotSort::Name,
        skip_blank: false,
        totals: true,
    };
    v.find.pause();
    v.grid.reset();
    v.grid.pivot = Some(Box::new(Dialog {
        request,
        target: None,
        new_copy: false,
        source: None,
        fixed_end,
        columns,
        projection,
        version: None,
        debounce: None,
        task: None,
        ready: None,
    }));
    Ok(())
}

pub(super) fn poll(ctx: &CanvasContext, tab: &mut Tab) -> Option<Book> {
    let mut d = tab.view.grid.pivot.take()?;
    let Body::Sheet(book) = &tab.body else {
        return None;
    };
    let version = (tab.serial, tab.at);
    let unchanged = match (&d.projection, &tab.view.grid.rows()) {
        (None, None) => true,
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        _ => false,
    };
    if !unchanged
        || *d.version.get_or_insert(version) != version
        || d.target.unwrap_or(d.request.sheet) != tab.view.index
    {
        tab.view.message("工作表已变化，请重新汇总");
        ctx.request_repaint();
        return None;
    }
    let mut cancel = false;
    let mut apply = false;
    let result = Modal::new(Id::new(("pivot", tab.id, tab.view.index)))
        .backdrop_color(Ink::from_black_alpha(48))
        .frame(Frame::new().fill(WHITE).corner_radius(12).inner_margin(20))
        .show(ctx, |u| d.draw(u, book, &mut cancel, &mut apply));
    if cancel || result.should_close() {
        ctx.memory_mut(|m| m.stop_text_input());
        ctx.request_repaint();
    } else if apply && let Some(Ok(out)) = d.ready.take() {
        ctx.memory_mut(|m| m.stop_text_input());
        ctx.request_repaint();
        if out.separate {
            return Some(out.book);
        }
        let dst = out.book.active;
        let v = &mut tab.view;
        v.sheet_places.insert(v.index, v.grid.physical(v.grid.at));
        v.goto(dst);
        v.find.stale = true;
        v.grid = Default::default();
        let label = if d.target.is_some() && !d.new_copy {
            "透视汇总已刷新"
        } else if out.book.sheets[dst].pivot_link().is_some() {
            "已生成汇总表，可在「数据」中刷新"
        } else {
            "已生成筛选结果快照"
        };
        v.message(format!(
            "{label}  ·  {} 条记录，{} 组",
            out.records, out.groups
        ));
        v.revision += 1;
        v.edit();
        tab.body = Body::Sheet(out.book);
        tab.record();
    } else {
        tab.view.grid.pivot = Some(d);
    }
    None
}
