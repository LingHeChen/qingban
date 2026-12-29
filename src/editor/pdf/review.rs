//! The review panel owns only a selection and uncommitted input. Creation,
//! changing a comment and deletion each go through one PDF transaction.
use super::*;
use qingban::pdf_edit::{Review, ReviewKind, ReviewList, ReviewValue};

mod list;

#[derive(Default)]
pub(super) struct Panel {
    pub(super) compose: bool,
    list: list::List,
    draft: Option<Draft>,
    reveal: bool,
    new_color: Option<u32>,
}

struct Draft {
    source: Review,
    value: ReviewValue,
    past: Vec<ReviewValue>,
    future: Vec<ReviewValue>,
    focus: bool,
}

impl Draft {
    fn changed(&self) -> bool {
        self.source.value != self.value
    }
    fn record(&mut self, before: ReviewValue) {
        if before != self.value {
            if self.past.len() == 24 {
                self.past.remove(1);
            }
            self.past.push(before);
            self.future.clear();
        }
    }
}

impl Panel {
    pub(super) fn needs_canvas(&self) -> bool {
        self.compose
            || self
                .draft
                .as_ref()
                .is_some_and(|draft| draft.source.writable)
    }
    pub(super) fn start(&mut self) {
        self.compose = true;
        self.draft = None;
        self.new_color = None;
    }
    pub(super) fn invalidate(&mut self) {
        self.list.invalidate();
        self.reset_selection();
    }
    pub(super) fn reset_selection(&mut self) {
        if !self.dirty() {
            self.draft = None;
            self.reveal = false;
        }
    }
    pub(super) fn count(&self, page: usize) -> Option<usize> {
        self.list.page_rows(page).map(<[Review]>::len)
    }
    pub(super) fn dirty(&self) -> bool {
        self.draft.as_ref().is_some_and(Draft::changed)
    }
    pub(super) fn can_undo(&self, redo: bool) -> Option<bool> {
        let draft = self.draft.as_ref()?;
        let available = if redo {
            !draft.future.is_empty()
        } else {
            !draft.past.is_empty()
        };
        (available || draft.changed()).then_some(available)
    }
    pub(super) fn undo(&mut self, redo: bool) -> bool {
        let Some(draft) = self.draft.as_mut() else {
            return false;
        };
        let (from, to) = if redo {
            (&mut draft.future, &mut draft.past)
        } else {
            (&mut draft.past, &mut draft.future)
        };
        if let Some(value) = from.pop() {
            to.push(std::mem::replace(&mut draft.value, value));
            true
        } else {
            draft.changed()
        }
    }
}

#[cfg(test)]
impl Tools {
    pub(in crate::editor) fn reviews_loaded(&self) -> bool {
        self.review.count(0).is_some()
    }
}

pub(super) fn close(v: &mut View) {
    if v.pdf.review.dirty() || v.pdf.has_note_input() {
        v.message("请先应用或取消当前批注");
        return;
    }
    v.pdf.notes = false;
    v.pdf.adding = false;
    v.pdf.focus = false;
    v.pdf.review.reset_selection();
}

fn select(v: &mut View, source: Review) {
    if v.index != source.page {
        v.goto(source.page);
    }
    v.pdf.selection = Default::default();
    v.pdf.review.reveal = true;
    v.pdf.review.draft = Some(Draft {
        value: source.value.clone(),
        source,
        past: vec![],
        future: vec![],
        focus: false,
    });
}

pub(super) fn commit(d: &mut Pdf, v: &mut View) -> Result<()> {
    if let Some(draft) = v.pdf.review.draft.as_ref()
        && draft.changed()
    {
        d.edit_review(&draft.source, Some(draft.value.clone()))?;
        v.pdf.review.draft = None;
        v.edit();
        v.rendered.clear();
    }
    Ok(())
}

pub(super) fn place(ui: &Pane, pt: Location, rect: Rect, d: &mut Pdf, v: &mut View) {
    let pdf = &mut v.pdf;
    if pdf.input.trim().is_empty() || !pdf.review.compose {
        pdf.adding = false;
        return;
    }
    let kind = if pdf.inline {
        ReviewKind::Text
    } else {
        ReviewKind::Note
    };
    let value = ReviewValue {
        text: pdf.input.clone(),
        color: pdf.review.new_color.unwrap_or(default_color(pdf.inline)),
        size: pdf.size,
    };
    let xy = (pt - rect.min) / rect.size();
    let [w, h] = d.pages[v.index].size();
    match d.add_review(v.index, [xy.x * w, xy.y * h], kind, value) {
        Ok(_) => {
            pdf.input.clear();
            pdf.review.compose = false;
            pdf.adding = false;
            pdf.review.list.reset_filter();
            v.rendered.clear();
            v.edit();
        }
        Err(e) => {
            pdf.adding = false;
            v.message(format!("{e:#}"));
        }
    }
    ui.ctx().request_repaint();
}

fn area(rect: Rect, [w, h]: [f32; 2], [x, y, rw, rh]: [f32; 4]) -> Rect {
    let scale = rect.size() / vec2(w, h);
    Rect::from_min_size(rect.min + vec2(x, y) * scale, vec2(rw, rh) * scale)
}

pub(super) fn interact(ui: &Pane, resp: &Hit, rect: Rect, d: &Pdf, v: &mut View) -> bool {
    if v.pdf.review.compose {
        return false;
    }
    let size = d.pages[v.index].size();
    if let Some(draft) = &v.pdf.review.draft
        && draft.source.page == v.index
        && let Some(bounds) = draft.source.rect
    {
        let r = area(rect, size, bounds).expand(3.);
        frame(ui.painter(), r, 3, GREEN.fade(0.06), GREEN);
        if std::mem::take(&mut v.pdf.review.reveal) {
            ui.scroll_to_rect(r.expand(18.), Some(Align::Center));
        }
    }
    if !v.pdf.review.dirty()
        && resp.clicked()
        && let Some(pt) = resp.interact_pointer_pos()
        && let Some(rows) = v.pdf.review.list.page_rows(v.index)
        && let Some(row) = rows.iter().rev().find(|a| {
            a.rect
                .is_some_and(|r| area(rect, size, r).expand(2.).contains(pt))
        })
    {
        select(v, row.clone());
        ui.ctx().request_repaint();
        return true;
    }
    false
}

fn default_color(inline: bool) -> u32 {
    if inline { 0x133931 } else { 0xf9c45d }
}

fn colors(ui: &mut Pane, color: &mut u32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.;
        for (ink, title) in [
            (0xf9c45d, "黄色"),
            (0xdc534a, "红色"),
            (0xc94283, "玫红"),
            (0x815ec6, "紫色"),
            (0x3472ce, "蓝色"),
            (0x078572, "绿色"),
            (0x133931, "墨绿"),
            (0x222629, "黑色"),
        ] {
            let (r, hit) = ui.allocate_exact_size(vec2(22., 29.), Interaction::click());
            let p = ui.painter();
            p.circle_filled(r.center(), 7.4, rgb(ink));
            if *color == ink || hit.hovered() {
                p.circle_stroke(
                    r.center(),
                    10.,
                    Stroke::new(1.4, if *color == ink { GREEN } else { LIGHT }),
                );
            }
            if hit
                .on_hover_cursor(Cursor::PointingHand)
                .on_hover_text(title)
                .clicked()
            {
                *color = ink;
            }
        }
    });
}

fn field(ui: &mut Pane, text: &mut String, focus: &mut bool, hint: &str) {
    let max = (ui.max_rect().height() - 216.).clamp(62., 186.);
    Scroller::vertical()
        .max_height(max)
        .id_salt("review-input")
        .show(ui, |ui| {
            let id = ui.id().with("text");
            if std::mem::take(focus) {
                edit::focus(ui, id, 0, text.chars().count());
            }
            let out = TextField::multiline(text)
                .id(id)
                .desired_rows(4)
                .char_limit(65536)
                .hint_text(hint)
                .margin(7)
                .show(ui);
            menus::text(&out, text);
        });
}

fn font_size(ui: &mut Pane, size: &mut f32) {
    ui.add(
        DragValue::new(size)
            .range(8.0..=96.0)
            .speed(0.25)
            .suffix(" pt"),
    );
}

enum Action {
    New,
    Close,
    Back,
    Apply,
    Remove,
    Pick(Review),
    Locate,
}

fn composer(ui: &mut Pane, pdf: &mut Tools) -> Option<Action> {
    let mut cmd = None;
    let old = pdf.inline;
    ui.horizontal(|ui| {
        ui.selectable_value(&mut pdf.inline, false, "便签");
        ui.selectable_value(&mut pdf.inline, true, "文字");
        if pdf.inline {
            font_size(ui, &mut pdf.size);
        }
    });
    if old != pdf.inline {
        pdf.review.new_color = None;
    }
    field(
        ui,
        &mut pdf.input,
        &mut pdf.focus,
        if pdf.inline {
            "输入要写在页面上的文字"
        } else {
            "输入便签内容"
        },
    );
    let color = pdf
        .review
        .new_color
        .get_or_insert(default_color(pdf.inline));
    colors(ui, color);
    let valid = !pdf.input.trim().is_empty();
    if !valid {
        pdf.adding = false;
    }
    ui.horizontal(|ui| {
        ui.add_enabled_ui(valid, |ui| {
            if action(
                ui,
                None,
                if pdf.adding {
                    "取消放置"
                } else {
                    "放到页面上"
                },
                true,
            ) {
                pdf.adding = !pdf.adding;
            }
        });
        if action(ui, None, "取消", false) {
            cmd = Some(Action::Back);
        }
    });
    if pdf.adding {
        ui.label(Caption::new("点击页面选择批注位置").size(13.).color(GREEN));
    }
    cmd
}

fn detail(ui: &mut Pane, draft: &mut Draft) -> Option<Action> {
    let mut cmd = None;
    let source = &draft.source;
    let before = draft.value.clone();
    ui.horizontal(|ui| {
        let page = format!("第 {} 页", source.page + 1);
        if ui
            .add(Button::new(Caption::new(page).size(13.).color(GREEN)).frame(false))
            .on_hover_text("定位批注")
            .clicked()
        {
            cmd = Some(Action::Locate);
        }
        ui.label(Caption::new(list::name(source.kind)).font(heavy(14.)));
        if source.kind == ReviewKind::Text && source.writable {
            font_size(ui, &mut draft.value.size);
        }
    });
    if !source.writable {
        let author = if source.author.is_empty() {
            "未署名".to_string()
        } else {
            truncate(&source.author, 12)
        };
        ui.label(
            Caption::new(format!("{author}  ·  只读"))
                .color(SUB)
                .size(13.),
        );
        ui.separator();
        Scroller::vertical()
            .max_height((ui.max_rect().height() - 192.).max(65.))
            .show(ui, |ui| {
                let text = &source.value.text;
                ui.add(
                    Label::new(if text.trim().is_empty() {
                        "此批注没有文字说明"
                    } else {
                        text.as_str()
                    })
                    .wrap(),
                );
            });
        ui.add_space(6.);
        if action(ui, None, "返回列表", false) {
            cmd = Some(Action::Back);
        }
        return cmd;
    }
    field(ui, &mut draft.value.text, &mut draft.focus, "添加批注说明");
    colors(ui, &mut draft.value.color);
    draft.record(before);
    ui.horizontal(|ui| {
        if action(ui, None, "应用", true) {
            cmd = Some(Action::Apply);
        }
        if action(ui, None, "取消", false) {
            cmd = Some(Action::Back);
        }
        if ui
            .add(Button::new(Caption::new("删除批注").size(13.).color(RED)).frame(false))
            .clicked()
        {
            cmd = Some(Action::Remove);
        }
    });
    cmd
}

pub(super) fn show(ui: &mut Pane, d: &mut Pdf, v: &mut View, area: &mut Rect) {
    let width = if area.width() < 740. { 246. } else { 280. };
    let r = Rect::from_min_max(area.right_top() - vec2(width, 0.), area.max);
    area.max.x = r.left();
    ui.painter().rect_filled(r, 0, WHITE);
    line(ui.painter(), r.left_top(), r.left_bottom(), LINE);
    let mut u = sub(ui, r.shrink2(vec2(12., 10.)), "review-panel");
    u.spacing_mut().item_spacing = vec2(5., 6.);
    let pdf = &mut v.pdf;
    let detail_active = pdf.review.draft.is_some();
    let creating = pdf.review.compose;
    let mut cmd = None;
    u.horizontal(|ui| {
        if (creating || detail_active) && tool(ui, Icon::Left, "返回批注列表") {
            if !pdf.has_note_input() && !pdf.review.dirty() {
                cmd = Some(Action::Back);
            } else {
                cmd = Some(Action::Close);
            }
        }
        ui.label(
            Caption::new(if creating {
                "添加批注"
            } else if detail_active {
                "批注详情"
            } else {
                "批注列表"
            })
            .font(heavy(15.)),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if tool(ui, Icon::Close, "收起批注") {
                cmd = Some(Action::Close);
            }
            if !creating
                && !detail_active
                && d.edit_available()
                && d.pages[v.index].copyable()
                && ui
                    .add(Button::new(Caption::new("添加便签").color(GREEN).size(13.)).frame(false))
                    .clicked()
            {
                cmd = Some(Action::New);
            }
        });
    });
    u.separator();
    let body = if creating {
        composer(&mut u, pdf)
    } else if let Some(draft) = &mut pdf.review.draft {
        detail(&mut u, draft)
    } else {
        pdf.review.list.show(&mut u, d, v.index).map(Action::Pick)
    };
    let Some(cmd) = cmd.or(body) else {
        return;
    };
    u.memory_mut(|m| m.stop_text_input());
    match cmd {
        Action::New => match check_editable(d) {
            Ok(()) => v.pdf.start_note(false),
            Err(e) => v.message(e.to_string()),
        },
        Action::Close => close(v),
        Action::Back => {
            pdf.review.draft = None;
            pdf.review.compose = false;
            pdf.input.clear();
            pdf.adding = false;
        }
        Action::Apply => match commit(d, v) {
            Ok(()) => v.pdf.review.reset_selection(),
            Err(e) => v.message(format!("{e:#}")),
        },
        Action::Remove => {
            let Some(draft) = &pdf.review.draft else {
                return;
            };
            match d.edit_review(&draft.source, None) {
                Ok(_) => {
                    pdf.review.draft = None;
                    v.edit();
                    v.rendered.clear();
                }
                Err(e) => v.message(format!("{e:#}")),
            }
        }
        Action::Pick(item) => select(v, item),
        Action::Locate => {
            if let Some(draft) = &pdf.review.draft {
                let index = draft.source.page;
                let selection = pdf.review.draft.take();
                if index != v.index {
                    v.goto(index);
                }
                v.pdf.review.draft = selection;
                v.pdf.review.reveal = true;
            }
        }
    }
    ui.ctx().request_repaint();
}
