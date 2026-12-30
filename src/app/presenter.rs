//! A separate native window. The audience frame and the Luau shell never see
//! a copy of the notes. Only discrete slide changes invalidate these previews.
use super::*;
use crate::controls::{CanvasContext, Delta, Event, Key, Modifiers, Rect, pos2, vec2};
use editor::PreviewTarget;
use gpui::{FontWeight, WeakEntity, WindowHandle, WindowOptions, div, px, rgb, size};
use std::cell::Cell;

type ChangeKey = (usize, usize, u64);
type RenderStamp = (ChangeKey, u32, u32, u32, PreviewTarget);
#[derive(Default)]
pub(super) struct Session {
    handle: Option<WindowHandle<Speaker>>,
    key: Option<ChangeKey>,
    marker: Option<(Delta, f32)>,
    settings: Rc<Cell<Option<Rehearsal>>>,
}

impl View {
    pub(super) fn sync_presenter(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let key = self.editor.speaker_key();
        if !self.editor.presenting() {
            self.presenter.settings.set(None);
        }
        let marker = self.editor.speaker_marker();
        if key == self.presenter.key && marker == self.presenter.marker {
            return;
        }
        if self.trace
            && marker.is_some() != self.presenter.marker.is_some()
            && let Some(state) = self.editor.presentation_trace()
        {
            eprintln!(
                "[gpui] pointer {:.3} {state}",
                self.started.elapsed().as_secs_f64()
            );
        }
        self.presenter.marker = marker;
        self.presenter.key = key;
        let audience = w.display(cx).map(|d| d.id());
        let weak = cx.weak_entity();
        cx.defer(move |cx| {
            let Some(owner) = weak.upgrade() else { return };
            if owner.read(cx).editor.speaker_key() != key {
                return;
            }
            let old = owner.read(cx).presenter.handle;
            if let Some(handle) = old {
                let result = handle.update(cx, |_, w, cx| {
                    if key.is_none() {
                        w.remove_window();
                    } else {
                        cx.notify();
                    }
                });
                if result.is_ok() && key.is_some() {
                    return;
                }
                owner.update(cx, |v, _| v.presenter.handle = None);
            }
            if key.is_none() {
                return;
            }
            // Prefer the primary display for notes if the audience window
            // has already been moved to the projector.
            let other = cx
                .primary_display()
                .filter(|d| Some(d.id()) != audience)
                .or_else(|| cx.displays().into_iter().find(|d| Some(d.id()) != audience));
            let id = other.as_ref().map(|d| d.id()).or(audience);
            let (bounds, minimum) = placement::centered(
                cx,
                id,
                size(px(884.), px(678.)),
                size(px(660.), px(492.)),
                placement::Frame::Native,
            );
            let options = WindowOptions {
                display_id: id,
                window_bounds: Some(bounds),
                window_min_size: Some(minimum),
                ..Default::default()
            };
            let handle = cx.open_window(options, |w, cx| cx.new(|cx| Speaker::new(weak, w, cx)));
            owner.update(cx, |v, cx| match handle {
                Ok(handle) => v.presenter.handle = Some(handle),
                Err(err) => {
                    eprintln!("无法打开演讲者视图 · {err}");
                    v.editor.dismiss_speaker();
                    cx.notify();
                }
            });
        });
    }
}
struct Speaker {
    owner: WeakEntity<View>,
    focus: FocusHandle,
    previews: editor::SlidePreviews,
    surface: Rc<RefCell<Surface>>,
    rendered: Option<RenderStamp>,
    state: Rehearsal,
    saved: Rc<Cell<Option<Rehearsal>>>,
    draft: Option<String>,
    pointing: Option<ChangeKey>,
}
#[derive(Clone, Copy)]
struct Rehearsal {
    start: Instant,
    timer: Timer,
    font: f32,
    next_build: bool,
    display: Option<u32>,
    private: bool,
}
impl Rehearsal {
    fn resume(
        last: Option<Self>,
        start: Instant,
        display: Option<u32>,
        primary: Option<u32>,
        multiple: bool,
    ) -> Self {
        let mut state = last.filter(|p| p.start == start).unwrap_or(Self {
            start,
            timer: Timer {
                began: start,
                paused: None,
            },
            font: 19.,
            next_build: true,
            display,
            private: multiple && (display.is_none() || display != primary),
        });
        state.moved(display);
        state
    }
    fn moved(&mut self, display: Option<u32>) {
        if self.display != display {
            self.display = display;
            self.private = true;
        }
    }
}
#[derive(Clone, Copy)]
struct Timer {
    began: Instant,
    paused: Option<Instant>,
}
impl Timer {
    fn toggle(&mut self, now: Instant) {
        if let Some(start) = self.paused.take() {
            self.began += now.saturating_duration_since(start);
        } else {
            self.paused = Some(now);
        }
    }
    fn read(&self, now: Instant) -> String {
        let s = self
            .paused
            .unwrap_or(now)
            .saturating_duration_since(self.began)
            .as_secs();
        if s < 3600 {
            format!("{:02}:{:02}", s / 60, s % 60)
        } else {
            format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
        }
    }
}
#[derive(Clone, Copy)]
enum Action {
    Send(Key),
    Privacy,
    Preview,
    Jump,
    Cancel,
    Toggle,
    Reset,
    Font(f32),
}
impl Speaker {
    fn new(owner: WeakEntity<View>, w: &mut Window, cx: &mut Context<Self>) -> Self {
        #[cfg(windows)]
        placement::watch(w, placement::Frame::Native);
        let focus = cx.focus_handle();
        focus.focus(w);
        w.set_window_title("演讲者视图  —  轻办");
        let parent = owner.clone();
        w.on_window_should_close(cx, move |_, cx| {
            let _ = parent.update(cx, |v, cx| {
                v.editor.dismiss_speaker();
                v.presenter.handle = None;
                v.presenter.key = None;
                cx.notify();
            });
            true
        });
        let began = owner
            .upgrade()
            .and_then(|o| {
                let host = o.read(cx);
                let sec = host.editor.speaker_page()?.began;
                host.started
                    .checked_add(Duration::from_secs_f64(sec.max(0.)))
            })
            .unwrap_or_else(Instant::now);
        let saved = owner
            .upgrade()
            .map(|o| o.read(cx).presenter.settings.clone())
            .unwrap_or_default();
        let state = Rehearsal::resume(
            saved.get(),
            began,
            w.display(cx).map(|d| d.id().into()),
            cx.primary_display().map(|d| d.id().into()),
            cx.displays().len() > 1,
        );
        saved.set(Some(state));
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if weak
                    .update(cx, |s, cx| {
                        if s.state.timer.paused.is_none() {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let ctx = CanvasContext::native(w.text_system().clone(), |_| {});
        Self {
            owner,
            focus,
            previews: editor::SlidePreviews::new(ctx),
            surface: Default::default(),
            rendered: None,
            state,
            saved,
            draft: None,
            pointing: None,
        }
    }
    fn point(
        &mut self,
        key: ChangeKey,
        area: Rect,
        pos: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.state.private || self.draft.is_some() || self.pointing != Some(key) {
            return;
        }
        let _ = self.owner.update(cx, |view, cx| {
            let raw = view.started.elapsed().as_secs_f64();
            if view
                .editor
                .speaker_point(key, pos2(pos.x.into(), pos.y.into()), area, raw)
            {
                cx.notify()
            }
        });
    }
    fn stop_pointing(&mut self, _: &gpui::MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.pointing = None;
    }
    fn clear_pointer(&self, cx: &mut Context<Self>) {
        let _ = self.owner.update(cx, |view, cx| {
            if view.editor.speaker_marker().is_some() {
                view.editor.clear_speaker_pointer();
                cx.notify()
            }
        });
    }
    fn command(&mut self, action: Action, cx: &mut Context<Self>) {
        self.pointing = None;
        match action {
            Action::Privacy => {
                self.clear_pointer(cx);
                self.state.private = !self.state.private;
                self.draft = None;
                self.rendered = None;
            }
            Action::Preview => self.state.next_build = !self.state.next_build,
            Action::Cancel => self.draft = None,
            Action::Jump => {
                if let Some(text) = self.draft.as_deref() {
                    let Some(index) = text.parse::<usize>().ok().and_then(|n| n.checked_sub(1))
                    else {
                        return;
                    };
                    if self
                        .owner
                        .update(cx, |v, cx| {
                            if !v.editor.speaker_page().is_some_and(|s| index < s.total) {
                                return false;
                            }
                            v.editor.speaker_jump(index);
                            cx.notify();
                            true
                        })
                        .unwrap_or(false)
                    {
                        self.draft = None;
                    }
                } else {
                    self.clear_pointer(cx);
                    self.draft = Some(String::new());
                }
            }
            Action::Toggle => self.state.timer.toggle(Instant::now()),
            Action::Reset => {
                self.state.timer.began = Instant::now();
                self.state.timer.paused = None;
            }
            Action::Font(amount) => self.state.font = (self.state.font + amount).clamp(14., 36.),
            Action::Send(key) => {
                if let Some(digit) = key.digit() {
                    if self.state.private {
                        return;
                    }
                    self.clear_pointer(cx);
                    let text = self.draft.get_or_insert_with(String::new);
                    if text.len() < 5 {
                        text.push(digit);
                    }
                    cx.notify();
                    return;
                }
                if let Some(text) = &mut self.draft {
                    match key {
                        Key::Enter => return self.command(Action::Jump, cx),
                        Key::Escape => return self.command(Action::Cancel, cx),
                        Key::Backspace => {
                            text.pop();
                            cx.notify();
                            return;
                        }
                        Key::B | Key::P | Key::Q => {}
                        _ => return,
                    }
                }
                let _ = self.owner.update(cx, |v, cx| {
                    if v.editor.speaker_key().is_none() {
                        return;
                    }
                    let modifiers = if key == Key::Q {
                        Modifiers::COMMAND
                    } else {
                        Modifiers::NONE
                    };
                    for pressed in [true, false] {
                        v.input.events.push(Event::Key {
                            key,
                            pressed,
                            modifiers,
                        });
                    }
                    cx.notify();
                });
                return;
            }
        }
        self.saved.set(Some(self.state));
        cx.notify();
    }
}

fn button(
    label: &'static str,
    action: Action,
    primary: bool,
    cx: &Context<Speaker>,
) -> impl IntoElement {
    div()
        .id(label)
        .h(px(32.))
        .px(px(12.))
        .rounded(px(7.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_size(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .bg(rgb(if primary { 0x147f6c } else { 0x2c393e }))
        .text_color(rgb(0xf4f9f8))
        .hover(move |s| s.bg(rgb(if primary { 0x179277 } else { 0x405058 })))
        .child(label)
        .on_click(cx.listener(move |speaker, _, _, cx| speaker.command(action, cx)))
}
fn row(y: f32) -> gpui::Div {
    div()
        .absolute()
        .left(px(20.))
        .right(px(20.))
        .top(px(y))
        .h(px(34.))
        .flex()
        .items_center()
        .gap(px(8.))
}
fn title(value: impl Into<gpui::SharedString>) -> gpui::Div {
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(0xf0f5f5))
        .text_size(px(15.))
        .child(value.into())
}
fn pad() -> gpui::Div {
    div().flex_1()
}
impl Render for Speaker {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use Action::*;
        let Some(host) = self.owner.upgrade() else {
            w.remove_window();
            return div();
        };
        let display = w.display(cx).map(|d| d.id().into());
        if self.state.display != display {
            self.state.moved(display);
            self.saved.set(Some(self.state));
            self.draft = None;
            self.rendered = None;
            self.pointing = None;
            self.clear_pointer(cx);
        }
        let app = &host.read(cx).editor;
        let Some(s) = app.speaker_page() else {
            w.remove_window();
            return div();
        };
        let mut root = div()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rgb(0x131d21))
            .text_color(rgb(0xabbdc2))
            .font_family(".SystemUIFont")
            .text_size(px(14.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|view, e: &gpui::KeyDownEvent, _, cx| {
                let k = &e.keystroke;
                let Some(key) = input::key(&k.key) else {
                    return;
                };
                let command = k.modifiers.platform || k.modifiers.control;
                let action = match key {
                    Key::W if command => Send(Key::P),
                    Key::Q if command => Send(Key::Q),
                    Key::H if !command && !k.modifiers.alt && !e.is_held => Privacy,
                    Key::Equals | Key::Plus => Font(2.),
                    Key::Minus => Font(-2.),
                    _ if command || k.modifiers.alt || e.is_held => return,
                    Key::Q => return,
                    _ => Send(key),
                };
                view.command(action, cx);
                cx.stop_propagation();
            }));

        // Build no private display list, accessibility nodes or slide text
        // while this window is on a new screen or deliberately concealed.
        if self.state.private {
            return root
                .flex()
                .flex_col()
                .justify_center()
                .items_center()
                .gap(px(16.))
                .child(title("已隐藏讲者内容"))
                .child("请将此窗口放在自己的屏幕上，再显示备注和预览。")
                .child(button("显示讲者内容   H", Privacy, true, cx))
                .child(button("关闭讲者窗口   P", Send(Key::P), false, cx));
        }
        let key = app.speaker_key().unwrap();
        let choice = self
            .draft
            .as_ref()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|&n| n >= 1 && n <= s.total)
            .map(|n| n - 1);
        let preview = choice.map_or_else(|| s.preview(self.state.next_build), PreviewTarget::Page);
        let viewport = w.viewport_size();
        let width = f32::from(viewport.width);
        let height = f32::from(viewport.height);
        let ymax = (height * 0.45).min(height - 330.).max(136.);
        let x = 20. + (width - 54.) * 0.57;
        let top = 96.;
        let slots = [
            Rect::from_min_max(pos2(20., top), pos2(x, top + ymax)),
            Rect::from_min_max(pos2(x + 14., top), pos2(width - 20., top + ymax)),
        ];
        let laser = (!s.black && !s.transitioning && self.draft.is_none())
            .then(|| s.preview_rect(slots[0]));
        let signature = (
            key,
            width.to_bits(),
            height.to_bits(),
            w.scale_factor().to_bits(),
            preview,
        );
        if self.rendered != Some(signature) {
            let draws =
                self.previews
                    .render(&s, vec2(width, height), w.scale_factor(), slots, preview);
            self.surface.borrow_mut().update(draws, w);
            self.rendered = Some(signature);
        }
        let next = match preview {
            PreviewTarget::Page(i) if choice.is_some() => format!("跳至第 {} 页", i + 1),
            PreviewTarget::Page(i) => format!("下一页   {}", i + 1),
            PreviewTarget::Build(i) => format!("下一步   {i} / {}", s.clicks),
            PreviewTarget::End => "已是最后一页".into(),
        };
        let page = format!("当前页   {} / {}", s.index + 1, s.total);
        let remaining = s.countdown(host.read(cx).started.elapsed().as_secs_f64());
        let progress = if s.transitioning {
            "切换中".to_owned()
        } else if let Some(seconds) = remaining {
            format!(
                "{seconds} 秒后{}",
                if s.next.is_some() { "翻页" } else { "结束" }
            )
        } else if s.clicks > 0 {
            format!("动画   {} / {}", s.step, s.clicks)
        } else if s.automatic {
            "自动翻页".to_owned()
        } else {
            String::new()
        };
        let current = s.index;
        let notes = s.notes.trim();
        let empty = notes.is_empty();
        let notes = if empty {
            "本页没有演讲者备注".to_owned()
        } else {
            notes.to_owned()
        };
        let black = s.black;
        let step = if s.step < s.clicks {
            "下一步   →"
        } else if s.next.is_some() {
            "下一页   →"
        } else {
            "结束放映   →"
        };
        let black_title = if black {
            "恢复画面   B"
        } else {
            "黑屏   B"
        };
        let timer_title = if self.state.timer.paused.is_some() {
            "继续计时"
        } else {
            "暂停计时"
        };
        let notes_y = top + ymax + 10.;
        for slot in slots {
            root = root.child(
                div()
                    .absolute()
                    .left(px(slot.left()))
                    .top(px(slot.top()))
                    .w(px(slot.width()))
                    .h(px(slot.height()))
                    .bg(rgb(0x091012)),
            );
        }
        if preview == PreviewTarget::End {
            root = root.child(
                div()
                    .absolute()
                    .top(px(top))
                    .left(px(x + 14.))
                    .right(px(20.))
                    .h(px(ymax))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child("放映结束"),
            );
        }
        let mut options = row(notes_y).child(title("演讲者备注")).child(pad());
        if let Some(text) = &self.draft {
            let prompt = if text.is_empty() {
                format!("输入页码  1–{}", s.total)
            } else if choice.is_none() {
                format!("{text}   超出页码")
            } else {
                format!("页码   {text}")
            };
            options = options
                .child(
                    div()
                        .text_color(rgb(if choice.is_none() && !text.is_empty() {
                            0xffb091
                        } else {
                            0x8cdecb
                        }))
                        .child(prompt),
                )
                .child(button("取消", Cancel, false, cx));
            if choice.is_some() {
                options = options.child(button("跳转   ↵", Jump, true, cx))
            }
        } else {
            if s.step < s.clicks && s.next.is_some() {
                options = options.child(button(
                    if self.state.next_build {
                        "预览下一页"
                    } else {
                        "预览下一步"
                    },
                    Preview,
                    false,
                    cx,
                ));
            }
            options = options
                .child(button("跳至…", Jump, false, cx))
                .child(button("A−", Font(-2.), false, cx))
                .child(button("A+", Font(2.), false, cx))
        }
        let mut controls = row(height - 50.)
            .child(button(black_title, Send(Key::B), black, cx))
            .child(pad());
        if self.draft.is_some() {
            controls = controls.child("数字键预览目标页    ↵ 确认    Esc 取消");
        } else if black {
            controls = controls.child("观众屏已暂停，可先选择要跳转的页面");
        } else {
            controls = controls
                .child(button("上一页", Send(Key::PageUp), false, cx))
                .child(button("跳过本页", Send(Key::PageDown), false, cx))
                .child(button("←   上一步", Send(Key::ArrowLeft), false, cx))
                .child(button(step, Send(Key::ArrowRight), true, cx));
        }
        root = root.children(Surface::layers(&self.surface));
        if let Some(area) = laser {
            use gpui::MouseButton::Left;
            // Draw over the cached previews, below the transparent hit region.
            // A pointer move must never rebuild the two slide display lists.
            if let Some((point, opacity)) = app.speaker_marker() {
                let center = area.min + point * area.size();
                root = root.child(
                    div()
                        .absolute()
                        .left(px(center.x - 5.))
                        .top(px(center.y - 5.))
                        .size(px(10.))
                        .rounded(px(5.))
                        .bg(rgb(0xe52828))
                        .border_1()
                        .border_color(rgb(0xffffff))
                        .opacity(opacity),
                );
            }
            root = root.child(
                div()
                    .absolute()
                    .left(px(area.left()))
                    .top(px(area.top()))
                    .w(px(area.width()))
                    .h(px(area.height()))
                    .cursor(gpui::CursorStyle::Crosshair)
                    .on_mouse_down(
                        Left,
                        cx.listener(move |view, e: &gpui::MouseDownEvent, _, cx| {
                            view.pointing = Some(key);
                            view.point(key, area, e.position, cx);
                        }),
                    )
                    .on_mouse_move(cx.listener(move |view, e: &gpui::MouseMoveEvent, _, cx| {
                        if e.pressed_button == Some(Left) {
                            view.point(key, area, e.position, cx);
                        }
                    }))
                    .on_mouse_up(Left, cx.listener(Self::stop_pointing))
                    .on_mouse_up_out(Left, cx.listener(Self::stop_pointing)),
            );
            if x > 337. {
                root = root.child(
                    div()
                        .absolute()
                        .top(px(64.))
                        .left(px(x - 108.))
                        .text_color(rgb(0xabbdc2))
                        .text_size(px(12.))
                        .child("拖动指示观众屏"),
                );
            }
        }
        root.child(
            row(12.)
                .child(title(if black {
                    "观众屏已黑屏"
                } else {
                    "演讲者视图"
                }))
                .child(button("隐藏内容   H", Privacy, false, cx))
                .child(pad())
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(22.))
                        .text_color(rgb(0x8cdecb))
                        .child(self.state.timer.read(Instant::now())),
                )
                .child(button(timer_title, Toggle, false, cx))
                .child(button("重置", Reset, false, cx))
                .child(button(
                    if self.draft.is_some() {
                        "取消   Esc"
                    } else {
                        "结束   Esc"
                    },
                    Send(Key::Escape),
                    false,
                    cx,
                )),
        )
        .child(
            row(57.)
                .child(title(page))
                .child(div().ml(px(8.)).text_color(rgb(0x8cdecb)).child(progress))
                .child(div().absolute().left(px(x - 6.)).child(title(next))),
        )
        .child(options)
        .child(
            div()
                .id(("notes", current))
                .absolute()
                .left(px(20.))
                .right(px(20.))
                .top(px(notes_y + 43.))
                .bottom(px(68.))
                .overflow_y_scroll()
                .line_height(px(self.state.font * 1.55))
                .text_size(px(self.state.font))
                .text_color(rgb(if empty { 0x81959a } else { 0xecf3f4 }))
                .child(notes),
        )
        .child(controls)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn presentation_keeps_private_state_only_for_same_show_and_same_display() {
        let start = Instant::now();
        let mut a = Rehearsal::resume(None, start, Some(1), Some(1), true);
        assert!(!a.private);
        a.timer.toggle(start + Duration::from_secs(9));
        a.font = 25.;
        a.next_build = false;
        let mut b = Rehearsal::resume(Some(a), start, Some(1), Some(1), true);
        assert!(!b.private && !b.next_build);
        assert_eq!(b.font, 25.);
        assert_eq!(b.timer.read(start + Duration::from_secs(100)), "00:09");
        b.moved(Some(2));
        assert!(b.private);
        let c = Rehearsal::resume(
            Some(a),
            start + Duration::from_secs(100),
            Some(2),
            Some(1),
            true,
        );
        assert!(c.private && c.next_build && c.timer.paused.is_none());
        assert_eq!(c.font, 19.);
        assert!(!Rehearsal::resume(None, start, Some(1), Some(1), false).private);
        assert!(Rehearsal::resume(None, start, None, Some(1), true).private);
    }

    #[test]
    fn speaker_elapsed_excludes_pauses_and_keeps_hours() {
        let began = Instant::now();
        let mut timer = Timer {
            began,
            paused: None,
        };
        timer.toggle(began + Duration::from_secs(65));
        assert_eq!(timer.read(began + Duration::from_secs(125)), "01:05");
        timer.toggle(began + Duration::from_secs(125));
        assert_eq!(timer.read(began + Duration::from_secs(3726)), "01:01:06");
    }
}
