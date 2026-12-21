//! Parse workbooks off the event loop. Queueing multi-file opens keeps just one
//! decompressor active, and each pending save is committed by the UI thread.
use super::*;
use qingban::office::sheet::{Book, LoadProgress};
use std::{
    collections::VecDeque,
    sync::Arc,
    thread::{self, JoinHandle},
};

#[derive(Default)]
pub(super) struct Jobs {
    queue: VecDeque<PathBuf>,
    read: Option<Opening>,
    save: Option<Saving>,
}
struct Opening {
    path: PathBuf,
    start: Instant,
    modified: Option<SystemTime>,
    progress: Arc<LoadProgress>,
    task: JoinHandle<Result<Book>>,
}
struct Saving {
    path: PathBuf,
    index: usize,
    modified: Option<SystemTime>,
    export: bool,
    // Some(false) closes the tab, Some(true) resumes the quit sequence.
    close: Option<bool>,
    task: JoinHandle<Result<tempfile::NamedTempFile>>,
}
impl Drop for Jobs {
    fn drop(&mut self) {
        if let Some(read) = &self.read {
            read.progress.cancel();
        }
    }
}
impl Jobs {
    pub fn saving(&self) -> bool {
        self.save.is_some()
    }

    pub fn pending(&self, path: &Path) -> bool {
        self.read
            .as_ref()
            .is_some_and(|r| !r.progress.cancelled() && same_file(path, &r.path))
            || self.queue.iter().any(|p| same_file(path, p))
    }
    pub fn enqueue(&mut self, path: PathBuf) {
        if !self.pending(&path) {
            self.queue.push_back(path);
        }
    }
    fn start_next(&mut self, ctx: &CanvasContext) -> Result<()> {
        if self.read.is_some() || self.saving() {
            return Ok(());
        }
        let Some(path) = self.queue.pop_front() else {
            return Ok(());
        };
        let modified = mtime(&path);
        let progress = Arc::new(LoadProgress::default());
        let file = path.clone();
        let report = progress.clone();
        let wake = ctx.waker();
        let task = thread::Builder::new()
            .name("xlsx-open".into())
            .spawn(move || {
                let result = Book::open(&file, &report);
                wake.request_repaint();
                result
            })?;
        self.read = Some(Opening {
            path,
            modified,
            progress,
            start: Instant::now(),
            task,
        });
        Ok(())
    }
    pub fn prepare(
        &mut self,
        index: usize,
        path: PathBuf,
        book: Book,
        close: Option<bool>,
    ) -> Result<()> {
        ensure!(!self.saving(), "已有保存任务");
        ensure!(
            Kind::from_path(&path) == Some(book.kind()),
            "文件名与表格格式不符"
        );
        let modified = mtime(&path);
        let file = path.clone();
        let task = thread::Builder::new()
            .name("xlsx-save".into())
            .spawn(move || book.stage(&file))?;
        self.save = Some(Saving {
            export: false,
            index,
            path,
            modified,
            close,
            task,
        });
        Ok(())
    }
    pub fn export_csv(
        &mut self,
        index: usize,
        path: PathBuf,
        book: Book,
        i: usize,
        rows: Option<Arc<Vec<usize>>>,
    ) -> Result<()> {
        ensure!(!self.saving(), "已有保存任务");
        ensure!(
            Kind::from_path(&path) == Some(Kind::Csv),
            "导出文件请使用 .csv 后缀"
        );
        let modified = mtime(&path);
        let target = path.clone();
        let task = thread::Builder::new()
            .name("export-csv".into())
            .spawn(move || book.stage_csv(i, &target, rows.as_deref().map(Vec::as_slice)))?;
        self.save = Some(Saving {
            export: true,
            path,
            index,
            modified,
            task,
            close: None,
        });
        Ok(())
    }
    pub fn status(&mut self, ctx: &CanvasContext) {
        if !self.queue.is_empty() && self.read.is_none() && !self.saving() {
            ctx.request_repaint();
        }
        if let Some(save) = &self.save {
            ctx.request_repaint_after(Duration::from_millis(70));
            Modal::new(Id::new("saving"))
                .backdrop_color(Ink::from_black_alpha(35))
                .frame(Frame::new().corner_radius(10).inner_margin(20).fill(WHITE))
                .show(ctx, |u| {
                    u.set_width(332.);
                    u.label(
                        Caption::new(if save.export {
                            "正在导出 CSV…"
                        } else {
                            "正在保存工作簿…"
                        })
                        .font(heavy(16.)),
                    );
                    u.add_space(4.);
                    u.label(Caption::new(truncate(&filename(&save.path), 28)).color(SUB));
                });
        } else if let Some(load) = &self.read {
            ctx.request_repaint_after(Duration::from_millis(65));
            if load.start.elapsed() < Duration::from_millis(110) {
                return;
            }
            floating_status(ctx, |u| {
                Frame::new()
                    .fill(WHITE)
                    .inner_margin(14)
                    .stroke(Stroke::new(1.0_f32, LINE))
                    .corner_radius(9)
                    .show(u, |ui| {
                        ui.set_width(386.);
                        ui.horizontal(|ui| {
                            let (icon, _) =
                                ui.allocate_exact_size(vec2(25., 28.), Interaction::hover());
                            home::file_icon(
                                ui.painter(),
                                icon.center(),
                                25.,
                                Kind::from_path(&load.path).unwrap_or(Kind::Sheet),
                            );
                            ui.add_space(5.);
                            ui.label(
                                Caption::new(truncate(&filename(&load.path), 24)).font(heavy(14.)),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if tool(ui, Icon::Close, "取消打开") {
                                    load.progress.cancel()
                                }
                            });
                        });
                        let fraction = load.progress.fraction();
                        let note = if load.progress.cancelled() {
                            "正在取消…".into()
                        } else if !self.queue.is_empty() {
                            format!(
                                "正在打开   {:.0}%      另有 {} 个文件等候",
                                fraction * 100.,
                                self.queue.len()
                            )
                        } else {
                            format!("正在打开   {:.0}%", fraction * 100.)
                        };
                        ui.label(Caption::new(note).size(12.5).color(SUB));
                        ui.add(ProgressMeter::new(fraction).desired_height(4.).fill(GREEN));
                    });
            });
        }
    }
}
fn finish<T>(task: JoinHandle<Result<T>>) -> Result<T> {
    task.join()
        .map_err(|_| anyhow::anyhow!("处理工作簿时出现异常"))?
}
impl App {
    pub(super) fn poll_workbooks(&mut self, ctx: &CanvasContext) {
        if let Err(e) = self.process_workbooks(ctx) {
            self.say(format!("{e:#}"), true);
            ctx.request_repaint();
        }
    }
    fn process_workbooks(&mut self, ctx: &CanvasContext) -> Result<()> {
        if self.io.save.as_ref().is_some_and(|s| s.task.is_finished()) {
            let s = self.io.save.take().unwrap();
            let temp = finish(s.task)?;
            ensure!(
                mtime(&s.path) == s.modified,
                "文件在保存过程中被其他应用修改。请另存为。"
            );
            if s.modified.is_some() {
                temp.persist(&s.path).map_err(|e| e.error)?;
            } else {
                temp.persist_noclobber(&s.path).map_err(|e| e.error)?;
            }
            if s.export {
                self.home.record(&s.path);
                self.say("CSV 已导出", false);
            } else {
                self.saved(s.index, s.path);
            }
            if let Some(all) = s.close {
                self.remove(s.index);
                if all {
                    self.close_all(ctx)
                }
            }
            ctx.request_repaint();
            return Ok(());
        }
        if self.io.saving() {
            return Ok(());
        }
        if self.io.read.as_ref().is_some_and(|r| r.task.is_finished()) {
            let r = self.io.read.take().unwrap();
            let result = finish(r.task);
            if !r.progress.cancelled() {
                let book = result?;
                ensure!(
                    mtime(&r.path) == r.modified,
                    "工作簿在打开期间发生变化，请重新打开"
                );
                self.home.record(&r.path);
                self.add(filename(&r.path), Some(r.path), Body::Sheet(book));
            }
            ctx.request_repaint();
        }
        self.io.start_next(ctx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finish_jobs(app: &mut App, ctx: &CanvasContext) -> Result<()> {
        let start = Instant::now();
        while app.io.read.is_some() || !app.io.queue.is_empty() || app.io.saving() {
            app.process_workbooks(ctx)?;
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::yield_now();
        }
        Ok(())
    }

    #[test]
    fn cancelled_read_is_discarded_and_queue_continues() -> Result<()> {
        let ctx = CanvasContext::default();
        let mut app = App::new(&ctx);
        let root = tempfile::tempdir()?;
        let a = root.path().join("a.xlsx");
        let b = root.path().join("b.xlsx");
        for path in [&a, &b] {
            std::fs::write(path, Kind::Sheet.template())?;
            app.open(path.clone())?;
            app.open(path.clone())?;
        }
        app.process_workbooks(&ctx)?;
        assert_eq!(app.io.queue.len(), 1);
        app.io.read.as_ref().unwrap().progress.cancel();
        finish_jobs(&mut app, &ctx)?;
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(
            app.tabs[0].path.as_deref(),
            Some(b.canonicalize()?.as_path())
        );
        Ok(())
    }

    #[test]
    fn staged_save_rechecks_target_before_replacing_and_closing() -> Result<()> {
        let ctx = CanvasContext::default();
        let mut app = App::new(&ctx);
        let root = tempfile::tempdir()?;
        let path = root.path().join("output.xlsx");
        app.run(&ctx, Command::New(Kind::Sheet));
        let tab = &mut app.tabs[0];
        let Body::Sheet(b) = &mut tab.body else {
            unreachable!()
        };
        assert!(b.sheets[0].set((0, 0), "编辑内容".into()));
        let book = b.clone();
        tab.view.edit();
        tab.record();
        app.io.prepare(0, path.clone(), book.clone(), Some(false))?;
        std::fs::write(&path, b"concurrent update")?;
        assert!(finish_jobs(&mut app, &ctx).is_err());
        assert_eq!(std::fs::read(&path)?, b"concurrent update");
        assert!(app.tabs[0].dirty());
        assert_eq!(std::fs::read_dir(root.path())?.count(), 1);
        let other = root.path().join("second.xlsx");
        app.io.prepare(0, other.clone(), book, Some(false))?;
        finish_jobs(&mut app, &ctx)?;
        assert!(app.tabs.is_empty());
        let Body::Sheet(again) = Body::open(&other)? else {
            unreachable!()
        };
        assert_eq!(again.sheets[0].input((0, 0)), "编辑内容");
        Ok(())
    }
}
