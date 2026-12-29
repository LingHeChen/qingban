//! Viewport offsets are content-local logical pixels. Lay out only visible
//! rows on large sheets, and keep the offset independent of the row count.
use super::*;
use std::ops::Range;

/// A page turn consumes the tail of the same gesture, even after switching
/// pages. AppKit reports a new gesture explicitly. A precision wheel resets
/// after a pause or reversal. A regular wheel has independent detents.
#[derive(Default)]
pub(super) struct Wheel {
    last: Option<f64>,
    turn: f32,
    muted: bool,
    phased: bool,
    released: bool,
    momentum: bool,
    dragged: bool,
    horizontal: bool,
    fine: bool,
    reverse: f32,
    zoom: bool,
    shift: bool,
    target: Option<Id>,
}
impl Wheel {
    pub(super) fn begin(&mut self) {
        *self = Self {
            phased: true,
            ..Default::default()
        };
    }
    pub(super) fn end(&mut self) {
        self.phased = true;
        self.released = true;
    }
    pub(super) fn during_drag(&mut self) {
        // Keep panning an enlarged page, but never promote the remaining
        // wheel motion to a page change when the user releases an object.
        self.turn = 0.;
        self.dragged = true;
    }
    pub(super) fn mode(&mut self, modifiers: Modifiers) -> (bool, bool) {
        // Pressing Command to copy during an inertial scroll must not zoom
        // the page. The momentum belongs to the gesture that just ended.
        if !self.momentum {
            self.zoom = modifiers.command && !modifiers.shift && !modifiers.alt;
            self.shift = modifiers.shift;
        }
        (self.zoom, self.shift)
    }
    pub(super) fn receive(&mut self, now: Option<f64>, delta: Delta, unit: MouseWheelUnit) -> bool {
        let (now, fine, phased) = match unit {
            MouseWheelUnit::Line => (now, false, false),
            MouseWheelUnit::Point => (now, true, self.phased),
            #[cfg(target_os = "macos")]
            MouseWheelUnit::PixelWheel => (now, true, false),
            #[cfg(target_os = "macos")]
            MouseWheelUnit::Momentum => {
                // The direct phase may have ended over the window chrome.
                self.end();
                (now, true, true)
            }
            #[cfg(any(windows, test))]
            MouseWheelUnit::Windows { sent, fine } => (Some(f64::from(sent) * 0.001), fine, false),
        };
        let gap = if fine || self.fine { 0.32 } else { 0.14 };
        let along = if self.horizontal { delta.x } else { delta.y };
        // Precision pads sometimes bounce a few pixels backwards at lift.
        // A sustained reversal may start a new turn, a single twitch cannot.
        if self.turn * along < 0. {
            self.reverse += along.abs();
        } else if along != 0. {
            self.reverse = 0.;
        }
        // A late frame isn't a new finger contact. Only reset a phased swipe
        // on an explicit begin or a switch to a phase-less wheel.
        if !phased
            && (self.phased
                // Only keep suppressing the tail if this gesture included
                // fine deltas. A new mouse notch should pan the next page
                // immediately, even if the user is still turning the wheel.
                || self.muted && !self.fine && !fine
                || now
                    .zip(self.last)
                    .is_some_and(|(t, last)| t < last || t - last > gap)
                || self.reverse >= if fine || self.fine { 16. } else { 2. })
        {
            *self = Self::default();
        }
        self.last = now;
        self.fine |= fine;
        self.momentum = self.released;
        !(self.muted || self.zoom && self.momentum)
    }
    fn turn(&mut self, target: Id, d: Delta, allow_horizontal: bool, swipes: PageSwipes) -> i32 {
        // Native momentum keeps moving through long pages, but a tail hitting
        // the paper edge is not an instruction to advance a slide or page.
        if self.muted || self.momentum || self.dragged {
            return 0;
        }
        let horizontal = allow_horizontal && d.x.abs() > d.y.abs() * 1.7;
        if self.fine
            && (swipes == PageSwipes::Off || !horizontal && swipes == PageSwipes::Horizontal)
        {
            self.turn = 0.;
            return 0;
        }
        let along = if horizontal {
            d.x
        } else if d.y.abs() > d.x.abs() * 1.25 {
            d.y
        } else {
            return 0;
        };
        if self.target != Some(target) || self.horizontal != horizontal || self.turn * along < 0. {
            self.target = Some(target);
            self.horizontal = horizontal;
            self.turn = 0.;
        }
        self.turn += along;
        if self.turn.abs() < if horizontal { 65. } else { 46. } {
            return 0;
        }
        self.muted = true;
        if self.turn < 0. { 1 } else { -1 }
    }
}

#[derive(Clone, Copy)]
struct SmartZoom {
    target: f32,
    previous: f32,
    was_fitted: bool,
}

impl Pane {
    pub(super) fn accepts_gesture(&self, area: Rect) -> bool {
        let route = self.ctx().0.route.borrow();
        self.enabled
            && (!route.prev_modal || self.brush.order >= Order::Dialog)
            && self.input(|i| {
                i.pointer.pos.is_some_and(|p| {
                    area.intersect(self.clip_rect()).contains(p)
                        && (route.flyouts.is_empty()
                            || route
                                .flyouts
                                .iter()
                                .rposition(|menu| menu.bounds.contains(p))
                                .is_some_and(|depth| self.brush.order == Order::Menu(depth)))
                })
            })
    }
    /// Call after the scrollable canvas. A visible scroll region always gets
    /// first refusal, so only a continued scroll at its edge changes pages.
    pub fn page_turn(&self, key: impl Hash, area: Rect, allow_horizontal: bool) -> i32 {
        if !self.accepts_gesture(area) {
            return 0;
        }
        self.input_mut(|i| {
            if i.pointer.primary_down() || i.pointer.any_released() || i.scroll == Delta::ZERO {
                return 0;
            }
            let d = i.scroll;
            let turn = i
                .wheel
                .turn(self.id.with(key), d, allow_horizontal, i.page_swipes);
            if turn != 0 {
                i.scroll = Delta::ZERO;
            }
            turn
        })
    }
    pub fn gesture_zoom(&self, area: Rect, current: f32, min: f32, max: f32) -> Option<f32> {
        self.gesture_view(area, current, false, min, max)
            .map(|(zoom, _)| zoom)
    }
    /// A second smart magnify returns to the previous scale, including
    /// auto-fit. A subsequent pinch starts a new, independent zoom sequence.
    pub fn gesture_view(
        &self,
        area: Rect,
        current: f32,
        fit: bool,
        min: f32,
        max: f32,
    ) -> Option<(f32, bool)> {
        if !self.accepts_gesture(area) {
            return None;
        }
        let (smart, factor) = self.input_mut(|i| {
            if i.pointer.primary_down() || i.magnification == 1. && !i.smart_zoom {
                return None;
            }
            let factor = std::mem::replace(&mut i.magnification, 1.);
            i.scroll = Delta::ZERO;
            Some((std::mem::take(&mut i.smart_zoom), factor))
        })?;
        let key = self.id().with("smart-magnify");
        let bound = |x: f32| x.clamp(min.min(current), max.max(current));
        self.ctx().data_mut(|data| {
            let restore = data.get_temp::<SmartZoom>(key);
            data.remove::<SmartZoom>(key);
            if !smart {
                return Some((bound(current * factor), false));
            }
            if !fit
                && let Some(saved) = restore
                && (saved.target - current).abs() < 0.001
            {
                return Some((saved.previous, saved.was_fitted));
            }
            let target = if fit && current < max - 0.01 {
                bound(current * 1.8)
            } else if current > 1.15 {
                bound(1.)
            } else {
                bound(1.8)
            };
            data.insert_temp(
                key,
                SmartZoom {
                    target,
                    previous: current,
                    was_fitted: fit,
                },
            );
            Some((target, false))
        })
    }
}

#[derive(Clone, Copy)]
struct Zoom {
    scale: f32,
    origin: Delta,
}
impl Zoom {
    fn anchored(self, previous: Self, offset: Delta, pointer: Delta) -> Delta {
        ((offset + pointer - previous.origin) * (self.scale / previous.scale) + self.origin
            - pointer)
            .max(Delta::ZERO)
    }
}

#[derive(Default, Clone, Copy)]
pub struct ScrollState {
    pub offset: Delta,
    // At row 900,000 even one logical pixel can be below f32 resolution.
    // Preserve the remainder of each axis without changing GPUI geometry.
    carry: Delta,
    extent: Delta,
    zoom: Option<Zoom>,
    thumbs: [Option<ThumbDrag>; 2],
}

#[derive(Clone, Copy)]
struct ThumbDrag {
    at: f32,
    offset: f32,
}

fn pan(value: f32, delta: f32, max: f32, carry: &mut f32) -> f32 {
    let exact =
        (f64::from(value) + f64::from(*carry) - f64::from(delta)).clamp(0., f64::from(max.max(0.)));
    let next = exact as f32;
    *carry = (exact - f64::from(next)) as f32;
    next
}

pub struct ScrollResult<T> {
    pub inner: T,
    pub state: ScrollState,
}
pub struct Scroller {
    x: bool,
    y: bool,
    key: Option<Id>,
    width_fixed: bool,
    height_fixed: bool,
    offset: [Option<f32>; 2],
    bars: bool,
    max_h: f32,
    zoom: Option<Zoom>,
}
impl Scroller {
    pub fn new([x, y]: [bool; 2]) -> Self {
        Self {
            x,
            y,
            key: None,
            width_fixed: false,
            height_fixed: false,
            offset: [None, None],
            bars: true,
            max_h: f32::INFINITY,
            zoom: None,
        }
    }
    pub fn both() -> Self {
        Self::new([true, true])
    }
    pub fn vertical() -> Self {
        Self::new([false, true])
    }
    pub fn horizontal() -> Self {
        Self::new([true, false])
    }
    pub fn id_salt(mut self, key: impl Hash) -> Self {
        self.key = Some(Id::new(key));
        self
    }
    pub fn max_height(mut self, v: f32) -> Self {
        self.max_h = v;
        self
    }
    pub fn auto_shrink(mut self, [x, y]: [bool; 2]) -> Self {
        self.width_fixed = !x;
        self.height_fixed = !y;
        self
    }
    pub fn hide_bars(mut self) -> Self {
        self.bars = false;
        self
    }
    pub fn vertical_scroll_offset(mut self, y: f32) -> Self {
        self.offset[1] = Some(y);
        self
    }
    pub fn scroll_offset(mut self, v: Delta) -> Self {
        self.offset = [Some(v.x), Some(v.y)];
        self
    }
    /// The unscrolled content origin may move when a centered document grows
    /// wider than its viewport. Keep the same content point under the fingers.
    pub fn zoom_anchor(mut self, scale: f32, origin: Delta) -> Self {
        self.zoom = Some(Zoom { scale, origin });
        self
    }
    pub fn show<T>(self, u: &mut Pane, f: impl FnOnce(&mut Pane) -> T) -> ScrollResult<T> {
        self.show_viewport(u, |u, _| f(u))
    }
    pub fn show_rows<T>(
        self,
        u: &mut Pane,
        height: f32,
        count: usize,
        f: impl FnOnce(&mut Pane, Range<usize>) -> T,
    ) -> ScrollResult<T> {
        self.show_viewport(u, |child, vp| {
            let step = (height + child.spacing().item_spacing.y).max(1.);
            let first = ((vp.top() / step).floor() as usize).min(count);
            let end = ((vp.bottom() / step).ceil() as usize + 1).min(count);
            child.set_min_height((count as f32 * step - child.spacing().item_spacing.y).max(0.));
            child.add_space(step * first as f32);
            child.push_id(first, |c| f(c, first..end)).inner
        })
    }
    pub fn show_viewport<T>(
        self,
        u: &mut Pane,
        f: impl FnOnce(&mut Pane, Rect) -> T,
    ) -> ScrollResult<T> {
        let key = self.key.unwrap_or_else(|| u.next_id());
        let id = u.id.with(("viewport", key));
        let mut state = u
            .ctx()
            .data(|d| d.get_temp::<ScrollState>(id))
            .unwrap_or_default();
        let mut area = u.remaining();
        area.max.y = area.max.y.min(area.min.y + self.max_h);
        let size = area.size().max(Delta::ZERO);
        let mut offset = state.offset;
        let wheel = u.accepts_gesture(area);
        if let (Some(new), Some(old)) = (self.zoom, state.zoom)
            && new.scale != old.scale
            && old.scale > 0.
        {
            let pointer = u
                .input(|i| i.pointer.pos)
                .filter(|_| wheel)
                .unwrap_or_else(|| area.center());
            offset = new.anchored(old, offset, pointer - area.min);
            // A vertically resized sidebar must stay horizontally stationary
            // even on the resize frame, before the extent is known.
            if !self.x {
                offset.x = 0.;
            }
            if !self.y {
                offset.y = 0.;
            }
            state.carry = Delta::ZERO;
        }
        state.zoom = self.zoom;
        if wheel && u.input(|i| i.scroll != Delta::ZERO) {
            let delta = u.input(|i| i.scroll);
            let carry = state.carry;
            if self.x {
                let dx = if !self.y && delta.x.abs() < delta.y.abs() {
                    delta.y
                } else {
                    delta.x
                };
                offset.x = pan(offset.x, dx, state.extent.x - size.x, &mut state.carry.x);
            }
            if self.y {
                offset.y = pan(
                    offset.y,
                    delta.y,
                    state.extent.y - size.y,
                    &mut state.carry.y,
                )
            }
            if offset != state.offset || state.carry != carry {
                u.input_mut(|i| {
                    i.scroll = Delta::ZERO;
                    i.wheel.turn = 0.;
                })
            }
        }
        if let Some(x) = self.offset[0] {
            state.carry.x = 0.;
            offset.x = x.max(0.)
        }
        if let Some(y) = self.offset[1] {
            state.carry.y = 0.;
            offset.y = y.max(0.)
        }
        let mut child = u.child(id, area.translate(-offset), Layout::top_down(Align::Min));
        child.set_clip_rect(area.intersect(u.clip_rect()));
        let reveal = Rc::new(Cell::new(None));
        child.reveal = Some(reveal.clone());
        let inner = f(
            &mut child,
            Rect::from_min_size(Location::ZERO + offset, size),
        );
        state.extent = child.min_rect().size();
        let shown = vec2(
            if !self.width_fixed && self.x {
                size.x.min(state.extent.x)
            } else {
                size.x
            },
            if !self.height_fixed && self.y {
                size.y.min(state.extent.y)
            } else {
                size.y
            },
        );
        let rect = u.reserve(shown);
        state.offset = offset;
        if let Some((r, align)) = reveal.get() {
            state.offset.x += adjust(r.left(), r.right(), rect.left(), rect.right(), align);
            state.offset.y += adjust(r.top(), r.bottom(), rect.top(), rect.bottom(), align);
        }
        let extent = state.extent;
        state.offset.x = if self.x {
            state.offset.x.clamp(0., (extent.x - shown.x).max(0.))
        } else {
            0.
        };
        state.offset.y = if self.y {
            state.offset.y.clamp(0., (extent.y - shown.y).max(0.))
        } else {
            0.
        };
        if self.bars {
            if self.y && extent.y > shown.y + 0.5 {
                bar(
                    u,
                    id.with("y"),
                    rect,
                    true,
                    extent.y,
                    &mut state.offset.y,
                    &mut state.thumbs[1],
                )
            }
            if self.x && extent.x > shown.x + 0.5 {
                bar(
                    u,
                    id.with("x"),
                    rect,
                    false,
                    extent.x,
                    &mut state.offset.x,
                    &mut state.thumbs[0],
                )
            }
        }
        if offset != state.offset {
            state.carry = Delta::ZERO;
            u.ctx().request_repaint()
        }
        u.ctx().data_mut(|d| d.insert_temp(id, state));
        ScrollResult { inner, state }
    }
}
fn adjust(lo: f32, hi: f32, min: f32, max: f32, align: Option<Align>) -> f32 {
    if let Some(a) = align {
        return lo - min - a.offset(max - min - (hi - lo));
    }
    if lo < min {
        lo - min
    } else if hi > max {
        (hi - max).min((lo - min).max(0.))
    } else {
        0.
    }
}
fn bar(
    u: &mut Pane,
    id: Id,
    r: Rect,
    vertical: bool,
    extent: f32,
    offset: &mut f32,
    grab: &mut Option<ThumbDrag>,
) {
    let (start, length) = if vertical {
        (r.top(), r.height())
    } else {
        (r.left(), r.width())
    };
    if length < 22. {
        return;
    }
    let thumb = (length * length / extent).max(20.).min(length - 1.);
    let scale = (extent - length) / (length - thumb);
    let pos = *offset / scale;
    let axis = |pt: Location| if vertical { pt.y - start } else { pt.x - start };
    let on_thumb = |at: f32| (pos - 1.0..=pos + thumb + 1.0).contains(&at);
    let area = if vertical {
        Rect::from_min_size(r.right_top() - vec2(9., 0.), vec2(9., length))
    } else {
        Rect::from_min_size(r.left_bottom() - vec2(0., 8.), vec2(length, 8.))
    };
    let response = u.interact(area, id, Interaction::click_and_drag());
    // A tap on a thumb must be a no-op. Recentring it by even one pixel
    // can jump past thousands of rows. Keep the original grip after the
    // pointer moves beyond the track and on a coalesced release frame.
    if response.clicked()
        && let Some(p) = response.interact_pointer_pos()
        && !on_thumb(axis(p))
    {
        *offset = ((axis(p) - thumb * 0.5) * scale).clamp(0., extent - length);
    }
    if let Some(p) = response.drag_origin() {
        let at = axis(p);
        *grab = Some(ThumbDrag {
            at: if on_thumb(at) { at } else { pos + thumb * 0.5 },
            offset: *offset,
        });
    }
    if let Some(drag) = *grab {
        if u.input(|i| i.key_pressed(Key::Escape)) {
            *offset = drag.offset.min(extent - length);
            *grab = None;
        } else if (response.dragged() || response.drag_stopped())
            && let Some(p) = response.interact_pointer_pos()
        {
            *offset = (drag.offset + (axis(p) - drag.at) * scale).clamp(0., extent - length);
        }
        if !response.dragged() {
            *grab = None;
        }
    }
    let pos = *offset / scale;
    if response.dragged() {
        u.ctx().set_cursor_icon(Cursor::Grabbing);
    } else if response.hover_pos().is_some_and(|p| on_thumb(axis(p))) {
        u.ctx().set_cursor_icon(Cursor::Grab);
    }
    let active = response.hovered() || response.dragged();
    let width = if active { 6. } else { 3.5 };
    let track = if vertical {
        Rect::from_min_size(
            pos2(r.right() - width - 1.5, r.top() + pos),
            vec2(width, thumb),
        )
    } else {
        Rect::from_min_size(
            pos2(r.left() + pos, r.bottom() - width - 1.5),
            vec2(thumb, width),
        )
    };
    u.painter().rect_filled(
        track,
        width * 0.5,
        if active {
            Ink::pair_rgba(0x54656f9e, 0xbdd4ddbf)
        } else {
            Ink::pair_rgba(0x69787e50, 0xadc4cd6a)
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trackpad_scrollbar_keeps_its_grip_and_uses_the_release_position() {
        let ctx = CanvasContext::default();
        let show = |events| {
            let mut y = 0.;
            ctx.run(
                FrameInput {
                    screen_rect: Some(Rect::from_min_size(Location::ZERO, vec2(200., 400.))),
                    events,
                    focused: true,
                    ..Default::default()
                },
                |ctx| {
                    let mut ui = Pane::root(ctx);
                    y = Scroller::vertical()
                        .auto_shrink([false, false])
                        .show(&mut ui, |u| u.set_min_height(31_000_000.))
                        .state
                        .offset
                        .y;
                },
            );
            y
        };
        let pt = |y| pos2(197., y);
        let button = |y, pressed| Event::PointerButton {
            pos: pt(y),
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        show(vec![]);
        show(vec![button(17., true)]);
        assert_eq!(show(vec![button(17., false)]), 0.);
        show(vec![button(17., true)]);
        let half = show(vec![button(207., false)]);
        assert!((half - 15_499_800.).abs() < 2., "{half}");
        show(vec![button(207., true)]);
        assert_eq!(show(vec![Event::PointerMoved(pt(600.))]), 30_999_600.);
        assert_eq!(show(vec![Event::PointerMoved(pt(470.))]), 30_999_600.);
        assert_eq!(show(vec![button(207., false)]), half);
    }

    #[test]
    fn trackpad_fractional_motion_at_the_end_of_a_large_sheet_is_preserved() {
        let mut value = 27_900_000.;
        let mut carry = 0.;
        for _ in 0..32 {
            value = pan(value, -0.25, 31_000_000., &mut carry);
        }
        assert_eq!(value, 27_900_008.);
        for _ in 0..32 {
            value = pan(value, 0.25, 31_000_000., &mut carry);
        }
        assert_eq!(value, 27_900_000.);
        assert_eq!(pan(value, -0.5, value, &mut carry), value);
        assert_eq!(carry, 0.);
    }

    #[test]
    fn trackpad_inertial_tail_pans_without_turning_pages() {
        let mut w = Wheel::default();
        let slide = Id::new("slide");
        let across = vec2(-90., 2.);
        assert!(w.receive(Some(0.01), across, MouseWheelUnit::Point));
        assert_eq!(w.turn(slide, across, false, PageSwipes::Both), 0);
        w.end();
        assert!(w.receive(Some(0.02), across, MouseWheelUnit::Point));
        assert_eq!(w.mode(Modifiers::COMMAND), (false, false));
        assert_eq!(w.turn(slide, across, true, PageSwipes::Both), 0);
        w.begin();
        assert!(w.receive(Some(0.03), across, MouseWheelUnit::Point));
        assert_eq!(w.turn(slide, across, true, PageSwipes::Horizontal), 1);
        assert!(!w.receive(Some(0.04), across, MouseWheelUnit::Point));
        w.end();
        assert!(!w.receive(Some(0.47), across, MouseWheelUnit::Point));
        assert!(!w.receive(Some(0.52), -across, MouseWheelUnit::Point));
        w.begin();
        assert!(w.receive(Some(0.53), -across, MouseWheelUnit::Point));
        assert_eq!(w.turn(slide, -across, true, PageSwipes::Both), -1);
        assert!(w.receive(Some(0.54), across, MouseWheelUnit::Line));
        assert_eq!(w.turn(slide, across, true, PageSwipes::Off), 1);
    }

    #[test]
    fn a_fresh_mouse_notch_pans_immediately_after_turning_a_page() {
        for windows in [false, true] {
            let mut w = Wheel::default();
            let page = Id::new("page");
            let units = |sent| {
                if windows {
                    MouseWheelUnit::Windows { sent, fine: false }
                } else {
                    MouseWheelUnit::Line
                }
            };
            let step = vec2(0., -84.);
            assert!(w.receive(Some(0.), step, units(0)));
            assert_eq!(w.turn(page, step, true, PageSwipes::Off), 1);
            assert!(w.receive(Some(0.08), step, units(80)));
            // The new page consumed the wheel motion. Only a small delta
            // remains at the bottom, so do not carry over the previous turn.
            assert_eq!(w.turn(page, vec2(0., -4.), true, PageSwipes::Off), 0);
            assert!(w.receive(Some(0.16), step, units(160)));
            assert_eq!(w.turn(page, step, true, PageSwipes::Off), 1);
        }
    }

    #[test]
    fn trackpad_windows_page_units_and_scroll_jitter_stay_bounded() {
        let unit = |sent| MouseWheelUnit::Windows { sent, fine: true };
        let rect = Some(Rect::from_min_size(Location::ZERO, vec2(1200., 800.)));
        let one_page = vec2(0., -(u32::MAX as f32));
        assert_eq!(unit(0).points(one_page, rect), vec2(0., -560.));
        assert_eq!(unit(0).points(one_page * 0.25, rect), vec2(0., -140.));
        let mut w = Wheel::default();
        let mut turn = |sent, lines, frame| {
            let d = unit(sent).points(vec2(0., lines), rect);
            if w.receive(Some(frame), d, unit(sent)) {
                w.turn(Id::new("deck"), d, true, PageSwipes::Both)
            } else {
                0
            }
        };
        assert_eq!(turn(200, -2., 0.), 1);
        assert_eq!(turn(350, -2., 0.5), 0);
        assert_eq!(turn(360, 0.075, 0.6), 0);
        assert_eq!(turn(368, -2., 0.7), 0);
        assert_eq!(turn(400, 2., 0.8), -1);
        assert_eq!(turn(850, 2., 0.9), -1);
    }
}
