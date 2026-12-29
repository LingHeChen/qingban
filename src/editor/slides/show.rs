//! Presentation-only state. Never put transport, page number entry or blackout
//! into the document, the undo stack or the saved PPTX.
use super::*;
use animation::{Clock, Sample};
use qingban::office::slides::Jump;
use transition::Outgoing;
mod ink;
mod overview;

pub(super) fn button_width(narrow: bool) -> f32 {
    if narrow { 60. } else { 94. }
}

/// Keep one-click playback available at small widths. The extra options and
/// keyboard hints live here so they never need to obscure the projected page.
pub(super) fn button(ui: &mut Pane, d: &Deck, v: &mut View, narrow: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(button_width(narrow), 31.), Interaction::hover());
    let split = rect.right() - 26.;
    let play = hit(
        ui,
        Rect::from_min_max(rect.min, pos2(split, rect.bottom())),
        "present",
    );
    let menu = hit(
        ui,
        Rect::from_min_max(pos2(split, rect.top()), rect.max),
        "present-menu",
    );
    let painter = ui.painter();
    let fill = if play.hovered() { rgb(0x006654) } else { GREEN };
    painter.rect_filled(rect, 6, fill);
    if menu.hovered() {
        painter.rect_filled(menu.rect.shrink(2.), 5, PAPER.fade(0.16));
    }
    line(
        painter,
        pos2(split, rect.top() + 7.),
        pos2(split, rect.bottom() - 7.),
        PAPER.fade(0.36),
    );
    on_center(
        painter,
        Icon::PlaySolid,
        rect.left_center() + vec2(17., 0.),
        16.,
        PAPER,
    );
    if !narrow {
        label(
            painter,
            rect.left_center() + vec2(29., 0.),
            Align2::LEFT_CENTER,
            "放映",
            font(13.5),
            PAPER,
        );
    }
    on_center(painter, Icon::Down, menu.rect.center(), 14., PAPER);
    let start = play
        .on_hover_cursor(Cursor::PointingHand)
        .on_hover_text("从此页放映   F5")
        .clicked();
    menu.on_hover_cursor(Cursor::PointingHand)
        .on_hover_text("放映选项");
    menu.dropdown_menu(|u| {
        u.set_min_width(256.);
        u.spacing_mut().interact_size.y = 30.;
        if menus::item(u, "从头放映", "", true) {
            v.goto(d.slides.iter().position(|s| !s.scene.hidden).unwrap_or(0));
            v.start_presentation(u.ctx(), false);
        }
        if menus::item(u, "从此页放映", "F5", true) {
            v.start_presentation(u.ctx(), false);
        }
        if menus::item(u, "在窗口中放映", "⇧ F5", true) {
            v.start_presentation(u.ctx(), true);
        }
        if menus::item(u, "演讲者视图", "放映时按 P", true) {
            v.start_presentation(u.ctx(), true);
            v.presentation.as_mut().unwrap().speaker = true;
        }
        if menus::item(u, "自定义放映", "", true) {
            custom::open(v, d);
        }
        if menus::item(u, "幻灯片总览", "放映时按 G", true) {
            v.start_presentation(u.ctx(), false);
            v.presentation.as_mut().unwrap().start_overview = true;
        }
        if menus::item(u, "用画笔放映", "放映时按 I", true) {
            v.start_presentation(u.ctx(), false);
            v.presentation.as_mut().unwrap().start_pen = true;
        }
        if menus::item(u, "切换、动画和备注", "", true) {
            v.inspector.open();
        }
        u.separator();
        u.checkbox(&mut v.reduce_motion, "减少动态效果");
        u.checkbox(&mut v.manual_slides, "仅手动翻页");
        u.checkbox(&mut v.media.edge_controls, "移至底部显示媒体控制条");
        u.separator();
        shortcut_row(u, [("C", "控制条"), ("K", "播放 / 暂停"), ("M", "静音")]);
        shortcut_row(u, [("J", "后退 5 秒"), ("L", "前进 5 秒"), ("B", "黑屏")]);
        u.label(
            Caption::new("画笔仅在本次放映中保留，按 E 清除本页。")
                .size(12.)
                .color(SUB),
        );
        u.add_space(4.);
    });
    if start || ui.is_enabled() && ui.input(|i| i.key_pressed(Key::F5)) {
        v.start_presentation(ui.ctx(), ui.input(|i| i.modifiers.shift));
    }
}

fn shortcut_row(ui: &mut Pane, keys: [(&str, &str); 3]) {
    let (row, _) = ui.allocate_exact_size(vec2(256., 25.), Interaction::hover());
    let p = ui.painter();
    for (x, (key, title)) in [16., 104., 202.].into_iter().zip(keys) {
        let center = row.left_center() + vec2(x, 0.);
        frame(
            p,
            Rect::from_center_size(center, vec2(19., 18.)),
            4,
            PALE,
            LINE,
        );
        label(p, center, Align2::CENTER_CENTER, key, heavy(11.), TEXT);
        label(
            p,
            center + vec2(15., 0.),
            Align2::LEFT_CENTER,
            title,
            font(12.),
            TEXT,
        );
    }
}

#[derive(Clone, Copy)]
pub(super) struct Laser {
    pub point: Delta,
    pub moved: f64,
    pub opacity: f32,
}

#[derive(Default)]
pub(in crate::editor) struct Presentation {
    entered_fullscreen: bool,
    pub(in crate::editor) black: bool,
    start_overview: bool,
    start_pen: bool,
    overview: Option<overview::Overview>,
    pub(super) pen: ink::Pen,
    digits: String,
    expires: f64,
    error: Option<String>,
    external: Option<url::Url>,
    page: Option<usize>,
    // Keep the editor, media and animation keyed by the real slide. Only
    // navigation / speaker controls address a slot in the custom sequence.
    route: Option<Vec<usize>>,
    cursor: usize,
    pub(super) return_panel: Option<Box<custom::Panel>>,
    previous: Option<usize>,
    pub(in crate::editor) revision: u64,
    pub(in crate::editor) speaker: bool,
    pub(super) private_target: Option<usize>,
    /// The audience clock owns the fade. Both windows draw its current result.
    pub(super) laser: Option<Laser>,
    pub(super) clock: Clock,
    pub(super) triggers: HashMap<u32, Clock>,
    pub(super) outgoing: Option<Outgoing>,
    paused_at: f64,
    offset: f64,
    pub(super) began: f64,
}

impl View {
    pub(super) fn start_custom_presentation(
        &mut self,
        ctx: &CanvasContext,
        d: &Deck,
        id: u32,
        speaker: bool,
    ) -> bool {
        let Some(mut pages) = d.custom_pages(id) else {
            self.message("放映方案引用了已移除的页面");
            return false;
        };
        pages.retain(|&i| !d.slides[i].scene.hidden);
        let Some(&first) = pages.first() else {
            self.message("此方案中的幻灯片全部隐藏，无法放映");
            return false;
        };
        self.goto(first);
        self.start_presentation(ctx, speaker);
        if let Some(show) = &mut self.presentation {
            show.route = Some(pages);
            show.speaker = speaker;
        }
        true
    }
    pub(super) fn start_presentation(&mut self, ctx: &CanvasContext, windowed: bool) {
        self.inspector.reset_preview();
        self.media.leave_page();
        self.editing = false;
        self.focus = None;
        let entered_fullscreen = !windowed && !ctx.input(|i| i.fullscreen);
        self.presentation = Some(Presentation {
            entered_fullscreen,
            began: ctx.input(|i| i.time.unwrap_or_default()),
            ..Default::default()
        });
        if entered_fullscreen {
            ctx.send(HostCommand::Fullscreen(true));
        }
    }

    pub(in crate::editor) fn end_presentation(&mut self, ctx: &CanvasContext) {
        self.media.leave_page();
        if let Some(show) = self.presentation.take() {
            if let Some(panel) = show.return_panel {
                self.inspector.custom = Some(panel);
            }
            if show.entered_fullscreen {
                ctx.send(HostCommand::Fullscreen(false));
            }
        }
        self.jump = true;
    }
}

impl Presentation {
    pub(super) fn position(&self, index: usize) -> usize {
        if self.route.is_some() {
            self.cursor
        } else {
            index
        }
    }
    pub(super) fn count(&self, d: &Deck) -> usize {
        self.route.as_ref().map_or(d.slides.len(), Vec::len)
    }
    pub(super) fn physical(&self, slot: usize) -> Option<usize> {
        self.route
            .as_ref()
            .map_or(Some(slot), |r| r.get(slot).copied())
    }
    pub(super) fn neighbor(&self, d: &Deck, index: usize, forward: bool) -> Option<usize> {
        let Some(route) = &self.route else {
            return neighbor(d, index, forward);
        };
        if forward {
            (self.cursor + 1 < route.len()).then_some(self.cursor + 1)
        } else {
            self.cursor.checked_sub(1)
        }
    }
    fn linked_slot(&self, index: usize) -> Option<usize> {
        let Some(route) = &self.route else {
            return Some(index);
        };
        // Repeated slides are distinct stops. Prefer the next occurrence.
        ((self.cursor + 1..route.len()).chain(0..=self.cursor)).find(|&i| route[i] == index)
    }
    pub(in crate::editor) fn trace(&self) -> String {
        format!(
            "step={} transition={} speaker={} triggers={} laser={}",
            self.clock.step,
            self.outgoing.is_some(),
            self.speaker,
            self.triggers.len(),
            self.laser.is_some()
        )
    }
    pub(in crate::editor) fn clear_page(&mut self) {
        self.external = None;
        self.digits.clear();
        self.error = None;
        self.black = false;
        self.pen.stop();
        self.laser = None;
        self.triggers.clear();
        self.page = None;
        self.outgoing = None;
        self.clock = Clock::default();
        self.revision = self.revision.wrapping_add(1);
    }

    fn warn(&mut self, reason: String, now: f64) {
        self.digits.clear();
        self.error = Some(reason);
        self.expires = now + 3.;
    }

    fn jump(&mut self, ui: &Pane, count: usize, now: f64) -> Option<usize> {
        if now >= self.expires {
            self.digits.clear();
            self.error = None;
        }
        let digit = ui.input(|i| {
            [
                Key::Num0,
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
            .position(|k| i.key_pressed(k))
        });
        if let Some(n) = digit {
            self.error = None;
            if self.digits.len() < 6 {
                self.digits.push((b'0' + n as u8) as char);
            }
            self.expires = now + 4.;
        }
        if ui.input(|i| i.key_pressed(Key::Backspace)) {
            self.digits.pop();
            self.expires = now + 4.;
        }
        if !self.digits.is_empty() && ui.input(|i| i.key_pressed(Key::Enter)) {
            let index = self.digits.parse::<usize>().unwrap_or_default();
            self.digits.clear();
            if (1..=count).contains(&index) {
                return Some(index - 1);
            }
            self.warn(format!("请输入 1 至 {count} 之间的页码"), now);
        }
        None
    }

    fn hint(&self, ui: &Pane, count: usize, now: f64) {
        let text = if !self.digits.is_empty() {
            format!(
                "跳至第 {} 页    /    共 {count} 页      ↵ 确认",
                self.digits
            )
        } else if let Some(error) = &self.error {
            error.clone()
        } else {
            return;
        };
        let r = ui.max_rect();
        let p = ui.painter();
        let g = p.layout(text, font(14.), PAPER, (r.width() - 72.).clamp(1., 560.));
        let banner = Rect::from_min_size(r.left_top() + vec2(18., 18.), g.size() + vec2(28., 20.));
        p.rect_filled(banner, 10, rgb(0x151c22).fade(0.95));
        p.paragraph(banner.min + vec2(14., 10.), g);
        ui.ctx()
            .request_repaint_after(Duration::from_secs_f64((self.expires - now).max(0.)));
    }
}

pub(super) fn neighbor(d: &Deck, index: usize, forward: bool) -> Option<usize> {
    if forward {
        (index + 1..d.slides.len()).find(|&j| !d.slides[j].scene.hidden)
    } else {
        (0..index).rev().find(|&j| !d.slides[j].scene.hidden)
    }
}

fn schedule(ctx: &CanvasContext, delay: f64) {
    ctx.request_repaint_after(Duration::from_secs_f64(delay.clamp(0.001, 86400.)));
}

impl Presentation {
    pub(super) fn in_overview(&self) -> bool {
        self.overview.is_some()
    }
    pub(super) fn time(&self, raw: f64) -> f64 {
        if self.black || self.external.is_some() || self.in_overview() {
            self.paused_at - self.offset
        } else {
            raw - self.offset
        }
    }
    pub(super) fn sample(&self, slide: &Slide, now: f64) -> Sample {
        Sample::at(&slide.scene.animation, self.clock, &self.triggers, now)
    }
    fn enter(&mut self, d: &Deck, v: &View, now: f64, at_end: bool) {
        self.clear_page();
        self.page = Some(v.index);
        let anim = &d.slides[v.index].scene.animation;
        self.clock = Clock::new(now);
        if at_end {
            self.clock.step = anim.clicks();
        }
        if at_end || v.reduce_motion {
            self.clock.start -= anim.duration(self.clock.step);
        }
    }
    fn navigate(
        &mut self,
        d: &Deck,
        v: &mut View,
        slot: usize,
        now: f64,
        at_end: bool,
        animate: bool,
    ) {
        let Some(index) = self.physical(slot).filter(|i| *i < d.slides.len()) else {
            return;
        };
        let from = v.index;
        let old = self.position(from);
        if slot != old {
            self.previous = Some(old);
        }
        self.cursor = slot;
        let after = &d.slides[index];
        let duration = after.scene.transition.duration;
        let outgoing = if animate && from != index && !v.reduce_motion && duration > 0. {
            let before = &d.slides[from];
            Some(Outgoing::new(
                from,
                before,
                after,
                self.sample(before, now),
                now,
            ))
        } else {
            None
        };
        v.goto(index);
        self.enter(
            d,
            v,
            if outgoing.is_some() {
                now + duration
            } else {
                now
            },
            at_end,
        );
        self.outgoing = outgoing;
    }
    fn changed(&mut self, ctx: &CanvasContext) {
        self.laser = None;
        self.revision = self.revision.wrapping_add(1);
        ctx.request_repaint();
    }
    fn pointer(&mut self, ui: &Pane, page: Rect, raw: f64) {
        let Some(marker) = self.laser.as_mut() else {
            return;
        };
        let remaining = 1.2 - (raw - marker.moved).max(0.);
        if remaining <= 0. || !self.speaker {
            self.laser = None;
            return;
        }
        let opacity = (remaining / 0.24).min(1.) as f32;
        marker.opacity = opacity;
        let center = page.min + marker.point * page.size();
        let r = (page.height() * 0.008).clamp(4., 9.);
        let p = ui.painter().with_clip_rect(page);
        p.circle_filled(center, r * 2.4, rgb(0xff342b).fade(0.22 * opacity));
        p.circle_filled(center, r + 1.5, PAPER.fade(opacity));
        p.circle_filled(center, r, rgb(0xe52828).fade(opacity));
        schedule(
            ui.ctx(),
            if remaining > 0.24 {
                remaining - 0.24
            } else {
                0.016
            },
        );
    }
    fn frame(&mut self, ui: &mut Pane, d: &Deck, v: &mut View) -> bool {
        let r = ui.max_rect();
        ui.painter().rect_filled(r, 0, Ink::BLACK);
        let resp = ui.interact(r, ui.id().with("show"), Interaction::click());
        let enabled = ui.is_enabled() && self.external.is_none();
        let raw = ui.input(|i| i.time.unwrap_or_default());
        let ctx = ui.ctx().clone();
        let key = |k| enabled && ctx.input(|i| i.modifiers == Modifiers::NONE && i.key_pressed(k));
        if key(Key::Escape) && !self.in_overview() {
            if self.pen.active && !self.black {
                self.pen.stop();
                self.changed(&ctx);
            } else {
                return true;
            }
        }
        if key(Key::P) {
            self.speaker = !self.speaker;
            self.changed(&ctx);
        }
        if self.page != Some(v.index) {
            let now = self.time(raw);
            let duration = d.slides[v.index].scene.transition.duration;
            let opening = self.page.is_none() && !v.reduce_motion && duration > 0.;
            self.enter(d, v, now + if opening { duration } else { 0. }, false);
            if opening {
                self.outgoing = Some(Outgoing::opening(now));
            }
        }
        let count = self.count(d);
        let current = self.position(v.index);
        let close_overview = self.in_overview() && key(Key::G);
        if !self.black
            && !self.in_overview()
            && (std::mem::take(&mut self.start_overview) || key(Key::G))
        {
            if let Some(picker) = overview::Overview::new(d, current, self.route.as_deref()) {
                self.overview = Some(picker);
                self.pen.stop();
                self.paused_at = raw;
                self.digits.clear();
                self.error = None;
                v.media.blackout(true);
                self.changed(&ctx);
            } else {
                self.warn("没有可供总览的非隐藏页".into(), self.time(raw));
            }
        }
        if let Some(picker) = &mut self.overview {
            let to = self
                .private_target
                .take()
                .filter(|i| *i < count)
                .or_else(|| close_overview.then_some(current))
                .or_else(|| picker.draw(ui, d, v));
            if let Some(index) = to {
                self.overview = None;
                self.offset += (raw - self.paused_at).max(0.);
                if index != current {
                    self.navigate(d, v, index, self.time(raw), false, false);
                } else {
                    v.media.blackout(false);
                }
                self.changed(&ctx);
            }
            return false;
        }
        // The speaker has already confirmed a destination. The draft page
        // number never enters the audience event stream or hint banner.
        if let Some(index) = self.private_target.take().filter(|i| *i < count) {
            let black = self.black;
            self.navigate(d, v, index, self.time(raw), false, false);
            self.black = black;
            self.changed(&ctx);
        }
        if key(Key::B)
            || self.black
                && (resp.clicked()
                    || resp.secondary_clicked()
                    || key(Key::Space)
                    || key(Key::Enter))
        {
            if self.black {
                self.offset += (raw - self.paused_at).max(0.)
            } else {
                self.paused_at = raw;
            }
            self.black = !self.black;
            self.error = None;
            self.digits.clear();
            v.media.blackout(self.black);
            self.changed(&ctx);
            return false;
        }
        if self.black {
            return false;
        }
        if key(Key::I) || std::mem::take(&mut self.start_pen) {
            self.pen.toggle();
            self.digits.clear();
            self.error = None;
            self.changed(&ctx);
        }
        let now = self.time(raw);
        let submitting = !self.digits.is_empty() && now < self.expires && key(Key::Enter);
        if enabled
            && ui.input(|i| i.modifiers == Modifiers::NONE)
            && let Some(target) = self.jump(ui, count, now)
            && target != self.position(v.index)
        {
            self.navigate(d, v, target, now, false, false);
            return false;
        }
        let custom = self.route.is_some();
        let first = || {
            if custom {
                0
            } else {
                d.slides.iter().position(|s| !s.scene.hidden).unwrap_or(0)
            }
        };
        let last = || {
            if custom {
                return count - 1;
            }
            d.slides
                .iter()
                .rposition(|s| !s.scene.hidden)
                .unwrap_or(count - 1)
        };
        if key(Key::Home) || key(Key::End) {
            let target = if key(Key::Home) { first() } else { last() };
            self.navigate(d, v, target, now, false, false);
            return false;
        }
        let s = (r.width() / d.width).min(r.height() / d.height);
        let page = Rect::from_center_size(r.center(), vec2(d.width, d.height) * s);
        let slide = &d.slides[v.index];
        let transition = &slide.scene.transition;
        let anim = &slide.scene.animation;
        let turn = if enabled {
            ui.page_turn("ppt-show", r, true)
        } else {
            0
        };
        let next_key = key(Key::Space)
            || key(Key::Enter) && !submitting
            || key(Key::ArrowRight)
            || key(Key::ArrowDown)
            || turn > 0;
        let prev_key = key(Key::ArrowLeft) || key(Key::ArrowUp) || turn < 0;
        if let Some(old) = &self.outgoing {
            if now < self.clock.start {
                if next_key || resp.clicked() {
                    self.outgoing = None;
                    self.clock.start = now;
                    self.changed(&ctx);
                } else if prev_key || resp.secondary_clicked() {
                    if let Some(target) = old
                        .index
                        .and_then(|n| if custom { self.previous } else { Some(n) })
                    {
                        self.navigate(d, v, target, now, true, false);
                    } else {
                        self.outgoing = None;
                        self.clock.start = now;
                    }
                    self.changed(&ctx);
                    return false;
                } else if !key(Key::PageUp) && !key(Key::PageDown) {
                    let sample = self.sample(slide, now);
                    transition::draw(ui, d, v, page, old, &sample, now);
                    self.hint(ui, count, now);
                    schedule(&ctx, 0.016);
                    return false;
                } else {
                    self.outgoing = None;
                    self.clock.start = now;
                }
            } else {
                self.outgoing = None;
                self.changed(&ctx);
            }
            if (next_key || resp.clicked()) && self.clock.start == now {
                return false;
            }
        }
        for error in v.media.enter_page(d, v.index) {
            self.warn(error, now);
        }
        v.media.poll(&ctx);
        if let Some(reason) = v.media.error() {
            self.warn(reason, now);
        }
        let sample = self.sample(slide, now);
        if sample.active {
            schedule(&ctx, 0.016);
        } else if let Some(delay) = sample.next {
            schedule(&ctx, delay);
        }
        paint::slide(ui, page, d.width, slide, v, true, Some(&sample));
        self.pointer(ui, page, raw);
        if let Some(url) = &self.external {
            if links::confirm(&ctx, url) {
                self.external = None;
                self.offset += (raw - self.paused_at).max(0.);
                self.changed(&ctx);
            }
            return false;
        }
        let writing = self.pen.draw(ui, v.index, page, enabled);
        if enabled
            && ui.input(|i| {
                i.pointer.any_released() && writing
                    || i.key_pressed(Key::E)
                    || i.key_pressed(Key::Z)
            })
        {
            self.changed(&ctx);
        }
        let transport = writing || v.media.controls(ui, r, true);
        if !enabled {
            return false;
        }
        let pointer = ui
            .input(|i| i.pointer.interact_pos())
            .filter(|p| !writing && page.contains(*p));
        let hover =
            pointer.and_then(|p| target(slide, &sample, page, [0., 0., d.width, d.height], p));
        let media_hit = match hover {
            Some(Action::Media(j)) => Some(j),
            _ => None,
        };
        let trigger = match hover {
            Some(Action::Trigger(id)) => Some(id),
            _ => None,
        };
        if !transport && hover.is_some() {
            ctx.set_cursor_icon(Cursor::PointingHand);
        }
        let clicked = resp.clicked() && !transport;
        if clicked && let Some(Action::Link(link)) = hover {
            let target = match link {
                Jump::Part(_) | Jump::Slide(_) => {
                    d.link_index(link).and_then(|i| self.linked_slot(i))
                }
                Jump::Web(address) => {
                    if let Some(url) = links::web(address) {
                        self.external = Some(url);
                        self.paused_at = raw;
                    } else {
                        self.warn("不支持该网页地址".into(), now);
                    }
                    self.changed(&ctx);
                    return false;
                }
                Jump::First => Some(first()),
                Jump::Last => Some(last()),
                Jump::Next => self.neighbor(d, v.index, true),
                Jump::Previous => self.neighbor(d, v.index, false),
                Jump::Back => self.previous.filter(|i| *i < count),
                Jump::End => return true,
            };
            if let Some(to) = target {
                self.navigate(d, v, to, now, false, true);
            } else {
                self.warn("没有可跳转的页面".into(), now);
            }
            self.changed(&ctx);
            return false;
        }
        if clicked && let Some(id) = trigger {
            let track = &anim.triggers[&id];
            let c = self.triggers.entry(id).or_insert_with(|| Clock::new(now));
            if !c.advance(track, now) {
                *c = Clock::new(now);
                c.advance(track, now);
            }
            if v.reduce_motion {
                c.start = now - track[c.step].duration;
            }
            self.changed(&ctx);
        }
        let play = if clicked {
            media_hit
        } else if key(Key::K) {
            v.media.key.map(|(_, j)| j).or_else(|| {
                slide
                    .shapes
                    .iter()
                    .position(|o| !o.design.hidden && o.media.is_some())
            })
        } else {
            None
        };
        if let Some(j) = play
            && let Err(e) = v.media.activate(d, v.index, j)
        {
            self.warn(e.to_string(), now);
        }
        let plain_click = clicked && media_hit.is_none() && trigger.is_none();
        let mut forward = next_key || plain_click;
        let back = prev_key || resp.secondary_clicked() && !transport;
        if forward && self.clock.advance(&anim.steps, now) {
            if v.reduce_motion {
                self.clock.start = now - anim.duration(self.clock.step);
            }
            self.changed(&ctx);
            return false;
        }
        if back && self.clock.back(&anim.steps, now) {
            self.changed(&ctx);
            return false;
        }
        if plain_click || key(Key::Space) || key(Key::Enter) && !submitting {
            let (consumed, error) = v.media.page_click(d, v.index);
            if let Some(reason) = error {
                self.warn(reason, now);
            }
            if consumed || plain_click && !transition.on_click && !v.manual_slides {
                forward = false;
            }
        }
        if now >= self.expires {
            self.digits.clear();
            self.error = None;
        }
        if v.media.showing_error() {
            self.error = None;
        }
        self.hint(ui, count, now);
        if !v.manual_slides
            && !writing
            && self.clock.step >= anim.clicks()
            && let Some(after) = transition.after
        {
            let wait = after + anim.duration(self.clock.step) - self.clock.elapsed(now);
            if wait > 0. {
                schedule(&ctx, wait);
            } else if self.digits.is_empty() && !back && !key(Key::PageUp) && !submitting {
                forward = true;
            }
        }
        if forward || key(Key::PageDown) {
            let Some(index) = self.neighbor(d, v.index, true) else {
                // A swipe at the end should not accidentally close the show.
                return turn == 0;
            };
            self.navigate(d, v, index, now, false, !key(Key::PageDown));
        } else if (back || key(Key::PageUp))
            && let Some(index) = self.neighbor(d, v.index, false)
        {
            self.navigate(d, v, index, now, back, false);
        }
        false
    }
}

enum Action<'a> {
    Trigger(u32),
    Media(usize),
    Link(&'a Jump),
}
struct Pointer<'a> {
    slide: &'a Slide,
    sample: Option<&'a Sample>,
    page: Rect,
    pos: Location,
}
impl<'a> Pointer<'a> {
    fn find(
        &self,
        objects: &'a [Object],
        bounds: geometry::Box2,
        space: [f32; 4],
        top: bool,
    ) -> Option<Action<'a>> {
        for (j, obj) in objects.iter().enumerate().rev() {
            let d = &obj.design;
            if d.hidden {
                continue;
            }
            let trigger =
                self.sample.is_some() && self.slide.scene.animation.triggers.contains_key(&d.id);
            let media = top && obj.media.is_some();
            if !trigger && !media && d.jump.is_none() && d.group.is_none() {
                continue;
            }
            let fx = self.sample.map(|a| a.object(d.id)).unwrap_or_default();
            let g = bounds.child(obj, space, fx, self.page);
            if !fx.unclipped(g.rect, self.pos) {
                continue;
            }
            if let Some(group) = &d.group
                && let Some(action) = self.find(&group.objects, g, group.space, false)
            {
                return Some(action);
            }
            if !g.contains(obj.geom, d, self.pos) {
                continue;
            }
            if trigger {
                return Some(Action::Trigger(d.id));
            }
            if media {
                return Some(Action::Media(j));
            }
            if let Some(jump) = d.jump.as_ref() {
                return Some(Action::Link(jump));
            }
        }
        None
    }
}
fn target<'a>(
    slide: &'a Slide,
    sample: &'a Sample,
    page: Rect,
    space: [f32; 4],
    p: Location,
) -> Option<Action<'a>> {
    let bounds = geometry::Box2::new(page);
    let pointer = Pointer {
        slide,
        sample: Some(sample),
        page,
        pos: p,
    };
    pointer
        .find(&slide.shapes, bounds, space, true)
        .or_else(|| {
            Pointer {
                sample: None,
                ..pointer
            }
            .find(&slide.scene.underlay, bounds, space, false)
        })
}

pub(in crate::editor) fn present(ui: &mut Pane, d: &Deck, v: &mut View) {
    let mut show = v.presentation.take().expect("presentation mode");
    let finished = show.frame(ui, d, v);
    v.presentation = Some(show);
    if finished {
        v.end_presentation(ui.ctx());
    }
}
