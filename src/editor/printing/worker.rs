//! Keep expensive pagination, formula evaluation and PDF writing off the UI
//! thread. A cancelled worker must finish before its replacement starts.
use super::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::thread::{self, JoinHandle};

pub(super) enum Target {
    Dialog,
    File(PathBuf, Option<SystemTime>),
    Images(Vec<usize>),
}
pub(super) enum Ready {
    Page(Arc<Plan>, usize, Vec<u8>, FormulaReport),
    Review(Target, Vec<u8>, FormulaReport),
    Output(Target, Vec<u8>),
}

pub(super) struct Job {
    cancel: Arc<AtomicBool>,
    done: Arc<AtomicUsize>,
    total: usize,
    handle: Option<JoinHandle<Result<Ready>>>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Job {
    fn spawn(
        total: usize,
        work: impl FnOnce(&AtomicBool, &AtomicUsize) -> Result<Ready> + Send + 'static,
    ) -> Result<Self> {
        let cancel = Arc::<AtomicBool>::default();
        let done = Arc::<AtomicUsize>::default();
        let (stop, count) = (cancel.clone(), done.clone());
        let handle = thread::Builder::new()
            .name("print".into())
            .spawn(move || work(&stop, &count))?;
        Ok(Self {
            cancel,
            done,
            total,
            handle: Some(handle),
        })
    }
    pub fn preview(
        src: Arc<Source>,
        settings: Settings,
        name: String,
        plan: Option<Arc<Plan>>,
        page: usize,
        start: Option<usize>,
    ) -> Result<Self> {
        Self::spawn(0, move |stop, _| {
            let plan = match plan {
                Some(plan) => plan,
                None => Arc::new(Plan::create(src, settings, name, stop)?),
            };
            let page = start
                .map_or(page, |i| plan.start_page(i))
                .min(plan.pages() - 1);
            let (data, report) = plan.render_report(&[page], stop, |_| {})?;
            Ok(Ready::Page(plan, page, data, report))
        })
    }
    pub fn output(plan: Arc<Plan>, pages: Vec<usize>, target: Target) -> Result<Self> {
        Self::spawn(pages.len(), move |stop, done| {
            let (data, report) = plan.render_report(&pages, stop, |n| done.store(n, Relaxed))?;
            Ok(if report.needs_review() {
                Ready::Review(target, data, report)
            } else {
                Ready::Output(target, data)
            })
        })
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Relaxed)
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Relaxed)
    }
    pub fn progress(&self) -> Option<(usize, usize)> {
        (self.total > 0).then(|| (self.done.load(Relaxed), self.total))
    }
    pub fn finished(&self) -> bool {
        self.handle.as_ref().is_none_or(|t| t.is_finished())
    }
    pub fn result(mut self) -> Option<Result<Ready>> {
        let task = self.handle.take()?;
        let r = task
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("无法生成打印页面")));
        if self.cancelled() { None } else { Some(r) }
    }
}
