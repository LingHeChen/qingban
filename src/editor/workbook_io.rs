//! Parse workbooks and import binary Office files off the event loop. Queueing multi-file opens keeps just one
//! decompressor active, and each pending save is committed by the UI thread.
use super::output_review::Decision;
use super::*;
use qingban::office::{
    formula::FormulaReport,
    sheet::{Book, LoadProgress},
};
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
    pub(super) split: Option<pdf::PageOutputJob>,
}
struct Opening {
    path: PathBuf,
    start: Instant,
    modified: Option<SystemTime>,
    progress: Arc<LoadProgress>,
    task: JoinHandle<Result<Opened>>,
}
enum Opened {
    Workbook(Book, String),
    Document(legacy::Import),
}
fn read_file(path: &Path, progress: &LoadProgress) -> Result<Opened> {
    if let Some(kind) = legacy::target(path) {
        let import = legacy::import(path, progress)?;
        if kind == Kind::Sheet {
            let book = Book::read_bytes(import.bytes, progress)?;
            return Ok(Opened::Workbook(book, import.warning));
        }
        return Ok(Opened::Document(import));
    }
    Ok(Opened::Workbook(Book::open(path, progress)?, String::new()))
}
struct Saving {
    path: PathBuf,
    index: usize,
    modified: Option<SystemTime>,
    export: Option<Kind>,
    // Some(false) closes the tab, Some(true) resumes the quit sequence.
    close: Option<bool>,
    stage: Stage,
}
enum Stage {
    Writing(JoinHandle<Result<(tempfile::NamedTempFile, FormulaReport)>>),
    Review(tempfile::NamedTempFile, FormulaReport, Option<Decision>),
}
impl Saving {
    fn ready(&self) -> bool {
        match &self.stage {
            Stage::Writing(t) => t.is_finished(),
            Stage::Review(_, _, answer) => answer.is_some(),
        }
    }
}
impl Drop for Jobs {
    fn drop(&mut self) {
        if let Some(split) = &self.split {
            split.cancel();
        }
        if let Some(read) = &self.read {
            read.progress.cancel();
        }
    }
}
impl Jobs {
    pub fn busy(&self) -> bool {
        self.read.is_some() || !self.queue.is_empty() || self.saving()
    }
    pub fn saving(&self) -> bool {
        self.save.is_some() || self.split.is_some()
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
            .name("office-open".into())
            .spawn(move || {
                let result = read_file(&file, &report);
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
        modified: Option<SystemTime>,
        book: Book,
        close: Option<bool>,
    ) -> Result<()> {
        ensure!(!self.saving(), "已有保存任务");
        ensure!(
            Kind::from_path(&path) == Some(book.kind()),
            "文件名与表格格式不符"
        );
        let file = path.clone();
        let task = thread::Builder::new()
            .name("xlsx-save".into())
            .spawn(move || Ok((book.stage(&file)?, FormulaReport::default())))?;
        self.save = Some(Saving {
            export: None,
            index,
            path,
            modified,
            close,
            stage: Stage::Writing(task),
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
        self.export_file(index, path, Kind::Csv, move |target| {
            book.stage_csv_report(i, target, rows.as_deref().map(Vec::as_slice))
        })
    }

    /// Only a verified temporary file crosses back to the UI thread. The
    /// original tab and its saved revision remain untouched by every export.
    pub(super) fn export_file(
        &mut self,
        index: usize,
        path: PathBuf,
        kind: Kind,
        stage: impl FnOnce(&Path) -> Result<(tempfile::NamedTempFile, FormulaReport)> + Send + 'static,
    ) -> Result<()> {
        ensure!(!self.saving(), "已有保存任务");
        ensure!(
            Kind::from_path(&path) == Some(kind),
            "导出文件请使用 .{} 后缀",
            kind.ext()
        );
        let modified = mtime(&path);
        let target = path.clone();
        let task = thread::Builder::new()
            .name(format!("export-{}", kind.ext()))
            .spawn(move || stage(&target))?;
        self.save = Some(Saving {
            export: Some(kind),
            path,
            index,
            modified,
            stage: Stage::Writing(task),
            close: None,
        });
        Ok(())
    }
    pub fn status(&mut self, ctx: &CanvasContext) {
        if let Some(split) = &self.split {
            split.status(ctx);
            return;
        }
        if !self.queue.is_empty() && self.read.is_none() && !self.saving() {
            ctx.request_repaint();
        }
        if let Some(save) = &mut self.save {
            if let Stage::Review(_, report, answer) = &mut save.stage {
                let label = save.export.map_or_else(
                    || "仍然保存".into(),
                    |k| format!("仍然导出 {}", k.ext().to_ascii_uppercase()),
                );
                *answer = output_review::confirm(ctx, report, &label, false);
                return;
            }
            ctx.request_repaint_after(Duration::from_millis(70));
            Modal::new(Id::new("saving"))
                .backdrop_color(Ink::from_black_alpha(35))
                .frame(Frame::new().corner_radius(10).inner_margin(20).fill(WHITE))
                .show(ctx, |u| {
                    u.set_width(332.);
                    u.label(
                        Caption::new(match save.export {
                            Some(Kind::Pdf) => "正在提取 PDF 页面…".into(),
                            Some(kind) => format!("正在导出 {}…", kind.ext().to_ascii_uppercase()),
                            None => "正在保存工作簿…".into(),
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
                                legacy::target(&load.path)
                                    .or_else(|| Kind::from_path(&load.path))
                                    .unwrap_or(Kind::Sheet),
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
                        } else if legacy::target(&load.path).is_some() {
                            "正在以兼容模式打开…".into()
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
        .map_err(|_| anyhow::anyhow!("处理文件时出现异常"))?
}
impl App {
    pub(super) fn poll_workbooks(&mut self, ctx: &CanvasContext) {
        if let Err(e) = self.process_workbooks(ctx) {
            self.say(format!("{e:#}"), true);
            ctx.request_repaint();
        }
    }
    pub(super) fn process_workbooks(&mut self, ctx: &CanvasContext) -> Result<()> {
        if self
            .io
            .split
            .as_ref()
            .is_some_and(pdf::PageOutputJob::ready)
        {
            let message = self.io.split.take().unwrap().finish()?;
            self.say(message, false);
            ctx.request_repaint();
            return Ok(());
        }
        if self.io.save.as_ref().is_some_and(Saving::ready) {
            let mut s = self.io.save.take().unwrap();
            let temp = match s.stage {
                Stage::Writing(task) => {
                    let (temp, report) = finish(task)?;
                    if report.needs_review() {
                        s.stage = Stage::Review(temp, report, None);
                        self.io.save = Some(s);
                        ctx.request_repaint();
                        return Ok(());
                    }
                    temp
                }
                Stage::Review(temp, _, Some(Decision::Submit)) => temp,
                Stage::Review(_, report, Some(Decision::Locate)) => {
                    self.review_formula(s.index, &report);
                    ctx.request_repaint();
                    return Ok(());
                }
                Stage::Review(..) => {
                    self.say("已取消导出，目标文件未修改", false);
                    ctx.request_repaint();
                    return Ok(());
                }
            };
            commit_staged(temp, &s.path, s.modified)?;
            if let Some(kind) = s.export {
                self.home.record(&s.path);
                self.say(format!("{} 已导出", kind.ext().to_ascii_uppercase()), false);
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
                let opened = result.with_context(|| format!("无法打开 {}", filename(&r.path)))?;
                ensure!(
                    mtime(&r.path) == r.modified,
                    "文件在打开期间发生变化，请重新打开"
                );
                let (body, warning) = match opened {
                    Opened::Workbook(book, warning) => (Body::Sheet(book), warning),
                    Opened::Document(import) => {
                        (Body::read(import.kind, import.bytes)?, import.warning)
                    }
                };
                self.home.record(&r.path);
                self.add(filename(&r.path), Some(r.path), body);
                if !warning.is_empty() {
                    self.say(format!("兼容模式 · {warning}"), false);
                    self.tabs.last_mut().unwrap().import_warning = warning;
                }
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
    fn compatibility_mode_keeps_the_original_until_save_as_succeeds() -> Result<()> {
        let ctx = CanvasContext::default();
        let mut app = App::new(&ctx);
        let mut shell = crate::shell::Shell::new()?;
        for (ext, kind) in [
            ("doc", Kind::Word),
            ("xls", Kind::Sheet),
            ("ppt", Kind::Slides),
        ] {
            let root = tempfile::tempdir()?;
            let original = root.path().join(format!("旧文件.{ext}"));
            let bytes = std::fs::read(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join(format!("engine/tests/fixtures/legacy/mixed.{ext}")),
            )?;
            std::fs::write(&original, &bytes)?;
            let sibling = original.with_extension(kind.ext());
            std::fs::write(&sibling, b"existing copy")?;
            app.open(original.clone())?;
            app.open(original.clone())?;
            finish_jobs(&mut app, &ctx)?;
            assert_eq!(app.tabs.len(), 1);
            assert_eq!(app.tabs[0].path.as_ref(), Some(&original.canonicalize()?));
            assert_eq!(app.tabs[0].body.kind(), kind);
            assert!(!app.tabs[0].dirty());
            assert!(app.title().contains("兼容模式"));
            assert_eq!(std::fs::read_dir(root.path())?.count(), 2);
            app.current = None;
            assert!(
                app.model(920, 700)
                    .files
                    .iter()
                    .any(|f| f.name == filename(&original))
            );
            app.current = Some(0);
            let view = shell.present(app.model(920, 700))?;
            let badge = view.find("compat.save").expect("compatible save button");
            assert!(badge.label().contains(&ext.to_ascii_uppercase()));
            assert!(badge.tip.contains(&kind.ext().to_ascii_uppercase()));
            assert_eq!(shell.click("compat.save", "")?.0, "save_as");
            let name = app.tabs[0].suggested_name();
            assert_eq!(name, format!("旧文件 (2).{}", kind.ext()));
            let tab = &mut app.tabs[0];
            match &mut tab.body {
                Body::Word(doc) => doc.lines[0].text = "文档编辑".into(),
                Body::Sheet(book) => assert!(book.sheets[0].set((7, 0), "表格编辑".into())),
                Body::Slides(deck) => deck.slides[0].shapes[0].text = "幻灯片编辑".into(),
                _ => unreachable!(),
            }
            tab.view.edit();
            tab.record();
            assert!(tab.dirty());
            // A cancelled Save or a failed save must not change the open document.
            assert!(!app.save(0, false, None)?);
            assert!(app.take_panel().is_some());
            assert!(app.save_to(0, original.clone(), true, None).is_err());
            let alias = root.path().join(format!("别名.{}", kind.ext()));
            std::fs::hard_link(&original, &alias)?;
            assert!(app.save_to(0, alias, true, None).is_err());
            assert!(app.tabs[0].compatible() && app.tabs[0].dirty());
            app.prompt = Some(Prompt::Close(0, false));
            let close = shell.present(app.model(920, 700))?;
            assert!(
                close
                    .find("dialog.save")
                    .unwrap()
                    .label()
                    .contains("另存为")
            );
            app.prompt = None;
            let out = root.path().join(name);
            assert!(app.save_to(0, out.clone(), true, None)?);
            assert!(!app.tabs[0].dirty());
            assert_eq!(app.tabs[0].path.as_ref(), Some(&out));
            assert!(!app.title().contains("兼容模式"));
            assert!(
                shell
                    .present(app.model(920, 700))?
                    .find("compat.save")
                    .is_none()
            );
            assert_eq!(std::fs::read(&original)?, bytes);
            assert_eq!(std::fs::read(&sibling)?, b"existing copy");
            match Body::open(&out)? {
                Body::Word(doc) => assert_eq!(doc.lines[0].text, "文档编辑"),
                Body::Sheet(book) => assert_eq!(book.sheets[0].input((7, 0)), "表格编辑"),
                Body::Slides(deck) => assert_eq!(deck.slides[0].shapes[0].text, "幻灯片编辑"),
                _ => unreachable!(),
            }
            app.remove(0);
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
    fn staged_save_rechecks_existing_file_and_keeps_empty_markdown_valid() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("文稿.markdown");
        std::fs::write(&path, "原件")?;
        let modified = mtime(&path);
        let doc = Body::read(Kind::Markdown, Vec::new())?;
        let staged = doc.stage(&path)?;
        std::fs::write(&path, "外部修改")?;
        std::fs::File::options()
            .write(true)
            .open(&path)?
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000))?;
        assert!(commit_staged(staged, &path, modified).is_err());
        assert_eq!(std::fs::read_to_string(&path)?, "外部修改");
        assert_eq!(std::fs::read_dir(root.path())?.count(), 1);

        let modified = mtime(&path);
        commit_staged(doc.stage(&path)?, &path, modified)?;
        assert_eq!(path.metadata()?.len(), 0);
        assert_eq!(Body::open(&path)?.kind(), Kind::Markdown);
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
        app.io
            .prepare(0, path.clone(), None, book.clone(), Some(false))?;
        std::fs::write(&path, b"concurrent update")?;
        assert!(finish_jobs(&mut app, &ctx).is_err());
        assert_eq!(std::fs::read(&path)?, b"concurrent update");
        assert!(app.tabs[0].dirty());
        assert_eq!(std::fs::read_dir(root.path())?.count(), 1);
        let other = root.path().join("second.xlsx");
        app.io.prepare(0, other.clone(), None, book, Some(false))?;
        finish_jobs(&mut app, &ctx)?;
        assert!(app.tabs.is_empty());
        let Body::Sheet(again) = Body::open(&other)? else {
            unreachable!()
        };
        assert_eq!(again.sheets[0].input((0, 0)), "编辑内容");
        Ok(())
    }
}
