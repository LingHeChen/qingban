//! A local comparison owns two tab identifiers, never two editable copies.
//! Only the current revisions are captured. Returning from a source location
//! reuses the report unless the user has changed either document.
use super::*;
use qingban::compare::{Change, Options, Report, structure, visual};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering::Relaxed},
    mpsc,
};
mod display;
mod job;
mod outline;
mod pages;
use job::{Event, Job, Request};
use outline::Outline;
use pages::Pages;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Mode {
    #[default]
    Pages,
    Outline,
    Text,
}
pub(super) use display::toolbar;
mod rows;
use rows::Rows;

#[derive(Default)]
pub(super) struct Session {
    pub(super) visible: bool,
    pair: [Option<usize>; 2],
    revisions: [u64; 2],
    choosing: Option<usize>,
    importing: Option<(usize, PathBuf)>,
    options: Options,
    refresh: bool,
    job: Option<Job>,
    report: Option<Report>,
    rows: Rows,
    mode: Mode,
    pages: Pages,
    outline: Outline,
    text_failure: Option<String>,
    progress: String,
    exporting: bool,
    pdf: Option<Vec<u8>>,
    failure: Option<String>,
    message: Option<(String, Instant, bool)>,
}

#[derive(Default, PartialEq)]
enum Action {
    #[default]
    None,
    Back,
    Pick(usize),
    Browse(usize),
    Choose(usize, usize),
    Swap,
    Jump(usize, usize),
    Copy,
    Export,
    ExportPdf,
    Preview(usize),
    Locate(usize, usize, Option<usize>),
}

fn eligible(tab: &Tab) -> bool {
    matches!(tab.body, Body::Word(_) | Body::Pdf(_))
}

fn usable(tab: &Tab) -> Result<()> {
    ensure!(eligible(tab), "仅支持 Word 和 PDF 文档");
    ensure!(
        !tab.view.pdf.has_note_input(),
        "请先放置或清空「{}」中尚未添加的批注文字",
        tab.name
    );
    ensure!(
        !tab.view.pdf.has_pending(),
        "请先应用或取消「{}」的待处理改稿",
        tab.name
    );
    Ok(())
}

impl Session {
    pub(super) fn contains(&self, id: usize) -> bool {
        self.pair.contains(&Some(id))
    }
    fn tabs<'a>(&self, tabs: &'a [Tab]) -> [Option<&'a Tab>; 2] {
        self.pair.map(|id| tabs.iter().find(|t| Some(t.id) == id))
    }
    fn choose(&mut self, side: usize, t: &Tab) -> Result<()> {
        usable(t)?;
        ensure!(self.pair[1 - side] != Some(t.id), "请选择另一份文件");
        self.message = None;
        if self.pair[side] != Some(t.id) || self.failure.is_some() {
            self.pair[side] = Some(t.id);
            self.restart();
        }
        self.choosing = self.pair.iter().position(Option::is_none);
        Ok(())
    }
    fn restart(&mut self) {
        self.job = None;
        self.refresh = self.pair.iter().all(Option::is_some);
        self.report = None;
        self.failure = None;
        self.text_failure = None;
        self.pages = Pages::default();
        self.outline = Outline::default();
        self.rows = Rows::default();
        self.message = None;
        self.exporting = false;
        self.pdf = None;
        self.progress = String::new();
    }
    fn swap(&mut self) {
        self.pair.swap(0, 1);
        self.revisions.swap(0, 1);
        self.restart();
    }
    fn request(&self, req: Request) -> Result<()> {
        self.job.as_ref().context("比对任务已结束")?.request(req)
    }
    fn text_options_changed(&mut self) {
        if self.request(Request::Text(self.options)).is_err() {
            self.restart();
        } else {
            self.report = None;
            self.text_failure = None;
        }
    }
    fn ready(&self) -> bool {
        (self.report.is_some() || self.text_failure.is_some())
            && (self.outline.report.is_some() || self.failure.is_some() && self.report.is_some())
    }
    fn apply(&mut self, event: Event) {
        match event {
            Event::Text(opts, result) if opts == self.options => match result {
                Ok(report) => {
                    self.rows.refresh(&report, None);
                    self.report = Some(report);
                    self.text_failure = None;
                }
                Err(e) => self.text_failure = Some(format!("{e:#}")),
            },
            Event::Text(..) => (),
            Event::Ready(pages, report, printable) => {
                self.progress.clear();
                self.pages.load(pages, printable);
                self.outline.load(report);
            }
            Event::Progress(msg) => self.progress = msg,
            Event::Preview(i, result) if i == self.pages.index => {
                self.pages.loading = false;
                match result {
                    Ok(img) => self.pages.image = Some(img),
                    Err(e) => self.pages.error = Some(format!("{e:#}")),
                }
            }
            Event::Preview(..) => (),
            Event::Export(result) => {
                self.exporting = false;
                self.progress.clear();
                match result {
                    Ok(bytes) => self.pdf = Some(bytes),
                    Err(e) => self.error(format!("{e:#}")),
                }
            }
            Event::Error(msg) => {
                self.job = None;
                self.failure = Some(msg);
                self.exporting = false;
            }
        }
    }
    pub(super) fn error(&mut self, text: String) {
        self.message = Some((text, Instant::now(), true));
    }
    fn confirm(&mut self, text: &str) {
        self.message = Some((text.to_owned(), Instant::now(), false));
    }
    fn poll(&mut self, tabs: &[Tab], ctx: &CanvasContext) -> Result<()> {
        while let Some(job) = &self.job {
            match job.results.try_recv() {
                Ok(event) => self.apply(event),
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.job = None;
                    self.exporting = false;
                    anyhow::bail!("比对意外中断，请重试");
                }
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }
        if self.job.is_some() && (!self.ready() || self.pages.loading || self.exporting) {
            ctx.request_repaint_after(Duration::from_millis(85));
        }
        if self.refresh {
            self.refresh = false;
            let [Some(a), Some(b)] = self.tabs(tabs) else {
                anyhow::bail!("比对文件已关闭");
            };
            self.revisions = [a, b].map(|t| t.states[t.at].revision);
            self.job = Some(Job::begin([a, b], self.options, ctx)?);
            ctx.request_repaint_after(Duration::from_millis(85));
        }
        Ok(())
    }
    fn summary(&self, tabs: &[Tab]) -> Option<String> {
        let [Some(a), Some(b)] = self.tabs(tabs) else {
            return None;
        };
        if !self.ready() {
            return None;
        }
        let mut out = format!("文档比对\n原稿    {}\n修订稿  {}\n\n", a.name, b.name);
        if let Some(r) = &self.outline.report {
            out.push_str(&r.summary());
            out.push_str(&format!(
                "\n页面比对    {} 组有变化，共 {} 组\n",
                self.pages.changed.len(),
                self.pages.stats.len()
            ));
            for page in self.pages.stats.iter().filter(|s| s.changed()) {
                out.push_str(&page.summary());
                out.push('\n');
            }
        } else if let Some(error) = &self.failure {
            out.push_str(&format!("未完成页面及结构比对。{error}\n"));
        }
        if let Some(r) = &self.report {
            out.push_str("\n正文文字\n");
            out.push_str(&r.text_summary());
        } else if let Some(error) = &self.text_failure {
            out.push_str(&format!("\n未完成正文比对。{error}\n"));
        }
        Some(out)
    }
}

impl App {
    pub(super) fn comparing(&self) -> bool {
        self.comparison.as_ref().is_some_and(|s| s.visible)
    }

    pub(super) fn start_comparison(&mut self, ctx: &CanvasContext) -> Result<()> {
        let current = self.current.context("请先打开 Word 或 PDF 文档")?;
        let t = &self.tabs[current];
        usable(t)?;
        if let Some(review) = &mut self.comparison
            && review.contains(t.id)
        {
            let [Some(a), Some(b)] = review.tabs(&self.tabs) else {
                anyhow::bail!("请重新选择比对文件");
            };
            usable(a)?;
            usable(b)?;
            if review.revisions != [a, b].map(|t| t.states[t.at].revision) {
                review.restart();
            }
            review.visible = true;
        } else {
            let mut others = self
                .tabs
                .iter()
                .filter(|other| t.id != other.id && eligible(other));
            let second = others
                .next()
                .filter(|t| others.next().is_none() && usable(t).is_ok());
            self.comparison = Some(Session {
                visible: true,
                pair: [Some(t.id), second.map(|t| t.id)],
                choosing: second.is_none().then_some(1),
                refresh: second.is_some(),
                ..Default::default()
            });
        }
        self.tabs[current].view.find.pause();
        self.toast = None;
        Popup::close_all(ctx);
        ctx.memory_mut(|m| m.stop_text_input());
        Ok(())
    }

    // Go through the normal open path: reuse dirty tabs, keep DOC conversion
    // in compatibility mode, and leave the original active tab unchanged.
    fn compare_file(&mut self, side: usize, path: PathBuf) -> Result<()> {
        let path = path.canonicalize().context("无法访问所选文件")?;
        ensure!(
            matches!(
                Kind::from_path(&path).or_else(|| legacy::target(&path)),
                Some(Kind::Word | Kind::Pdf)
            ),
            "请选择 PDF、DOCX 或 DOC 文件"
        );
        let original = self.current;
        self.open(path.clone())?;
        self.current = original;
        let review = self.comparison.as_mut().context("比对窗口已关闭")?;
        if let Some(tab) = self
            .tabs
            .iter()
            .find(|t| t.path.as_ref().is_some_and(|p| same_file(p, &path)))
        {
            review.choose(side, tab)?;
        } else {
            ensure!(self.io.pending(&path), "无法打开所选文件");
            review.importing = Some((side, path));
        }
        Ok(())
    }

    fn poll_compare_import(&mut self, s: &mut Session, ctx: &CanvasContext) -> Result<()> {
        let Some((side, path)) = &s.importing else {
            return Ok(());
        };
        let active = self.current;
        let result = self.process_workbooks(ctx);
        self.current = active;
        if self.io.pending(path) {
            ctx.request_repaint_after(Duration::from_millis(70));
            return result;
        }
        let target = self
            .tabs
            .iter()
            .find(|t| t.path.as_ref().is_some_and(|p| same_file(p, path)));
        let side = *side;
        s.importing = None;
        result?;
        s.choose(side, target.context("文档导入已取消")?)
    }

    fn locate_change(&mut self, s: &mut Session, side: usize, edit: usize) -> Result<()> {
        let report = s.report.as_ref().context("比对尚未完成")?;
        let range = report
            .edits
            .get(edit)
            .context("找不到这处差异")?
            .range(side);
        let i = self
            .tabs
            .iter()
            .position(|t| Some(t.id) == s.pair[side])
            .context("文档已关闭")?;
        let t = &mut self.tabs[i];
        usable(t)?;
        ensure!(
            t.states[t.at].revision == s.revisions[side],
            "内容已变化，请重新比对"
        );
        let document = &report.documents[side];
        t.view.goto(document.location(range).part);
        t.view.find.open = false;
        t.view.find.pause();
        if let Body::Pdf(pdf) = &t.body {
            t.view.pdf.mark_comparison(document.pdf_marks(pdf, range));
        } else {
            let (_, selection) = document.selection(range);
            t.view.focus = Some(selection.start);
            t.view.word_reveal = Some(selection);
        }
        self.current = Some(i);
        s.visible = false;
        Ok(())
    }

    fn locate_structure(
        &mut self,
        s: &mut Session,
        side: usize,
        page: usize,
        part: Option<usize>,
    ) -> Result<()> {
        let i = self
            .tabs
            .iter()
            .position(|t| Some(t.id) == s.pair[side])
            .context("文档已关闭")?;
        let t = &mut self.tabs[i];
        usable(t)?;
        ensure!(
            t.states[t.at].revision == s.revisions[side],
            "内容已变化，请重新比对"
        );
        let index = if let Body::Word(doc) = &t.body {
            part.context("该页没有可定位的正文")?
                .min(doc.lines.len().saturating_sub(1))
        } else {
            page
        };
        t.view.goto(index);
        t.view.find.open = false;
        t.view.find.pause();
        t.view.pdf.mark_comparison(Vec::new());
        self.current = Some(i);
        s.visible = false;
        Ok(())
    }

    pub(super) fn draw_comparison(&mut self, ctx: &CanvasContext) {
        let Some(mut s) = self.comparison.take() else {
            return;
        };
        let window_close = ctx.input(|i| i.close_requested) && !self.closing;
        if window_close {
            ctx.send(HostCommand::CancelClose);
        }
        let quit = ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Q));
        let close =
            window_close || quit || ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::W));
        if close {
            if quit {
                self.close_all(ctx);
            }
            ctx.request_repaint();
            return;
        }
        if let Err(e) = self.poll_compare_import(&mut s, ctx) {
            s.error(format!("{e:#}"));
        }
        if let Err(e) = s.poll(&self.tabs, ctx) {
            s.failure = Some(format!("{e:#}"));
        }
        if let Some(bytes) = s.pdf.take() {
            self.destination(
                "文档比对报告.pdf".into(),
                "pdf",
                move |app, _, path| {
                    ensure!(
                        path.extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf")),
                        "请另存为 .pdf 文件"
                    );
                    app.check_target(&path, None)?;
                    atomic_save(&path, &bytes)?;
                    if let Some(s) = &mut app.comparison {
                        s.confirm("对照 PDF 已保存");
                    }
                    Ok(())
                },
            );
        }
        let action = s.show(&mut Pane::root(ctx), &self.tabs);
        if !matches!(action, Action::None) {
            ctx.request_repaint();
        }
        let result = match action {
            Action::None => Ok(()),
            Action::Back => {
                Popup::close_all(ctx);
                return;
            }
            Action::Swap => {
                s.swap();
                Ok(())
            }
            Action::Pick(side) => {
                s.choosing = Some(side);
                Ok(())
            }
            Action::Choose(side, id) => self
                .tabs
                .iter()
                .find(|t| t.id == id)
                .context("找不到文档")
                .and_then(|t| s.choose(side, t)),
            Action::Browse(side) => {
                self.choose_files("docx,doc,pdf", move |app, _, mut files| {
                    ensure!(files.len() == 1, "请一次选择一份文件");
                    app.compare_file(side, files.remove(0))
                });
                Ok(())
            }
            Action::Locate(side, page, part) => self.locate_structure(&mut s, side, page, part),
            Action::Preview(index) => {
                s.mode = Mode::Pages;
                if s.pages.go(index) {
                    s.request(Request::Preview(index))
                } else {
                    Ok(())
                }
            }
            Action::ExportPdf => s.request(Request::Pdf).map(|()| {
                s.exporting = true;
                s.progress = "正在生成对照 PDF…".into();
            }),
            Action::Jump(side, edit) => self.locate_change(&mut s, side, edit),
            Action::Copy | Action::Export => {
                if let Some(text) = s.summary(&self.tabs) {
                    if action == Action::Copy {
                        ctx.copy_text(text);
                        s.confirm("已复制完整比对报告");
                    } else {
                        self.destination(
                            "文档比对报告.txt".into(),
                            "txt",
                            move |app, _, path| {
                                ensure!(
                                    path.extension()
                                        .is_some_and(|ext| ext.eq_ignore_ascii_case("txt")),
                                    "请另存为 .txt 文件"
                                );
                                app.check_target(&path, None)?;
                                atomic_save(&path, text.as_bytes())?;
                                if let Some(s) = &mut app.comparison {
                                    s.confirm("比对报告已保存");
                                }
                                Ok(())
                            },
                        );
                    }
                }
                Ok(())
            }
        };
        if let Err(e) = result {
            s.error(format!("{e:#}"));
        }
        self.comparison = Some(s);
    }
}
