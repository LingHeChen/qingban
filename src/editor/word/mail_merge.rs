//! The dialog owns one immutable preview. Closing it releases all recipient
//! data. Only the template's field assignments and source identity survive
//! between insertions, so returning to a template never reuses stale rows.
use super::*;
use qingban::office::{
    sheet::{Book, LoadProgress, ROWS, Sheet, column},
    word::{
        TextSpan,
        mail_merge::{Batch, Headings, MAX_ROWS, Mapping, Output, Template},
    },
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    thread::JoinHandle,
};

mod dialog;
mod source;
use source::{Data, Origin};

#[derive(Default)]
pub(in crate::editor) struct MailMerge {
    visible: bool,
    selection: Option<TextSpan>,
    template: Option<Arc<Template>>,
    data: Option<Data>,
    origin: Option<Origin>,
    sheet: usize,
    header: String,
    first: String,
    last: String,
    bindings: Vec<(String, Option<usize>)>,
    insertion: Option<usize>,
    filename: Option<usize>,
    batch: Option<Arc<Batch>>,
    position: usize,
    job: Option<Job>,
    error: Option<String>,
    finished: Option<PathBuf>,
    copied: bool,
}

impl View {
    pub(in crate::editor) fn merging(&self) -> bool {
        self.word_merge.as_ref().is_some_and(|m| m.visible)
    }
}

pub(super) fn toolbar(ui: &mut Pane, doc: &Word, v: &mut View) {
    if !ui
        .add_sized([70., 30.], Button::new("邮件合并").frame(false))
        .on_hover_text("用 XLSX 或 CSV 的每一行生成一份独立的 DOCX，例如通知、邀请函或证书")
        .clicked()
    {
        return;
    }
    open(ui.ctx(), doc, v);
}

pub(super) fn open(ctx: &CanvasContext, doc: &Word, v: &mut View) {
    if v.word_tracking {
        v.message("请先结束文字修订");
        return;
    }
    let span = selection::selected(v);
    let can_insert = span.start.0 == span.end.0
        && v.word_selection.cells.is_none()
        && !v.word_selection.protected()
        && doc
            .lines
            .get(span.start.0)
            .is_some_and(Paragraph::can_paste_format);
    v.find.pause();
    v.find.open = false;
    v.graphic.close();
    v.word_brush = None;
    ctx.memory_mut(|m| m.stop_text_input());
    let d = v.word_merge.get_or_insert_with(Default::default);
    d.visible = true;
    d.selection = can_insert.then_some(span);
    let doc = doc.clone();
    if let Err(e) = d.start(ctx, "正在识别合并域", 0, move |p| {
        Ok(Done::Template(Arc::new(Template::read(&doc, &p.stop)?)))
    }) {
        d.error = Some(e.to_string());
    }
}

enum Action {
    None,
    Close,
    ChooseFile,
    Select(Origin, usize),
    ReadHeadings,
    Insert,
    Preview,
    Change,
    Open,
    Export,
}

enum Done {
    Template(Arc<Template>),
    Source(Box<Data>, Result<Headings>, bool),
    Preview(Arc<Batch>),
    Copy(String, Box<Word>),
    Files(Output),
}

#[derive(Default)]
struct Progress {
    stop: AtomicBool,
    count: AtomicUsize,
    load: LoadProgress,
}
struct Job {
    text: &'static str,
    total: usize,
    progress: Arc<Progress>,
    task: Option<JoinHandle<Result<Done>>>,
}
impl Job {
    fn cancel(&self) {
        self.progress.stop.store(true, Relaxed);
        self.progress.load.cancel();
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl MailMerge {
    fn start(
        &mut self,
        ctx: &CanvasContext,
        text: &'static str,
        total: usize,
        run: impl FnOnce(&Progress) -> Result<Done> + Send + 'static,
    ) -> Result<()> {
        let progress = Arc::new(Progress::default());
        let worker = progress.clone();
        let wake = ctx.waker();
        let task = std::thread::Builder::new()
            .name("word-mail-merge".into())
            .spawn(move || {
                let value = run(&worker);
                wake.request_repaint();
                value
            })?;
        self.job = Some(Job {
            text,
            total,
            progress,
            task: Some(task),
        });
        self.error = None;
        ctx.request_repaint();
        Ok(())
    }

    fn close(&mut self) {
        // An unconfirmed header edit must never reuse assignments from the
        // previous header when the user comes back to insert another field.
        if let Some(h) = self.data.as_ref().and_then(|d| d.headings.as_ref()) {
            self.header = (h.row + 1).to_string();
        }
        self.visible = false;
        self.selection = None;
        self.data = None;
        self.template = None;
        self.batch = None;
        self.error = None;
        self.finished = None;
        self.copied = false;
    }

    fn tick(&mut self, app: &mut App, i: usize, ctx: &CanvasContext) -> Result<()> {
        let Some(mut job) = self.job.take() else {
            return Ok(());
        };
        let Some(task) = job.task.take() else {
            return Ok(());
        };
        if !task.is_finished() {
            job.task = Some(task);
            self.job = Some(job);
            ctx.request_repaint_after(Duration::from_millis(80));
            return Ok(());
        }
        ctx.request_repaint();
        let result = task.join();
        if job.progress.stop.load(Relaxed) {
            // Discard even a fully staged result if cancellation won the race.
            self.close();
            selection::restore_focus(&mut app.tabs[i].view);
            app.say("已取消邮件合并，未输出文件", false);
            return Ok(());
        }
        match result.map_err(|_| anyhow::anyhow!("邮件合并任务中断，未输出文件"))?? {
            Done::Template(template) => {
                self.template = Some(template);
                if let Some(source) = self.origin.take() {
                    self.read_source(&app.tabs, ctx, source, Some(self.sheet), true)?;
                }
            }
            Done::Source(data, headings, restore) => {
                self.install(*data, headings, restore)?;
            }
            Done::Preview(batch) => {
                self.position = 0;
                self.batch = Some(batch);
            }
            Done::Copy(name, word) => {
                self.close();
                app.add(name, None, Body::Word(*word));
                app.tabs.last_mut().unwrap().saved = None;
                app.say("已打开独立副本，模板未更改", false);
            }
            Done::Files(output) => {
                self.finished = Some(output.publish(&app.tabs[i].name)?);
            }
        }
        Ok(())
    }

    fn insert(&mut self, tab: &mut Tab) -> Result<()> {
        let span = self.selection.context("请先在正文或表格中放置光标")?;
        let title = self
            .headings()?
            .columns
            .iter()
            .find_map(|(c, name)| (Some(*c) == self.insertion).then_some(name))
            .context("请选择要插入的列")?;
        ensure!(
            !title.contains(['{', '}']),
            "此列名中有花括号，请用普通合并域手动匹配"
        );
        let binding = self.bindings.iter().position(|(name, _)| name == title);
        if let Some(i) = binding
            && let Some(other) = self.bindings[i].1
            && Some(other) != self.insertion
        {
            anyhow::bail!(
                "「{title}」已匹配 {} 列。不同列请使用不同域名，在下方分别匹配",
                column(other)
            );
        }
        let field = format!("{{{{{title}}}}}");
        let Body::Word(doc) = &mut tab.body else {
            anyhow::bail!("请重新打开模板")
        };
        let (idx, at) = span
            .replace_text(doc, &field)
            .context("此处不能插入域，请在普通正文或表格内放置光标")?;
        // Assign the selected physical column even with repeated headings.
        if let Some(i) = binding {
            self.bindings[i].1 = self.insertion;
        } else {
            self.bindings.push((title.clone(), self.insertion));
        }
        let v = &mut tab.view;
        v.goto(idx);
        v.focus = Some(at);
        v.word_range = Some((idx, at..at));
        v.revision += 1;
        v.paper = None;
        v.edit();
        tab.record();
        self.close();
        Ok(())
    }

    fn act(&mut self, action: Action, app: &mut App, i: usize, ctx: &CanvasContext) -> Result<()> {
        match action {
            Action::None => {}
            Action::Close => {
                if let Some(job) = &self.job {
                    job.cancel();
                } else {
                    self.close();
                    selection::restore_focus(&mut app.tabs[i].view);
                }
            }
            Action::ChooseFile => self.choose_file(app, i),
            Action::Select(source, sheet) => {
                self.read_source(&app.tabs, ctx, source, Some(sheet), false)?
            }
            Action::ReadHeadings => self.reread(ctx)?,
            Action::Insert => self.insert(&mut app.tabs[i])?,
            Action::Preview => {
                let template = self.template.clone().context("请先选择模板")?;
                let data = self.data.as_ref().context("请选择数据源")?;
                data.origin.check(&app.tabs)?;
                let book = data.book.clone();
                let headers = self.headings()?.clone();
                let map = Mapping {
                    rows: source::row(&self.first)?..source::row(&self.last)? + 1,
                    columns: self
                        .bindings
                        .iter()
                        .map(|(name, c)| c.with_context(|| format!("请为「{name}」选择对应列")))
                        .collect::<Result<_>>()?,
                    filename: self.filename,
                };
                self.start(ctx, "正在读取记录", 0, move |p| {
                    Ok(Done::Preview(Arc::new(
                        template.prepare(&book, &headers, &map, &p.stop)?,
                    )))
                })?;
            }
            Action::Change => {
                self.batch = None;
                self.error = None;
            }
            Action::Open => {
                let batch = self.batch.clone().context("请先预览")?;
                let index = self.position;
                self.start(ctx, "正在生成独立副本", 0, move |_| {
                    let doc = batch.open_copy(index)?;
                    Ok(Done::Copy(
                        batch.records()[index].filename.clone(),
                        Box::new(doc),
                    ))
                })?;
            }
            Action::Export => {
                let id = app.tabs[i].id;
                app.choose_folder(move |app, ctx, dir| {
                    let Some(index) = app.current.filter(|&index| app.tabs[index].id == id) else {
                        return Ok(());
                    };
                    let Some(d) = app.tabs[index]
                        .view
                        .word_merge
                        .as_mut()
                        .filter(|d| d.visible)
                    else {
                        return Ok(());
                    };
                    let Some(batch) = d.batch.clone() else {
                        return Ok(());
                    };
                    if app.recovery.private_path(&dir) {
                        d.error = Some("请将文档生成到备份目录外".into());
                    } else if let Err(e) = d.start(
                        ctx,
                        "正在生成并校验",
                        batch.records().len(),
                        move |p| batch.stage(&dir, &p.stop, &p.count).map(Done::Files),
                    ) {
                        d.error = Some(format!("{e:#}"));
                    }
                    Ok(())
                });
            }
        }
        Ok(())
    }
}

pub(in crate::editor) fn merge_dialog(app: &mut App, ctx: &CanvasContext) {
    let Some(i) = app.current.filter(|&i| app.tabs[i].view.merging()) else {
        return;
    };
    let Some(mut d) = app.tabs[i].view.word_merge.take() else {
        return;
    };
    if d.visible {
        let mut action = Action::None;
        let result = Modal::new(Id::new(("word-mail-merge", app.tabs[i].id)))
            .backdrop_color(Ink::from_black_alpha(48))
            .frame(Frame::new().fill(WHITE).corner_radius(12).inner_margin(20))
            .show(ctx, |u| action = d.draw(u, &app.tabs, i));
        if result.should_close() {
            action = Action::Close;
        }
        if !matches!(action, Action::None) {
            ctx.memory_mut(|m| m.stop_text_input());
            ctx.request_repaint();
            if let Err(e) = d.act(action, app, i, ctx) {
                d.error = Some(format!("{e:#}"));
            }
        }
    }
    // A cancellation submitted on the last progress frame must win even
    // when all files have already been prepared in the staging directory.
    if let Err(e) = d.tick(app, i, ctx) {
        d.error = Some(format!("{e:#}"));
    }
    app.tabs[i].view.word_merge = Some(d);
}
