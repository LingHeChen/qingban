//! Evaluate cold or long references off the GUI thread. Each worker uses an
//! immutable snapshot. Check intervening edits before publishing its results.
use super::*;
use qingban::office::formula::{Dependencies, Results};
use std::collections::HashMap;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread::JoinHandle,
};

type Traces = HashMap<Coord, Dependencies>;

// Tab revisions are monotonic even when a new edit replaces the redo branch.
// Keep only completed values and their dependencies, never workbook snapshots or jobs.
#[derive(Default)]
pub(super) struct History(std::collections::VecDeque<Version>);
struct Version {
    key: (u64, usize),
    values: Results,
    traces: Traces,
}
impl GridState {
    pub(in crate::editor) fn remember_formulas(&mut self, revision: u64, sheet: usize) {
        if self.recalc.values.is_empty() {
            return;
        }
        let key = (revision, sheet);
        let history = &mut self.formula_history.0;
        history.retain(|v| v.key != key);
        let mut values = Results::new();
        let mut traces = Traces::new();
        for (&at, value) in &self.recalc.values {
            let Some(deps) = self.recalc.traces.get(&at) else {
                continue;
            };
            if matches!(value, Err(CalcError::Pending))
                || matches!(value, Ok(qingban::office::formula::Scalar::Text(s)) if s.len() > 4096)
            {
                continue;
            }
            values.insert(at, value.clone());
            traces.insert(at, deps.clone());
            if values.len() == 64 {
                break;
            }
        }
        if history.len() == 12 {
            history.pop_front();
        }
        history.push_back(Version {
            key,
            values,
            traces,
        });
    }
    pub(in crate::editor) fn restore_formulas(&mut self, revision: u64, sheet: usize) {
        let history = &mut self.formula_history.0;
        if let Some(i) = history.iter().position(|v| v.key == (revision, sheet)) {
            let saved = history.remove(i).unwrap();
            self.recalc.values.extend(saved.values);
            self.recalc.traces.extend(saved.traces);
        }
    }
}
struct Job {
    stop: Arc<AtomicBool>,
    handle: JoinHandle<(Results, Traces)>,
    edits: Vec<Coord>,
}
#[derive(Default)]
pub(super) struct Recalc {
    pub values: Results,
    traces: Traces,
    job: Option<Job>,
}
impl Drop for Recalc {
    fn drop(&mut self) {
        self.cancel();
    }
}
#[test]
fn intervening_edits_filter_worker_results_and_whole_columns() {
    let Body::Sheet(mut book) = Body::read(Kind::Sheet, Kind::Sheet.template().to_vec()).unwrap()
    else {
        unreachable!()
    };
    let sh = &mut book.sheets[0];
    assert!(sh.set((0, 0), "=SUM(B1:B62823)".into()));
    assert!(sh.set((0, 2), "=A1+1".into()));
    assert!(sh.set((0, 3), "=SUM(E:E)".into()));
    assert!(sh.set((0, 4), "3".into()));
    let ctx = CanvasContext::default();
    let mut worker = Recalc::default();
    worker.schedule(&ctx, &book, 0, vec![(0, 0), (0, 2), (0, 3)]);
    worker.edited((20, 1));
    worker.edited((20, 1));
    worker.edited((30, 6));
    assert_eq!(worker.job.as_ref().unwrap().edits.len(), 2);
    let start = std::time::Instant::now();
    while worker.job.is_some() {
        worker.poll(&ctx);
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(worker.values.len(), 1);
    assert!(worker.values.contains_key(&(0, 3)));
    worker.edited((62_825, 4));
    assert!(worker.values.is_empty());
}
#[cfg(test)]
impl GridState {
    pub(in crate::editor) fn seed_result(&mut self, at: Coord, n: f64) {
        self.recalc
            .values
            .insert(at, Ok(qingban::office::formula::Scalar::Number(n)));
    }
    pub(in crate::editor) fn has_computed(&self, at: Coord) -> bool {
        self.recalc.values.contains_key(&at)
    }
}
impl Recalc {
    pub fn active(&self) -> bool {
        self.job.is_some() || !self.values.is_empty()
    }
    pub fn edited(&mut self, at: Coord) {
        self.traces.retain(|_, deps| !deps.affected(at));
        self.values.retain(|pos, _| self.traces.contains_key(pos));
        if let Some(job) = &mut self.job
            && !job.edits.contains(&at)
        {
            if job.edits.len() >= 32 {
                self.cancel();
            } else {
                job.edits.push(at);
            }
        }
    }
    pub fn cancel(&mut self) {
        if let Some(job) = self.job.take() {
            job.stop.store(true, Relaxed);
        }
    }
    pub fn poll(&mut self, ctx: &CanvasContext) -> bool {
        if self
            .job
            .as_ref()
            .is_some_and(|job| job.handle.is_finished())
        {
            let job = self.job.take().unwrap();
            if let Ok((mut results, mut traces)) = job.handle.join() {
                traces.retain(|_, deps| !job.edits.iter().any(|&at| deps.affected(at)));
                results.retain(|at, _| traces.contains_key(at));
                if self.values.len() + results.len() > 8192 {
                    self.values.clear();
                    self.traces.clear();
                }
                self.traces.extend(traces);
                self.values.extend(results);
                return true;
            }
        }
        if self.job.is_some() {
            ctx.request_repaint_after(Duration::from_millis(70));
        }
        false
    }
    pub fn schedule(&mut self, ctx: &CanvasContext, b: &Book, i: usize, at: Vec<Coord>) {
        if at.is_empty() || self.job.is_some() {
            return;
        }
        let wake = ctx.waker();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let book = b.clone();
        if let Ok(handle) = std::thread::Builder::new()
            .name("formula".into())
            .spawn(move || {
                let mut calc = Calc::workbook(&book, i).cancellable(&flag);
                let mut out = Results::new();
                let mut traces = Traces::new();
                for pos in at.into_iter().take(8192) {
                    if flag.load(Relaxed) {
                        break;
                    }
                    let (result, deps) = calc.tracked_value(pos);
                    out.insert(pos, result);
                    traces.insert(pos, deps);
                }
                wake.request_repaint();
                (out, traces)
            })
        {
            self.job = Some(Job {
                stop,
                handle,
                edits: Vec::new(),
            });
            ctx.request_repaint_after(Duration::from_millis(30));
        }
    }
}
