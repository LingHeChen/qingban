#[cfg(feature = "mcp")]
mod agent;
#[cfg(feature = "mcp")]
pub(crate) use agent::stdio;
mod compare;
mod edit;
mod form;
mod graphic;
mod grid;
mod home;
mod markdown;
mod media;
mod menus;
mod output_review;
mod palette;
mod panel;
mod paste_image;
mod pdf;
mod printing;
mod recovery;
mod search;
mod settings;
mod sidebar;
mod slides;
pub(crate) use slides::speaker::{PreviewTarget, SlidePreviews};
mod theme;
mod updates;
mod word;
mod workbook_io;
pub(crate) mod workspace;
use crate::controls::*;
use anyhow::{Context as _, Result, ensure};
use qingban::{
    Align as Justify, Body, Kind, Picture, Style as RunStyle, atomic_save, export, native,
    office::legacy,
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};
use theme::*;

#[derive(Default)]
enum Command {
    #[default]
    None,
    Open,
    Path(PathBuf),
    Example(Kind),
    New(Kind),
    Images,
    Home,
    Switch(usize),
    Close(usize),
    Save(bool),
    SaveTab(usize, bool),
    Export,
    ExportCsv,
    ExportValues {
        selection: bool,
    },
    ExtractPages(Vec<usize>),
    SplitPages(Vec<usize>),
    PdfImages(pdf::ImageExport),
    Compare,
    Print,
    Undo(bool),
    Settings,
    Help,
    Palette,
    NewMenu,
    CloseAll,
    #[cfg(feature = "mcp")]
    Agent,
}
#[derive(Clone, Copy, PartialEq)]
enum Prompt {
    Settings,
    Recovery,
    Palette,
    Close(usize, bool),
    New,
    Help,
    Updates,
    #[cfg(feature = "mcp")]
    Agent,
    #[cfg(feature = "mcp")]
    Access,
}
#[derive(Default)]
struct View {
    index: usize,
    selection: Option<usize>,
    editing: bool,
    focus: Option<usize>,
    jump: bool,
    sidebar: bool,
    rail: sidebar::Rail,
    word_ruler: bool,
    word_outline: Option<Box<word::Outline>>,
    zoom: f32,
    fit: bool,
    presentation: Option<slides::Presentation>,
    objects: slides::Tools,
    inspector: slides::Inspector,
    graphic: graphic::State,
    reduce_motion: bool,
    manual_slides: bool,
    grid: grid::GridState,
    sheet_places: HashMap<usize, (usize, usize)>,
    find: search::Find,
    cache: edit::ImageCache,
    paper: Option<word::Paper>,
    word_range: Option<(usize, std::ops::Range<usize>)>,
    word_selection: word::Selection,
    word_brush: Option<word::FormatBrush>,
    word_tracking: bool,
    word_review: Option<word::ReviewPanel>,
    word_merge: Option<Box<word::MailMerge>>,
    word_reveal: Option<std::ops::Range<usize>>,
    table_shape: Option<(usize, usize)>,
    rendered: HashMap<(usize, usize), PictureHandle>,
    changed: bool,
    group: Option<u64>,
    notice: Option<String>,
    status: String,
    revision: u64,
    // Unlike revision, this must never become part of a text field's ID.
    sheet_generation: u64,
    attachment: Option<panel::Attachment>,
    pdf: pdf::Tools,
    md: markdown::State,
    media: media::State,
}
impl View {
    fn new(kind: Kind) -> Self {
        Self {
            sidebar: kind != Kind::Word,
            zoom: 1.,
            fit: matches!(kind, Kind::Slides | Kind::Pdf),
            ..Default::default()
        }
    }
    fn edit(&mut self) {
        self.changed = true;
        self.group = None;
    }
    fn typing(&mut self, k: u64) {
        self.changed = true;
        self.group = Some(k);
    }
    fn message(&mut self, msg: impl Into<String>) {
        self.notice = Some(msg.into())
    }
    fn goto(&mut self, index: usize) {
        self.graphic.close();
        self.inspector.reset_preview();
        self.objects.clear();
        self.media.leave_page();
        if let Some(show) = &mut self.presentation {
            show.clear_page();
        }
        self.index = index;
        self.word_range = None;
        self.word_selection = Default::default();
        self.word_brush = None;
        self.word_review = None;
        self.word_reveal = None;
        self.selection = None;
        self.jump = true;
        self.editing = false;
        self.focus = None;
        self.pdf.reset();
    }
    fn scale(&mut self, amount: f32) {
        self.fit = false;
        self.zoom = ((self.zoom * 10. + amount).round() / 10.).clamp(0.35, 3.);
    }
    fn gesture(&mut self, ui: &Pane, area: Rect) {
        if let Some((zoom, fit)) = ui.gesture_view(area, self.zoom, self.fit, 0.35, 3.) {
            self.zoom = zoom;
            self.fit = fit;
            ui.ctx().request_repaint();
        }
    }
}
struct Snapshot {
    body: Body,
    revision: u64,
    md_caret: Option<TextRange>,
}
struct Tab {
    id: usize,
    name: String,
    path: Option<PathBuf>,
    recovery_origin: Option<PathBuf>,
    modified: Option<SystemTime>,
    import_warning: String,
    pdf_needs_copy: bool,
    body: Body,
    view: View,
    states: Vec<Snapshot>,
    at: usize,
    saved: Option<u64>,
    serial: u64,
    last: Option<(u64, Instant)>,
}
impl Tab {
    fn new(id: usize, name: String, path: Option<PathBuf>, body: Body) -> Self {
        let mut view = View::new(body.kind());
        if let Body::Sheet(book) = &body {
            view.index = book.active
        }
        let modified = path.as_ref().and_then(|p| mtime(p));
        Self {
            id,
            name,
            path,
            recovery_origin: None,
            modified,
            import_warning: String::new(),
            pdf_needs_copy: matches!(&body, Body::Pdf(doc) if doc.needs_copy()),
            states: vec![Snapshot {
                body: body.clone(),
                revision: 0,
                md_caret: None,
            }],
            at: 0,
            saved: Some(0),
            serial: 0,
            last: None,
            body,
            view,
        }
    }
    fn compatible(&self) -> bool {
        self.path.as_deref().and_then(legacy::target).is_some()
    }
    fn assembling_pdf(&self) -> bool {
        self.path.is_some() && self.pdf_needs_copy
    }
    fn suggested_name(&self) -> String {
        let Some(path) = self
            .path
            .as_deref()
            .filter(|_| self.compatible() || self.assembling_pdf())
        else {
            return self.name.clone();
        };
        let ext = self.body.kind().ext();
        let candidate = path.with_extension(ext);
        if !candidate.exists() {
            return filename(&candidate);
        }
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        for n in 2..=1000 {
            let name = format!("{stem} ({n}).{ext}");
            if !path.with_file_name(&name).exists() {
                return name;
            }
        }
        format!("{stem} 副本.{ext}")
    }
    fn uncommitted(&self) -> bool {
        self.view.changed
            || self.view.grid.has_validation_draft()
            || self.view.pdf.has_pending()
            || self.view.pdf.has_note_input()
    }
    fn dirty(&self) -> bool {
        self.saved != Some(self.states[self.at].revision) || self.uncommitted()
    }
    // Make every path that consumes the document see the same text as
    // the inspector. Leave a failed draft editable, even on "save & close".
    fn finish_pdf_input(&mut self) -> Result<()> {
        if let Body::Pdf(doc) = &mut self.body {
            pdf::commit_pending(doc, &mut self.view)?;
            self.record();
            self.view.pdf.check_placement()?;
        }
        Ok(())
    }
    fn finish_input(&mut self) -> Result<()> {
        ensure!(
            grid::commit_validation(self),
            "请修正当前单元格的内容，或按 Esc 取消输入"
        );
        self.finish_pdf_input()
    }
    fn record(&mut self) {
        self.record_input(None);
    }
    fn record_input(&mut self, md: Option<(TextRange, TextRange)>) {
        if !self.view.changed {
            return;
        }
        self.view.changed = false;
        if let Body::Pdf(doc) = &self.body {
            self.pdf_needs_copy = doc.needs_copy();
            self.view.pdf.invalidate_bookmarks();
        }
        if matches!(self.body, Body::Sheet(_)) {
            self.view.sheet_generation += 1;
        }
        let merge = self
            .view
            .group
            .zip(self.last)
            .is_some_and(|(g, (prev, t))| g == prev && t.elapsed() < Duration::from_millis(900))
            && self.at > 0
            && md.is_none_or(|(before, _)| self.states[self.at].md_caret == Some(before))
            && self.saved != Some(self.states[self.at].revision);
        self.last = self.view.group.take().map(|g| (g, Instant::now()));
        self.serial += 1;
        if !merge && let Some((before, _)) = md {
            self.states[self.at].md_caret = Some(before);
        }
        self.states.truncate(self.at + usize::from(!merge));
        self.states.push(Snapshot {
            body: self.body.clone(),
            revision: self.serial,
            md_caret: md.map(|(_, after)| after),
        });
        let limit = match &self.body {
            Body::Markdown(d) => (32 * 1024 * 1024 / d.text.len().max(1)).clamp(2, 60),
            Body::Word(w) if w.lines.len() > 2000 => 8,
            Body::Slides(d) if d.slides.len() > 120 => 10,
            Body::Sheet(b) if b.kind() == Kind::Csv && b.is_large() => 5,
            Body::Sheet(b) if b.sheets.iter().any(|s| s.edit_count() > 10_000) => 6,
            Body::Pdf(p) => p.history_limit(),
            _ => 60,
        };
        // Keep ordinary undo history on large worksheets. Only structural
        // operations that create a new backing file consume the archive budget.
        let limit = if let Body::Sheet(b) = &self.body
            && b.kind() == Kind::Sheet
            && b.is_large()
        {
            let mut distinct = 1;
            let mut last = b;
            self.states
                .iter()
                .rev()
                .take(limit)
                .take_while(|snapshot| {
                    if let Body::Sheet(sh) = &snapshot.body
                        && !last.shares_archive(sh)
                    {
                        distinct += 1;
                        last = sh;
                    }
                    distinct <= 5
                })
                .count()
        } else {
            limit
        };
        if self.states.len() > limit {
            self.states.drain(0..self.states.len() - limit);
        }
        self.at = self.states.len() - 1;
        self.view.pdf.mark_comparison(Vec::new());
        self.view.rendered.clear();
        self.view.find.stale = true;
        self.view.grid.mark_changed();
    }
    fn undo(&mut self, redo: bool) {
        if self.view.grid.cancel_validation_draft() {
            return;
        }
        if self.view.pdf.undo_pending(redo) {
            return;
        }
        let next = if redo {
            self.at + 1
        } else {
            self.at.saturating_sub(1)
        };
        if next >= self.states.len() || next == self.at {
            return;
        }
        let sheet_changed = matches!((&self.body,&self.states[next].body),
            (Body::Sheet(a),Body::Sheet(b)) if a.sheets.len()!=b.sheets.len()
              || a.sheets.iter().zip(&b.sheets).any(|(x,y)|x.name!=y.name || x.hidden!=y.hidden));
        self.at = next;
        self.body = self.states[next].body.clone();
        self.pdf_needs_copy = matches!(&self.body, Body::Pdf(doc) if doc.needs_copy());
        self.view.pdf.mark_comparison(Vec::new());
        self.last = None;
        let v = &mut self.view;
        v.rendered.clear();
        v.paper = None;
        v.word_range = None;
        v.word_selection = Default::default();
        v.word_brush = None;
        v.word_review = None;
        v.word_reveal = None;
        v.editing = false;
        v.focus = None;
        v.revision += 1;
        v.sheet_generation += 1;
        v.md.invalidate();
        if let Some(caret) = self.states[next].md_caret {
            v.md.restore(caret);
        }
        v.jump = true;
        v.find.stale = true;
        v.grid.invalidate_formulas();
        v.grid.clear_projection();
        v.grid.reset();
        if let Body::Sheet(b) = &self.body
            && (sheet_changed || b.sheets.get(v.index).is_none_or(|s| s.hidden))
        {
            v.index = b.active;
            v.sheet_places.clear();
            v.graphic.close();
            v.grid = Default::default();
        }
        v.pdf.reset();
        v.pdf.invalidate_bookmarks();
        v.index = v.index.min(
            match &self.body {
                Body::Word(w) => w.lines.len(),
                Body::Slides(d) => d.slides.len(),
                Body::Sheet(b) => b.sheets.len(),
                Body::Pdf(d) => d.pages.len(),
                Body::Markdown(_) => 1,
            }
            .saturating_sub(1),
        );
        if let Body::Word(d) = &self.body {
            v.focus = Some(d.lines[v.index].text.chars().count())
        }
        if let Body::Slides(d) = &self.body {
            v.inspector.reset_preview();
            v.media.leave_page();
            v.objects.clear();
            v.selection = v.selection.filter(|&i| i < d.slides[v.index].shapes.len())
        }
    }
}
fn mtime(p: &Path) -> Option<SystemTime> {
    p.metadata().ok()?.modified().ok()
}
// Keep one destination timestamp from preflight through any background
// serialization or review. Never replace a file created after preflight.
fn commit_staged(
    temp: tempfile::NamedTempFile,
    path: &Path,
    modified: Option<SystemTime>,
) -> Result<()> {
    ensure!(
        mtime(path) == modified,
        "文件在保存过程中被其他应用修改。请另存为。"
    );
    if modified.is_some() {
        temp.persist(path).map_err(|e| e.error)?;
    } else {
        temp.persist_noclobber(path).map_err(|e| e.error)?;
    }
    Ok(())
}
#[cfg(windows)]
fn same_file(a: &Path, b: &Path) -> bool {
    a == b || same_file::is_same_file(a, b).unwrap_or(false)
}
#[cfg(unix)]
fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    if a == b {
        return true;
    }
    match (a.metadata(), b.metadata()) {
        (Ok(left), Ok(right)) => left.dev() == right.dev() && left.ino() == right.ino(),
        _ => false,
    }
}
fn filename(p: &Path) -> String {
    p.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
pub struct App {
    #[cfg(feature = "mcp")]
    agent: agent::Agent,
    home: home::Home,
    settings: settings::State,
    recovery: recovery::Manager,
    updates: updates::Updates,
    tabs: Vec<Tab>,
    current: Option<usize>,
    next: usize,
    prompt: Option<Prompt>,
    palette: palette::Palette,
    preview: Option<printing::Preview>,
    comparison: Option<compare::Session>,
    toast: Option<(String, Instant, bool)>,
    closing: bool,
    panel_active: bool,
    panel: Option<panel::Panel>,
    io: workbook_io::Jobs,
}
impl App {
    pub fn new(ctx: &CanvasContext) -> Self {
        let mut app = Self {
            #[cfg(feature = "mcp")]
            agent: agent::Agent::load(ctx),
            home: home::Home::load(),
            settings: Default::default(),
            recovery: recovery::Manager::load(),
            updates: updates::Updates::load(ctx),
            tabs: vec![],
            current: None,
            next: 0,
            prompt: None,
            palette: Default::default(),
            preview: None,
            comparison: None,
            toast: None,
            closing: false,
            panel_active: false,
            panel: None,
            io: Default::default(),
        };
        let mut args = std::env::args_os().skip(1).filter(|_| !cfg!(test));
        while let Some(arg) = args.next() {
            if arg == "--example" || arg == "--new" {
                if let Some(ext) = args.next()
                    && let Some(k) =
                        Kind::from_path(Path::new(&format!("new.{}", ext.to_string_lossy())))
                {
                    app.run(
                        ctx,
                        if arg == "--example" {
                            Command::Example(k)
                        } else {
                            Command::New(k)
                        },
                    )
                }
            } else if !arg.to_string_lossy().starts_with('-') {
                app.run(ctx, Command::Path(arg.into()))
            }
        }
        app
    }
    fn say(&mut self, text: impl Into<String>, error: bool) {
        self.toast = Some((text.into(), Instant::now(), error));
    }
    fn add(&mut self, name: String, path: Option<PathBuf>, body: Body) {
        self.next += 1;
        self.current = Some(self.tabs.len());
        let mut tab = Tab::new(self.next, name, path, body);
        self.home.files.preferences.apply(&mut tab);
        self.tabs.push(tab);
    }
    fn open(&mut self, path: PathBuf) -> Result<()> {
        let path = path
            .canonicalize()
            .with_context(|| format!("无法访问 {}", filename(&path)))?;
        if let Some(i) = self
            .tabs
            .iter()
            .position(|t| t.path.as_deref().is_some_and(|p| same_file(p, &path)))
        {
            self.current = Some(i);
            return Ok(());
        }
        if legacy::target(&path).is_some()
            || matches!(Kind::from_path(&path), Some(Kind::Sheet | Kind::Csv))
        {
            self.io.enqueue(path);
            return Ok(());
        }
        let body = Body::open(&path)?;
        self.home.record(&path);
        self.add(filename(&path), Some(path), body);
        Ok(())
    }
    fn check_target(&self, path: &Path, except: Option<usize>) -> Result<()> {
        let saving_original = except
            .and_then(|i| self.tabs.get(i))
            .and_then(|t| t.path.as_deref())
            .is_some_and(|p| same_file(p, path));
        ensure!(
            saving_original
                || !self.tabs.iter().any(|t| {
                    t.recovery_origin
                        .as_deref()
                        .is_some_and(|p| same_file(p, path))
                }),
            "恢复副本需要另存或导出到新文件，请保留原件"
        );
        ensure!(
            !self.recovery.private_path(path),
            "请将文件保存到备份目录外"
        );
        ensure!(
            !self
                .tabs
                .iter()
                .enumerate()
                .any(|(i, t)| Some(i) != except
                    && t.path.as_deref().is_some_and(|p| same_file(p, path))),
            "目标文件已打开，请选择其他文件名"
        );
        Ok(())
    }
    fn save(&mut self, i: usize, ask: bool, close: Option<bool>) -> Result<bool> {
        self.tabs[i].finish_input()?;
        let tab = &self.tabs[i];
        let kind = tab.body.kind();
        let ask = ask || tab.compatible() || tab.assembling_pdf();
        if ask || tab.path.is_none() {
            let ext =
                if kind == Kind::Markdown && tab.name.to_ascii_lowercase().ends_with(".markdown") {
                    "markdown"
                } else {
                    kind.ext()
                };
            let id = tab.id;
            self.destination(tab.suggested_name(), ext, move |app, ctx, path| {
                let index = app
                    .tabs
                    .iter()
                    .position(|t| t.id == id)
                    .context("待保存标签已关闭")?;
                if app.save_to(index, path, ask, close)?
                    && let Some(all) = close
                {
                    app.remove(index);
                    if all {
                        app.close_all(ctx);
                    }
                }
                Ok(())
            });
            return Ok(false);
        }
        self.save_to(i, tab.path.clone().unwrap(), ask, close)
    }
    fn save_to(&mut self, i: usize, path: PathBuf, ask: bool, close: Option<bool>) -> Result<bool> {
        self.tabs[i].finish_input()?;
        // Tab navigation alone does not dirty the document. Persist the
        // visible sheet when the user actually saves a workbook.
        let tab = &mut self.tabs[i];
        if let Body::Sheet(book) = &mut tab.body
            && book.sheets.get(tab.view.index).is_some_and(|sh| !sh.hidden)
        {
            book.active = tab.view.index;
        }
        let tab = &self.tabs[i];
        let original = tab.path.as_deref().is_some_and(|p| same_file(p, &path));
        if tab.compatible() {
            ensure!(
                Kind::from_path(&path) == Some(tab.body.kind()) && !original,
                "请将兼容模式中的更改另存为 {}，原文件保持不变",
                tab.body.kind().ext().to_ascii_uppercase()
            );
        }
        self.check_target(&path, Some(i))?;
        if matches!(&tab.body, Body::Pdf(doc) if doc.needs_copy()) {
            ensure!(
                !original,
                "增删、复制或合并 PDF 页面可能影响书签和附件，请另存为新文件以保留原稿"
            );
        }
        ensure!(
            !self.io.pending(&path),
            "目标工作簿正在打开，请先等待加载完成"
        );
        // Save As may point back to the open file, including via an alias.
        let modified = mtime(&path);
        ensure!(
            !original || modified == tab.modified,
            "文件已在其他应用中更改。请另存为新文件以保留两份内容。"
        );
        if let Body::Sheet(book) = &tab.body
            && book.is_large()
        {
            if !ask && !tab.dirty() && tab.path.as_ref() == Some(&path) {
                self.say("文件已保存", false);
                return Ok(true);
            }
            self.io.prepare(i, path, modified, book.clone(), close)?;
            return Ok(false);
        }
        let (staged, verified) = if tab.pdf_needs_copy {
            ensure!(
                Kind::from_path(&path) == Some(Kind::Pdf),
                "请选择 PDF 文件名"
            );
            // Verify the new source first, then atomically save it. Later
            // edits target this copy, without repeating the Save As prompt.
            let bytes = tab.body.bytes()?;
            let verified = Body::Pdf(native::Pdf::read(&bytes)?);
            (qingban::stage_bytes(&path, &bytes, false)?, Some(verified))
        } else {
            (tab.body.stage(&path)?, None)
        };
        commit_staged(staged, &path, modified)?;
        if let Some(verified) = verified {
            let tab = &mut self.tabs[i];
            tab.states[tab.at].body = verified.clone();
            tab.body = verified;
            tab.pdf_needs_copy = false;
            tab.view.pdf = Default::default();
            tab.view.rendered.clear();
            tab.view.find.stale = true;
        }
        self.saved(i, path);
        Ok(true)
    }
    fn saved(&mut self, i: usize, path: PathBuf) {
        let tab = &mut self.tabs[i];
        self.recovery.clear(tab.id);
        tab.recovery_origin = None;
        tab.saved = Some(tab.states[tab.at].revision);
        tab.modified = mtime(&path);
        tab.import_warning.clear();
        tab.name = filename(&path);
        tab.path = Some(path.clone());
        tab.last = None;
        self.home.record(&path);
        self.say("文件已保存", false);
    }
    fn remove(&mut self, i: usize) {
        self.recovery.clear(self.tabs[i].id);
        if self
            .comparison
            .as_ref()
            .is_some_and(|s| s.contains(self.tabs[i].id))
        {
            self.comparison = None;
        }
        self.tabs.remove(i);
        self.current = self.current.and_then(|v| {
            if self.tabs.is_empty() {
                None
            } else {
                Some(if v > i {
                    v - 1
                } else {
                    v.min(self.tabs.len() - 1)
                })
            }
        });
    }
    fn close_all(&mut self, ctx: &CanvasContext) {
        if let Some(i) = self.tabs.iter().position(Tab::dirty) {
            self.current = Some(i);
            self.prompt = Some(Prompt::Close(i, true))
        } else {
            self.closing = true;
            ctx.send(HostCommand::Close)
        }
    }
    fn run(&mut self, ctx: &CanvasContext, cmd: Command) {
        if matches!(cmd, Command::None) {
            return;
        }
        let result = self.execute(ctx, cmd);
        if let Err(e) = result {
            self.say(format!("{e:#}"), true)
        }
        ctx.request_repaint();
    }
    fn execute(&mut self, ctx: &CanvasContext, cmd: Command) -> Result<()> {
        use Command::*;
        if !matches!(cmd, Undo(_) | None)
            && let Some(i) = self.current
            && !grid::commit_validation(&mut self.tabs[i])
        {
            return Ok(());
        }
        if matches!(
            cmd,
            Command::Switch(_)
                | Command::Home
                | Command::Open
                | Command::Path(_)
                | Command::Example(_)
                | Command::New(_)
                | Command::Print
                | Command::Export
                | Command::Undo(_)
                | Command::Close(_)
                | Command::CloseAll
        ) {
            for tab in &mut self.tabs {
                tab.view.media.leave_page();
            }
        }
        match cmd {
            Open => self.choose_files(
                "docx,doc,xlsx,xls,pptx,ppt,pdf,md,markdown,csv",
                |app, _, files| {
                    for p in files {
                        if let Err(e) = app.open(p) {
                            app.say(format!("{e:#}"), true)
                        }
                    }
                    Ok(())
                },
            ),
            Path(p) => self.open(p)?,
            Example(k) => {
                let (name, data) = k.example();
                self.add(name.into(), Option::None, Body::read(k, data.to_vec())?)
            }
            New(k) => {
                let name = format!("未命名{} {}.{}", k.label(), self.next + 1, k.ext());
                self.add(name, Option::None, Body::read(k, k.template().to_vec())?);
                if let Some(t) = self.tabs.last_mut() {
                    if k == Kind::Word {
                        t.view.focus = Some(0)
                    } else if k == Kind::Markdown {
                        t.view.md.start_editing();
                    } else if k == Kind::Pdf {
                        t.view.pdf.start_editing()
                    }
                }
            }
            Images => self.choose_files(panel::IMAGES, |app, _, paths| {
                let pics = paths
                    .iter()
                    .map(|path| Picture::from_path(path))
                    .collect::<Result<Vec<_>>>()?;
                let data = export::images(&pics)?;
                app.add(
                    "图片合并.pdf".into(),
                    Option::None,
                    Body::read(Kind::Pdf, data)?,
                );
                app.tabs.last_mut().unwrap().saved = Option::None;
                Ok(())
            }),
            Switch(i) => self.current = Some(i),
            Home => self.current = Option::None,
            SaveTab(i, ask) => {
                self.save(i, ask, Option::None)?;
            }
            Save(ask) => {
                if let Some(i) = self.current {
                    self.save(i, ask, Option::None)?;
                }
            }
            Compare => self.start_comparison(ctx)?,
            Print | Export => {
                if let Some(i) = self.current {
                    self.tabs[i].finish_input()?;
                    self.preview = Some(printing::Preview::new(
                        &self.tabs[i],
                        matches!(cmd, Export),
                    )?);
                    let view = &mut self.tabs[i].view;
                    view.grid.pause();
                    view.find.pause();
                    view.rendered.clear();
                    view.cache.clear();
                    Popup::close_all(ctx);
                    ctx.memory_mut(|m| {
                        if let Some(id) = m.focused() {
                            m.surrender_focus(id)
                        }
                    });
                }
            }
            ExportValues { selection } => {
                if let Some(i) = self.current
                    && let t = &self.tabs[i]
                    && let Body::Sheet(book) = &t.body
                {
                    ensure!(
                        !selection || !t.view.grid.multiple(),
                        "请选择一块连续区域导出"
                    );
                    let area = selection.then(|| t.view.grid.region());
                    let header = t.view.grid.projected_header();
                    let rows = t.view.grid.rows();
                    let sheet = t.view.index;
                    let suffix = if selection {
                        "选区"
                    } else if rows.is_some() {
                        "筛选结果"
                    } else {
                        "明细"
                    };
                    let stem = std::path::Path::new(&t.name)
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy();
                    let name = format!("{stem}-{suffix}.xlsx");
                    let book = book.clone();
                    self.destination(name, "xlsx", move |app, _, path| {
                        app.check_target(&path, Option::None)?;
                        ensure!(!app.io.pending(&path), "目标文件正在打开");
                        app.io.export_file(i, path, Kind::Sheet, move |target| {
                            book.stage_values_xlsx(
                                sheet,
                                target,
                                rows.as_deref().map(Vec::as_slice),
                                area,
                                header,
                            )
                        })
                    });
                }
            }
            ExportCsv => {
                if let Some(i) = self.current {
                    let t = &self.tabs[i];
                    if let Body::Sheet(book) = &t.body {
                        let name = format!(
                            "{}-{}.csv",
                            std::path::Path::new(&t.name)
                                .file_stem()
                                .unwrap_or_default()
                                .to_string_lossy(),
                            if t.view.grid.projected() {
                                "筛选结果"
                            } else {
                                "明细"
                            }
                        );
                        let book = book.clone();
                        let sheet = t.view.index;
                        let rows = t.view.grid.rows();
                        self.destination(name, "csv", move |app, _, p| {
                            app.check_target(&p, Option::None)?;
                            ensure!(!app.io.pending(&p), "目标文件正在打开");
                            app.io.export_csv(i, p, book, sheet, rows)
                        });
                    }
                }
            }
            ExtractPages(pages) => pdf::extract(self, pages)?,
            SplitPages(ends) => pdf::split_pdf(self, ends)?,
            PdfImages(plan) => pdf::export_images(self, plan)?,
            Close(i) => {
                if self.tabs[i].dirty() {
                    self.prompt = Some(Prompt::Close(i, false));
                    self.current = Some(i)
                } else {
                    self.remove(i)
                }
            }
            CloseAll => self.close_all(ctx),
            Undo(redo) => {
                if let Some(i) = self.current {
                    self.tabs[i].undo(redo)
                }
            }
            #[cfg(feature = "mcp")]
            Agent => self.prompt = Some(Prompt::Agent),
            Settings => self.open_settings(ctx),
            Help => self.prompt = Some(Prompt::Help),
            Palette => self.open_palette(ctx),
            NewMenu => self.prompt = Some(Prompt::New),
            None => (),
        }
        Ok(())
    }
    fn shortcuts(&mut self, ctx: &CanvasContext) -> Command {
        use Command::*;
        if self
            .current
            .is_some_and(|i| self.tabs[i].view.word_review.is_some())
        {
            return None;
        }
        let key = |m, k| ctx.input_mut(|input| input.consume_key(m, k));
        let cmd = Modifiers::COMMAND;
        let shift = cmd | Modifiers::SHIFT;
        if let Some(i) = self.current
            && self.tabs[i].view.presentation.is_some()
        {
            if key(cmd, Key::Q) {
                self.tabs[i].view.end_presentation(ctx);
                return CloseAll;
            }
            return None;
        }
        if key(cmd, Key::O) {
            return Open;
        }
        if key(cmd, Key::N) {
            return NewMenu;
        }
        if key(cmd, Key::Q) {
            return CloseAll;
        }
        if key(cmd, Key::Comma) {
            return Settings;
        }
        if key(cmd, Key::W) {
            return self.current.map_or(CloseAll, Close);
        }
        if key(cmd, Key::Num0) {
            return Home;
        }
        for (i, k) in [
            Key::Num1,
            Key::Num2,
            Key::Num3,
            Key::Num4,
            Key::Num5,
            Key::Num6,
            Key::Num7,
            Key::Num8,
            Key::Num9,
        ]
        .into_iter()
        .enumerate()
        {
            if i < self.tabs.len() && key(cmd, k) {
                return Switch(i);
            }
        }
        if let Some(i) = self.current {
            let t = &mut self.tabs[i];
            let v = &mut t.view;
            if key(shift, Key::P) {
                return Palette;
            }
            if key(shift, Key::S) {
                return Save(true);
            }
            if key(cmd, Key::S) {
                return Save(false);
            }
            if key(cmd, Key::P) {
                return Print;
            }
            if key(cmd, Key::E) && t.body.kind() != Kind::Pdf {
                return Export;
            }
            let edit_matches = if cfg!(target_os = "macos") {
                key(Modifiers { alt: true, ..cmd }, Key::F)
            } else {
                key(cmd, Key::H)
            };
            if edit_matches || key(cmd, Key::F) {
                v.find.toggle(ctx, edit_matches);
            }
            if !v.find.focused(ctx) && !word::outline_focused(ctx) {
                if key(shift, Key::Z) || key(cmd, Key::Y) {
                    return Undo(true);
                }
                if key(cmd, Key::Z) {
                    return Undo(false);
                }
            }
            if key(cmd, Key::Minus) {
                v.scale(-1.)
            }
            if key(cmd, Key::Plus) || key(cmd, Key::Equals) {
                v.scale(1.)
            }
            if v.find.open && !Popup::is_any_open(ctx) && key(Modifiers::NONE, Key::Escape) {
                v.find.close(ctx);
            }
        } else if key(cmd, Key::F) {
            self.home.focus = true
        }
        None
    }
    fn modal(&mut self, ctx: &CanvasContext) {
        if self.prompt == Some(Prompt::Settings) {
            self.settings_dialog(ctx);
            return;
        }
        if self.prompt == Some(Prompt::Palette) {
            self.palette_dialog(ctx);
            return;
        }
        if self.prompt == Some(Prompt::Recovery) {
            self.recovery_dialog(ctx);
            return;
        }
        // The two permission dialogs stay entirely in Rust. Luau never receives
        // a pending request, a grant or an action that could approve access.
        #[cfg(feature = "mcp")]
        if let Some(prompt @ (Prompt::Agent | Prompt::Access)) = self.prompt {
            self.agent_dialog(ctx, prompt == Prompt::Access);
            return;
        }
        if self.has_dialog()
            && !self.updates.installing()
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.prompt = None;
            ctx.request_repaint();
        }
    }
}
impl App {
    pub(crate) fn draw(&mut self, ctx: &CanvasContext) {
        self.sync_appearance();
        self.draw_content(ctx);
        self.save_sidebar_size();
        self.poll_recovery(ctx);
    }
    fn draw_content(&mut self, ctx: &CanvasContext) {
        if self.panel_active {
            return;
        }
        ctx.input_mut(|i| i.page_swipes = self.home.files.page_swipes);
        if self.poll_updates(ctx) {
            self.closing = true;
            ctx.send(HostCommand::Close);
            return;
        }
        #[cfg(feature = "mcp")]
        self.poll_agent(ctx);
        if self.comparing() {
            self.draw_comparison(ctx);
            return;
        }
        if self.preview.is_some() {
            self.draw_print(ctx);
            return;
        }
        let editing = self
            .current
            .is_some_and(|i| self.tabs[i].view.grid.preparing() || self.tabs[i].view.merging());
        if self.prompt.is_none() && !editing {
            self.poll_workbooks(ctx);
        }
        if ctx.input(|i| i.close_requested) && !self.closing {
            if self.presenting()
                && let Some(i) = self.current
            {
                ctx.send(HostCommand::CancelClose);
                self.tabs[i].view.end_presentation(ctx);
                ctx.request_repaint();
                return;
            } else if self.io.saving() || editing || self.updates.installing() {
                ctx.send(HostCommand::CancelClose);
            } else if self.tabs.iter().any(Tab::dirty) {
                ctx.send(HostCommand::CancelClose);
                self.close_all(ctx);
            } else if self.can_close() {
                // The host may have deferred a native close until its input
                // queue drained. Replay it even if those events left no edits.
                ctx.send(HostCommand::Close);
            }
        }
        if self.prompt.is_none() && !self.io.saving() && !editing && self.panel.is_none() {
            for file in ctx.input(|i| i.dropped_files.clone()) {
                self.run(ctx, Command::Path(file))
            }
            let cmd = self.shortcuts(ctx);
            self.run(ctx, cmd);
            self.paste_image(ctx);
        }
        if self.preview.is_some() {
            self.draw_print(ctx);
            return;
        }
        // Luau overlays own the pointer and keyboard until a choice is made.
        // Disabling the document widgets here would surrender the active
        // TextField cursor on every frame, even when the user presses Cancel.
        if self.new_dialog() && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::N)) {
            self.prompt = None;
            ctx.request_repaint();
        }
        // Keep the document data and undo history in background tabs, but
        // never keep their decoded display images resident in the GPU.
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            if self.current != Some(i) {
                tab.view.grid.pause();
                tab.view.find.pause();
                tab.view.cache.clear();
                tab.view.rendered.clear();
                if let Body::Pdf(doc) = &mut tab.body {
                    tab.view.pdf.release_cache(doc);
                }
            }
        }
        let mut cmd = Command::None;
        {
            let ui = &mut Pane::root(ctx);
            let mut area = ui.max_rect();
            let windowed_show = cfg!(windows) && self.presenting() && !ctx.input(|i| i.fullscreen);
            if windowed_show {
                let bar = Rect::from_min_size(area.min, vec2(area.width(), workspace::TAB_HEIGHT));
                ui.painter().rect_filled(bar, 0, PALE);
                let mut title = bar;
                title.max.x -= workspace::CAPTION_WIDTH as f32;
                label(
                    &ui.painter().with_clip_rect(title),
                    title.left_center() + vec2(14., 0.),
                    Align2::LEFT_CENTER,
                    format!("放映中　{}", self.title()),
                    font(13.),
                    TEXT,
                );
                drag_region(ui, title);
            }
            if !self.tabs.is_empty() && (!self.presenting() || windowed_show) {
                area.min.y += workspace::TAB_HEIGHT;
            }
            if (self.prompt.is_some() && !self.has_dialog()) || self.io.saving() || editing {
                ui.disable()
            }
            if let Some(i) = self.current {
                // Some editors read raw keys even when their controls are
                // disabled. Esc dismissing a modal must never undo a cell.
                let modal_input = self
                    .prompt
                    .is_some()
                    .then(|| ctx.input_mut(InputState::suspend));
                let t = &mut self.tabs[i];
                let mut content = sub(ui, area, ("editor", t.id));
                // Clipboard edits are standalone undo steps, even during
                // a burst of typing in the same paragraph or cell.
                let clipboard_edit = ctx.input(|i| {
                    i.events
                        .iter()
                        .any(|e| matches!(e, Event::Paste(_) | Event::Cut))
                });
                let resume = self.comparison.as_ref().is_some_and(|s| s.contains(t.id));
                let before = t.view.md.selection(ctx);
                let action = edit::show(&mut content, t, resume);
                if let Some(input) = modal_input {
                    ctx.input_mut(|i| *i = input);
                }
                if t.view.changed && clipboard_edit {
                    t.view.group = None;
                }
                if !matches!(action, Command::None) {
                    cmd = action
                }
                if t.view.changed {
                    t.record_input(before.zip(t.view.md.selection(ctx)));
                }
                if let Some(msg) = t.view.notice.take() {
                    self.say(msg, false)
                }
            }
        }
        if let Some(i) = self.current
            && let Some(attachment) = self.tabs[i].view.attachment.take()
        {
            self.attach(self.tabs[i].id, attachment);
        }
        let pending = self.current.filter(|&i| self.tabs[i].view.grid.preparing());
        if let Some(i) = pending {
            if let Some(out) = grid::poll_edit(ctx, self, i) {
                self.add(out.name.into(), None, Body::Sheet(out.book));
                self.tabs.last_mut().unwrap().saved = None;
                self.say(out.notice, false);
                ctx.request_repaint();
            }
        } else if self.prompt.is_none() && !self.io.saving() && !editing && self.panel.is_none() {
            self.run(ctx, cmd)
        }
        #[cfg(feature = "mcp")]
        self.validate_agent();
        if self.prompt.is_none() && !self.io.saving() {
            word::merge_dialog(self, ctx);
        }
        self.modal(ctx);
        if self.prompt.is_none() && pending.is_none() {
            self.io.status(ctx);
        }
        if self.presenting() {
            // Notices about the editor and file operations never cover a presentation.
            self.toast = None;
            return;
        }
        let screen = ctx.content_rect();
        if let Some((msg, time, error)) = &self.toast {
            if time.elapsed() < Duration::from_secs(if *error { 7 } else { 3 }) {
                let p = ctx.brush(Order::Tooltip);
                let g = p.layout(
                    msg.clone(),
                    font(14.),
                    WHITE,
                    screen.width().min(640.) - 50.,
                );
                let r = Rect::from_center_size(
                    screen.center_bottom() - vec2(0., 59. + g.size().y * 0.5),
                    g.size() + vec2(32., 21.),
                );
                p.rect_filled(r, 7, if *error { RED } else { INK });
                p.paragraph(r.min + vec2(16., 10.), g);
                ctx.request_repaint_after(Duration::from_millis(500));
            } else {
                self.toast = None
            }
        }
        if ctx.input(|i| i.hovering_file) {
            let p = ctx.brush(Order::Tooltip);
            frame(&p, screen.shrink(10.), 10, WHITE.fade(0.94), GREEN);
            label(
                &p,
                screen.center(),
                Align2::CENTER_CENTER,
                "松开以打开文件",
                heavy(24.),
                GREEN,
            );
        }
    }
}
#[cfg(test)]
mod tests;

fn window_inset(ui: &Pane) -> f32 {
    if cfg!(windows) || ui.input(|i| i.fullscreen) {
        0.
    } else {
        87.
    }
}
fn drag_region(ui: &mut Pane, r: Rect) {
    if !r.is_positive() {
        return;
    }
    if cfg!(windows) {
        ui.ctx().set_caption_drag(r);
        return;
    }
    let response = ui.interact(
        r,
        ui.id().with(("drag", r.left().to_bits())),
        Interaction::click_and_drag(),
    );
    if response.drag_started_by(PointerButton::Primary) {
        ui.ctx().send(HostCommand::StartDrag);
    }
    if response.double_clicked() {
        let maximized = ui.input(|i| i.maximized);
        ui.ctx().send(HostCommand::Maximized(!maximized));
    }
}
