//! The divider has its own hit target above both scroll regions, so the
//! pointer stays captured even when a rapid drag crosses the document.
use super::*;

#[derive(Default)]
pub(super) struct Rail {
    pub preferred: Option<f32>,
    saved: bool,
    grab: Option<f32>,
    highlight: Option<Rect>,
}
impl Rail {
    pub(super) fn take_change(&mut self) -> Option<Option<f32>> {
        std::mem::take(&mut self.saved).then_some(self.preferred)
    }
}

fn limits(kind: Kind, available: f32) -> (f32, f32) {
    let (min, max) = if kind == Kind::Pdf {
        (136., 430.)
    } else {
        (148., 520.)
    };
    let top = (available - 300.)
        .max(min)
        .min(max)
        .min((available - 132.).max(0.))
        .floor();
    (min.min(top), top)
}
pub(super) fn dragging(v: &View) -> bool {
    v.rail.grab.is_some()
}
pub(super) fn width(ui: &Pane, area: Rect, v: &mut View, kind: Kind, default: f32) -> f32 {
    let rail = &mut v.rail;
    let (min, max) = limits(kind, area.width());
    let fit = |x: f32| x.round().clamp(min, max);
    let current = fit(rail.preferred.unwrap_or(default));
    let divider = |width: f32| {
        Rect::from_min_size(
            pos2(area.left() + width - 3., area.top()),
            vec2(9., area.height()),
        )
    };
    rail.highlight = None;
    if !ui.is_enabled() || max <= min {
        rail.grab = None;
        return current;
    }
    let id = ui.id().with(("outline-divider", kind.ext()));
    let mut overlay = Pane::suggestions(ui.ctx(), id, area);
    overlay.set_clip_rect(ui.clip_rect().intersect(area));
    let response = overlay.interact(divider(current), id, Interaction::click_and_drag());
    if let Some(origin) = response.drag_origin() {
        rail.grab = Some(origin.x - area.left() - current);
    }
    if response.double_clicked() {
        rail.preferred = None;
        rail.saved = true;
    } else if (response.dragged() || response.drag_stopped())
        && let (Some(pointer), Some(grab)) = (response.interact_pointer_pos(), rail.grab)
    {
        rail.preferred = Some(fit(pointer.x - area.left() - grab));
        rail.saved = response.drag_stopped();
    }
    if !response.dragged() {
        rail.grab = None
    }
    let result = fit(rail.preferred.unwrap_or(default));
    if response.hovered() || response.dragged() {
        rail.highlight = Some(divider(result));
        if !response.dragged() {
            response.on_hover_text("拖动调整目录宽度，双击恢复默认");
        }
    }
    if response.drag_stopped() || response.double_clicked() {
        ui.ctx().request_repaint();
    }
    result
}

pub(super) fn edge(ui: &Pane, v: &View, _kind: Kind) {
    if let Some(r) = v.rail.highlight {
        ui.ctx().set_cursor_icon(Cursor::ResizeHorizontal);
        let p = ui.painter();
        let line = Rect::from_min_size(r.min + vec2(2., 0.), vec2(2., r.height()));
        p.rect_filled(line, 0, GREEN.fade(if dragging(v) { 0.86 } else { 0.48 }));
        p.rect_filled(
            Rect::from_center_size(line.center(), vec2(4., 26.)),
            2,
            GREEN,
        );
    }
}
