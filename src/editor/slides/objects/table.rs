//! Inside an open table, freeze the gesture at mouse-down. Draw one divider
//! while dragging and rebuild the native drawing just once, on release.
use super::*;
use qingban::office::slides::{Graphic, SlideTable};

#[derive(Clone, Copy)]
pub(super) enum Gesture {
    Move,
    Select(bool),
    Resize(Divider),
    Cancelled,
}

#[derive(Clone, Copy)]
pub(super) struct Divider {
    axis: usize,
    index: usize,
    at: f32,
}

type Frame = geometry::Box2;

impl Divider {
    fn near(t: &SlideTable, g: Frame, p: Location) -> Option<Self> {
        let [x, y] = g.local(p);
        let (r, c) = t.cell_at(x, y);
        let span = t.span_at(r, c);
        // Only the visible sides of a merged rectangle are adjustable.
        let [l, top, w, h] = t.cell_bounds(r, c);
        let (left, right) = if t.rtl {
            (c + span.cols, c)
        } else {
            (c, c + span.cols)
        };
        [
            (0, left, l, w, t.cols()),
            (0, right, l + w, w, t.cols()),
            (1, r, top, h, t.rows()),
            (1, r + span.rows, top + h, h, t.rows()),
        ]
        .into_iter()
        .filter_map(|(axis, index, at, size, count)| {
            let scale = [g.rect.width(), g.rect.height()][axis];
            let distance = ([x, y][axis] - at).abs() * scale;
            (index > 0 && index < count && distance <= (size * scale * 0.2).min(4.5))
                .then_some((distance, Self { axis, index, at }))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, d)| d)
    }
    fn cursor(self, g: Frame) -> Cursor {
        let p = if self.axis == 0 { [1., 0.] } else { [0., 1.] };
        resize_cursor(g.point(p) - g.point([0., 0.]))
    }
    fn resize(
        self,
        ui: &Pane,
        t: &SlideTable,
        g: Frame,
        points: (Location, Location, Delta),
        zoom: f32,
        release: bool,
    ) -> Option<Graphic> {
        let (press, pointer, motion) = points;
        let column = self.axis == 0;
        let dims = if column { &t.widths } else { &t.heights };
        let i = self.index;
        if i >= dims.len() {
            return None;
        }
        let pixels = [g.rect.width(), g.rect.height()][self.axis];
        let sum = dims.iter().sum::<f32>();
        let dir = if column && t.rtl { -1. } else { 1. };
        let units = sum * zoom / pixels;
        let old = dims[i - 1];
        let total = old + dims[i];
        let min = (units * 10.).min(total * 0.25);
        let dx = g.local(pointer)[self.axis] - g.local(press)[self.axis];
        // Keep the frame and all non-adjacent dimensions unchanged.
        let a = (old + dx * sum * dir).clamp(min.min(old), total - min.min(dims[i]));
        let b = total - a;
        if release {
            if (a - old).abs() < 0.01 || a <= 0. || b <= 0. {
                return None;
            }
            let mut next = t.clone();
            let dims = if column {
                &mut next.widths
            } else {
                &mut next.heights
            };
            dims[i - 1] = a;
            dims[i] = b;
            return Some(Graphic::Table(next));
        }
        let x = self.at + dir * (a - old) / sum;
        let line = if column {
            [[x, 0.], [x, 1.]]
        } else {
            [[0., x], [1., x]]
        };
        let screen = g.local(pointer)[self.axis] - g.local(pointer - motion)[self.axis];
        let axis = if column { [screen, 0.] } else { [0., screen] };
        follow_pointer(ui, pointer, g.point(axis) - g.point([0., 0.]));
        ui.ctx().set_cursor_icon(self.cursor(g));
        ui.painter()
            .line_segment(line.map(|p| g.point(p)), Stroke::new(2., GREEN));
        let clip = ui.clip_rect();
        if clip.width() > 116. && clip.height() > 32. {
            let p = pos2(
                pointer.x.clamp(clip.left() + 56., clip.right() - 56.),
                (pointer.y - 24.).clamp(clip.top() + 15., clip.bottom() - 15.),
            );
            let name = if column { "列宽" } else { "行高" };
            ui.painter()
                .rect_filled(Rect::from_center_size(p, vec2(108., 24.)), 4, GREEN);
            label(
                ui.painter(),
                p,
                Align2::CENTER_CENTER,
                format!("{name} {:.1} pt", a / units),
                font(12.),
                WHITE,
            );
        }
        None
    }
}

pub(super) fn interact(
    ui: &Pane,
    v: &mut View,
    t: &SlideTable,
    hit: &Hit,
    g: Frame,
    page: Rect,
) -> (bool, Option<Graphic>) {
    let mods = ui.input(|i| i.modifiers);
    let Some((press, pointer, motion)) = drag_points(v, hit, page) else {
        if !mods.command
            && !mods.shift
            && let Some(pos) = hit.hover_pos()
            && let Some(edge) = Divider::near(t, g, pos)
        {
            ui.ctx().set_cursor_icon(edge.cursor(g));
        }
        return (false, None);
    };
    let mode = *v.objects.table_drag.get_or_insert_with(|| {
        if mods.command {
            Gesture::Move
        } else if !mods.shift
            && let Some(edge) = Divider::near(t, g, press)
        {
            Gesture::Resize(edge)
        } else {
            Gesture::Select(mods.shift)
        }
    });
    match mode {
        Gesture::Move => (false, None),
        Gesture::Cancelled => (true, None),
        Gesture::Resize(edge) => (
            true,
            edge.resize(
                ui,
                t,
                g,
                (press, pointer, motion),
                v.zoom,
                hit.drag_stopped(),
            ),
        ),
        Gesture::Select(extend) => {
            follow_pointer(ui, pointer, motion);
            if !extend {
                let [x, y] = g.local(press);
                v.graphic.pick(t.cell_at(x, y), false);
            }
            let [x, y] = g.local(pointer);
            v.graphic.pick(t.cell_at(x, y), true);
            ui.ctx().set_cursor_icon(Cursor::Crosshair);
            ui.ctx().request_repaint();
            (true, None)
        }
    }
}
