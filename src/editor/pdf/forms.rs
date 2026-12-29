//! Fill a PDF in a private draft. Normal field interaction never runs a PDF
//! action. Only a fully verified document becomes one desktop undo step.
use super::*;
use qingban::pdf_edit::{Form, FormKind, FormRevision, FormValue};
use std::{sync::Arc, thread::JoinHandle};

enum Done {
    Read(Form),
    Written(FormRevision),
}

pub(super) struct Session {
    job: Option<JoinHandle<Result<Done>>>,
    draft: Option<Draft>,
    error: Option<String>,
    discard: bool,
}

struct Step {
    widget: usize,
    value: FormValue,
}

struct Draft {
    form: Arc<Form>,
    values: Vec<FormValue>,
    active: usize,
    focus: bool,
    reveal: bool,
    undo: Vec<Step>,
    redo: Vec<Step>,
}

impl Draft {
    fn new(form: Form, page: usize) -> Self {
        let active = form
            .widgets()
            .iter()
            .position(|w| w.page == page)
            .unwrap_or(0);
        let values = form.fields().iter().map(|f| f.value.clone()).collect();
        Self {
            form: Arc::new(form),
            values,
            active,
            focus: true,
            reveal: true,
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    fn changed(&self) -> bool {
        self.form
            .fields()
            .iter()
            .zip(&self.values)
            .any(|(f, v)| &f.value != v)
    }

    fn go(&mut self, widget: usize) {
        self.active = widget;
        self.focus = true;
        self.reveal = true;
    }

    fn advance(&mut self, back: bool) {
        let n = self.form.widgets().len();
        self.go(if back {
            (self.active + n - 1) % n
        } else {
            (self.active + 1) % n
        });
    }

    fn set(&mut self, value: FormValue) {
        let i = self.form.widgets()[self.active].field;
        if value == self.values[i] {
            return;
        }
        let previous = std::mem::replace(&mut self.values[i], value);
        if self.undo.len() >= 96 {
            self.undo.remove(0);
        }
        self.undo.push(Step {
            widget: self.active,
            value: previous,
        });
        self.redo.clear();
    }

    fn hit(&mut self, widget: usize) {
        self.go(widget);
        let w = &self.form.widgets()[widget];
        match self.form.fields()[w.field].kind {
            FormKind::Check => {
                let selected = matches!(self.values[w.field], FormValue::Selected(None));
                self.set(FormValue::Selected(selected.then_some(w.option)));
            }
            FormKind::Radio => self.set(FormValue::Selected(Some(w.option))),
            _ => {}
        }
    }

    fn undo(&mut self, redo: bool) {
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        if let Some(step) = from.pop() {
            let i = self.form.widgets()[step.widget].field;
            to.push(Step {
                widget: step.widget,
                value: std::mem::replace(&mut self.values[i], step.value),
            });
            self.go(step.widget);
        }
    }
}

impl Session {
    pub(super) fn pending(&self) -> bool {
        self.draft.as_ref().is_some_and(Draft::changed)
    }
    pub(super) fn can_undo(&self, redo: bool) -> bool {
        self.job.is_none()
            && self.draft.as_ref().is_some_and(|d| {
                if redo {
                    !d.redo.is_empty()
                } else {
                    !d.undo.is_empty()
                }
            })
    }
    pub(super) fn undo(&mut self, redo: bool) {
        if self.can_undo(redo)
            && let Some(d) = &mut self.draft
        {
            d.undo(redo);
            self.error = None;
        }
    }
    pub(super) fn status(&self) -> String {
        if let Some(d) = &self.draft {
            let skip = d.form.skipped();
            let details = if skip > 0 {
                format!("  ·  {skip} 个字段只读")
            } else {
                String::new()
            };
            format!(
                "填写表单  {} / {}   ·   Tab 下一项   Shift + Tab 上一项{details}",
                d.active + 1,
                d.form.widgets().len()
            )
        } else {
            "正在检查表单…".into()
        }
    }

    fn save(&mut self) -> Result<()> {
        let d = self.draft.as_ref().context("表单未就绪")?;
        let form = d.form.clone();
        let values = d.values.clone();
        self.job = Some(
            std::thread::Builder::new()
                .name("pdf-form-save".into())
                .spawn(move || form.prepare(&values).map(Done::Written))?,
        );
        self.error = None;
        Ok(())
    }
}

pub(super) fn start(ctx: &CanvasContext, d: &Pdf, v: &mut View) -> Result<()> {
    v.pdf.check_placement()?;
    let input = d.form_input()?;
    let job = std::thread::Builder::new()
        .name("pdf-form-read".into())
        .spawn(move || input.read().map(Done::Read))?;
    v.pdf.editor.disable();
    v.pdf.pages.reset();
    v.pdf.selection = Default::default();
    v.pdf.adding = false;
    v.pdf.notes = false;
    v.pdf.form = Some(Session {
        job: Some(job),
        draft: None,
        error: None,
        discard: false,
    });
    ctx.memory_mut(|m| m.stop_text_input());
    ctx.request_repaint();
    Ok(())
}

fn applied(v: &mut View) {
    v.pdf.form = None;
    v.rendered.clear();
    v.edit();
    v.message("已填写表单，可继续编辑或保存到 PDF");
}

// Save, Save As, printing and tab close must all see the same values.
pub(super) fn commit(d: &mut Pdf, v: &mut View) -> Result<()> {
    let Some(session) = v.pdf.form.as_ref() else {
        return Ok(());
    };
    ensure!(session.job.is_none(), "正在处理表单，请稍后重试");
    if session.pending() {
        let draft = session.draft.as_ref().context("表单未就绪")?;
        draft.form.prepare(&draft.values)?.apply(d)?;
        applied(v);
    } else {
        v.pdf.form = None;
    }
    Ok(())
}

fn leave(ctx: &CanvasContext, v: &mut View) {
    v.pdf.form = None;
    ctx.memory_mut(|m| m.stop_text_input());
    ctx.request_repaint();
}

pub(super) fn toolbar(ui: &mut Pane, v: &mut View) {
    let Some(s) = v.pdf.form.as_mut() else { return };
    if s.job.is_some() {
        ui.label(
            Caption::new(if s.draft.is_some() {
                "正在验证表单…"
            } else {
                "正在读取表单…"
            })
            .size(13.)
            .color(SUB),
        );
        if s.draft.is_none() && action(ui, None, "取消", false) {
            leave(ui.ctx(), v);
        }
        return;
    }
    let Some(d) = s.draft.as_mut() else { return };
    if action(ui, Some(Icon::Check), "完成填写", true) {
        if d.changed() {
            ui.memory_mut(|m| m.stop_text_input());
            if let Err(e) = s.save() {
                s.error = Some(e.to_string());
            }
            ui.ctx().request_repaint();
        } else {
            leave(ui.ctx(), v);
        }
        return;
    }
    if action(ui, None, "取消", false) {
        if d.changed() {
            s.discard = true;
        } else {
            leave(ui.ctx(), v);
        }
        return;
    }
    sep(ui);
    if button(ui, Icon::Left, "上一项   Shift + Tab", false, true) {
        d.advance(true);
    }
    ui.label(Caption::new(format!("{} / {}", d.active + 1, d.form.widgets().len())).size(13.));
    if button(ui, Icon::Right, "下一项   Tab", false, true) {
        d.advance(false);
    }
    if ui.clip_rect().width() > 820. {
        sep(ui);
        ui.label(
            Caption::new("点击蓝色区域填写，Tab 切换")
                .size(13.)
                .color(SUB),
        );
    }
}

fn entry(ui: &mut Pane, area: &mut Rect, draft: &mut Draft) -> bool {
    let form = draft.form.clone();
    let w = &form.widgets()[draft.active];
    let field = &form.fields()[w.field];
    let multiline = matches!(
        field.kind,
        FormKind::Text {
            multiline: true,
            ..
        }
    );
    let h = if multiline { 70. } else { 44. };
    let r = Rect::from_min_size(area.min, vec2(area.width(), h));
    area.min.y = r.bottom();
    ui.painter().rect_filled(r, 0, WHITE);
    line(ui.painter(), r.left_bottom(), r.right_bottom(), LINE);
    let mut u = strip(ui, r.shrink2(vec2(12., 2.)), "form-entry");
    let title = if field.required {
        format!("{} *", field.name)
    } else {
        field.name.clone()
    };
    u.label(
        Caption::new(truncate(&title, 18))
            .font(heavy(13.))
            .color(INK),
    )
    .on_hover_text(title);
    u.add_space(9.);
    let focus = std::mem::take(&mut draft.focus);
    let mut changed = false;
    match (&field.kind, &draft.values[w.field]) {
        (FormKind::Text { max_len, .. }, FormValue::Text(s)) => {
            let mut text = s.clone();
            let id = u.id().with(("pdf-fill-text", w.field));
            if focus {
                edit::focus(&mut u, id, 0, text.chars().count());
                u.ctx().request_repaint();
            }
            let width = (u.available_width() - 96.).clamp(90., 640.);
            let input = if multiline {
                TextField::multiline(&mut text).desired_rows(3)
            } else {
                TextField::singleline(&mut text)
            };
            let out = input
                .id(id)
                .font(font(14.))
                .margin(Margin::symmetric(7, 4))
                .min_size(vec2(width, 30.))
                .desired_width(width - 14.)
                .vertical_align(if multiline { Align::Min } else { Align::Center })
                .hint_text(if multiline {
                    "输入多行文字"
                } else {
                    "输入文字"
                })
                .show(&mut u);
            menus::text(&out, &text);
            let len = text.encode_utf16().count();
            if *max_len < 16384 || len > *max_len {
                u.label(
                    Caption::new(format!("{len}/{max_len}"))
                        .size(12.)
                        .color(if len > *max_len { RED } else { SUB }),
                );
            }
            if out.response.changed() {
                draft.set(FormValue::Text(text));
                changed = true;
            }
        }
        (FormKind::Dropdown(options), FormValue::Selected(selected)) => {
            if focus {
                u.memory_mut(|m| m.stop_text_input());
            }
            let selected = *selected;
            let title = selected.map_or("请选择", |i| options[i].as_str());
            let mut choice = None;
            edit::dropdown_width(&mut u, &truncate(title, 30), 280., |m| {
                Scroller::vertical()
                    .id_salt(("form-options", w.field))
                    .max_height(260.)
                    .show_rows(m, 28., options.len(), |m, range| {
                        for i in range {
                            if m.selectable_label(selected == Some(i), truncate(&options[i], 30))
                                .on_hover_text(&options[i])
                                .clicked()
                            {
                                choice = Some(i);
                            }
                        }
                    });
            });
            if let Some(i) = choice {
                draft.set(FormValue::Selected(Some(i)));
                u.close();
                changed = true;
            }
        }
        (_, FormValue::Selected(option)) => {
            if focus {
                u.memory_mut(|m| m.stop_text_input());
            }
            let checked = *option == Some(w.option);
            let label = if checked { "已选中" } else { "选中此项" };
            if action(&mut u, checked.then_some(Icon::Check), label, checked)
                || u.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Space))
            {
                draft.hit(draft.active);
                changed = true;
            }
            u.label(Caption::new("空格键选择").size(12.).color(SUB));
        }
        _ => {}
    }
    changed
}

pub(super) fn panel(ui: &mut Pane, d: &mut Pdf, v: &mut View, area: &mut Rect) {
    let Some(mut session) = v.pdf.form.take() else {
        return;
    };
    let ctx = ui.ctx();
    if session.job.as_ref().is_some_and(JoinHandle::is_finished) {
        let result = session
            .job
            .take()
            .unwrap()
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("表单任务中断，已保留原稿")));
        match result {
            Ok(Done::Read(model)) => session.draft = Some(Draft::new(model, v.index)),
            Ok(Done::Written(revision)) => match revision.apply(d) {
                Ok(()) => {
                    applied(v);
                    ctx.request_repaint();
                    return;
                }
                Err(e) => session.error = Some(format!("{e:#}")),
            },
            Err(e) if session.draft.is_none() => {
                v.message(format!("{e:#}"));
                ctx.request_repaint();
                return;
            }
            Err(e) => session.error = Some(format!("{e:#}")),
        }
    }
    if session.job.is_some() {
        ctx.request_repaint_after(Duration::from_millis(45));
    } else if let Some(draft) = &mut session.draft {
        if ui.is_enabled() && !session.discard && !Popup::is_any_open(ctx) && !v.find.focused(ctx) {
            let key = |mods, k| ui.input_mut(|i| i.consume_key(mods, k));
            if key(Modifiers::NONE, Key::Escape) {
                if !draft.changed() {
                    leave(ctx, v);
                    return;
                }
                session.discard = true;
            } else if key(Modifiers::SHIFT, Key::Tab) {
                draft.advance(true);
            } else if key(Modifiers::NONE, Key::Tab) {
                draft.advance(false);
            }
        }
        if session.discard {
            let mut discard = false;
            let mut stay = false;
            let dialog = Modal::new(Id::new("pdf-form-discard"))
                .frame(Frame::new().corner_radius(10).inner_margin(20).fill(WHITE))
                .show(ctx, |u| {
                    u.set_width(280.);
                    u.label(Caption::new("放弃本次填写的内容？").font(heavy(16.)));
                    u.add_space(8.);
                    u.horizontal(|u| {
                        stay = action(u, None, "继续填写", true);
                        discard = action(u, None, "放弃修改", false);
                    });
                });
            if discard {
                leave(ctx, v);
                return;
            }
            if stay || dialog.should_close() {
                session.discard = false;
            }
        }
        if draft.reveal {
            let page = draft.form.widgets()[draft.active].page;
            if page != v.index {
                v.goto(page);
            }
        }
        if entry(ui, area, draft) {
            session.error = None;
        }
        if let Some(err) = &session.error {
            let r = Rect::from_min_size(area.min, vec2(area.width(), 25.));
            area.min.y = r.bottom();
            let mut row = strip(ui, r.shrink2(vec2(12., 0.)), "form-error");
            row.label(Caption::new(truncate(err, 64)).color(RED).size(13.))
                .on_hover_text(err);
        }
    }
    v.pdf.form = Some(session);
}

pub(super) fn paint(ui: &mut Pane, paper: Rect, v: &mut View) {
    let Some(session) = v.pdf.form.as_mut() else {
        return;
    };
    let Some(draft) = session.draft.as_mut() else {
        return;
    };
    let list = draft.form.widgets();
    let first = list.partition_point(|w| w.page < v.index);
    let mut click = None;
    for (i, w) in list
        .iter()
        .enumerate()
        .skip(first)
        .take_while(|(_, w)| w.page == v.index)
    {
        let [x, y, width, height] = w.rect;
        let rect = Rect::from_min_size(
            paper.min + vec2(x, y) * v.zoom,
            vec2(width, height) * v.zoom,
        )
        .intersect(paper);
        let active = i == draft.active;
        if active && std::mem::take(&mut draft.reveal) {
            ui.scroll_to_rect(rect.expand(14.), None);
        }
        if !ui.is_rect_visible(rect) {
            continue;
        }
        let field = &draft.form.fields()[w.field];
        let value = &draft.values[w.field];
        let text = match (&field.kind, value) {
            (FormKind::Text { .. }, FormValue::Text(s)) => Some(s.as_str()),
            (FormKind::Dropdown(options), FormValue::Selected(Some(n))) => {
                Some(options[*n].as_str())
            }
            _ => None,
        };
        let hit = ui.interact(rect, ui.id().with(("form-widget", i)), Interaction::click());
        if session.job.is_none() && !session.discard {
            hit.on_hover_cursor(if matches!(field.kind, FormKind::Text { .. }) {
                Cursor::Text
            } else {
                Cursor::PointingHand
            })
            .on_hover_text(&field.name);
            if hit.clicked() {
                click = Some(i);
            }
        }
        let fill = rgb(0x397CC8);
        let p = ui.painter().with_clip_rect(rect);
        // This overlay covers the original field on white PDF paper.
        let text_color = rgb(0x20292c);
        let accent = rgb(0x087a68);
        p.rect_filled(rect, 1, PAPER);
        p.rect_filled(
            rect,
            1,
            fill.fade(if hit.hovered() || active { 0.15 } else { 0.07 }),
        );
        if let Some(s) = text {
            let size = (12. * v.zoom).min(rect.height() * 0.75).max(1.);
            let multiline = matches!(
                field.kind,
                FormKind::Text {
                    multiline: true,
                    ..
                }
            );
            if multiline {
                let layout = p.layout(
                    s.to_owned(),
                    font(size),
                    text_color,
                    (rect.width() - 6.).max(1.),
                );
                p.paragraph(rect.min + vec2(3., 2.), layout);
            } else {
                label(
                    &p,
                    rect.left_center() + vec2(3., 0.),
                    Align2::LEFT_CENTER,
                    s,
                    font(size),
                    text_color,
                );
            }
        } else if matches!(value,FormValue::Selected(Some(n)) if *n==w.option) {
            let side = rect.width().min(rect.height());
            if field.kind == FormKind::Radio {
                p.circle_filled(rect.center(), side * 0.31, accent);
            } else {
                on_center(&p, Icon::Check, rect.center(), side, accent);
            }
        }
        ui.painter().rect_stroke(
            rect,
            2,
            Stroke::new(
                if active { 2. } else { 1. },
                if active { accent } else { fill },
            ),
            StrokeKind::Inside,
        );
    }
    if let Some(i) = click {
        draft.hit(i);
        session.error = None;
        ui.ctx().request_repaint();
    }
}
