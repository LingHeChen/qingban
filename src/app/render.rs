use super::*;
use crate::shell::Node;
use gpui::{
    AnyElement, App, CursorStyle, ElementInputHandler, ExternalPaths, FontWeight, MouseButton,
    Render, Rgba, SharedString, WindowControlArea, canvas, div, px, rgb, rgba, svg,
};

// Resolve only Luau workspace tokens here. Colours in user files, swatches
// inside editors, exports and the print renderer never go through this map.
fn shell_color(s: &str, foreground: bool) -> Rgba {
    let hex = s.trim_start_matches('#');
    let n = u32::from_str_radix(hex, 16).unwrap_or_default();
    if hex.len() == 8 {
        return rgba(if crate::controls::dark() && n == 0x132a354f {
            0x00000076
        } else {
            n
        });
    }
    if !crate::controls::dark() {
        return rgb(n);
    }
    rgb(match n {
        0xffffff if !foreground => 0x202528,
        0xedf2f2 => 0x171c1f,
        0xf4f8f7 | 0xf5f7f7 | 0xf5f8f7 | 0xf5f8f8 | 0xfbfcfc | 0xf2f6f5 => 0x191e21,
        0xe4ebeb | 0xe8eeee | 0xe2ebe9 => 0x394347,
        0xf1f5f5 | 0xf3f6f6 | 0xe6edec | 0xe8efed | 0xe6efec => 0x2d363a,
        0x172d32 | 0x20323a => 0xeff4f4,
        0x394c50 | 0x405458 => 0xd8e1e2,
        0x5c6b70 | 0x607378 => 0xa5b3b8,
        0x88999d | 0x9caeae => 0x91a2a9,
        0xbdc9cc => 0x56656a,
        0x143d38 => 0xb8f2e4,
        0x087a68 => 0x66d9bc,
        0x087963 if foreground => 0x66d9bc,
        0x087963 => 0x096e5d,
        0x056452 => 0x0d806a,
        0xe5f5ee | 0xdcf2e9 => 0x183f38,
        0xd8f0e5 => 0x215247,
        0xa04c31 | 0xa54126 | 0xb2493a | 0xbb5b50 | 0xbf433d => 0xff938c,
        0xb4581c | 0xd99836 => 0xffbc70,
        0xfff1e2 => 0x463523,
        0x3675d2 => 0x85b8ff,
        0xedf4ff => 0x22354e,
        0xdfedff => 0x294568,
        0x118062 => 0x74d8b0,
        0xe6f6ed => 0x1c3c33,
        0xd7efe3 => 0x255344,
        0xd76b34 => 0xffac79,
        0xfff1e5 => 0x463027,
        0xffe7d4 => 0x593d30,
        0xd34e57 => 0xff929d,
        0xfeedef | 0xfff0ef => 0x482b33,
        0xffe1e4 => 0x60343f,
        0x695ab6 => 0xb9abff,
        0xf1eefd => 0x332f4b,
        0xe9e3fd => 0x463e64,
        0x227e96 => 0x70cddd,
        0xe5f5f8 => 0x203b44,
        0xd8eef3 => 0x284d5a,
        _ => n,
    })
}
fn parse(s: &str) -> Rgba {
    shell_color(s, false)
}
fn foreground(s: &str) -> Rgba {
    shell_color(s, true)
}

// These must be freshly painted, above the workspace and its modal scrims.
// GPUI's Windows backend uses the hitboxes to dispatch native non-client
// messages (including WM_CLOSE, which goes through on_window_should_close).
fn caption_buttons(maximized: bool, width: u32) -> impl IntoElement {
    use WindowControlArea::{Close, Max, Min};
    let controls = [
        (Min, "caption-min", "最小化"),
        if maximized {
            (Max, "caption-restore", "还原")
        } else {
            (Max, "caption-max", "最大化")
        },
        (Close, "caption-close", "关闭"),
    ];
    div()
        .absolute()
        .right_0()
        .top_0()
        .flex()
        .flex_row()
        .h(px(editor::workspace::TAB_HEIGHT))
        .w(px(width as f32))
        .children(controls.map(|(area, icon, tip)| {
            let hover = if area == Close {
                rgb(0xc42b1c)
            } else {
                parse("#e2ebe9")
            };
            div()
                .id(icon)
                .group(icon)
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .occlude()
                .cursor(CursorStyle::Arrow)
                .window_control_area(area)
                .hover(move |s| s.bg(hover))
                .tooltip(move |_, cx| cx.new(|_| Tip(tip.into())).into())
                .child(
                    svg()
                        .size(px(16.))
                        .path(icon)
                        .text_color(foreground("#394c50"))
                        .when(area == Close, |s| {
                            s.group_hover(icon, |s| s.text_color(rgb(0xffffff)))
                        }),
                )
        }))
}

struct Tip(SharedString);
struct TabDrag {
    id: usize,
    slot: usize,
    title: SharedString,
}
impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .bg(rgb(0x23363b))
            .text_color(rgb(0xffffff))
            .text_size(px(12.))
            .rounded(px(5.))
            .px_2()
            .py_1()
            .shadow_sm()
            .child(self.0.clone())
    }
}

// Documents have their own repaint cadence. The fixed-height Luau components
// can reuse GPUI's entire prepaint/paint/dispatch recording while the document
// scrolls, plays a video or blinks its cursor. Do not cache the scrolling
// library or its native input handler inside one of these views.
pub(super) struct Chrome {
    parent: gpui::WeakEntity<View>,
    node: Rc<Node>,
}

impl Render for Chrome {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let inner = self
            .parent
            .upgrade()
            .map(|parent| parent.read(cx).element(&self.node, &parent, w));
        let mut chrome = div().flex().flex_col().size_full().children(inner);
        if self.node.component.as_deref() == Some("documents")
            && let Some(host) = self.parent.upgrade()
        {
            chrome = chrome.on_scroll_wheel(w.listener_for(&host, View::pan_tabs));
        }
        chrome
    }
}

impl View {
    fn show_context(
        &mut self,
        which: &str,
        key: usize,
        e: &gpui::MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        if self.editor.blocked() {
            return;
        }
        if let Err(err) = self
            .shell
            .context(which, key, e.position.x.into(), e.position.y.into())
        {
            self.editor.error(err.to_string());
        }
        cx.stop_propagation();
        cx.notify();
    }
    fn workspace(
        &mut self,
        root: &Node,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Option<AnyElement>) {
        let mut shell = div().flex().flex_col().flex_1().min_h_0();
        let mut overlay = None;
        let host = cx.entity();
        let mut retained = std::collections::HashMap::new();
        for part in &root.children {
            match part.component.as_deref() {
                Some("context" | "dialog") => {
                    if matches!(part.id.as_str(), "dismiss" | "dialog.overlay") {
                        overlay = Some(self.element(part, &host, w));
                    }
                }
                Some(key @ ("documents" | "commands" | "status"))
                    if part.style.height.is_some() =>
                {
                    if key == "status" {
                        shell = shell.child(div().flex_1().min_h_0());
                    }
                    let view = self
                        .parts
                        .remove(key)
                        .filter(|v| Rc::ptr_eq(&v.read(cx).node, part))
                        .unwrap_or_else(|| {
                            cx.new(|_| Chrome {
                                parent: host.downgrade(),
                                node: part.clone(),
                            })
                        });
                    let mut style = gpui::StyleRefinement {
                        flex_shrink: Some(0.),
                        ..Default::default()
                    };
                    style.size.height = part.style.height.map(|h| px(h).into());
                    style.size.width = Some(gpui::relative(1.).into());
                    // GPUI 0.2 replays the paint cache without replaying
                    // window_control_area hitboxes. Keep the drag strip live.
                    let chrome = gpui::AnyView::from(view.clone());
                    shell = if cfg!(windows) && key == "documents" {
                        shell.child(
                            div()
                                .flex_shrink_0()
                                .w_full()
                                .h(px(editor::workspace::TAB_HEIGHT))
                                .child(chrome),
                        )
                    } else {
                        shell.child(chrome.cached(style))
                    };
                    retained.insert(key.to_owned(), view);
                }
                _ => shell = shell.child(self.element(part, &host, w)),
            }
        }
        self.parts = retained;
        (shell.into_any_element(), overlay)
    }

    fn element(&self, node: &Node, host: &Entity<View>, window: &Window) -> AnyElement {
        let style = &node.style;
        let mut d = div().flex().relative().flex_shrink_0().min_w_0();
        if style.flex_direction == "row" {
            d = d.flex_row()
        } else {
            d = d.flex_col()
        }
        if let Some(width) = style.width {
            d = d.w(px(width))
        }
        if let Some(height) = style.height {
            d = d.h(px(height))
        }
        if let Some(max_height) = style.max_height {
            d = d.max_h(px(max_height))
        }
        if style.grow {
            d = d.flex_1().min_h_0();
        }
        if style.position == "absolute" {
            d = d.absolute().left(px(style.left)).top(px(style.top))
        }
        if style.align_items == "center" {
            d = d.items_center()
        }
        match style.justify_content.as_str() {
            "center" => d = d.justify_center(),
            "end" => d = d.justify_end(),
            "space-between" => d = d.justify_between(),
            _ => (),
        }
        if let Some(bg) = style.background.as_deref() {
            d = d.bg(parse(bg))
        }
        if style.padding > 0. {
            d = d.p(px(style.padding))
        }
        if let Some(x) = style.padding_x {
            d = d.px(px(x));
        }
        if style.gap > 0. {
            d = d.gap(px(style.gap));
        }
        if style.border_radius > 0. {
            d = d.rounded(px(style.border_radius))
        }
        if style.border_width > 0. {
            d = d
                .border(px(style.border_width))
                .border_color(parse(style.border_color.as_deref().unwrap_or("#e4ebeb")))
        }
        if style.shadow {
            d = d.shadow_lg()
        }
        if style.drag && cfg!(windows) {
            // A flex spacer in a vertically centered row otherwise has zero
            // height. Leave the top edge free for resizing the window.
            d = d
                .h(px(style.height.unwrap_or(32.)))
                .window_control_area(WindowControlArea::Drag);
        } else if style.drag {
            d = d.on_mouse_down(MouseButton::Left, |e, w, cx| {
                if e.click_count == 2 {
                    w.zoom_window()
                } else {
                    w.start_window_move()
                }
                cx.stop_propagation();
            });
        }
        if let Some(fg) = style.color.as_deref() {
            d = d.text_color(foreground(fg))
        }
        match node.kind.as_str() {
            "Image" => {
                return d
                    .child(
                        svg()
                            .size_full()
                            .path(node.icon.clone())
                            .text_color(foreground(style.color.as_deref().unwrap_or("#5c6b70"))),
                    )
                    .into_any_element();
            }
            "Text" => {
                let sz = style.font_size.unwrap_or(14.);
                let weight = FontWeight(style.font_weight.max(400) as f32);
                let mut value = SharedString::from(node.text.clone());
                if style.wrap {
                    return d
                        .text_size(px(sz))
                        .line_height(px((sz * 1.6).round()))
                        .font_weight(weight)
                        .whitespace_normal()
                        .child(value)
                        .into_any_element();
                }
                if style.grow || style.width.is_some() {
                    d = d.block().overflow_hidden();
                }
                // GPUI's flex measurement may first offer unbounded width.
                // Shape known-width labels explicitly so neither Chinese
                // filenames nor combining sequences are cut mid-glyph.
                if let Some(width) = style.width
                    && value.chars().count() as f32 * (sz + 2.) > width
                {
                    use unicode_segmentation::UnicodeSegmentation;
                    let mut style = window.text_style();
                    style.font_family = ".SystemUIFont".into();
                    style.font_weight = weight;
                    let measure = |s: SharedString| {
                        let run = style.to_run(s.len());
                        window.text_system().shape_line(s, px(sz), &[run], None)
                    };
                    let line = measure(value.clone());
                    if line.width > px(width - 1.) {
                        let budget = px(width - 2.) - measure("…".into()).width;
                        let end = value
                            .grapheme_indices(true)
                            .map(|(i, _)| i)
                            .take_while(|&i| line.x_for_index(i) <= budget)
                            .last()
                            .unwrap_or(0);
                        value = format!("{}…", &value[..end]).into();
                    }
                }
                return d
                    .text_size(px(sz))
                    .line_height(px((sz * 1.42).round()))
                    .font_weight(weight)
                    .whitespace_nowrap()
                    .child(value)
                    .into_any_element();
            }
            "Input" => {
                return d
                    .text_color(foreground("#20323a"))
                    .text_size(px(13.))
                    .line_height(px(21.))
                    .child(self.search.clone())
                    .into_any_element();
            }
            _ => (),
        }
        for child in &node.children {
            d = d.child(self.element(child, host, window));
        }
        if style.scroll {
            return d
                .id(SharedString::from(style.scroll_id.clone()))
                .overflow_y_scroll()
                .into_any_element();
        }
        if node.kind != "Button" || style.disabled {
            if !node.tip.is_empty() && !node.id.is_empty() {
                let title = SharedString::from(node.tip.clone());
                return d
                    .id(SharedString::from(node.id.clone()))
                    .tooltip(move |_, cx| cx.new(|_| Tip(title.clone())).into())
                    .into_any_element();
            }
            return d.into_any_element();
        }
        let id = node.id.clone();
        let mut b = d.id(SharedString::from(id.clone()));
        let background = matches!(id.as_str(), "dismiss" | "dialog.overlay" | "dialog.card");
        if !background {
            b = b.cursor_pointer()
        } else {
            b = b.occlude()
        }
        if !background && let Some(hover) = style.hover_background.as_deref().map(parse) {
            b = b
                .hover(move |s| s.bg(hover))
                .active(move |s| s.opacity(0.7));
        }
        if !node.tip.is_empty() {
            let title: SharedString = node.tip.clone().into();
            b = b.tooltip(move |_, cx| cx.new(|_| Tip(title.clone())).into());
        }
        if !node.menu.is_empty() {
            let which = node.menu.clone();
            let key = node.key;
            if node.menu == "tab" {
                if let Some(slot) = self.editor.tab_slot(key) {
                    let drag = TabDrag {
                        id: key,
                        slot,
                        title: node.tip.clone().into(),
                    };
                    b = b
                        .on_drag(drag, |tab, _, _, cx| cx.new(|_| Tip(tab.title.clone())))
                        .drag_over::<TabDrag>(move |style, tab, _, _| {
                            if tab.id == key {
                                return style;
                            }
                            let style = style
                                .bg(parse("#e5f5ee"))
                                .border_color(foreground("#087963"));
                            if tab.slot < slot {
                                style.border_r_2()
                            } else {
                                style.border_l_2()
                            }
                        })
                        .on_drop(
                            window.listener_for(host, move |view, tab: &TabDrag, w, cx| {
                                if tab.id != key && w.is_window_active() && !view.shell.has_popup()
                                {
                                    view.input
                                        .command("tab_move".into(), format!("{},{key}", tab.id));
                                    cx.notify();
                                }
                                cx.stop_propagation();
                            }),
                        );
                }
                b = b.on_mouse_down(
                    MouseButton::Middle,
                    window.listener_for(host, move |view, _, _, cx| {
                        view.dispatch(&format!("close.{key}"), "", cx);
                        cx.stop_propagation();
                    }),
                );
            }
            b = b.on_mouse_down(
                MouseButton::Right,
                window.listener_for(host, move |view, e: &gpui::MouseDownEvent, _, cx| {
                    view.show_context(&which, key, e, cx);
                }),
            );
        }
        #[cfg(target_os = "macos")]
        let context = (!node.menu.is_empty()).then(|| (node.menu.clone(), node.key));
        b.on_click(
            window.listener_for(host, move |view, _event: &gpui::ClickEvent, w, cx| {
                cx.stop_propagation();
                view.focus.focus(w);
                #[cfg(target_os = "macos")]
                if let Some((name, key)) = &context
                    && let gpui::ClickEvent::Mouse(click) = _event
                    && click.down.modifiers.control
                {
                    view.show_context(name, *key, &click.down, cx);
                    return;
                }
                view.dispatch(&id, "", cx);
            }),
        )
        .into_any_element()
    }
}

impl Render for View {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = w.viewport_size();
        self.editor.system_appearance(matches!(
            w.appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        ));
        self.frame(w, cx);
        if self.dark != crate::controls::dark() {
            self.dark = crate::controls::dark();
            self.parts.clear();
            self.search.update(cx, |_, cx| cx.notify());
        }
        self.sync_presenter(w, cx);
        let model = self.editor.model(
            f32::from(viewport.width) as u32,
            f32::from(viewport.height) as u32,
        );
        let caption_width = model.caption_width;
        self.search
            .update(cx, |input, cx| input.sync(&model.filter, cx));
        if self.editor.take_search_focus() {
            if self.search.read(cx).focus_handle.is_focused(w) {
                self.focus.focus(w);
            } else {
                self.search.read(cx).focus_handle.focus(w);
            }
        } else if self.editor.editing() && self.search.read(cx).focus_handle.is_focused(w) {
            self.focus.focus(w);
        }
        #[cfg(feature = "dev-ui")]
        let snapshot = self.dev_frame(model);
        #[cfg(not(feature = "dev-ui"))]
        let snapshot = self.shell.present(model);
        let (shell, menu) = match snapshot {
            Ok(root) => self.workspace(&root, w, cx),
            Err(e) => {
                eprintln!("[workspace] {e}");
                (
                    div()
                        .p_6()
                        .child(format!("界面更新失败 · {e}"))
                        .into_any_element(),
                    None,
                )
            }
        };
        let layers = Surface::layers(&self.surface);
        let focus = self.focus.clone();
        let entity = cx.entity();
        let input_enabled =
            self.editor.editing() && !self.editor.has_dialog() && !self.editor.panel_active();
        // In a slideshow letters and digits control playback. A text client
        // would let the system IME take them as a new composition instead.
        let accepts_text = input_enabled && !self.editor.presenting();
        let paint = canvas(
            |_, _, _| (),
            move |bounds, _, w, cx: &mut App| {
                if input_enabled {
                    // A modal can occlude the root hitbox, and a native child may stop
                    // bubbling. Capture the complete pointer sequence exactly once.
                    macro_rules! forward {
                        ($event:ty, $handler:ident) => {{
                            let view = entity.downgrade();
                            w.on_mouse_event(move |e: &$event, phase, w, cx| {
                                if phase.capture() {
                                    let _ = view.update(cx, |v, cx| v.$handler(e, w, cx));
                                }
                            });
                        }};
                    }
                    forward!(gpui::MouseDownEvent, mouse_down);
                    forward!(gpui::MouseUpEvent, mouse_up);
                    forward!(gpui::MouseMoveEvent, mouse_move);
                    forward!(gpui::ScrollWheelEvent, scroll);
                }
                if accepts_text && focus.is_focused(w) {
                    w.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
                }
            },
        )
        .absolute()
        .inset_0()
        .size_full();
        let outer = div()
            .id("qingban-window")
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .bg(parse("#ffffff"))
            .font_family(".SystemUIFont")
            .text_color(foreground("#172d32"))
            .text_size(px(14.))
            .track_focus(&self.focus)
            .on_any_mouse_down(cx.listener(|view, _, w, _| view.focus.focus(w)))
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(Self::key_up))
            .on_modifiers_changed(cx.listener(Self::modifiers_changed))
            .on_drop(cx.listener(|v, drop: &ExternalPaths, w, cx| {
                v.focus.focus(w);
                v.paths.extend(drop.paths().iter().cloned());
                cx.notify();
            }))
            .child(shell);
        #[cfg(target_os = "macos")]
        let outer = super::menu::attach(outer, cx, self);
        let mut outer = outer;
        if self.editor.blocked() || crate::controls::Popup::is_any_open(&self.layout) {
            outer = outer.child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .cursor(CursorStyle::Arrow),
            );
        }
        if let Some(cursor) = self.input.cursor {
            outer = outer.cursor(cursor);
        }
        let mut outer = outer.children(layers).child(paint).children(menu);
        if caption_width > 0 && !w.is_fullscreen() {
            if self.editor.immersive()
                && let Some(r) = self.caption_drag
            {
                outer = outer.child(
                    div()
                        .absolute()
                        .left(px(r.left()))
                        .top(px(r.top() + 5.))
                        .w(px(r.width()))
                        .h(px((r.height() - 5.).max(0.)))
                        .window_control_area(WindowControlArea::Drag),
                );
            }
            outer = outer.child(caption_buttons(w.is_maximized(), caption_width));
        }
        outer
    }
}
