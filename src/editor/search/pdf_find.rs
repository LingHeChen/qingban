//! The view owns just one cancellable search and a bounded hit list. Native
//! PDF handles stay on the thread where they were created.
use super::*;
use native::Pdf;
use qingban::pdf_edit::{EditPage, LayoutIssue, ReplaceScope, SearchResults};

mod review;

struct Job {
    cancel: Arc<AtomicBool>,
    rx: Receiver<Result<SearchResults>>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Relaxed)
    }
}

impl Job {
    fn start(doc: &Pdf, query: String, sensitive: bool) -> Result<Self> {
        let input = doc.search_source()?;
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        std::thread::Builder::new()
            .name("pdf-find".to_owned())
            .spawn(move || {
                let _ = tx.send(input.find(&query, sensitive, &stop));
            })?;
        Ok(Self { cancel, rx })
    }
}

#[derive(Default)]
pub(super) struct State {
    pub results: SearchResults,
    pub reveal: bool,
    case: bool,
    due: Option<Instant>,
    job: Option<Job>,
    resume: Option<usize>,
    error: Option<String>,
    review: Option<review::Review>,
}

impl State {
    pub(super) fn busy(&self) -> bool {
        self.job.is_some() || self.due.is_some()
    }
    pub(super) fn clear(&mut self) -> bool {
        let active = self.busy() || !self.results.hits.is_empty();
        self.job = None;
        self.due = None;
        self.results = SearchResults::default();
        self.reveal = false;
        self.error = None;
        self.resume = None;
        self.review = None;
        active
    }

    fn poll(&mut self, query: &str, doc: &Pdf, ctx: &CanvasContext) -> bool {
        if let Some(due) = self.due {
            if let Some(wait) = due.checked_duration_since(Instant::now()) {
                ctx.request_repaint_after(wait);
                return false;
            }
            self.due = None;
            match Job::start(doc, query.to_owned(), self.case) {
                Ok(job) => self.job = Some(job),
                Err(e) => self.error = Some(format!("{e:#}")),
            }
        }
        if let Some(job) = &self.job {
            match job.rx.try_recv() {
                Ok(result) => {
                    self.job = None;
                    match result {
                        Ok(r) => {
                            self.results = r;
                            return true;
                        }
                        Err(e) => self.error = Some(format!("{e:#}")),
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(40))
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.job = None;
                    self.error = Some("PDF 查找意外中断，请重试".to_owned());
                }
            }
        }
        false
    }
}

fn choice(ui: &mut Pane, text: &str, width: f32, on: bool, enabled: bool, hint: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(
        vec2(width, 28.),
        if enabled {
            Interaction::click()
        } else {
            Interaction::hover()
        },
    );
    if on || enabled && resp.hovered() {
        ui.painter()
            .rect_filled(r, 5, if on { MINT } else { HOVER });
    }
    label(
        ui.painter(),
        r.center(),
        Align2::CENTER_CENTER,
        text,
        font(13.),
        if !enabled {
            rgb(0xa5b0b4)
        } else if on {
            GREEN
        } else {
            TEXT
        },
    );
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(Cursor::PointingHand)
    }
    resp.on_hover_text(hint).clicked() && enabled
}

fn select(doc: &mut Pdf, v: &mut View) {
    v.pdf.replacement_issue = None;
    let Some(hit) = v.find.pdf.results.hits.get(v.find.cursor) else {
        return;
    };
    let (page, id) = (hit.page, hit.object());
    if v.pdf.has_pending() {
        if let Err(e) = pdf::commit_pending(doc, v) {
            v.message(format!("{e:#}"));
            return;
        }
        v.find.stale = true;
        return;
    }
    if page != v.index {
        v.goto(page);
    }
    if v.pdf.editing()
        && let Some(id) = id
    {
        pdf::focus_item(doc, v, id);
    }
    v.find.pdf.reveal = true;
}

fn replace(doc: &mut Pdf, v: &mut View, scope: ReplaceScope<'_>, ctx: &CanvasContext) {
    if v.pdf.has_pending() {
        match pdf::commit_pending(doc, v) {
            Ok(()) => {
                v.find.stale = true;
                v.message("已应用当前改稿，查找结果更新后请再替换")
            }
            Err(e) => v.message(format!("{e:#}")),
        }
        return;
    }
    let find = &mut v.find;
    let result = doc.replace_text(&find.pdf.results, scope, &find.replacement);
    match result {
        Ok(r) => {
            let mut msg = format!("已替换 {} 处", r.replaced);
            if r.skipped > 0 {
                msg.push_str(&format!("，跳过 {} 处只读内容", r.skipped))
            }
            if r.unchanged > 0 {
                msg.push_str(&format!("，{} 处相同", r.unchanged))
            }
            if r.replaced > 0 {
                let resume = if let ReplaceScope::One(i) = scope {
                    let skip = if find.pdf.case {
                        find.replacement.matches(&find.query).count()
                    } else {
                        find.replacement
                            .to_lowercase()
                            .matches(&find.query.to_lowercase())
                            .count()
                    };
                    Some(i + skip)
                } else {
                    None
                };
                find.pdf.clear();
                find.pdf.resume = resume;
                find.stale = true;
                v.pdf.reset();
                v.rendered.clear();
                v.edit();
                ctx.memory_mut(|m| {
                    m.surrender_focus(Id::new("search-input"));
                    m.surrender_focus(Id::new("replace-input"));
                });
            }
            v.message(msg);
        }
        Err(e) => {
            // Nothing was committed. Keep the query and input intact so
            // the user can shorten the replacement and retry in place.
            if let Some(&EditPage(page)) = e.downcast_ref::<EditPage>() {
                let issue = e.downcast_ref::<LayoutIssue>().copied();
                let hits = &find.pdf.results.hits;
                let target = hits
                    .iter()
                    .enumerate()
                    .filter(|(i, h)| h.page == page && h.editable() && scope.contains(*i, page))
                    .min_by_key(|(i, h)| {
                        use qingban::pdf_edit::Id;
                        let exact = issue.is_some_and(|fault| match (h.object(), fault.source) {
                            (Some(Id::Paragraph { first, last }), Id::Original(n)) => {
                                (first..=last).contains(&n)
                            }
                            (id, source) => id == Some(source),
                        });
                        (!exact, i.abs_diff(find.cursor))
                    });
                if let Some((i, _)) = target {
                    find.cursor = i;
                    select(doc, v);
                    v.pdf.replacement_issue = issue;
                    let id = Id::new("replace-input");
                    set_selection(ctx, id, 0, v.find.replacement.chars().count());
                    ctx.memory_mut(|m| m.request_focus(id));
                }
            }
            v.message(format!("未替换，{e:#}"));
        }
    }
    ctx.request_repaint()
}

pub(super) fn show(ui: &mut Pane, doc: &mut Pdf, v: &mut View) {
    let f = &mut v.find;
    let width = ui.available_width();
    let replace_width = ((width - 585.) * 0.5).clamp(74., 220.);
    let field_width = if f.replace { replace_width } else { 228. };
    let field = TextField::singleline(&mut f.query)
        .id(Id::new("search-input"))
        .hint_text("查找 PDF 文字")
        .margin(Margin::symmetric(8, 4))
        .desired_width(field_width - 16.)
        .min_size(vec2(field_width, 28.))
        .show(ui);
    menus::text(&field, &f.query);
    let input = field.response;
    let focus = std::mem::take(&mut f.focus);
    if focus {
        input.request_focus()
    }
    let enter = input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    let toggle = choice(ui, "Aa", 34., f.pdf.case, true, "区分大小写");
    if toggle {
        f.pdf.case = !f.pdf.case;
    }
    let changed = input.changed() || toggle;
    if changed {
        v.pdf.replacement_issue = None;
    }
    if changed || f.stale {
        let resume = if changed || focus { None } else { f.pdf.resume };
        f.pdf.clear();
        f.pdf.resume = resume;
        f.stale = false;
        f.cursor = 0;
        if !f.query.is_empty() {
            f.pdf.due = Some(Instant::now() + Duration::from_millis(if changed { 130 } else { 0 }));
        }
    }
    let ready = f.pdf.poll(&f.query, doc, ui.ctx());
    let count = f.pdf.results.hits.len();
    let resume = if ready { f.pdf.resume.take() } else { None };
    if let Some(n) = resume
        && count > 0
    {
        f.cursor = n % count
    }
    let limited = f.pdf.results.limited;
    let current = f.pdf.results.hits.get(f.cursor);
    let editable = current.is_some_and(|h| h.editable());
    let status = if f.pdf.error.is_some() {
        "查找失败".to_owned()
    } else if f.pdf.busy() {
        "查找中…".into()
    } else if count == 0 {
        "0 / 0".into()
    } else {
        format!(
            "{} / {count}{}",
            f.cursor + 1,
            if limited {
                "+"
            } else if !editable {
                " 只读"
            } else {
                ""
            }
        )
    };
    let hint = if let Some(msg) = &f.pdf.error {
        msg.as_str()
    } else if limited {
        "仅显示前 10,000 项，请缩小查找范围后批量替换"
    } else if count != 0 && !editable {
        "批注或无法安全修改的文字，仅定位到页面"
    } else if matches!(
        current.and_then(|hit| hit.object()),
        Some(qingban::pdf_edit::Id::Paragraph { .. })
    ) {
        "本段有跨行匹配，替换时会重新排版这一段"
    } else {
        "按匹配次数计数，支持中文和英文"
    };
    let (r, resp) = ui.allocate_exact_size(vec2(92., 28.), Interaction::hover());
    label(
        ui.painter(),
        r.center(),
        Align2::CENTER_CENTER,
        status,
        font(12.),
        SUB,
    );
    resp.on_hover_text(hint);
    let back = button(ui, Icon::Up, "上一处   ⇧ Enter", false, count > 0)
        || enter && ui.input(|i| i.modifiers.shift);
    let next = button(ui, Icon::Down, "下一处   Enter", false, count > 0) || enter && !back;
    if enter {
        input.request_focus()
    }
    let available = doc.edit_available();
    let toggled = choice(
        ui,
        "替换",
        50.,
        f.replace,
        available,
        if available {
            "展开或收起替换"
        } else {
            pdf::read_only_hint(doc)
        },
    );
    // Keyboard shortcuts can open the replace bar directly. A normal
    // find or repaint must not trigger the signature check.
    if (focus && f.replace || toggled && !f.replace)
        && let Err(e) = pdf::check_editable(doc)
    {
        f.replace = false;
        f.pdf.review = None;
        input.request_focus();
        v.message(e.to_string());
        ui.ctx().request_repaint();
        return;
    }
    if toggled {
        v.pdf.replacement_issue = None;
        f.replace = !f.replace;
        if !f.replace {
            f.pdf.review = None;
            input.request_focus()
        }
        ui.ctx().request_repaint();
    }
    let mut action = None;
    if f.replace && available {
        let field_width = replace_width;
        let field = TextField::singleline(&mut f.replacement)
            .id(Id::new("replace-input"))
            .hint_text("替换为，留空删除")
            .margin(Margin::symmetric(7, 4))
            .desired_width(field_width - 14.)
            .min_size(vec2(field_width, 28.))
            .show(ui);
        menus::text(&field, &f.replacement);
        if field.response.changed() {
            v.pdf.replacement_issue = None;
        }
        if toggled {
            field.response.request_focus()
        }
        let go = field.response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if choice(
            ui,
            "替换此处",
            72.,
            false,
            editable,
            "只替换当前匹配项   Enter",
        ) || go && editable
        {
            action = Some(ReplaceScope::One(f.cursor));
        }
        if choice(
            ui,
            "替换本页",
            72.,
            false,
            !limited && f.pdf.results.editable_count(Some(v.index)) > 0,
            "替换当前页的所有可编辑匹配项，可一次撤销",
        ) {
            action = Some(ReplaceScope::Page(v.index));
        }
        let bulk = !limited && f.pdf.results.editable_count(None) > 0;
        if choice(
            ui,
            "选择替换",
            70.,
            false,
            bulk,
            "查看上下文，只替换勾选的匹配项",
        ) {
            f.pdf
                .review
                .get_or_insert_with(|| review::Review::new(&f.pdf.results))
                .visible = true;
            ui.memory_mut(|m| m.stop_text_input());
            ui.ctx().request_repaint();
        }
        if choice(
            ui,
            "全部替换",
            72.,
            false,
            bulk,
            "替换全文可编辑匹配项，可一次撤销",
        ) {
            action = Some(ReplaceScope::All);
        }
    }
    let close = ui
        .with_layout(Layout::right_to_left(Align::Center), |ui| {
            tool(ui, Icon::Close, "关闭   Esc")
        })
        .inner;
    if close {
        f.close(ui.ctx());
        return;
    }
    if let Some(r) = &mut f.pdf.review
        && r.visible
    {
        let result = r.show(ui.ctx(), &f.pdf.results, v.index, &f.replacement);
        if let Some(choice) = result {
            r.visible = false;
            match choice {
                review::Action::Apply => {
                    let mask = r.mask.clone();
                    replace(doc, v, ReplaceScope::Checked(&mask), ui.ctx());
                }
                review::Action::Locate(index) => {
                    f.cursor = index;
                    select(doc, v);
                }
                review::Action::Cancel => f.pdf.review = None,
            }
            ui.ctx().request_repaint();
        }
        return;
    }
    if count > 0
        && (next
            || back
            || ready
                && !v.pdf.has_pending()
                && (resume.is_some() || input.has_focus() || f.focused(ui.ctx())))
    {
        f.cursor = (f.cursor + if back { count - 1 } else { usize::from(next) }) % count;
        select(doc, v);
    }
    if let Some(scope) = action {
        replace(doc, v, scope, ui.ctx())
    }
}
