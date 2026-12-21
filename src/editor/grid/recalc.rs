//! Evaluate cold or long references off the GUI thread. Each worker uses an
//! immutable snapshot and is discarded as soon as the document changes.
use super::*;
use qingban::office::formula::Results;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread::JoinHandle,
};

#[derive(Default)]
pub(super) struct Recalc {
    pub values: Results,
    job: Option<(Arc<AtomicBool>, JoinHandle<Results>)>,
}
impl Drop for Recalc {
    fn drop(&mut self) {
        self.cancel();
    }
}
impl Recalc {
    pub fn cancel(&mut self) {
        if let Some((stop, _)) = self.job.take() {
            stop.store(true, Relaxed);
        }
    }
    pub fn poll(&mut self, ctx: &CanvasContext) {
        if self.job.as_ref().is_some_and(|(_, job)| job.is_finished()) {
            let (_, job) = self.job.take().unwrap();
            if let Ok(results) = job.join() {
                if self.values.len() >= 8192 {
                    self.values.clear();
                }
                self.values.extend(results);
            }
        }
        if self.job.is_some() {
            ctx.request_repaint_after(Duration::from_millis(70));
        }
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
                for pos in at {
                    if flag.load(Relaxed) {
                        break;
                    }
                    out.insert(pos, calc.value(pos));
                }
                wake.request_repaint();
                out
            })
        {
            self.job = Some((stop, handle));
            ctx.request_repaint_after(Duration::from_millis(30));
        }
    }
}
