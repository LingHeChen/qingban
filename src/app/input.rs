use super::*;
use crate::controls::{
    Event, Key, Location, Modifiers, MouseWheelUnit, PointerButton, Preedit, Rect, pos2, vec2,
};
use gpui::{
    Bounds, CursorStyle, EntityInputHandler, KeyDownEvent, KeyUpEvent, ModifiersChangedEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollDelta,
    ScrollWheelEvent, UTF16Selection, point, px, size,
};
use std::ops::Range;

#[derive(Default)]
pub(crate) struct Input {
    pub events: Vec<Event>,
    tab_pan: f32,
    // Each action is ordered after the native events that preceded it. A
    // mouse-up can arrive in the same frame as a paste or a composition commit.
    pub(super) actions: Vec<(Vec<Event>, String, String)>,
    pub mods: Modifiers,
    pub pointer: Location,
    // Interpret a Control-click as one secondary press/release even if the
    // modifier is released before the trackpad.
    #[cfg(target_os = "macos")]
    control_click: bool,
    pub ime: Option<Rect>,
    pub marked: String,
    selection: Range<usize>,
    pub cursor: Option<CursorStyle>,
}
impl Input {
    pub(crate) fn push_scroll(&mut self, e: &ScrollWheelEvent) {
        self.mods = modifiers(e.modifiers);
        self.pointer = position(e.position);
        if matches!(e.touch_phase, gpui::TouchPhase::Started) {
            self.events.push(Event::ScrollBegan);
        }
        self.events.push(Event::PointerMoved(self.pointer));
        #[cfg(windows)]
        if !self.mods.shift
            && !self.mods.alt
            && let Some(delta) = super::precision::magnification()
        {
            self.events.push(Event::Magnify {
                delta,
                smart: false,
            });
            return;
        }
        let (unit, delta) = match e.delta {
            ScrollDelta::Pixels(p) => {
                #[cfg(target_os = "macos")]
                let unit = super::gestures::pixel_source();
                #[cfg(not(target_os = "macos"))]
                let unit = MouseWheelUnit::Point;
                (unit, vec2(p.x.into(), p.y.into()))
            }
            ScrollDelta::Lines(p) => {
                #[cfg(windows)]
                let unit = super::precision::lines();
                #[cfg(not(windows))]
                let unit = MouseWheelUnit::Line;
                (unit, vec2(p.x, p.y))
            }
        };
        self.events.push(Event::MouseWheel {
            unit,
            delta,
            modifiers: self.mods,
        });
        if matches!(e.touch_phase, gpui::TouchPhase::Ended) {
            self.events.push(Event::ScrollEnded);
        }
    }

    pub(crate) fn command(&mut self, cmd: String, arg: String) {
        if !cmd.is_empty() {
            self.actions
                .push((std::mem::take(&mut self.events), cmd, arg));
        }
    }
    pub(super) fn reset_events(&mut self) {
        self.events.clear();
        self.actions.clear();
    }
    pub fn caret(&self) -> Rect {
        self.ime
            .unwrap_or_else(|| Rect::from_min_size(self.pointer, vec2(1., 20.)))
    }
    pub(crate) fn preedit(&self) -> Option<Preedit> {
        if self.marked.is_empty() {
            return None;
        }
        let scalar = |offset| {
            let byte = crate::field::utf16_to_utf8(&self.marked, offset);
            self.marked[..byte].chars().count()
        };
        Some(Preedit {
            text: self.marked.as_str().into(),
            selection: scalar(self.selection.start)..scalar(self.selection.end),
        })
    }
    pub fn paste(&mut self, cx: &gpui::App) {
        self.paste_with_options(cx, false)
    }
    pub fn paste_with_options(&mut self, cx: &gpui::App, values_only: bool) {
        if let Some(item) = cx.read_from_clipboard() {
            self.push_clipboard(item, values_only);
        }
    }
    fn push_clipboard(&mut self, item: gpui::ClipboardItem, values_only: bool) {
        if let Some(text) = item.text() {
            let text = text.replace("\r\n", "\n");
            let marker = item
                .metadata()
                .filter(|s| s.starts_with("qingban-") && s.len() <= 40)
                .cloned();
            self.events.push(if marker.is_some() || values_only {
                Event::PasteWithOptions {
                    text,
                    marker,
                    values_only,
                }
            } else {
                Event::Paste(text)
            });
        } else if !values_only
            && let Some(gpui::ClipboardEntry::Image(image)) = item.into_entries().next()
        {
            self.events
                .push(Event::PasteImage(std::sync::Arc::new(image.bytes)));
        }
    }
    fn replace_marked(&mut self, range: Option<Range<usize>>, text: &str) -> usize {
        if let Some(r) = range
            && !self.marked.is_empty()
        {
            let start = crate::field::utf16_to_utf8(&self.marked, r.start);
            let end = crate::field::utf16_to_utf8(&self.marked, r.end);
            let offset = self.marked[..start].encode_utf16().count();
            self.marked.replace_range(start..end.max(start), text);
            offset
        } else {
            self.marked.clear();
            self.marked.push_str(text);
            0
        }
    }
    pub(crate) fn commit(&mut self, text: &str) {
        self.marked.clear();
        self.selection = 0..0;
        if text.is_empty() || matches!(text, "\r" | "\n" | "\t") {
            return;
        }
        // Multiple native insertions can arrive before the next GPUI frame.
        // The spreadsheet opens the active cell on the first Text event.
        if let Some(Event::Text(last)) = self.events.last_mut() {
            last.push_str(text);
        } else {
            self.events.push(Event::Text(text.to_owned()));
        }
    }
    pub(crate) fn mark(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        sel: Option<Range<usize>>,
    ) {
        let offset = self.replace_marked(range, text);
        let len = text.encode_utf16().count();
        let selected = sel.unwrap_or(len..len);
        let start = selected.start.min(len);
        self.selection = offset + start..offset + selected.end.clamp(start, len);
    }
    fn finish_marked(&mut self) {
        let text = std::mem::take(&mut self.marked);
        self.commit(&text);
    }
    fn mouse_button(
        &mut self,
        m: gpui::Modifiers,
        p: Point<Pixels>,
        b: MouseButton,
        pressed: bool,
        click_count: usize,
    ) {
        let button = match b {
            #[cfg(target_os = "macos")]
            MouseButton::Left
                if {
                    if pressed {
                        self.control_click = m.control;
                        m.control
                    } else {
                        std::mem::take(&mut self.control_click)
                    }
                } =>
            {
                PointerButton::Secondary
            }
            MouseButton::Left => PointerButton::Primary,
            MouseButton::Right => PointerButton::Secondary,
            MouseButton::Middle => PointerButton::Middle,
            _ => return,
        };
        self.mods = modifiers(m);
        let to = position(p);
        if self.pointer != to {
            self.pointer = to;
            self.events.push(Event::PointerMoved(to));
        }
        self.events.push(Event::PointerButton {
            pos: self.pointer,
            button,
            pressed,
            modifiers: self.mods,
        });
        if pressed && button == PointerButton::Primary && click_count != 0 {
            self.events
                .push(Event::ClickCount(click_count.min(3) as u8));
        }
    }
}
fn position(p: Point<Pixels>) -> Location {
    pos2(p.x.into(), p.y.into())
}
fn modifiers(m: gpui::Modifiers) -> Modifiers {
    Modifiers {
        alt: m.alt,
        ctrl: m.control,
        shift: m.shift,
        mac_cmd: cfg!(target_os = "macos") && m.platform,
        command: if cfg!(target_os = "macos") {
            m.platform
        } else {
            m.control
        },
    }
}
pub(super) fn key(name: &str) -> Option<Key> {
    match name {
        "enter" | "return" => Some(Key::Enter),
        "escape" => Some(Key::Escape),
        "backspace" => Some(Key::Backspace),
        "delete" => Some(Key::Delete),
        "space" => Some(Key::Space),
        "tab" => Some(Key::Tab),
        "left" => Some(Key::ArrowLeft),
        "right" => Some(Key::ArrowRight),
        "up" => Some(Key::ArrowUp),
        "down" => Some(Key::ArrowDown),
        "home" => Some(Key::Home),
        "end" => Some(Key::End),
        "pageup" | "page-up" => Some(Key::PageUp),
        "pagedown" | "page-down" => Some(Key::PageDown),
        _ => Key::from_name(&name.to_ascii_uppercase()),
    }
}
impl View {
    pub(super) fn mouse_down(
        &mut self,
        e: &MouseDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(windows)]
        if super::precision::non_client_button() {
            return;
        }
        self.focus.focus(w);
        if self.shell.has_popup() {
            return;
        }
        if self.editor.editing() {
            self.input
                .mouse_button(e.modifiers, e.position, e.button, true, e.click_count);
            cx.notify();
        }
    }
    pub(super) fn mouse_up(&mut self, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        #[cfg(windows)]
        if super::precision::non_client_button() {
            return;
        }
        if self.editor.editing() && !self.shell.has_popup() {
            self.input
                .mouse_button(e.modifiers, e.position, e.button, false, e.click_count);
            cx.notify();
        }
    }
    pub(super) fn mouse_move(
        &mut self,
        e: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shell.has_popup() || !self.editor.editing() {
            return;
        }
        self.input.mods = modifiers(e.modifiers);
        let pos = position(e.position);
        if self.input.pointer == pos {
            return;
        }
        self.input.pointer = pos;
        if let Some(Event::PointerMoved(p)) = self.input.events.last_mut() {
            *p = pos
        } else {
            self.input.events.push(Event::PointerMoved(pos));
        }
        cx.notify()
    }
    pub(super) fn pan_tabs(
        &mut self,
        e: &ScrollWheelEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(windows)]
        if super::precision::magnification().is_some() {
            return;
        }
        if self.editor.blocked()
            || self.shell.has_popup()
            || crate::controls::Popup::is_any_open(&self.layout)
            || e.modifiers.control
            || e.modifiers.platform
            || e.modifiers.alt
        {
            return;
        }
        let (x, y) = match e.delta {
            ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y)),
            ScrollDelta::Lines(p) => (p.x * 72., p.y * 72.),
        };
        let delta = if x.abs() > y.abs() { x } else { y };
        if !delta.is_finite() {
            return;
        }
        if matches!(e.touch_phase, gpui::TouchPhase::Started) || self.input.tab_pan * delta < 0. {
            self.input.tab_pan = 0.;
        }
        self.input.tab_pan += delta;
        let step = (self.input.tab_pan / 72.).trunc().clamp(-8., 8.) as i32;
        if step != 0 {
            self.input.tab_pan %= 72.;
            if self.shell.pan_tabs(-step).is_ok() {
                cx.notify()
            }
        }
        cx.stop_propagation();
    }
    pub(super) fn scroll(&mut self, e: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.editor.editing() || self.shell.has_popup() {
            return;
        }
        self.input.push_scroll(e);
        cx.notify();
    }
    pub(super) fn modifiers_changed(
        &mut self,
        e: &ModifiersChangedEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.input.mods = modifiers(e.modifiers);
        if self.editor.editing() {
            cx.notify()
        }
    }
    pub(super) fn key_down(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(k) = key(&e.keystroke.key) else {
            return;
        };
        if k == Key::Escape && cx.stop_active_drag(w) {
            cx.stop_propagation();
            return;
        }
        let mods = modifiers(e.keystroke.modifiers);
        self.input.mods = mods;
        if e.is_held
            && mods.command
            && matches!(k, Key::F | Key::G | Key::H | Key::N | Key::Comma | Key::P)
        {
            cx.stop_propagation();
            return;
        }
        if self.editor.presenting()
            && e.is_held
            && matches!(
                k,
                Key::B
                    | Key::C
                    | Key::E
                    | Key::G
                    | Key::I
                    | Key::K
                    | Key::M
                    | Key::P
                    | Key::Space
                    | Key::Enter
                    | Key::Escape
            )
        {
            cx.stop_propagation();
            return;
        }
        if self.editor.has_dialog() {
            if k == Key::Escape
                || (self.editor.new_dialog()
                    && mods.command
                    && !mods.alt
                    && !mods.shift
                    && k == Key::N)
            {
                self.dispatch("dialog.cancel", "", cx);
            }
            if k == Key::Enter && !e.is_held && self.shell.has_action("dialog.save") {
                self.dispatch("dialog.save", "", cx);
            }
            cx.stop_propagation();
            return;
        }
        if self.shell.has_popup() {
            let _ = self.shell.dismiss();
            if k == Key::Escape {
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        if self.search.read(cx).focus_handle.is_focused(w) {
            if k == Key::Escape {
                self.focus.focus(w);
                self.dispatch("search", "", cx);
                cx.stop_propagation();
                return;
            }
            if !mods.command
                || matches!(
                    k,
                    Key::A | Key::C | Key::X | Key::V | Key::ArrowLeft | Key::ArrowRight
                )
            {
                return;
            }
        }
        if k == Key::V
            && mods.command
            && mods.alt
            && !mods.shift
            && self.editor.can_open_paste_options()
        {
            if !e.is_held {
                self.input.command("paste_options".into(), String::new());
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if mods.command
            && !mods.alt
            && (!mods.shift || k == Key::V && self.editor.has_special_paste())
            && matches!(k, Key::C | Key::X | Key::V)
        {
            match k {
                Key::C => self.input.events.push(Event::Copy),
                Key::X => self.input.events.push(Event::Cut),
                _ => self.input.paste_with_options(cx, mods.shift),
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let handled = mods.command
            || mods.ctrl
            || matches!(
                k,
                Key::Backspace
                    | Key::Delete
                    | Key::Enter
                    | Key::Escape
                    | Key::Tab
                    | Key::ArrowLeft
                    | Key::ArrowRight
                    | Key::ArrowUp
                    | Key::ArrowDown
                    | Key::PageUp
                    | Key::PageDown
                    | Key::Home
                    | Key::End
                    | Key::F2
                    | Key::F3
                    | Key::F4
                    | Key::F5
            );
        // Let the operating system translate printable keys and IME candidates
        // through EntityInputHandler exactly once. Do not insert key_char here.
        if !handled && !self.editor.immersive() {
            return;
        }
        self.input.events.push(Event::Key {
            key: k,
            pressed: true,
            modifiers: mods,
        });
        if handled || self.editor.presenting() {
            cx.stop_propagation();
        }
        cx.notify();
    }
    pub(super) fn key_up(&mut self, e: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(k) = key(&e.keystroke.key) {
            self.input.mods = modifiers(e.keystroke.modifiers);
            if self.layout.input(|i| i.key_down(k))
                || self
                    .input
                    .events
                    .iter()
                    .any(|event| matches!(event,Event::Key{key,..} if *key==k))
            {
                self.input.events.push(Event::Key {
                    key: k,
                    pressed: false,
                    modifiers: self.input.mods,
                });
                cx.notify();
            }
        }
    }
}

// The document controller owns the actual selection and replacement. Marked
// text remains provisional here so typing pinyin never mutates an XLSX cell,
// sends partial input to MCP, or creates intermediate undo history.
impl EntityInputHandler for View {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let units: Vec<_> = self.input.marked.encode_utf16().collect();
        let r = range.start.min(units.len())..range.end.min(units.len());
        let s = String::from_utf16(units.get(r.clone())?).ok()?;
        *actual = Some(r);
        Some(s)
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.input.selection.clone(),
            reversed: false,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.input.marked.is_empty()).then(|| 0..self.input.marked.encode_utf16().count())
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.input.finish_marked();
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if range.is_some() && !self.input.marked.is_empty() {
            self.input.replace_marked(range, text);
            self.input.finish_marked();
        } else {
            self.input.commit(text);
        }
        cx.notify();
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.input.mark(range, text, selection);
        cx.notify();
    }
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let r = self.input.caret();
        Some(Bounds::new(
            point(px(r.left()), px(r.top())),
            size(px(r.width().max(1.)), px(r.height().max(16.))),
        ))
    }
    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        self.input
            .caret()
            .contains(position(p))
            .then_some(self.input.selection.start)
    }
}

/// One native frame may contain a complete drag, multiple clicks or a paste
/// followed by Enter. Preserve those transitions for the layout controller. In
/// particular drag_started_by requires the button to still be down that pass.
pub(crate) fn batches(queue: Vec<Event>) -> Vec<Vec<Event>> {
    if queue.len() <= 1 {
        return vec![queue];
    }
    let mut result = Vec::new();
    let mut batch = Vec::new();
    for event in queue {
        // A slow frame can contain a full contact, its momentum, and even
        // the next touch. Never reclassify an earlier delta as a new swipe.
        let boundary = matches!(batch.last(), Some(Event::ScrollEnded))
            || match &event {
                Event::ScrollBegan => batch.iter().any(|e| matches!(e, Event::MouseWheel { .. })),
                Event::PointerButton { pressed: false, .. } => !batch.is_empty(),
                Event::PointerButton { pressed: true, .. } => {
                    batch.iter().any(|e| !matches!(e, Event::PointerMoved(_)))
                }
                Event::PointerMoved(_) => batch
                    .iter()
                    .any(|e| matches!(e, Event::PointerButton { .. })),
                Event::Key { pressed: true, .. } => batch.iter().any(|e| {
                    matches!(
                        e,
                        Event::Text(_)
                            | Event::Cut
                            | Event::Paste(_)
                            | Event::PasteImage(_)
                            | Event::PasteWithOptions { .. }
                            | Event::Key { pressed: true, .. }
                            | Event::PointerButton { .. }
                    )
                }),
                Event::Text(_)
                | Event::Paste(_)
                | Event::PasteImage(_)
                | Event::PasteWithOptions { .. }
                | Event::Cut
                | Event::Copy => batch.iter().any(|e| !matches!(e, Event::PointerMoved(_))),
                _ => false,
            };
        if boundary {
            result.push(std::mem::take(&mut batch));
        }
        batch.push(event);
    }
    result.push(batch);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trackpad_uses_native_multi_click_count_even_when_rendering_is_delayed() {
        use crate::controls::{CanvasContext, FrameInput};
        let mut input = Input::default();
        let pos = point(px(265.), px(225.));
        for taps in [1, 2, 3, 1] {
            for pressed in [true, false] {
                input.mouse_button(Default::default(), pos, MouseButton::Left, pressed, taps);
            }
        }
        let ctx = CanvasContext::default();
        let mut counts = Vec::new();
        for (i, events) in batches(input.events).into_iter().enumerate() {
            let frame = FrameInput {
                events,
                time: Some(i as f64),
                focused: true,
                ..Default::default()
            };
            let _ = ctx.run(frame, |c| {
                counts.push(c.input(|i| i.pointer.primary_click_count()))
            });
        }
        assert_eq!(counts, [1, 1, 2, 2, 3, 3, 1, 1]);
    }

    #[test]
    fn trackpad_separates_fast_lift_and_next_touch_in_a_single_frame() {
        let mut input = Input::default();
        for (y, touch_phase) in [
            (-63., gpui::TouchPhase::Started),
            (0., gpui::TouchPhase::Ended),
            (-64., gpui::TouchPhase::Moved),
            (0., gpui::TouchPhase::Started),
        ] {
            input.push_scroll(&ScrollWheelEvent {
                position: point(px(300.), px(250.)),
                delta: ScrollDelta::Pixels(point(px(0.), px(y))),
                touch_phase,
                modifiers: Default::default(),
            });
        }
        let frames = batches(input.events);
        assert_eq!(frames.len(), 3);
        assert_eq!(frames[0].last(), Some(&Event::ScrollEnded));
        assert_eq!(frames[2].first(), Some(&Event::ScrollBegan));
        assert!(
            matches!(frames[1].last(), Some(Event::MouseWheel { delta, .. }) if delta.y == -64.)
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn control_click_pairs_the_secondary_press_even_after_modifier_release() {
        let mut input = Input::default();
        let pos = point(px(100.), px(50.));
        let control = gpui::Modifiers {
            control: true,
            ..Default::default()
        };
        for (m, pressed) in [
            (control, true),
            (Default::default(), false),
            (Default::default(), true),
            (control, false),
        ] {
            input.mouse_button(m, pos, MouseButton::Left, pressed, 1);
        }
        let buttons: Vec<_> = input
            .events
            .iter()
            .filter_map(|e| match *e {
                Event::PointerButton { button, .. } => Some(button),
                _ => None,
            })
            .collect();
        use PointerButton::*;
        assert_eq!(buttons, [Secondary, Secondary, Primary, Primary]);
    }
    #[test]
    fn clipboard_pictures_only_route_to_normal_paste() {
        let mut input = Input::default();
        let item = || {
            gpui::ClipboardItem::from(gpui::Image::from_bytes(
                gpui::ImageFormat::Png,
                vec![0x89, b'P', b'N', b'G'],
            ))
        };
        input.push_clipboard(item(), true);
        assert!(input.events.is_empty());
        input.push_clipboard(item(), false);
        assert!(
            matches!(&input.events[..], [Event::PasteImage(bytes)] if bytes.as_slice() == b"\x89PNG")
        );
    }
    #[test]
    fn composition_keeps_uncommitted_text_out_of_document() {
        let mut input = Input::default();
        input.mark(None, "zhong", Some(2..3));
        input.mark(None, "中文😀", None);
        assert_eq!(input.selection, 4..4);
        assert!(input.events.is_empty());
        input.commit("中文😀");
        input.commit("确认");
        assert_eq!(input.events, vec![Event::Text("中文😀确认".into())]);
        assert!(input.marked.is_empty());
        input.mark(None, "cancel", None);
        input.mark(None, "", Some(0..0));
        input.commit("");
        assert_eq!(input.events.len(), 1);
    }
    #[test]
    fn ime_replaces_utf16_subranges_and_finishes_once() {
        let mut input = Input::default();
        input.mark(None, "中文😀ban", None);
        input.mark(Some(4..7), "办", Some(0..1));
        assert_eq!(input.marked, "中文😀办");
        assert_eq!(input.selection, 4..5);
        assert_eq!(input.preedit().unwrap().selection, 3..4);
        input.mark(Some(2..4), "轻", None);
        assert_eq!(input.marked, "中文轻办");
        assert_eq!(input.selection, 3..3);
        assert!(input.events.is_empty());
        input.finish_marked();
        input.finish_marked();
        assert_eq!(input.events, vec![Event::Text("中文轻办".into())]);
    }
    #[test]
    fn shortcuts_and_printable_keys_are_not_duplicated() {
        for (name, expected) in [
            ("s", Key::S),
            ("tab", Key::Tab),
            ("down", Key::ArrowDown),
            ("=", Key::Equals),
            ("pageup", Key::PageUp),
            ("f2", Key::F2),
        ] {
            assert_eq!(key(name), Some(expected));
        }
        assert!(key("中").is_none());
        let groups = batches(vec![
            Event::Paste("编辑".into()),
            Event::Key {
                key: Key::Enter,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ]);
        assert_eq!(groups.len(), 2);
    }
}
