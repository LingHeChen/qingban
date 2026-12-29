//! A print session is separate from the editor. It captures the current
//! (including unsaved) document once and never writes print settings into it.
use super::output_review::Decision;
use super::*;
use qingban::office::formula::FormulaReport;
use qingban::printing::{
    PageChoice, Paper, Plan, Scale, Scope, Settings, SheetView, Source, page_numbers,
};
use std::{rc::Rc, sync::Arc};

mod controls;
mod images;
mod paper;
#[cfg(test)]
mod tests;
mod worker;
use worker::{Job, Ready, Target};

#[derive(Default, Clone, Copy, PartialEq)]
enum Action {
    #[default]
    None,
    Back,
    Cancel,
    Print,
    Export,
    Images,
}

pub(super) struct Preview {
    tab_id: usize,
    name: String,
    kind: Kind,
    export_mode: bool,
    defaults: Settings,
    settings: Settings,
    custom_margin: bool,
    extended: bool,
    stale: bool,
    source: Option<Arc<Source>>,
    excerpt: Option<Arc<Source>>,
    selected_text: bool,
    original: Option<Rc<native::Pdf>>,
    editable: bool,
    plan: Option<Arc<Plan>>,
    page: usize,
    initial: Option<usize>,
    page_entry: String,
    choice: PageChoice,
    range: String,
    zoom: Option<f32>,
    raster: Option<(usize, PictureHandle)>,
    rendered: Option<native::Page>,
    job: Option<Job>,
    review: Option<(Target, Vec<u8>, FormulaReport)>,
    images: Option<Box<pdf::ImageDialog>>,
    refresh: Option<Instant>,
    error: Option<String>,
    message: Option<(String, bool)>,
}

impl Preview {
    pub(super) fn report_error(&mut self, text: String) {
        self.message = Some((text, true));
    }

    pub fn new(t: &Tab, export_mode: bool) -> Result<Self> {
        let mut settings = Settings::for_body(&t.body);
        let kind = t.body.kind();
        let index = t.view.index;
        let (mut original, mut source) = (None, None);
        let mut view = SheetView::default();
        let excerpt = if let Body::Word(doc) = &t.body
            && let Some(lines) = t.view.word_selection.print_excerpt(doc)
        {
            Some(Arc::new(Source::Text(lines)))
        } else if let Body::Word(doc) = &t.body
            && let Some((i, range)) = &t.view.word_range
            && *i == index
            && let Some(p) = doc
                .lines
                .get(*i)
                .and_then(|p| p.print_excerpt(range.clone()))
        {
            Some(Arc::new(Source::Text(vec![p])))
        } else {
            None
        };
        let mut page = 0;
        let mut stale = false;
        let mut editable = true;
        match &t.body {
            Body::Sheet(book) => {
                view = t.view.grid.print_view(index);
                settings = Settings::for_sheet(&book.sheets[index]);
                if view.filtered.is_some() {
                    settings.grid.scope = Scope::Filtered;
                    settings.grid.breaks.clear();
                    settings.grid.repeat_rows = 1;
                    settings.grid.repeat = t.view.grid.print_header(&book.sheets[index]);
                } else if settings.grid.scope == Scope::Current && settings.grid.repeat == 0 {
                    settings.grid.repeat = t.view.grid.print_header(&book.sheets[index]);
                }
                stale = t.view.grid.print_stale();
                if let Some((lo, hi)) = view.selection
                    && view.filtered.is_none()
                    && settings.grid.area.is_empty()
                    && lo != hi
                {
                    use qingban::office::sheet::address;
                    settings.grid.area = format!("{}:{}", address(lo), address(hi));
                }
            }
            Body::Slides(d) if export_mode => {
                // Retain the original display size when exporting a deck.
                settings.paper = Paper::Original([d.width.min(d.height), d.height.max(d.width)]);
                settings.landscape = d.width > d.height;
                settings.margins = [0.; 4];
            }
            Body::Pdf(pdf) => {
                ensure!(pdf.printable(), "此 PDF 禁止打印");
                ensure!(!pdf.pages.is_empty(), "此 PDF 没有可打印的页面");
                page = index.min(pdf.pages.len() - 1);
                editable = pdf.edit_available();
                original = Some(Rc::new(pdf.clone()));
            }
            _ => {}
        }
        if original.is_none() {
            source = Some(Source::capture(&t.body, t.path.as_deref(), view)?);
        }
        let choice = if editable
            && original
                .as_ref()
                .is_some_and(|p| p.pages.len() > qingban::printing::MAX_OUTPUT_PAGES)
        {
            PageChoice::Current
        } else {
            PageChoice::All
        };
        Ok(Self {
            tab_id: t.id,
            name: t.name.clone(),
            kind,
            export_mode,
            defaults: settings.clone(),
            settings,
            custom_margin: false,
            extended: false,
            stale,
            source,
            excerpt,
            selected_text: false,
            original,
            editable,
            plan: None,
            page,
            initial: Some(index),
            page_entry: (page + 1).to_string(),
            choice,
            range: String::new(),
            zoom: None,
            raster: None,
            rendered: None,
            job: None,
            review: None,
            images: None,
            refresh: (kind != Kind::Pdf).then(Instant::now),
            error: None,
            message: None,
        })
    }
    fn total(&self) -> usize {
        self.original.as_ref().map_or_else(
            || self.plan.as_ref().map_or(0, |p| p.pages()),
            |p| p.pages.len(),
        )
    }
    fn selection_count(&self) -> Result<usize> {
        // Drawing a print-only PDF's controls must not allocate a list of
        // every page on every frame. The system panel handles its page range.
        if !self.editable && self.choice == PageChoice::All {
            return Ok(self.total());
        }
        self.selection().map(|pages| pages.len())
    }
    fn selection(&self) -> Result<Vec<usize>> {
        if !self.editable {
            // A print-only PDF goes intact to the system print dialog.
            ensure!(self.choice == PageChoice::All, "请在系统打印窗口选择页码");
            return Ok((0..self.total()).collect());
        }
        let pages = page_numbers(self.choice, self.page, self.total(), &self.range)?;
        if let Some(plan) = &self.plan {
            plan.validate_output(&pages)?
        }
        Ok(pages)
    }
    fn pdf_page(&self) -> Option<&native::Page> {
        self.original
            .as_ref()
            .and_then(|p| p.pages.get(self.page))
            .or(self.rendered.as_ref())
    }
    fn outputting(&self) -> bool {
        self.review.is_some()
            || self.images.is_some()
            || self.job.as_ref().is_some_and(|j| j.progress().is_some())
    }
    #[cfg(test)]
    pub(super) fn capturable(&self) -> bool {
        self.raster.is_some() || self.error.is_some()
    }
    fn ready(&self) -> bool {
        self.error.is_none()
            && self.pdf_page().is_some()
            && self.review.is_none()
            && self.images.is_none()
            && self.job.is_none()
            && self.refresh.is_none()
    }
    fn change(&mut self, reflow: bool) {
        if let Some(job) = &self.job {
            job.cancel()
        }
        self.error = None;
        self.message = None;
        self.raster = None;
        self.rendered = None;
        self.page_entry = (self.page + 1).to_string();
        if reflow {
            self.plan = None
        }
        if self.source.is_some() {
            self.refresh =
                Some(Instant::now() + Duration::from_millis(if reflow { 100 } else { 0 }));
        }
    }
    fn go(&mut self, n: usize) {
        if self.outputting() || self.total() == 0 {
            return;
        }
        let n = n.min(self.total() - 1);
        if self.page != n {
            self.page = n;
            self.initial = None;
            self.change(false);
        } else {
            self.page_entry = (n + 1).to_string()
        }
    }
    fn reset(&mut self) {
        self.settings = self.defaults.clone();
        self.selected_text = false;
        self.custom_margin = false;
        self.extended = false;
        self.zoom = None;
        self.range.clear();
        self.choice = PageChoice::All;
        self.message = None;
        if self.original.is_none() {
            self.page = 0;
            self.initial = Some(0);
            self.change(true);
        }
    }
    fn poll(&mut self, ctx: &CanvasContext, app: &mut App) {
        if self.job.as_ref().is_some_and(Job::finished) {
            let output = self.outputting();
            if let Some(result) = self.job.take().and_then(Job::result)
                && let Err(e) = result.and_then(|ready| self.finish(app, ready))
            {
                if output {
                    self.message = Some((format!("{e:#}"), true))
                } else {
                    self.error = Some(format!("{e:#}"))
                }
            }
            ctx.request_repaint();
        }
        if self.job.is_none()
            && self.refresh.is_some_and(|at| Instant::now() >= at)
            && let Some(src) = (if self.selected_text {
                &self.excerpt
            } else {
                &self.source
            })
        {
            self.refresh = None;
            let title = Path::new(&self.name)
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            match Job::preview(
                src.clone(),
                self.settings.clone(),
                title,
                self.plan.clone(),
                self.page,
                self.initial,
            ) {
                Ok(job) => self.job = Some(job),
                Err(e) => self.error = Some(e.to_string()),
            }
        }
        if self.job.is_some() || self.refresh.is_some() {
            ctx.request_repaint_after(Duration::from_millis(28))
        }
    }
    fn finish(&mut self, app: &mut App, ready: Ready) -> Result<()> {
        match ready {
            Ready::Page(plan, n, data, report) => {
                let pdf = native::Pdf::read(&data)?;
                if report.needs_review() {
                    self.message = Some((
                        format!("本页有 {} 处公式待核对", report.cached + report.unavailable),
                        true,
                    ));
                }
                self.rendered = pdf.pages.into_iter().next();
                self.page = n;
                self.page_entry = (n + 1).to_string();
                if self.initial.take().is_some()
                    && self.choice == PageChoice::All
                    && page_numbers(PageChoice::All, n, plan.pages(), "")
                        .and_then(|p| plan.validate_output(&p))
                        .is_err()
                {
                    self.choice = PageChoice::Current
                }
                self.plan = Some(plan);
                self.raster = None;
            }
            Ready::Review(target, data, report) => {
                self.review = Some((target, data, report));
            }
            Ready::Output(target, data) => match target {
                Target::Dialog => app.print(data, self.name.clone()),
                Target::Images(pages) => {
                    ensure!(
                        self.original.is_none(),
                        "请在 PDF 的「页面」菜单中选择「PDF 转图片」"
                    );
                    self.images = Some(pdf::ImageDialog::from_print(data, pages, self.page)?);
                }
                Target::File(path, modified) => {
                    app.check_target(&path, None)?;
                    ensure!(!app.io.pending(&path), "目标文件正在打开");
                    ensure!(
                        mtime(&path) == modified,
                        "输出期间目标文件已改变，请重新导出"
                    );
                    atomic_save(&path, &data)?;
                    app.home.record(&path);
                    self.message = Some((format!("已导出 {}", filename(&path)), false));
                }
            },
        }
        Ok(())
    }
    fn check_extraction(&mut self) -> Result<()> {
        if let Some(doc) = &self.original
            && let Err(e) = pdf::check_editable(doc)
        {
            // Keep the intact document available to the system print panel.
            self.editable = false;
            self.choice = PageChoice::All;
            return Err(e);
        }
        Ok(())
    }
    fn submit(&mut self, app: &mut App, action: Action) -> Result<()> {
        ensure!(self.ready(), "请等待预览生成");
        let pages = self.selection()?;
        let target = if action == Action::Export {
            self.check_extraction()?;
            let mut name = filename(&PathBuf::from(&self.name).with_extension("pdf"));
            if self.original.is_some() {
                let stem = Path::new(&name)
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy();
                name = format!("{stem}-副本.pdf")
            }
            app.destination(name, "pdf", move |app, _, path| {
                app.check_target(&path, None)?;
                ensure!(!app.io.pending(&path), "目标文件正在打开");
                let modified = mtime(&path);
                let mut session = app.preview.take().context("打印预览已关闭")?;
                let result = session.output(app, Target::File(path, modified), pages);
                app.preview = Some(session);
                result
            });
            return Ok(());
        } else if action == Action::Images {
            ensure!(
                self.original.is_none() && self.plan.is_some(),
                "请在 PDF 的「页面」菜单中选择「PDF 转图片」"
            );
            Target::Images(pages.clone())
        } else {
            ensure!(action == Action::Print, "请选择输出方式");
            Target::Dialog
        };
        self.output(app, target, pages)
    }
    fn output(&mut self, app: &mut App, target: Target, pages: Vec<usize>) -> Result<()> {
        self.message = None;
        if let Some(pdf) = &self.original
            && matches!(target, Target::Dialog)
            && pages.iter().copied().eq(0..pdf.pages.len())
        {
            app.print_pdf(pdf.clone(), self.name.clone());
            return Ok(());
        }
        self.check_extraction()?;
        if let Some(pdf) = &self.original {
            let data = if pages.iter().copied().eq(0..pdf.pages.len()) {
                pdf.bytes()?
            } else {
                native::Pdf {
                    pages: pages.iter().map(|&p| pdf.pages[p].clone()).collect(),
                }
                .bytes()?
            };
            self.finish(app, Ready::Output(target, data))?;
        } else if let Some(plan) = &self.plan {
            self.job = Some(Job::output(plan.clone(), pages, target)?);
        }
        Ok(())
    }
}

impl App {
    pub(super) fn draw_print(&mut self, ctx: &CanvasContext) {
        let Some(mut session) = self.preview.take() else {
            return;
        };
        let window_close = ctx.input(|i| i.close_requested) && !self.closing;
        if window_close {
            ctx.send(HostCommand::CancelClose)
        }
        let quit = ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Q));
        let escape = ctx.input(|i| i.key_pressed(Key::Escape)) && !Popup::is_any_open(ctx);
        let close =
            window_close || quit || ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::W));
        let image_overlay = session.images.is_some() || self.io.split.is_some();
        if !image_overlay && (close || escape && !session.outputting()) {
            Popup::close_all(ctx);
            if quit {
                self.close_all(ctx)
            }
            ctx.request_repaint();
            return;
        }
        let mut action = if image_overlay {
            Action::None
        } else if escape {
            Action::Cancel
        } else {
            session.keys(ctx)
        };
        let before = session.settings.clone();
        let selected = session.selected_text;
        let old_choice = (session.choice, session.range.clone());
        {
            let ui = &mut Pane::root(ctx);
            if session.review.is_some() || image_overlay {
                ui.disable();
            }
            ui.painter().rect_filled(ui.max_rect(), 0, WHITE);
            let r = ui.max_rect();
            let side = if r.width() >= 960. { 292. } else { 272. };
            let top = Rect::from_min_size(r.min, vec2(r.width(), 43.));
            let left = Rect::from_min_max(top.left_bottom(), pos2(r.left() + side, r.bottom()));
            let right = Rect::from_min_max(left.right_top(), r.max);
            session.topbar(ui, top, &mut action);
            session.sidebar(ui, left, &mut action);
            session.canvas(ui, right);
            line(ui.painter(), left.right_top(), left.right_bottom(), LINE);
        }
        if image_overlay {
            session.image_overlay(self, ctx, close || escape);
            self.preview = Some(session);
            return;
        }
        if let Some((target, _, report)) = &session.review {
            let submit = match target {
                Target::Dialog => "仍然打印",
                Target::File(..) => "仍然导出 PDF",
                Target::Images(_) => "仍然导出图片",
            };
            let answer = if escape {
                Some(Decision::Cancel)
            } else {
                output_review::confirm(ctx, report, submit, true)
            };
            if let Some(decision) = answer {
                let (target, data, report) = session.review.take().unwrap();
                ctx.request_repaint();
                match decision {
                    Decision::Locate => {
                        if let Some(i) = self.tabs.iter().position(|t| t.id == session.tab_id) {
                            self.review_formula(i, &report);
                        } else {
                            self.say("已取消输出，来源工作簿已关闭", false);
                        }
                        return;
                    }
                    Decision::Submit => {
                        session.message = None;
                        if let Err(e) = session.finish(self, Ready::Output(target, data)) {
                            session.report_error(format!("{e:#}"));
                        }
                    }
                    Decision::Cancel => {
                        session.message = Some(("已取消输出".into(), false));
                    }
                }
            }
            self.preview = Some(session);
            return;
        }
        if action == Action::Back {
            Popup::close_all(ctx);
            ctx.request_repaint();
            return;
        }
        if old_choice != (session.choice, session.range.clone()) {
            session.message = None
        }
        if before != session.settings || selected != session.selected_text {
            if selected != session.selected_text
                || before.grid.scope != session.settings.grid.scope
                || before.grid.area != session.settings.grid.area
            {
                session.page = 0;
                session.initial = Some(0);
            }
            // A Markdown outline never changes the text or the pages. Keep the
            // current page, selection and laid-out figures when possible.
            let mut redraw = false;
            if before.markdown_borders != session.settings.markdown_borders
                && let Some(plan) = session.plan.as_mut().and_then(Arc::get_mut)
            {
                plan.set_markdown_borders(session.settings.markdown_borders);
                redraw = plan.settings() == &session.settings;
            }
            session.change(!redraw);
            ctx.request_repaint();
        } else if action == Action::Cancel {
            if let Some(job) = &session.job {
                job.cancel()
            }
            session.message = Some(("已取消输出".to_owned(), false));
            ctx.request_repaint();
        } else if matches!(action, Action::Print | Action::Export | Action::Images)
            && session.ready()
        {
            if let Err(e) = session.submit(self, action) {
                session.message = Some((format!("{e:#}"), true))
            }
            ctx.request_repaint();
        }
        // Poll only after processing input. An Escape or Back on the final
        // rendering frame still prevents the native dialog and the disk write.
        session.poll(ctx, self);
        self.preview = Some(session);
    }
}

impl Preview {
    fn keys(&mut self, ctx: &CanvasContext) -> Action {
        if self.outputting() || Popup::is_any_open(ctx) {
            return Action::None;
        }
        let key = |m, k| ctx.input_mut(|i| i.consume_key(m, k));
        // Repeating the preview shortcut must never submit a print job.
        if key(Modifiers::COMMAND, Key::P) {
            return Action::Back;
        }
        if self.editable && key(Modifiers::COMMAND, Key::E) {
            return Action::Export;
        }
        if !ctx.wants_keyboard_input() {
            if key(Modifiers::NONE, Key::ArrowLeft) || key(Modifiers::NONE, Key::PageUp) {
                self.go(self.page.saturating_sub(1))
            }
            if key(Modifiers::NONE, Key::ArrowRight) || key(Modifiers::NONE, Key::PageDown) {
                self.go(self.page + 1)
            }
            if key(Modifiers::NONE, Key::Home) {
                self.go(0)
            }
            if key(Modifiers::NONE, Key::End) {
                self.go(self.total().saturating_sub(1))
            }
            if key(Modifiers::COMMAND, Key::Num0) {
                self.zoom = None
            }
        }
        Action::None
    }

    fn topbar(&self, ui: &mut Pane, r: Rect, action: &mut Action) {
        let p = ui.painter().clone();
        p.rect_filled(r, 0, PALE);
        line(&p, r.left_bottom(), r.right_bottom(), LINE);
        let mut r = r;
        if cfg!(windows) {
            r.max.x -= workspace::CAPTION_WIDTH as f32;
        }
        let inset = window_inset(ui);
        let x = r.left() + inset + 10.;
        let y = r.center().y;
        if inset > 0. {
            line(&p, pos2(x - 9., y - 11.), pos2(x - 9., y + 11.), LINE)
        }
        let back = Rect::from_center_size(pos2(x + 39., y), vec2(78., 30.));
        let resp = hit(ui, back, "print-back");
        if resp.hovered() {
            p.rect_filled(back, 5, HOVER);
        }
        on_center(&p, Icon::Left, pos2(x + 15., y), 16., TEXT);
        label(
            &p,
            pos2(x + 29., y),
            Align2::LEFT_CENTER,
            "返回",
            font(14.),
            TEXT,
        );
        line(&p, pos2(x + 86., y - 11.), pos2(x + 86., y + 11.), LINE);
        label(
            &p,
            pos2(x + 104., y),
            Align2::LEFT_CENTER,
            "打印预览",
            heavy(15.),
            INK,
        );
        if resp.on_hover_text("返回编辑   Esc").clicked() {
            *action = Action::Back;
        }
        // Leave both primary actions and the settings scroll area unchanged
        // on narrow windows. Exclude the new button from the drag region.
        let end = if self.original.is_none() {
            let button = Rect::from_center_size(pos2(r.right() - 74., y), vec2(114., 31.));
            if controls::flat_button(
                ui,
                button,
                Some(Icon::Image),
                "导出图片",
                false,
                self.ready() && self.selection().is_ok(),
            ) {
                *action = Action::Images;
            }
            button.left() - 3.
        } else {
            r.right()
        };
        label(
            &p.with_clip_rect(Rect::from_min_max(r.min, pos2(end - 16., r.bottom()))),
            pos2(x + 189., y),
            Align2::LEFT_CENTER,
            truncate(&self.name, ((end - x - 202.) / 13.).max(6.) as usize),
            font(13.),
            SUB,
        );
        drag_region(
            ui,
            Rect::from_min_max(pos2(back.right() + 2., r.top()), pos2(end, r.bottom())),
        );
    }
}
