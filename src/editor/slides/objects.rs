//! Selection and transforms live in slide points, so zoom changes, successive
//! small drags and animated repaints cannot accumulate rounding errors.
use super::*;
use std::collections::BTreeSet;

#[derive(Default)]
pub(in crate::editor) struct Tools {
    others: BTreeSet<usize>,
    drag: Option<Drag>,
    turn: Option<u64>,
    cancelled_marquee: bool,
    pub(super) no_snap: bool,
    pub(super) preserve_aspect: bool,
}
struct Drag {
    boxes: Vec<(usize, Rect)>,
    bounds: Rect,
    delta: Delta,
    group: u64,
    guides: [Option<f32>; 2],
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Action {
    Duplicate,
    Delete,
    Front,
    Back,
    Raise,
    Lower,
    Align(usize),
    Distribute(bool),
    Nudge(i8, i8),
}
impl Tools {
    pub(in crate::editor) fn clear(&mut self) {
        self.others.clear();
        self.drag = None;
        self.turn = None;
        self.cancelled_marquee = false;
    }
    pub(in crate::editor) fn multiple(&self) -> bool {
        !self.others.is_empty()
    }
    pub(super) fn selected_count(&self) -> usize {
        self.others.len() + 1
    }
}
pub(super) fn selectable(obj: &Object) -> bool {
    !obj.design.hidden && !obj.design.locked && obj.w > 0. && obj.h > 0.
}
pub(super) fn selected(v: &View, j: usize) -> bool {
    v.selection == Some(j) || v.selection.is_some() && v.objects.others.contains(&j)
}
pub(super) fn select(v: &mut View, j: Option<usize>) {
    if v.selection != j {
        v.graphic.close();
    }
    v.objects.clear();
    v.selection = j;
    v.editing = false;
    v.focus = None;
}
fn set(v: &mut View, indices: Vec<usize>) {
    select(v, None);
    v.objects.others.extend(indices);
    v.selection = v.objects.others.pop_last();
}
pub(super) fn toggle(v: &mut View, j: usize) {
    if v.selection == Some(j) {
        v.selection = v.objects.others.pop_last();
    } else if !v.objects.others.remove(&j) {
        v.objects.others.extend(v.selection.take());
        v.selection = Some(j);
    }
    v.editing = false;
    v.focus = None;
}
fn indices(v: &View, slide: &Slide) -> Vec<usize> {
    let mut list = vec![];
    if let Some(j) = v.selection {
        list.extend(
            v.objects
                .others
                .iter()
                .copied()
                .chain([j])
                .filter(|&i| slide.shapes.get(i).is_some_and(selectable)),
        );
        list.sort_unstable();
        list.dedup();
    }
    list
}
fn bounds(o: &Object) -> Rect {
    Rect::from_min_size(pos2(o.x, o.y), vec2(o.w, o.h))
}
fn visual(o: &Object) -> Rect {
    geometry::Box2 {
        angle: o.design.rotation,
        ..geometry::Box2::new(bounds(o))
    }
    .envelope()
}
fn boxes(slide: &Slide, ids: &[usize]) -> Option<Rect> {
    ids.iter()
        .map(|&i| visual(&slide.shapes[i]))
        .reduce(Rect::union)
}

// Keep the previous selection intact until release. Updating it mid-drag
// could open a media strip and change the zoom under the pointer.
pub(super) fn marquee(
    ui: &Pane,
    bg: &Hit,
    slide: &Slide,
    page: Rect,
    v: &mut View,
    cancel: bool,
) -> bool {
    let Some(area) = bg.drag_rect() else {
        v.objects.cancelled_marquee = false;
        return false;
    };
    v.objects.cancelled_marquee |= cancel;
    if v.objects.cancelled_marquee {
        return true;
    }
    let adding = ui.input(|i| i.modifiers.shift || i.modifiers.command);
    let mut ids = Vec::new();
    let color = rgb(0x177dd2);
    if bg.dragged() {
        ui.ctx().set_cursor_icon(Cursor::Crosshair);
        frame(ui.painter(), area, 0, color.fade(0.08), color);
    }
    for (j, o) in slide.shapes.iter().enumerate() {
        if !selectable(o) {
            continue;
        }
        let r = visual(o);
        let outer = Rect::from_min_size(page.min + r.min.to_vec2() * v.zoom, r.size() * v.zoom);
        let enclosed = area.contains_rect(outer) && page.intersects(outer);
        if enclosed || adding && selected(v, j) {
            ids.push(j);
            if bg.dragged() {
                outline_box(
                    ui.painter(),
                    object_rect(o, page, v.zoom),
                    o.design.rotation,
                    Stroke::new(1.4, color),
                );
            }
        }
    }
    if bg.drag_stopped() {
        set(v, ids);
        ui.ctx().request_repaint();
    }
    true
}
fn order(s: &mut Slide, v: &mut View, ids: &[usize], cmd: Action) -> bool {
    let mut order = (0..s.shapes.len()).collect::<Vec<_>>();
    let chosen = |j: &usize| ids.binary_search(j).is_ok();
    match cmd {
        Action::Front | Action::Back => order.sort_by_key(|j| chosen(j) == (cmd == Action::Front)),
        Action::Raise => {
            for j in (0..order.len() - 1).rev() {
                if chosen(&order[j]) && !chosen(&order[j + 1]) {
                    order.swap(j, j + 1);
                }
            }
        }
        Action::Lower => {
            for j in 1..order.len() {
                if chosen(&order[j]) && !chosen(&order[j - 1]) {
                    order.swap(j, j - 1);
                }
            }
        }
        _ => unreachable!(),
    }
    if order.iter().copied().eq(0..order.len()) {
        return false;
    }
    v.media.leave_page();
    let mut data = std::mem::take(&mut s.shapes)
        .into_iter()
        .map(Some)
        .collect::<Vec<_>>();
    s.shapes = order.iter().map(|&j| data[j].take().unwrap()).collect();
    set(
        v,
        order
            .iter()
            .enumerate()
            .filter_map(|(i, j)| chosen(j).then_some(i))
            .collect(),
    );
    true
}

pub(super) fn apply(d: &mut Deck, v: &mut View, cmd: Action) {
    use Action::*;
    let slide = &mut d.slides[v.index];
    let mut ids = indices(v, slide);
    let Some(group) = boxes(slide, &ids) else {
        return;
    };
    let mut changed = false;
    match cmd {
        Duplicate => {
            let shift = |end: f32, limit: f32| if end + 14. > limit { -14. } else { 14. };
            match slide.duplicate_objects(
                &ids,
                [
                    shift(group.right(), d.width),
                    shift(group.bottom(), d.height),
                ],
            ) {
                Ok(new) => {
                    set(v, new);
                    changed = true;
                }
                Err(e) => v.message(e.to_string()),
            }
        }
        Delete => {
            v.media.leave_page();
            slide.shapes.retain({
                let mut j = 0;
                move |_| {
                    let keep = ids.binary_search(&j).is_err();
                    j += 1;
                    keep
                }
            });
            slide.refresh_animation();
            select(v, None);
            changed = true;
        }
        Front | Back | Raise | Lower => changed = order(slide, v, &ids, cmd),
        Nudge(dx, dy) => {
            let delta = bounded_delta(group, vec2(dx as f32, dy as f32), vec2(d.width, d.height));
            if delta != Delta::ZERO {
                for &j in &ids {
                    let o = &mut slide.shapes[j];
                    o.x += delta.x;
                    o.y += delta.y;
                }
                use std::hash::{DefaultHasher, Hash, Hasher};
                let mut hash = DefaultHasher::new();
                ("nudge", v.index, ids).hash(&mut hash);
                let key = hash.finish();
                v.typing(key);
            }
        }
        Align(which) => {
            let r = if ids.len() == 1 {
                Rect::from_min_size(Location::ZERO, vec2(d.width, d.height))
            } else {
                group
            };
            for j in ids {
                let o = &mut slide.shapes[j];
                let before = visual(o);
                match which {
                    0 => o.x += r.left() - before.left(),
                    1 => o.x += r.center().x - before.center().x,
                    2 => o.x += r.right() - before.right(),
                    3 => o.y += r.top() - before.top(),
                    4 => o.y += r.center().y - before.center().y,
                    _ => o.y += r.bottom() - before.bottom(),
                }
                changed |= before != visual(o);
            }
        }
        Distribute(horizontal) => {
            if ids.len() < 3 {
                return;
            }
            let start = |o: &Object| {
                if horizontal {
                    visual(o).left()
                } else {
                    visual(o).top()
                }
            };
            let length = |o: &Object| {
                if horizontal {
                    visual(o).width()
                } else {
                    visual(o).height()
                }
            };
            ids.sort_by(|&a, &b| start(&slide.shapes[a]).total_cmp(&start(&slide.shapes[b])));
            let first = start(&slide.shapes[ids[0]]);
            let last = &slide.shapes[*ids.last().unwrap()];
            let extent = start(last) + length(last) - first;
            let gap = (extent - ids.iter().map(|&i| length(&slide.shapes[i])).sum::<f32>())
                / (ids.len() - 1) as f32;
            let mut pos = first;
            let n = ids.len();
            for (k, j) in ids.into_iter().enumerate() {
                let o = &mut slide.shapes[j];
                if k > 0 && k + 1 < n {
                    let delta = pos - start(o);
                    if delta.abs() > 0.0001 {
                        changed = true;
                        if horizontal {
                            o.x += delta
                        } else {
                            o.y += delta
                        }
                    }
                }
                pos += length(o) + gap;
            }
        }
    }
    if changed {
        v.edit();
    }
}
fn bounded_delta(r: Rect, d: Delta, limit: Delta) -> Delta {
    let bound =
        |x: f32, a: f32, b: f32, max: f32| x.clamp((1. - b).min(0.), (max - 1. - a).max(0.));
    vec2(
        bound(d.x, r.left(), r.right(), limit.x),
        bound(d.y, r.top(), r.bottom(), limit.y),
    )
}
pub(super) fn keyboard(ui: &Pane, d: &mut Deck, v: &mut View) {
    if !ui.is_enabled()
        || v.editing
        || ui.ctx().wants_keyboard_input()
        || Popup::is_any_open(ui.ctx())
    {
        return;
    }
    let key = |k| ui.input(|i| i.key_pressed(k));
    let m = ui.input(|i| i.modifiers);
    let list = || {
        d.slides[v.index]
            .shapes
            .iter()
            .enumerate()
            .filter_map(|(j, o)| selectable(o).then_some(j))
            .collect::<Vec<_>>()
    };
    if m.command && key(Key::A) {
        set(v, list());
        return;
    }
    if m.command && key(Key::D) && v.selection.is_some() {
        apply(d, v, Action::Duplicate);
        return;
    }
    if key(Key::Tab) && !m.command && !m.alt {
        let ids = list();
        let n = ids.len();
        if n > 0 {
            let pos = ids.iter().position(|j| Some(*j) == v.selection);
            let next = if m.shift {
                (pos.unwrap_or(0) + n - 1) % n
            } else {
                pos.map_or(0, |i| (i + 1) % n)
            };
            select(v, Some(ids[next]));
        }
        return;
    }
    if v.selection.is_none() || key(Key::PageDown) || key(Key::PageUp) {
        edit::page_keys(ui, v, d.slides.len(), true);
        return;
    }
    if key(Key::Delete) || key(Key::Backspace) {
        apply(d, v, Action::Delete);
        return;
    }
    if (key(Key::Enter) || key(Key::F2))
        && let Some(i) = v.selection
        && let Some(obj) = d.slides[v.index].shapes.get(i)
    {
        if obj.graphic().is_some() {
            open_graphic(v, i);
            v.graphic.focus();
        } else if obj.editable {
            select(v, Some(i));
            v.editing = true;
            v.focus = Some(obj.text.chars().count());
        } else if obj.media.is_some() {
            v.media.request = Some(i);
        }
        return;
    }
    let (dx, dy) = (
        key(Key::ArrowRight) as i8 - key(Key::ArrowLeft) as i8,
        key(Key::ArrowDown) as i8 - key(Key::ArrowUp) as i8,
    );
    if dx == 0 && dy == 0 {
        return;
    }
    if m.command && dy != 0 {
        apply(
            d,
            v,
            match (dy < 0, m.shift) {
                (true, true) => Action::Front,
                (true, false) => Action::Raise,
                (false, true) => Action::Back,
                (false, false) => Action::Lower,
            },
        );
    } else if !m.command {
        let n = if m.shift { 10 } else { 1 };
        apply(d, v, Action::Nudge(dx * n, dy * n));
    }
}

fn actions(u: &mut Pane, multiple: bool, n: usize) -> Option<Action> {
    use Action::*;
    let mut cmd = None;
    if menus::item(u, "复制对象", "⌘D", true) {
        cmd = Some(Duplicate)
    }
    if menus::item(u, "上移一层", "⌘↑", true) {
        cmd = Some(Raise)
    }
    if menus::item(u, "下移一层", "⌘↓", true) {
        cmd = Some(Lower)
    }
    if menus::item(u, "置于顶层", "⇧⌘↑", true) {
        cmd = Some(Front)
    }
    if menus::item(u, "置于底层", "⇧⌘↓", true) {
        cmd = Some(Back)
    }
    u.separator();
    u.label(
        Caption::new(if multiple {
            "对齐所选对象"
        } else {
            "对齐幻灯片"
        })
        .size(12.)
        .color(SUB),
    );
    for (row, titles) in [["靠左", "水平居中", "靠右"], ["靠上", "垂直居中", "靠下"]]
        .into_iter()
        .enumerate()
    {
        u.horizontal(|u| {
            for (i, name) in titles.into_iter().enumerate() {
                if u.button(name).clicked() {
                    cmd = Some(Align(row * 3 + i));
                    u.close();
                }
            }
        });
    }
    if n >= 3 {
        u.horizontal(|u| {
            for (name, h) in [("水平等间距", true), ("垂直等间距", false)] {
                if u.button(name).clicked() {
                    cmd = Some(Distribute(h));
                    u.close();
                }
            }
        });
    }
    u.separator();
    if menus::item(u, "删除对象", "Delete", true) {
        cmd = Some(Delete)
    }
    cmd
}
pub(super) fn menu(ui: &mut Pane, v: &mut View, d: &mut Deck) {
    if v.selection.is_none() {
        return;
    }
    let mut action = None;
    edit::dropdown(ui, "排列", |u| {
        let ids = indices(v, &d.slides[v.index]);
        u.set_min_width(225.);
        u.spacing_mut().interact_size.y = 25.;
        if ids.len() == 1 {
            let j = ids[0];
            let o = &mut d.slides[v.index].shapes[j];
            inspector::dimensions(u, o, v, j, vec2(d.width, d.height));
            u.separator();
        }
        u.checkbox(&mut v.objects.no_snap, "关闭对齐吸附");
        action = actions(u, ids.len() > 1, ids.len());
    });
    if let Some(cmd) = action {
        apply(d, v, cmd)
    }
}

fn nearest(values: &[f32], targets: &[f32], margin: f32) -> (f32, Option<f32>) {
    let mut best = margin + 0.0001;
    let mut guide = None;
    for value in values {
        for t in targets {
            let gap = t - value;
            if gap.abs() < best.abs() {
                best = gap;
                guide = Some(*t);
            }
        }
    }
    (if guide.is_some() { best } else { 0. }, guide)
}
fn resize(r: Rect, mode: [i8; 2], d: Delta, limit: Delta, aspect: bool) -> Rect {
    let [x, y] = mode;
    let max = vec2(limit.x * 3., limit.y * 3.).max(r.size());
    let min = vec2(r.width().min(6.), r.height().min(6.));
    let mut s = r.size() + d * vec2(x as f32, y as f32);
    s = vec2(s.x.clamp(min.x, max.x), s.y.clamp(min.y, max.y));
    if aspect && (x != 0 || y != 0) {
        let z = s / r.size();
        let ratio = if (z.x - 1.).abs() > (z.y - 1.).abs() {
            z.x
        } else {
            z.y
        };
        let lo = min / r.size();
        let hi = max / r.size();
        s = r.size() * ratio.clamp(lo.x.max(lo.y), hi.x.min(hi.y));
    }
    Rect::from_min_size(
        r.min
            + vec2(
                (r.width() - s.x) * (1. - x as f32) * 0.5,
                (r.height() - s.y) * (1. - y as f32) * 0.5,
            ),
        s,
    )
}

fn rotated(d: Delta, degrees: f32) -> Delta {
    let (s, c) = degrees.to_radians().sin_cos();
    vec2(d.x * c - d.y * s, d.x * s + d.y * c)
}
impl Drag {
    fn update(
        &mut self,
        slide: &mut Slide,
        size: Delta,
        mode: [i8; 2],
        snap: Option<f32>,
        aspect: bool,
    ) -> bool {
        let mut d = self.delta;
        let r = self.bounds;
        self.guides = [None; 2];
        let angle = if let [(j, _)] = self.boxes.as_slice() {
            slide.shapes[*j].design.rotation
        } else {
            0.
        };
        let local = mode != [0, 0] && angle.abs() > 0.01;
        if let Some(margin) = snap.filter(|_| !local) {
            let mut xs = vec![size.x / 2., 0., size.x];
            let mut ys = vec![size.y / 2., 0., size.y];
            for (j, obj) in slide.shapes.iter().enumerate() {
                if obj.design.hidden || self.boxes.binary_search_by_key(&j, |p| p.0).is_ok() {
                    continue;
                }
                let b = visual(obj);
                xs.extend([b.left(), b.center().x, b.right()]);
                ys.extend([b.top(), b.center().y, b.bottom()]);
            }
            let b = r.translate(d);
            let moving = mode == [0, 0];
            let fix = |axis: i8, coords: [f32; 3], others: Vec<f32>| {
                if moving {
                    nearest(&coords, &others, margin)
                } else if axis != 0 {
                    nearest(&[coords[(axis + 1) as usize]], &others, margin)
                } else {
                    (0., None)
                }
            };
            let (dx, vertical) = fix(mode[0], [b.left(), b.center().x, b.right()], xs);
            let (dy, horizontal) = fix(mode[1], [b.top(), b.center().y, b.bottom()], ys);
            d += vec2(dx, dy);
            self.guides = [vertical, horizontal];
        }
        let new = if mode == [0, 0] {
            r.translate(bounded_delta(r, d, size))
        } else if local {
            // Project the drag into the object's axes. Rotate the center
            // displacement back so the opposite grip stays under its anchor.
            let resized = resize(r, mode, rotated(d, -angle), size, aspect);
            Rect::from_center_size(
                r.center() + rotated(resized.center() - r.center(), angle),
                resized.size(),
            )
        } else {
            resize(r, mode, d, size, aspect)
        };
        let ratio = new.size() / r.size();
        let mut changed = false;
        for &(j, initial) in &self.boxes {
            let Some(obj) = slide.shapes.get_mut(j) else {
                continue;
            };
            let pos = new.min + (initial.min - r.min) * ratio;
            let size = initial.size() * ratio;
            if [obj.x, obj.y, obj.w, obj.h] != [pos.x, pos.y, size.x, size.y] {
                obj.x = pos.x;
                obj.y = pos.y;
                obj.w = size.x;
                obj.h = size.y;
                changed = true;
            }
        }
        changed
    }
}
fn drag(ui: &Pane, slide: &mut Slide, v: &mut View, hit: &Hit, mode: [i8; 2], limit: Delta) {
    if !hit.dragged() {
        return;
    }
    if hit.drag_started_by(PointerButton::Primary) || v.objects.drag.is_none() {
        let ids = indices(v, slide);
        let Some(mut r) = boxes(slide, &ids) else {
            return;
        };
        if ids.len() == 1 && mode != [0, 0] {
            r = bounds(&slide.shapes[ids[0]]);
        }
        let boxes = ids
            .into_iter()
            .map(|i| (i, bounds(&slide.shapes[i])))
            .collect();
        v.objects.drag = Some(Drag {
            boxes,
            bounds: r,
            delta: Delta::ZERO,
            group: (1 << 62) | ui.ctx().frame_id(),
            guides: [None; 2],
        });
    }
    let state = v.objects.drag.as_mut().unwrap();
    let m = ui.input(|i| i.modifiers);
    let aspect =
        mode != [0, 0] && (v.objects.preserve_aspect || mode[0] != 0 && mode[1] != 0 && m.shift);
    let margin = (!v.objects.no_snap && !m.alt && !aspect).then_some(4.5 / v.zoom);
    state.delta += hit.drag_delta() / v.zoom;
    let group = state.group;
    if state.update(slide, limit, mode, margin, aspect) {
        v.typing(group);
    }
}

fn outline_box(p: &Brush, r: Rect, angle: f32, stroke: Stroke) {
    if angle.abs() < 0.01 {
        p.rect_stroke(r, 0, stroke, StrokeKind::Outside);
        return;
    }
    let g = geometry::Box2 {
        angle,
        ..geometry::Box2::new(r)
    };
    p.add(Primitive::Path {
        points: [[0., 0.], [1., 0.], [1., 1.], [0., 1.]]
            .map(|q| g.point(q))
            .to_vec(),
        closed: true,
        fill: CLEAR,
        stroke,
    });
}
fn turn_handle(ui: &Pane, o: &mut Object, v: &mut View, outline: Rect, color: Ink) {
    let angle = o.design.rotation;
    let top = outline.center() + rotated(vec2(0., -outline.height() * 0.5), angle);
    let grip = top + rotated(vec2(0., -22.), angle);
    let hit = ui
        .interact(
            Rect::from_center_size(grip, Delta::splat(17.)),
            ui.id().with(("rotate", v.index, v.selection)),
            Interaction::drag(),
        )
        .on_hover_cursor(Cursor::Grab)
        .on_hover_text("拖动旋转，按住 Shift 每次旋转 15°");
    let p = ui.painter();
    p.line_segment([top, grip], Stroke::new(1., color));
    p.circle_filled(
        grip,
        5.,
        if hit.hovered() || hit.dragged() {
            color
        } else {
            WHITE
        },
    );
    p.circle_stroke(grip, 5., Stroke::new(1.5, color));
    if hit.dragged()
        && let Some(cursor) = hit.interact_pointer_pos()
    {
        ui.ctx().set_cursor_icon(Cursor::Grabbing);
        let d = cursor - outline.center();
        if d.x.hypot(d.y) < 3. {
            return;
        }
        let mut a = d.x.atan2(-d.y).to_degrees().rem_euclid(360.);
        if ui.input(|i| i.modifiers.shift) {
            a = (a / 15.).round() * 15.;
        } else if !v.objects.no_snap && !ui.input(|i| i.modifiers.alt) {
            let near = (a / 90.).round() * 90.;
            if (near - a).abs() < 2. {
                a = near;
            }
        }
        a = (a * 10.).round().rem_euclid(3600.) / 10.;
        if a != angle {
            std::sync::Arc::make_mut(&mut o.design).rotation = a;
            let group = *v
                .objects
                .turn
                .get_or_insert_with(|| (1 << 61) | ui.ctx().frame_id());
            v.typing(group);
        }
    }
}
fn handles(ui: &Pane, slide: &mut Slide, v: &mut View, page: Rect, limit: Delta) {
    let ids = indices(v, slide);
    let Some(mut r) = boxes(slide, &ids) else {
        return;
    };
    let angle = if let [j] = ids.as_slice() {
        let o = &slide.shapes[*j];
        r = bounds(o);
        if v.editing { 0. } else { o.design.rotation }
    } else {
        0.
    };
    let outline = Rect::from_min_size(page.min + r.min.to_vec2() * v.zoom, r.size() * v.zoom);
    let color = rgb(0x177dd2);
    if ids.len() > 1 {
        for &j in &ids {
            outline_box(
                ui.painter(),
                object_rect(&slide.shapes[j], page, v.zoom),
                slide.shapes[j].design.rotation,
                Stroke::new(1., color.fade(0.56)),
            );
        }
    }
    outline_box(ui.painter(), outline, angle, Stroke::new(1.3, color));
    if v.editing {
        return;
    }
    if let [j] = ids.as_slice()
        && slide.shapes[*j].media.is_none()
    {
        turn_handle(ui, &mut slide.shapes[*j], v, outline, color);
    }
    for [x, y] in [
        [-1, -1],
        [0, -1],
        [1, -1],
        [-1, 0],
        [1, 0],
        [-1, 1],
        [0, 1],
        [1, 1],
    ] {
        if x == 0 && outline.width() < 42. || y == 0 && outline.height() < 42. {
            continue;
        }
        let axes = vec2(x as f32, y as f32);
        let grip = outline.center() + rotated(axes * outline.size() * 0.5, angle);
        let rect = Rect::from_center_size(grip, Delta::splat(8.));
        let axis = rotated(axes, angle);
        let cursor = match (axis.y.atan2(axis.x).to_degrees() / 45.).round() as i32 % 4 {
            2 | -2 => Cursor::ResizeVertical,
            0 => Cursor::ResizeHorizontal,
            1 | -3 => Cursor::ResizeNwSe,
            _ => Cursor::ResizeNeSw,
        };
        let hit = ui
            .interact(
                rect.expand(3.),
                ui.id().with(("grip", v.index, x, y)),
                Interaction::drag(),
            )
            .on_hover_cursor(cursor);
        frame(
            ui.painter(),
            rect,
            2,
            if hit.hovered() || hit.dragged() {
                color
            } else {
                WHITE
            },
            color,
        );
        drag(ui, slide, v, &hit, [x, y], limit);
    }
    if let Some(d) = &v.objects.drag {
        let c = rgb(0xe74f84);
        if let Some(left) = d.guides[0] {
            let x = page.left() + left * v.zoom;
            line(ui.painter(), pos2(x, page.top()), pos2(x, page.bottom()), c);
        }
        if let Some(top) = d.guides[1] {
            let y = page.top() + top * v.zoom;
            line(ui.painter(), pos2(page.left(), y), pos2(page.right(), y), c);
        }
    }
}

pub(super) fn interact(
    ui: &mut Pane,
    v: &mut View,
    slide: &mut Slide,
    page: Rect,
    limit: Delta,
) -> Option<Action> {
    if !ui.input(|i| i.pointer.primary_down()) {
        v.objects.drag = None;
        v.objects.turn = None;
    }
    let mut cmd = None;
    for j in 0..slide.shapes.len() {
        let obj = &slide.shapes[j];
        if !selectable(obj) || v.editing && v.selection == Some(j) {
            continue;
        }
        let r = object_rect(obj, page, v.zoom);
        let g = geometry::Box2 {
            rect: r,
            angle: obj.design.rotation,
            flip_x: obj.design.flip_x,
            flip_y: obj.design.flip_y,
        };
        let envelope = g.envelope();
        let hitbox = if obj.geom == Geometry::Line {
            envelope.expand(4.)
        } else {
            envelope
        };
        let design = obj.design.clone();
        let geom = obj.geom;
        let hit = ui
            .interact_region(
                hitbox.intersect(page),
                ui.id().with((v.index, j)),
                Interaction::click_and_drag(),
                Some(std::rc::Rc::new(move |p| g.contains(geom, &design, p))),
            )
            .on_hover_cursor(Cursor::Grab);
        let active = selected(v, j);
        if hit.hovered() && !active {
            outline_box(ui.painter(), r, g.angle, Stroke::new(1., rgb(0x61ad9d)));
        }
        let in_panel = v.graphic.target == Some(graphic::Target::Slide(v.index, j));
        let table = match obj.graphic() {
            Some(qingban::office::slides::Graphic::Table(t)) => Some(t),
            _ => None,
        };
        if in_panel && let Some(t) = table {
            let span = graphic::table_selection(t, &v.graphic);
            let a = t.cell_bounds(span.row, span.col);
            let b = t.cell_bounds(span.row + span.rows - 1, span.col + span.cols - 1);
            let (x, y) = (a[0].min(b[0]), a[1].min(b[1]));
            let (right, bottom) = (
                (a[0] + a[2]).max(b[0] + b[2]),
                (a[1] + a[3]).max(b[1] + b[3]),
            );
            let corners =
                [[x, y], [right, y], [right, bottom], [x, bottom], [x, y]].map(|p| g.point(p));
            for pair in corners.windows(2) {
                ui.painter()
                    .line_segment([pair[0], pair[1]], Stroke::new(2., GREEN));
            }
        }
        let pick = |v: &mut View, extend: bool| {
            if let Some(pt) = hit.interact_pointer_pos() {
                let [x, y] = g.local(pt);
                if let Some(t) = table {
                    v.graphic.pick(t.cell_at(x, y), extend);
                }
                if let Some(i) = obj.smart_node_at(x, y) {
                    v.graphic.node = i;
                    v.graphic.invalid_reset();
                }
            }
        };
        if in_panel && hit.clicked() && !ui.input(|i| i.modifiers.command) {
            pick(v, ui.input(|i| i.modifiers.shift));
        } else if hit.clicked() && ui.input(|i| i.modifiers.shift || i.modifiers.command) {
            toggle(v, j);
        } else if hit.clicked()
            || !active && (hit.secondary_clicked() || hit.drag_started_by(PointerButton::Primary))
        {
            select(v, Some(j));
        }
        let edit = |v: &mut View| {
            select(v, Some(j));
            v.editing = true;
            v.focus = Some(obj.text.chars().count());
            ui.ctx().request_repaint();
        };
        if hit.double_clicked() {
            if obj.graphic().is_some() {
                open_graphic(v, j);
                pick(v, false);
                v.graphic.focus();
                ui.ctx().request_repaint();
            } else if obj.media.is_some() {
                v.media.request = Some(j);
            } else if obj.editable {
                edit(v);
            }
        }
        menus::show(&hit, |u| {
            u.set_min_width(202.);
            if obj.media.is_some() && menus::item(u, "播放媒体", "双击", true) {
                v.media.request = Some(j);
            }
            if let Some(data) = obj.graphic()
                && menus::item(u, &format!("编辑{}", data.label()), "↵", true)
            {
                open_graphic(v, j);
                pick(v, false);
            }
            if let Some(t) = table
                && menus::item(u, "复制表格数据", "", true)
            {
                u.ctx().copy_text(t.tsv());
            }
            if obj.editable && menus::item(u, "编辑文字", "↵", true) {
                edit(v);
            }
            if !obj.text.is_empty() && menus::item(u, "复制文字", "", true) {
                u.ctx().copy_text(obj.text.clone());
            }
            cmd = actions(u, v.objects.multiple(), v.objects.others.len() + 1);
        });
        if hit.dragged() {
            drag(ui, slide, v, &hit, [0, 0], limit);
            ui.ctx().set_cursor_icon(Cursor::Grabbing);
        }
    }
    handles(ui, slide, v, page, limit);
    cmd
}
