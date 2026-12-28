//! Reconcile immutable, explicitly selected sources. No query ever writes to
//! the input tabs. Only a confirmed export creates a new, unsaved workbook.
use super::*;
use qingban::office::sheet::{
    LoadProgress,
    query::{
        Progress,
        reconcile::{MAX_KEYS, Mode, Options, Report, Selection, Side, Status},
    },
};
use std::{
    sync::{Arc, atomic::Ordering::Relaxed},
    thread::JoinHandle,
};

mod dialog;
mod sources;

#[derive(Clone, Copy, PartialEq)]
struct Stamp(usize, u64, usize);
impl From<&Tab> for Stamp {
    fn from(t: &Tab) -> Self {
        Self(t.id, t.serial, t.at)
    }
}
#[derive(Clone)]
struct Fields {
    sheet: usize,
    header: String,
    key: usize,
    value: Option<usize>,
}
struct Target {
    book: Book,
    name: String,
    path: Option<PathBuf>,
    open: Option<Stamp>,
    fields: Fields,
}
pub(super) struct Dialog {
    stamp: Option<Stamp>,
    left: Fields,
    right: Option<Target>,
    mode: Mode,
    extra_keys: Vec<(usize, usize)>,
    tolerance: String,
    filter: Option<Status>,
    job: Option<Job>,
    report: Option<Arc<Report>>,
    copied: bool,
    error: Option<String>,
}
pub(super) fn menu(u: &mut Pane, v: &mut View, book: &Book) {
    let enabled = !v.grid.preparing() && !v.grid.editing_cell() && !v.grid.filter.busy();
    if u.add_enabled(enabled, Button::new("跨表对账…"))
        .on_hover_text("按一列或多列关联两张表，核对金额、文本或查缺失")
        .clicked()
    {
        open(v, book);
        u.memory_mut(|m| m.stop_text_input());
        u.close();
    }
}

pub(super) fn open(v: &mut View, book: &Book) {
    let left = Fields::new(&book.sheets[v.index], v.index, v.grid.at.1);
    v.find.pause();
    v.grid.reset();
    v.grid.reconcile = Some(Box::new(Dialog {
        stamp: None,
        left,
        right: None,
        mode: Mode::Key,
        extra_keys: Vec::new(),
        tolerance: String::new(),
        filter: None,
        job: None,
        report: None,
        copied: false,
        error: None,
    }));
}

enum Action {
    None,
    Close,
    ChooseFile,
    Pick(usize, usize),
    PickFileSheet(usize),
    Compare,
    Change,
    CopyNet,
    Export(Selection),
}
enum Output {
    Source(Box<Target>),
    Preview(Arc<Report>),
    Workbook(Box<Book>, Selection),
}
struct Job {
    caption: &'static str,
    progress: Arc<Progress>,
    load: Arc<LoadProgress>,
    task: Option<JoinHandle<Result<Output>>>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.progress.stop.store(true, Relaxed);
        self.load.cancel();
    }
}
impl Dialog {
    fn start(
        &mut self,
        ctx: &CanvasContext,
        caption: &'static str,
        run: impl FnOnce(&Progress, &LoadProgress) -> Result<Output> + Send + 'static,
    ) -> Result<()> {
        let progress = Arc::new(Progress::default());
        let load = Arc::new(LoadProgress::default());
        let (worker, reader) = (progress.clone(), load.clone());
        let wake = ctx.waker();
        let task = std::thread::Builder::new()
            .name("reconcile".into())
            .spawn(move || {
                let result = run(&worker, &reader);
                if !worker.stop.load(Relaxed) {
                    wake.request_repaint();
                }
                result
            })?;
        self.error = None;
        self.job = Some(Job {
            caption,
            progress,
            load,
            task: Some(task),
        });
        ctx.request_repaint();
        Ok(())
    }
    fn tick(&mut self, ctx: &CanvasContext) -> Option<NewWorkbook> {
        let mut job = self.job.take()?;
        let task = job.task.take()?;
        if !task.is_finished() {
            job.task = Some(task);
            self.job = Some(job);
            ctx.request_repaint_after(Duration::from_millis(90));
            return None;
        }
        ctx.request_repaint();
        match task
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("对账任务中断，原表未修改")))
        {
            Ok(Output::Source(target)) => {
                self.extra_keys.clear();
                self.right = Some(*target);
            }
            Ok(Output::Preview(report)) => {
                self.filter = None;
                self.report = Some(report);
            }
            Ok(Output::Workbook(book, selection)) => {
                return Some(NewWorkbook {
                    book: *book,
                    name: match selection {
                        Selection::All => "对账结果.xlsx",
                        Selection::Differences => "对账差异.xlsx",
                        Selection::Only(_) => "对账筛选结果.xlsx",
                    },
                    notice: "已打开独立对账结果，行号对应两张原表",
                });
            }
            Err(e) => self.error = Some(format!("{e:#}")),
        }
        None
    }
    fn act(&mut self, action: Action, ctx: &CanvasContext, app: &mut App, i: usize) -> Result<()> {
        let Body::Sheet(book) = &app.tabs[i].body else {
            return Ok(());
        };
        match action {
            Action::Pick(tab, sheet) => {
                self.right = None;
                self.select_tab(ctx, &app.tabs, i, tab, sheet)?;
            }
            Action::PickFileSheet(sheet) => {
                let target = self.right.take().context("请先选择右表")?;
                self.select(ctx, book, target, sheet)?;
            }
            Action::ChooseFile => choose_file(app, i),
            Action::Change => {
                self.report = None;
                self.copied = false;
                self.error = None;
            }
            Action::CopyNet => {
                if let Some(net) = self.report.as_ref().and_then(|r| r.net.as_ref()) {
                    ctx.copy_text(net.clone());
                    self.copied = true;
                }
            }
            Action::Compare => {
                let target = self.right.as_ref().context("请选择右表或从文件读入")?;
                let mode = self.mode;
                let a = self.left.side(mode)?;
                let b = target.fields.side(mode)?;
                let options = Options {
                    mode,
                    extra_keys: self.extra_keys.clone(),
                    tolerance: self.tolerance.clone(),
                };
                let left = book.clone();
                let right = target.book.clone();
                self.start(ctx, "正在核对", move |progress, _| {
                    left.reconcile_with(&right, a, b, &options, progress)
                        .map(Arc::new)
                        .map(Output::Preview)
                })?;
            }
            Action::Export(selection) => {
                let report = self.report.clone().context("请先核对")?;
                self.start(ctx, "正在生成结果", move |progress, _| {
                    Ok(Output::Workbook(
                        Box::new(report.to_selected_book(selection, progress)?),
                        selection,
                    ))
                })?;
            }
            _ => {}
        }
        Ok(())
    }
    fn valid(&mut self, tabs: &[Tab], i: usize) -> bool {
        let current = &tabs[i];
        let stamp = Stamp::from(current);
        self.left.sheet == current.view.index
            && *self.stamp.get_or_insert(stamp) == stamp
            && self
                .right
                .as_ref()
                .and_then(|target| target.open)
                .is_none_or(|other| tabs.iter().any(|t| Stamp::from(t) == other))
    }
}

fn choose_file(app: &mut App, i: usize) {
    let id = app.tabs[i].id;
    app.choose_files("xlsx,csv", move |app, ctx, paths| {
        let Some(i) = app.current.filter(|&i| app.tabs[i].id == id) else {
            return Ok(());
        };
        let Some(mut dialog) = app.tabs[i].view.grid.reconcile.take() else {
            return Ok(());
        };
        // Dismissing the picker bypasses this callback. Once a file is chosen,
        // a failed read must not silently allow comparing against the old one.
        dialog.right = None;
        if let Err(e) = dialog.select_path(ctx, &app.tabs, i, paths) {
            dialog.error = Some(format!("{e:#}"));
        }
        app.tabs[i].view.grid.reconcile = Some(dialog);
        Ok(())
    });
}

pub(super) fn poll(ctx: &CanvasContext, app: &mut App, i: usize) -> Option<NewWorkbook> {
    let mut d = app.tabs[i].view.grid.reconcile.take()?;
    let output = d.tick(ctx);
    if !d.valid(&app.tabs, i) {
        ctx.memory_mut(|m| m.stop_text_input());
        app.say("对账数据源已变化，请重新核对", true);
        ctx.request_repaint();
        return None;
    }
    if output.is_some() {
        ctx.memory_mut(|m| m.stop_text_input());
        return output;
    }
    let mut action = Action::None;
    let result = Modal::new(Id::new(("reconcile", app.tabs[i].id)))
        .backdrop_color(Ink::from_black_alpha(48))
        .frame(Frame::new().fill(WHITE).corner_radius(12).inner_margin(20))
        .show(ctx, |u| action = d.draw(u, &app.tabs, i));
    if !matches!(action, Action::None) || result.should_close() {
        ctx.memory_mut(|m| m.stop_text_input());
        ctx.request_repaint();
    }
    if !matches!(action, Action::Close) && !result.should_close() {
        if let Err(e) = d.act(action, ctx, app, i) {
            d.error = Some(format!("{e:#}"));
        }
        app.tabs[i].view.grid.reconcile = Some(d);
    }
    None
}

#[cfg(test)]
impl GridState {
    pub(in crate::editor) fn reconciliation_ready(&self) -> bool {
        self.reconcile
            .as_ref()
            .is_some_and(|d| d.job.is_none() && d.right.is_some())
    }
}
