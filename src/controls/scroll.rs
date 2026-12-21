//! Viewport offsets are content-local logical pixels. Lay out only visible
//! rows on large sheets, and keep the offset independent of the row count.
use super::*;
use std::ops::Range;

#[derive(Default, Clone, Copy)]
pub struct ScrollState {
    pub offset: Delta,
    extent: Delta,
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
        let allowed = {
            let route = u.ctx().0.route.borrow();
            (route.flyouts.is_empty() || u.brush.order >= Order::Menu(0))
                && (!route.prev_modal || u.brush.order >= Order::Dialog)
        };
        let pointer = u.input(|i| i.pointer.pos);
        let wheel = allowed
            && u.enabled
            && pointer.is_some_and(|p| area.intersect(u.clip_rect()).contains(p));
        if wheel {
            let delta = u.input(|i| i.scroll);
            if self.x {
                let dx = if !self.y && delta.x.abs() < delta.y.abs() {
                    delta.y
                } else {
                    delta.x
                };
                offset.x = (offset.x - dx).clamp(0., (state.extent.x - size.x).max(0.));
            }
            if self.y {
                offset.y = (offset.y - delta.y).clamp(0., (state.extent.y - size.y).max(0.))
            }
            if offset != state.offset {
                u.input_mut(|i| i.scroll = Delta::ZERO)
            }
        }
        if let Some(x) = self.offset[0] {
            offset.x = x.max(0.)
        }
        if let Some(y) = self.offset[1] {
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
                bar(u, id.with("y"), rect, true, extent.y, &mut state.offset.y)
            }
            if self.x && extent.x > shown.x + 0.5 {
                bar(u, id.with("x"), rect, false, extent.x, &mut state.offset.x)
            }
        }
        if offset != state.offset {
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
fn bar(u: &mut Pane, id: Id, r: Rect, vertical: bool, extent: f32, offset: &mut f32) {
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
    let area = if vertical {
        Rect::from_min_size(r.right_top() - vec2(9., 0.), vec2(9., length))
    } else {
        Rect::from_min_size(r.left_bottom() - vec2(0., 8.), vec2(length, 8.))
    };
    let response = u.interact(area, id, Interaction::click_and_drag());
    if response.clicked()
        && let Some(p) = response.interact_pointer_pos()
    {
        let at = if vertical { p.y } else { p.x };
        *offset = ((at - start - thumb * 0.5) * scale).clamp(0., extent - length);
    } else if response.dragged() {
        let d = response.drag_delta();
        *offset = (*offset + if vertical { d.y } else { d.x } * scale).clamp(0., extent - length);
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
        Ink(if active { 0x54656f9e } else { 0x69787e50 }),
    );
}
