//! The footer follows visible cells. A large or cold range is only read on
//! request, away from the UI thread, and only for the lifetime of that range.
use super::*;
use qingban::office::formula::Scalar;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread::JoinHandle,
};

#[derive(Default)]
pub(super) struct Statistics {
    areas: Vec<Area>,
    rows: Option<Arc<Vec<usize>>>,
    state: State,
}
#[derive(Default)]
enum State {
    #[default]
    Empty,
    Offer,
    Running(Job),
    Ready(Totals),
    Failed(String),
}
struct Job {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<Result<Totals>>>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}
struct Totals {
    cells: usize,
    numbers: usize,
    sum: String,
    average: String,
}
fn measure(
    sheet: &Sheet,
    calc: &mut Calc<'_>,
    areas: &[Area],
    rows: Option<&[usize]>,
    stop: Option<&AtomicBool>,
) -> Result<Option<Totals>> {
    // Even a small rectangle can contain thousands of formulas. Yield to
    // the opt-in worker before a drag can monopolize the event loop.
    let started = Instant::now();
    let (mut cells, mut numbers) = (0usize, 0);
    let (mut total, mut correction) = (0.0_f64, 0.0_f64);
    for (i, a) in areas.iter().enumerate() {
        for r in a.lo.0..=a.hi.0 {
            let row = if let Some(map) = rows {
                *map.get(r).context("筛选范围已变化")?
            } else {
                r
            };
            if let Some(stop) = stop {
                ensure!(!stop.load(Relaxed), "已取消");
                if !sheet.ready(row) {
                    let end = if rows.is_some() {
                        row + 1
                    } else {
                        (row + 256).min(a.hi.0 + 1)
                    };
                    sheet.prepare(row..end, stop)?;
                }
            } else if !sheet.ready(row) {
                return Ok(None);
            }
            if sheet.row_hidden(row) {
                continue;
            }
            for c in a.lo.1..=a.hi.1 {
                if sheet.column_hidden(c) || areas[..i].iter().any(|b| b.contains((r, c))) {
                    continue;
                }
                cells += 1;
                let at = (row, c);
                if cells.is_multiple_of(32) {
                    if let Some(stop) = stop {
                        ensure!(!stop.load(Relaxed), "已取消");
                    } else if started.elapsed() >= Duration::from_millis(5) {
                        return Ok(None);
                    }
                }
                match calc.value(at) {
                    Ok(Scalar::Number(x)) => {
                        let t = total + x;
                        correction += if total.abs() >= x.abs() {
                            (total - t) + x
                        } else {
                            (x - t) + total
                        };
                        total = t;
                        numbers += 1;
                    }
                    Ok(_) => (),
                    Err(CalcError::Pending) if stop.is_none() => return Ok(None),
                    Err(err) => anyhow::bail!("{} {}，未合计", address(at), err.label()),
                }
            }
        }
    }
    let sum = total + correction;
    ensure!(sum.is_finite(), "数值超过合计范围");
    ensure!(sheet.load_error().is_none(), "选区读取失败，未合计");
    Ok(Some(Totals {
        cells,
        numbers,
        sum: decimal(sum),
        average: decimal(sum / numbers.max(1) as f64),
    }))
}
impl Statistics {
    fn same_rows(&self, rows: &Option<Arc<Vec<usize>>>) -> bool {
        match (&self.rows, rows) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
    pub(super) fn update(
        &mut self,
        ctx: &CanvasContext,
        areas: Vec<Area>,
        rows: Option<Arc<Vec<usize>>>,
        sh: &Sheet,
        calc: &mut Calc<'_>,
    ) -> String {
        let n = areas.iter().map(|a| region_size(a.lo, a.hi)).sum::<usize>();
        if self.areas != areas || !self.same_rows(&rows) {
            self.areas = areas;
            self.rows = rows;
            self.state = if n > 10_000 {
                State::Offer
            } else {
                match measure(
                    sh,
                    calc,
                    &self.areas,
                    self.rows.as_deref().map(Vec::as_slice),
                    None,
                ) {
                    Ok(Some(t)) => State::Ready(t),
                    Ok(None) => State::Offer,
                    Err(e) => State::Failed(e.to_string()),
                }
            };
        }
        if let State::Running(job) = &mut self.state {
            if job.handle.as_ref().is_some_and(|h| h.is_finished()) {
                let result = job
                    .handle
                    .take()
                    .unwrap()
                    .join()
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("统计中断")));
                self.state = match result {
                    Ok(t) => State::Ready(t),
                    Err(e) => State::Failed(e.to_string()),
                };
            } else {
                ctx.request_repaint_after(Duration::from_millis(80));
            }
        }
        match &self.state {
            State::Failed(e) => e.clone(),
            State::Ready(t) if t.cells != n => {
                format!("可见 {} 格 · 已排除隐藏及重叠部分", t.cells)
            }
            State::Ready(t) if t.numbers == 0 => format!("选中 {} 格 · 无数值", t.cells),
            _ => format!("选中 {n} 格"),
        }
    }
}

impl GridState {
    pub(in crate::editor) fn metrics(&self) -> Vec<(&'static str, &'static str, String)> {
        match &self.statistics.state {
            State::Ready(t) if t.numbers > 0 => vec![
                ("sum", "合计", t.sum.clone()),
                ("count", "数值", t.numbers.to_string()),
                ("average", "平均", t.average.clone()),
            ],
            State::Offer => vec![("measure", "统计可见数值", String::new())],
            State::Running(_) => vec![("cancel", "统计中 · 取消", String::new())],
            State::Failed(e) => vec![("retry", "未合计 · 重试", e.clone())],
            _ => vec![],
        }
    }
    pub(in crate::editor) fn metric_action(
        &mut self,
        ctx: &CanvasContext,
        b: &Book,
        index: usize,
        arg: &str,
    ) -> Option<String> {
        if self.areas() != self.statistics.areas || !self.statistics.same_rows(&self.rows()) {
            return None;
        }
        let (_, name, value) = self.metrics().into_iter().find(|(id, ..)| *id == arg)?;
        match arg {
            "measure" | "retry" => {
                let b = b.clone();
                let areas = self.statistics.areas.clone();
                let rows = self.statistics.rows.clone();
                let stop = Arc::new(AtomicBool::new(false));
                let flag = stop.clone();
                let wake = ctx.waker();
                let handle = std::thread::Builder::new()
                    .name("selection-totals".into())
                    .spawn(move || {
                        let sh = &b.sheets[index];
                        let mut calc = Calc::workbook(&b, index).cancellable(&flag);
                        let result = measure(
                            sh,
                            &mut calc,
                            &areas,
                            rows.as_deref().map(Vec::as_slice),
                            Some(&flag),
                        )
                        .and_then(|value| value.context("选区未就绪"));
                        wake.request_repaint();
                        result
                    });
                match handle {
                    Ok(handle) => {
                        self.statistics.state = State::Running(Job {
                            stop,
                            handle: Some(handle),
                        })
                    }
                    Err(e) => return Some(format!("无法开始统计 · {e}")),
                }
            }
            "cancel" => self.statistics.state = State::Offer,
            _ => {
                ctx.copy_text(value);
                return Some(format!("已复制选区{name}"));
            }
        }
        ctx.request_repaint();
        None
    }
}
