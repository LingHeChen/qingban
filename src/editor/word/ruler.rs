//! The ruler is stationary in Y. Its zero comes from the laid-out column, so
//! horizontal scrolling, zoom, and mixed section sizes use the paper transform.
use super::*;
use qingban::printing::POINTS_PER_MM;
use std::ops::Range;

const HEIGHT: f32 = 30.;
const CM: f32 = POINTS_PER_MM * 10.;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Handle {
    First,
    Left,
    Right,
}

#[derive(Clone, Copy)]
struct Indents {
    first: f32,
    left: f32,
    right: f32,
    width: f32,
}
impl Indents {
    fn read(p: &Paragraph, row: &paper::Row, scale: f32) -> Self {
        Self {
            first: p.first_indent(),
            left: p.inset(),
            right: p.right_indent(),
            width: row.line_width / scale + frame_inset(p) + p.right_indent(),
        }
    }
    fn x(self, handle: Handle) -> f32 {
        match handle {
            Handle::First => self.left + self.first,
            Handle::Left => self.left,
            Handle::Right => self.width - self.right,
        }
    }
}
impl Handle {
    fn name(self, value: f32) -> &'static str {
        match self {
            Self::First if value < 0. => "悬挂缩进",
            Self::First => "首行缩进",
            Self::Left => "左缩进",
            Self::Right => "右缩进",
        }
    }
    fn value(self, i: &mut Indents) -> &mut f32 {
        match self {
            Self::First => &mut i.first,
            Self::Left => &mut i.left,
            Self::Right => &mut i.right,
        }
    }

    // Inspect the complete selection once at drag start. Use the intersection
    // of limits so a narrow section cannot silently collapse to a 1 pt column.
    fn limits(self, lines: Range<usize>, doc: &Word, paper: &Paper) -> Option<[f32; 2]> {
        let scale = paper.geometry[1];
        let (mut lo, mut hi): (f32, f32) = (-720., 720.);
        for j in lines {
            if !doc.can_adjust_indents(j) {
                return None;
            }
            let p = &doc.lines[j];
            let ind = Indents::read(p, &paper.rows[j], scale);
            let space = ind.width - p.style.size.max(12.);
            let (min, max) = match self {
                Self::First => (-ind.left, space - ind.left - ind.right),
                Self::Left => ((-ind.first).max(0.), space - ind.right - ind.first.max(0.)),
                Self::Right => (0., space - ind.left - ind.first.max(0.)),
            };
            lo = lo.max((min * 20.).ceil() / 20.);
            hi = hi.min((max * 20.).floor() / 20.);
        }
        (lo < hi).then_some([lo, hi])
    }

    fn apply(self, value: f32, lines: Range<usize>, doc: &mut Word, v: &mut View) {
        for j in lines {
            let p = &mut doc.lines[j];
            match self {
                Self::First if p.first_indent() != value => p.set_first_indent_points(value),
                Self::First => {}
                Self::Left => p.indent = value,
                Self::Right => p.set_right_indent(value),
            }
        }
        v.edit();
        selection::restore_focus(v);
    }

    fn marker(self, r: Rect, x: f32) -> Rect {
        let y = if self == Self::First { -1. } else { 1. };
        Rect::from_center_size(
            pos2(x, r.center().y + y * HEIGHT * 0.25),
            vec2(18., HEIGHT * 0.5),
        )
    }
    fn draw(self, bar: &Pane, x: f32, highlight: bool) {
        let c = self.marker(bar.max_rect(), x).center();
        let sign = if self == Self::First { 1. } else { -1. };
        let points = [(-6., -5.), (6., -5.), (6., 0.), (0., 5.), (-6., 0.)]
            .map(|(x, y)| c + vec2(x, y * sign));
        bar.painter().add(Primitive::convex_polygon(
            points.into(),
            if highlight { INK } else { GREEN },
            Stroke::new(1., WHITE),
        ));
    }
}

#[derive(Clone, Copy)]
struct Drag {
    id: Id,
    scale: f32,
    anchor: f32,
    limits: [f32; 2],
}

pub(super) fn reserve(ui: &mut Pane, area: &mut Rect, v: &mut View) -> Option<Pane> {
    if !v.word_ruler || area.height() < HEIGHT + 32. {
        return None;
    }
    let r = Rect::from_min_size(area.min, vec2(area.width(), HEIGHT));
    area.min.y += HEIGHT;
    let bar = sub(ui, r, "word-ruler");
    // Intercept Esc before a cross-paragraph text selection can consume it.
    if ui.ctx().data(|s| s.get_temp::<Drag>(bar.id()).is_some())
        && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
    {
        ui.ctx().data_mut(|s| s.remove::<Drag>(bar.id()));
        selection::restore_focus(v);
    }
    Some(bar)
}

fn ticks(bar: &Pane, start: f32, ind: Indents, scale: f32) {
    let r = bar.max_rect();
    let p = bar.painter();
    p.rect_filled(r, 0, PALE);
    let end = start + ind.width * scale;
    p.rect_filled(
        Rect::from_min_max(pos2(start, r.top()), pos2(end, r.bottom())),
        0,
        WHITE,
    );
    line(p, r.left_bottom(), r.right_bottom(), LINE);
    let step_cm = if CM * scale < 25. { 2 } else { 1 };
    let step = CM * scale * step_cm as f32;
    let divisions = if step < 32. { 2 } else { 4 };
    let spacing = step / divisions as f32;
    let first = ((r.left() - start) / spacing).ceil().max(0.) as usize;
    let last = ((r.right().min(end) - start) / spacing).floor() as usize;
    for n in first..=last {
        let x = start + n as f32 * spacing;
        if n == 0 {
            line(p, pos2(x, r.top()), pos2(x, r.bottom()), LINE);
        } else if n.is_multiple_of(divisions)
            && [Handle::First, Handle::Left, Handle::Right]
                .iter()
                .all(|&h| (x - (start + ind.x(h) * scale)).abs() > 11.)
        {
            let cm = n / divisions * step_cm;
            label(
                p,
                pos2(x, r.center().y),
                Align2::CENTER_CENTER,
                cm,
                font(11.),
                SUB,
            );
        } else {
            let tick = vec2(0., if n.is_multiple_of(2) { 3. } else { 1.5 });
            let center = pos2(x, r.center().y);
            line(p, center - tick, center + tick, LIGHT);
        }
    }
    if start > r.left() + 45. {
        label(
            p,
            r.left_center() + vec2(10., 0.),
            Align2::LEFT_CENTER,
            "厘米",
            font(11.),
            SUB,
        );
    }
}

fn guide(content: &mut Pane, x: f32, marker: Handle, value: f32, pointer: f32, dx: f32) {
    let r = content.clip_rect();
    if r.width() < 135. || r.height() < 33. {
        return;
    }
    let p = content.painter();
    line(p, pos2(x, r.top()), pos2(x, r.bottom()), GREEN);
    let tip = pos2(x.clamp(r.left() + 66., r.right() - 66.), r.top() + 17.);
    p.rect_filled(Rect::from_center_size(tip, vec2(128., 24.)), 4, GREEN);
    label(
        p,
        tip,
        Align2::CENTER_CENTER,
        format!("{} {:.2} 厘米", marker.name(value), value.abs() / CM),
        font(12.),
        WHITE,
    );
    let edge = if pointer < r.left() + 15. && dx < -1. {
        r.left() - 14.
    } else if pointer > r.right() - 15. && dx > 1. {
        r.right() + 14.
    } else {
        return;
    };
    content.scroll_to_rect(
        Rect::from_min_size(pos2(edge, r.center().y), Delta::ZERO),
        None,
    );
}

pub(super) fn show(
    bar: &Pane,
    content: &mut Pane,
    doc: &mut Word,
    v: &mut View,
    paper: &Paper,
    origin: Delta,
) {
    let existing = bar.ctx().data_mut(|s| {
        let drag = s.get_temp::<Drag>(bar.id());
        s.remove::<Drag>(bar.id());
        drag
    });
    let selected = selection::paragraphs(selection::selected(v));
    let index = selected.start;
    let (Some(row), Some(p)) = (paper.rows.get(index), doc.lines.get(index)) else {
        return;
    };
    let scale = paper.geometry[1];
    let mut ind = Indents::read(p, row, scale);
    let zero = origin.x + row.rect.left() + row.starts.first().map_or(0., |(_, p)| p.x)
        - frame_inset(p) * scale;
    if !content.is_enabled()
        || v.word_tracking
        || v.word_brush.is_some()
        || v.word_selection.protected()
        || v.word_selection.cells.is_some()
        || !doc.can_adjust_indents(index)
    {
        ticks(bar, zero, ind, scale);
        bar.interact(bar.max_rect(), bar.id(), Interaction::hover())
            .on_hover_text("请选择普通正文段落调整缩进");
        return;
    }

    let markers = [Handle::First, Handle::Left, Handle::Right];
    let mut active = None;
    for marker in markers {
        let id = bar.id().with((v.revision, &selected, marker));
        let r = marker.marker(bar.max_rect(), zero + ind.x(marker) * scale);
        let hit = bar.interact(r, id, Interaction::click_and_drag());
        if hit.hovered() && !(hit.dragged() || hit.drag_stopped()) {
            active = Some(marker);
            let n = *marker.value(&mut ind);
            hit.on_hover_cursor(Cursor::ResizeHorizontal)
                .on_hover_text(format!(
                    "{} {:.2} 厘米，拖动调整",
                    marker.name(n),
                    n.abs() / CM
                ));
            continue;
        }
        if v.changed || !(hit.dragged() || hit.drag_stopped()) {
            continue;
        }
        let Some(pointer) = hit.interact_pointer_pos() else {
            continue;
        };
        let drag = if let Some(press) = hit.drag_origin() {
            let Some(limits) = marker.limits(selected.clone(), doc, paper) else {
                v.message("请选择可调整缩进的普通正文段落");
                return;
            };
            Drag {
                id,
                scale,
                anchor: press.x - origin.x,
                limits,
            }
        } else if let Some(drag) = existing.filter(|d| d.id == id && d.scale == scale) {
            drag
        } else {
            continue;
        };
        let dx = pointer.x - origin.x - drag.anchor;
        let value = marker.value(&mut ind);
        let raw = *value + dx / scale * if marker == Handle::Right { -1. } else { 1. };
        let [lo, hi] = drag.limits;
        let raw = if raw.abs() * scale < 2. { 0. } else { raw };
        let next = ((raw * 20.).round() / 20.).clamp(lo, hi);
        if hit.drag_stopped() {
            if dx.abs() >= 1. && *value != next {
                marker.apply(next, selected, doc, v);
                *value = next;
            }
            break;
        }
        *value = next;
        bar.ctx().data_mut(|s| s.insert_temp(bar.id(), drag));
        bar.ctx().set_cursor_icon(Cursor::ResizeHorizontal);
        active = Some(marker);
        guide(
            content,
            zero + ind.x(marker) * scale,
            marker,
            next,
            pointer.x,
            dx,
        );
        break;
    }
    ticks(bar, zero, ind, scale);
    for marker in markers {
        marker.draw(bar, zero + ind.x(marker) * scale, active == Some(marker));
    }
}
