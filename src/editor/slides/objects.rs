//! Selection and transforms live in slide points, so zoom changes, successive
//! small drags and animated repaints cannot accumulate rounding errors.
use super::*;
use std::collections::BTreeSet;
mod table;

#[derive(Default)]
pub(in crate::editor) struct Tools {
    pub(super) pages: pages::Selection,
    pub(super) sorter: sorter::State,
    pub(super) child: Vec<usize>,
    pub(super) focus_child: bool,
    pub(super) reveal_find: bool,
    pub(super) crop_origin: Option<([f32; 4], u64)>,
    pub(super) brush: Option<text_tools::FormatBrush>,
    others: BTreeSet<usize>,
    drag: Option<Drag>,
    intent: Option<DragIntent>,
    drag_anchor: Option<Delta>,
    table_drag: Option<table::Gesture>,
    turn: Option<u64>,
    cancelled_marquee: bool,
    pub(super) no_snap: bool,
    pub(super) preserve_aspect: bool,
}
#[derive(Clone, Copy, PartialEq)]
enum DragIntent {
    Copy(usize),
    Cancelled,
}
struct Drag {
    boxes: Vec<(usize, Rect)>,
    bounds: Rect,
    delta: Delta,
    target: Rect,
    moving: bool,
    guides: [Option<guides::Guide>; 2],
    targets: guides::Targets,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Action {
    Clipboard(bool),
    Duplicate,
    Delete,
    Group,
    Ungroup,
    Front,
    Back,
    Raise,
    Lower,
    Move(usize),
    Pane,
    Hyperlink,
    Hide,
    Lock,
    Align(usize),
    Distribute(bool),
    Nudge(i8, i8),
}
impl Tools {
    pub(in crate::editor) fn clear(&mut self) {
        self.pages = Default::default();
        self.sorter.cancel_name();
        self.child.clear();
        self.focus_child = false;
        self.reveal_find = false;
        self.crop_origin = None;
        self.brush = None;
        self.others.clear();
        self.drag = None;
        self.intent = None;
        self.drag_anchor = None;
        self.table_drag = None;
        self.turn = None;
        self.cancelled_marquee = false;
    }
    pub(in crate::editor) fn multiple(&self) -> bool {
        !self.others.is_empty()
    }
    pub(super) fn selected_count(&self) -> usize {
        self.others.len() + 1
    }
    pub(super) fn copy_count(&self) -> Option<usize> {
        let DragIntent::Copy(_) = self.intent? else {
            return None;
        };
        Some(self.drag.as_ref()?.boxes.len())
    }
    fn preview_drag(&self) -> Option<&Drag> {
        self.drag.as_ref().filter(|_| self.intent.is_none())
    }
    /// The active canvas previews the same transform as mouse-up. Do not
    /// mutate the document, thumbnails or undo history on every pointer tick.
    pub(super) fn preview(&self, j: usize, page: Rect, zoom: f32) -> Option<Rect> {
        let drag = self.preview_drag()?;
        let i = drag.boxes.binary_search_by_key(&j, |&(id, _)| id).ok()?;
        let r = drag.project(drag.boxes[i].1);
        Some(Rect::from_min_size(
            page.min + r.min.to_vec2() * zoom,
            r.size() * zoom,
        ))
    }
    pub(super) fn cancel_drag(&mut self) -> bool {
        if self.intent.is_some() || self.drag.is_some() {
            // Keep capture until release. Otherwise the same press could
            // become a move of the original after the user pressed Escape.
            self.intent = Some(DragIntent::Cancelled);
            self.drag = None;
            return true;
        }
        if matches!(
            self.table_drag,
            Some(table::Gesture::Resize(_) | table::Gesture::Select(_))
        ) {
            self.table_drag = Some(table::Gesture::Cancelled);
            true
        } else {
            false
        }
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
pub(super) fn set(v: &mut View, indices: Vec<usize>) {
    select(v, None);
    v.objects.others.extend(indices);
    v.selection = v.objects.others.pop_last();
}
pub(super) fn toggle(v: &mut View, j: usize) {
    v.objects.pages = Default::default();
    v.objects.child.clear();
    v.objects.focus_child = false;
    if v.selection == Some(j) {
        v.selection = v.objects.others.pop_last();
    } else if !v.objects.others.remove(&j) {
        v.objects.others.extend(v.selection.take());
        v.selection = Some(j);
    }
    v.editing = false;
    v.focus = None;
}
pub(super) fn indices(v: &View, slide: &Slide) -> Vec<usize> {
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
/// Keep the press in slide units. A trackpad pan or automatic edge scroll
/// changes the page origin while the pointer can remain perfectly still.
fn drag_points(v: &mut View, hit: &Hit, page: Rect) -> Option<(Location, Location, Delta)> {
    let area = hit.drag_rect()?;
    let pointer = hit.interact_pointer_pos()?;
    let press = area.center() + (area.center() - pointer);
    let start = v
        .objects
        .drag_anchor
        .get_or_insert_with(|| (press - page.min) / v.zoom);
    // Choose the edge using screen motion. Once the origin has scrolled out
    // of view, slide-space movement can still be positive at the left edge.
    Some((page.min + *start * v.zoom, pointer, pointer - press))
}

/// Ask the enclosing scroller for at most one small step on a moving axis.
/// It schedules the next frame only if the viewport actually moved.
fn follow_pointer(ui: &Pane, pointer: Location, delta: Delta) {
    let r = ui.clip_rect();
    if r.width() <= 36. || r.height() <= 36. || !ui.input(|i| i.pointer.primary_down()) {
        return;
    }
    let axis = |p: f32, d: f32, lo: f32, hi: f32| {
        if d < -1. && p < lo + 18. || d > 1. && p > hi - 18. {
            p.clamp(lo, hi)
        } else {
            (lo + hi) * 0.5
        }
    };
    let p = pos2(
        axis(pointer.x, delta.x, r.left(), r.right()),
        axis(pointer.y, delta.y, r.top(), r.bottom()),
    );
    if p != r.center() {
        ui.scroll_to_rect(Rect::from_center_size(p, Delta::splat(36.)), None);
    }
}

pub(super) fn marquee(
    ui: &Pane,
    bg: &Hit,
    slide: &Slide,
    page: Rect,
    v: &mut View,
    cancel: bool,
) -> bool {
    let Some((press, pointer, motion)) = drag_points(v, bg, page) else {
        v.objects.cancelled_marquee = false;
        return false;
    };
    v.objects.cancelled_marquee |= cancel;
    if v.objects.cancelled_marquee {
        return true;
    }
    follow_pointer(ui, pointer, motion);
    let area = Rect::from_min_max(
        pos2(press.x.min(pointer.x), press.y.min(pointer.y)),
        pos2(press.x.max(pointer.x), press.y.max(pointer.y)),
    );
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
        Action::Move(slot) => {
            let target = slot.min(order.len()) - ids.partition_point(|&id| id < slot);
            order.retain(|j| !chosen(j));
            order.splice(target..target, ids.iter().copied());
        }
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

pub(super) fn apply(ctx: &CanvasContext, d: &mut Deck, v: &mut View, cmd: Action) {
    use Action::*;
    if cmd == Hyperlink {
        return links::open(v, d);
    }
    let slide = &mut d.slides[v.index];
    let mut ids = indices(v, slide);
    let Some(group) = boxes(slide, &ids) else {
        return;
    };
    let mut changed = false;
    match cmd {
        Clipboard(cut) => return clipboard::copy(ctx, d, v, cut),
        Pane => inspector::open_layers(v),
        Hyperlink => unreachable!(),
        Lock => {
            if !ids.iter().all(|&j| slide.shapes[j].can_lock_object()) {
                v.message("所选对象含媒体、页脚或受保护内容，无法一起锁定");
                return;
            }
            let count = ids.len();
            for j in ids {
                changed |= slide.shapes[j].set_object_locked(true);
            }
            select(v, None);
            inspector::open_layers(v);
            v.message(format!("已锁定 {count} 个对象，可在选择窗格解锁"));
        }
        Hide => {
            if !ids.iter().all(|&j| slide.shapes[j].can_edit_metadata()) {
                v.message("所选对象含媒体或受保护内容，无法一起隐藏");
                return;
            }
            for j in ids {
                changed |= slide.shapes[j].set_object_hidden(true);
            }
            select(v, None);
            inspector::open_layers(v);
        }
        Group | Ungroup => {
            let selection = if cmd == Group {
                slide.group_objects(&ids).map(|j| vec![j])
            } else if ids.len() == 1 {
                slide.ungroup_object(ids[0])
            } else {
                v.message("请先选择一个组合");
                return;
            };
            match selection {
                Ok(items) => {
                    v.media.leave_page();
                    set(v, items);
                    changed = true;
                }
                Err(e) => v.message(e.to_string()),
            }
        }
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
        Front | Back | Raise | Lower | Move(_) => changed = order(slide, v, &ids, cmd),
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
            let count = ids.len();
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
            let label = [
                "左对齐",
                "水平居中",
                "右对齐",
                "顶端对齐",
                "垂直居中",
                "底端对齐",
            ][which.min(5)];
            let target = if count == 1 {
                "相对幻灯片".into()
            } else {
                format!("{count} 个对象")
            };
            v.message(format!("{target} · {label}"));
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
            let axis = if horizontal { "水平" } else { "垂直" };
            let spacing = if gap < 0. {
                format!("重叠 {:.1} pt", -gap)
            } else {
                format!("间距 {gap:.1} pt")
            };
            v.message(format!("{n} 个对象 · {axis}等距分布 · {spacing}"));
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
        || v.objects.intent.is_some()
        || v.objects.drag.is_some()
        || v.objects.pages.dragged.is_some()
        || v.inspector.footer.is_some()
        || v.inspector.fonts.is_some()
        || v.inspector.custom.is_some()
        || v.inspector.background.is_some()
        || v.inspector.link.is_some()
        || v.editing
        || ui.ctx().wants_keyboard_input()
        || Popup::is_any_open(ui.ctx())
    {
        return;
    }
    if clipboard::keyboard(ui, d, v) || pages::keyboard(ui, d, v) {
        return;
    }
    let key = |k| ui.input(|i| i.key_pressed(k));
    let m = ui.input(|i| i.modifiers);
    if m.command && !m.alt && !m.shift && key(Key::L) {
        if v.selection.is_some() {
            apply(ui.ctx(), d, v, Action::Lock);
        } else {
            inspector::open_layers(v);
        }
        return;
    }
    if m.command && key(Key::K) && v.selection.is_some() && !v.objects.multiple() {
        return links::open(v, d);
    }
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
    if m.command && key(Key::G) && v.selection.is_some() {
        apply(
            ui.ctx(),
            d,
            v,
            if m.shift {
                Action::Ungroup
            } else {
                Action::Group
            },
        );
        return;
    }
    if m.command && key(Key::D) && v.selection.is_some() {
        apply(ui.ctx(), d, v, Action::Duplicate);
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
        // A drawing-panel cell action must never fall through to removing
        // the entire table (including when the selected cells were empty).
        if let Some(graphic::Target::Slide(page, j)) = v.graphic.target
            && page == v.index
            && v.selection == Some(j)
            && matches!(
                d.slides[page].shapes.get(j).and_then(Object::graphic),
                Some(qingban::office::slides::Graphic::Table(_))
            )
        {
            return;
        }
        apply(ui.ctx(), d, v, Action::Delete);
        return;
    }
    if (key(Key::Enter) || key(Key::F2))
        && let Some(i) = v.selection
        && let Some(obj) = d.slides[v.index].shapes.get(i)
    {
        if obj.graphic().is_some() {
            open_graphic(v, i);
            v.graphic.focus();
        } else if obj.is_group() && !v.objects.multiple() {
            inspector::edit_group(v, i, vec![]);
        } else if obj.can_crop_picture() && !v.objects.multiple() {
            inspector::open_picture(v, i);
        } else if obj.editable_member_text() {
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
            ui.ctx(),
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
        apply(ui.ctx(), d, v, Action::Nudge(dx * n, dy * n));
    }
}

fn actions(u: &mut Pane, n: usize, is_group: bool) -> Option<Action> {
    use Action::*;
    let multiple = n > 1;
    let mut cmd = None;
    if menus::item(u, "剪切", "⌘X", true) {
        cmd = Some(Clipboard(true));
    }
    if menus::item(u, "复制", "⌘C", true) {
        cmd = Some(Clipboard(false));
    }
    clipboard::paste_menu(u);
    if menus::item(u, "创建副本", "⌘D", true) {
        cmd = Some(Duplicate)
    }
    if multiple && menus::item(u, "组合", "⌘G", true) {
        cmd = Some(Group)
    }
    if !multiple && is_group && menus::item(u, "取消组合", "⇧⌘G", true) {
        cmd = Some(Ungroup)
    }
    if menus::item(u, "选择窗格", "", true) {
        cmd = Some(Pane);
    }
    if !multiple && menus::item(u, "超链接", "⌘K", true) {
        cmd = Some(Hyperlink);
    }
    if menus::item(u, "隐藏所选对象", "", true) {
        cmd = Some(Hide);
    }
    if menus::item(u, "锁定所选对象", "⌘L", true) {
        cmd = Some(Lock);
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
    if let Some(choice) = alignment(u, n, true) {
        cmd = Some(choice);
    }
    u.separator();
    if menus::item(u, "删除对象", "Delete", true) {
        cmd = Some(Delete)
    }
    cmd
}
pub(super) fn alignment(u: &mut Pane, n: usize, popup: bool) -> Option<Action> {
    use Action::{Align, Distribute};
    let mut cmd = None;
    for (row, titles) in [["靠左", "水平居中", "靠右"], ["靠上", "垂直居中", "靠下"]]
        .into_iter()
        .enumerate()
    {
        u.horizontal(|u| {
            for (i, name) in titles.into_iter().enumerate() {
                if u.button(name).clicked() {
                    cmd = Some(Align(row * 3 + i));
                    if popup {
                        u.close();
                    }
                }
            }
        });
    }
    if n >= 3 {
        u.horizontal(|u| {
            for (name, h) in [("水平等间距", true), ("垂直等间距", false)] {
                if u.button(name).clicked() {
                    cmd = Some(Distribute(h));
                    if popup {
                        u.close();
                    }
                }
            }
        });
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
        u.checkbox(&mut v.objects.no_snap, "关闭对齐吸附")
            .on_hover_text("拖动时自动对齐边缘、中心和相邻间距。按 Alt 临时关闭");
        let is_group = ids
            .first()
            .is_some_and(|&j| d.slides[v.index].shapes[j].is_group());
        action = actions(u, ids.len(), is_group);
    });
    if let Some(cmd) = action {
        apply(ui.ctx(), d, v, cmd)
    }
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
    fn destination(
        &mut self,
        slide: &Slide,
        size: Delta,
        mode: [i8; 2],
        snap: Option<f32>,
        aspect: bool,
        constrain: bool,
    ) -> Rect {
        let mut d = self.delta;
        let moving = mode == [0, 0];
        let lock_x = moving && constrain && d.y.abs() > d.x.abs();
        let lock_y = moving && constrain && !lock_x;
        if lock_x {
            d.x = 0.;
        }
        if lock_y {
            d.y = 0.;
        }
        let r = self.bounds;
        self.guides = [None; 2];
        let angle = if let [(j, _)] = self.boxes.as_slice() {
            slide.shapes[*j].design.rotation
        } else {
            0.
        };
        let local = mode != [0, 0] && angle.abs() > 0.01;
        if let Some(margin) = snap.filter(|_| !local) {
            let b = r.translate(d);
            if !lock_x {
                let (dx, guide) = self.targets.snap(b, false, mode[0], moving, margin);
                self.guides[0] = guide;
                d.x += dx;
            }
            if !lock_y {
                let (dy, guide) = self.targets.snap(b, true, mode[1], moving, margin);
                self.guides[1] = guide;
                d.y += dy;
            }
        }
        if mode == [0, 0] {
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
        }
    }
    fn project(&self, initial: Rect) -> Rect {
        let r = self.bounds;
        if self.moving {
            return initial.translate(self.target.min - r.min);
        }
        let ratio = self.target.size() / r.size();
        Rect::from_min_size(
            self.target.min + (initial.min - r.min) * ratio,
            initial.size() * ratio,
        )
    }
    fn commit(&self, slide: &mut Slide) -> bool {
        if self.target == self.bounds {
            return false;
        }
        let mut changed = false;
        for &(j, initial) in &self.boxes {
            let Some(obj) = slide.shapes.get_mut(j) else {
                continue;
            };
            let placed = self.project(initial);
            let pos = placed.min;
            let size = if self.moving {
                vec2(obj.w, obj.h)
            } else {
                placed.size()
            };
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
fn drag(
    ui: &mut Pane,
    slide: &mut Slide,
    v: &mut View,
    hit: &Hit,
    mode: [i8; 2],
    page: Rect,
    limit: Delta,
) {
    if v.objects.intent == Some(DragIntent::Cancelled) {
        return;
    }
    let Some((press, pointer, mut motion)) = drag_points(v, hit, page) else {
        return;
    };
    let copy = match v.objects.intent {
        Some(DragIntent::Copy(j)) if mode == [0, 0] => Some(j),
        _ => None,
    };
    if hit.primary_drag_began() || v.objects.drag.is_none() {
        let ids = match copy {
            Some(j) if !selected(v, j) => vec![j],
            _ => indices(v, slide),
        };
        if copy.is_some()
            && (ids.len() > 512 || ids.iter().any(|&i| !can_drag_copy(&slide.shapes[i])))
        {
            v.objects.intent = Some(DragIntent::Cancelled);
            v.message(if ids.len() > 512 {
                "每次最多复制 512 个对象"
            } else {
                "所选对象含占位符、媒体、字段或受保护的内容，无法拖动复制"
            });
            return;
        }
        let Some(mut r) = boxes(slide, &ids) else {
            return;
        };
        if ids.len() == 1 && mode != [0, 0] {
            r = bounds(&slide.shapes[ids[0]]);
        }
        let targets = guides::Targets::new(
            slide
                .shapes
                .iter()
                .enumerate()
                .filter(|(j, o)| {
                    !o.design.hidden && (copy.is_some() || ids.binary_search(j).is_err())
                })
                .map(|(_, o)| visual(o))
                .collect(),
            limit,
        );
        let boxes = ids
            .into_iter()
            .map(|i| (i, bounds(&slide.shapes[i])))
            .collect();
        v.objects.drag = Some(Drag {
            boxes,
            targets,
            bounds: r,
            delta: Delta::ZERO,
            target: r,
            moving: mode == [0, 0],
            guides: [None; 2],
        });
    }
    let mut state = v.objects.drag.take().unwrap();
    let m = ui.input(|i| i.modifiers);
    let aspect =
        mode != [0, 0] && (v.objects.preserve_aspect || mode[0] != 0 && mode[1] != 0 && m.shift);
    let margin = (!v.objects.no_snap && !m.alt && !aspect).then_some(4.5 / v.zoom);
    // An entire fast trackpad drag can arrive alongside mouse-up. Measure
    // from the press instead of dropping that last batch of deltas.
    let delta = (pointer - press) / v.zoom;
    if mode != [0, 0] {
        if mode[0] == 0 {
            motion.x = 0.;
        }
        if mode[1] == 0 {
            motion.y = 0.;
        }
    } else if m.shift {
        if delta.y.abs() > delta.x.abs() {
            motion.x = 0.;
        } else {
            motion.y = 0.;
        }
    }
    follow_pointer(ui, pointer, motion);
    state.delta = delta;
    let target = state.destination(slide, limit, mode, margin, aspect, m.shift);
    if copy.is_some() {
        let offset = target.min - state.bounds.min;
        let screen = offset * v.zoom;
        // Snap-back or returning to the source should not create a hidden
        // duplicate. Use the same three-point threshold as pointer input.
        let moved = screen.x.hypot(screen.y) >= 3.;
        if hit.drag_stopped() {
            if moved {
                let ids = state.boxes.iter().map(|&(id, _)| id).collect::<Vec<_>>();
                match slide.duplicate_objects(&ids, [offset.x, offset.y]) {
                    Ok(created) => {
                        set(v, created);
                        v.edit();
                    }
                    Err(e) => v.message(format!("未创建副本 · {e}")),
                }
            }
            ui.ctx().request_repaint();
            return;
        }
        if moved {
            paint::copy_preview(ui, v, slide, page, &state.boxes, screen);
            for &(j, _) in &state.boxes {
                let obj = &slide.shapes[j];
                let r = object_rect(obj, page, v.zoom).translate(screen);
                outline_box(
                    ui.painter(),
                    r,
                    obj.design.rotation,
                    Stroke::new(1.35, GREEN),
                );
            }
        }
    } else {
        if state.target != target {
            state.target = target;
            ui.ctx().request_repaint();
        }
        if hit.drag_stopped() {
            if state.commit(slide) {
                v.edit();
            }
            return;
        }
    }
    v.objects.drag = Some(state);
}

fn can_drag_copy(o: &Object) -> bool {
    o.can_edit_link()
        && o.design.placeholder.is_none()
        && (!o.is_group()
            || o.design
                .group
                .as_ref()
                .is_some_and(|g| g.objects.iter().all(can_drag_copy)))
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
    if (hit.dragged() || hit.drag_stopped())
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
fn nested_bounds(
    mut o: &Object,
    path: &[usize],
    outline: Rect,
    page: Rect,
) -> Option<geometry::Box2> {
    let mut g = geometry::Box2 {
        rect: outline,
        angle: o.design.rotation,
        flip_x: o.design.flip_x,
        flip_y: o.design.flip_y,
    };
    for &index in path {
        let group = o.design.group.as_ref()?;
        o = group.objects.get(index)?;
        if o.design.hidden {
            return None;
        }
        g = g.child(o, group.space, Default::default(), page);
    }
    Some(g)
}
fn resize_cursor(axis: Delta) -> Cursor {
    match (axis.y.atan2(axis.x).to_degrees() / 45.).round() as i32 % 4 {
        2 | -2 => Cursor::ResizeVertical,
        0 => Cursor::ResizeHorizontal,
        1 | -3 => Cursor::ResizeNwSe,
        _ => Cursor::ResizeNeSw,
    }
}
fn handles(ui: &mut Pane, slide: &mut Slide, v: &mut View, page: Rect, limit: Delta) {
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
    if let Some(drag) = v.objects.preview_drag() {
        r = drag.project(r);
    }
    let outline = Rect::from_min_size(page.min + r.min.to_vec2() * v.zoom, r.size() * v.zoom);
    let color = rgb(0x177dd2);
    if ids.len() > 1 {
        for &j in &ids {
            outline_box(
                ui.painter(),
                v.objects
                    .preview(j, page, v.zoom)
                    .unwrap_or_else(|| object_rect(&slide.shapes[j], page, v.zoom)),
                slide.shapes[j].design.rotation,
                Stroke::new(1., color.fade(0.56)),
            );
        }
    }
    outline_box(ui.painter(), outline, angle, Stroke::new(1.3, color));
    let mut reveal = outline;
    if let [j] = ids.as_slice()
        && !v.objects.child.is_empty()
        && let Some(g) = nested_bounds(&slide.shapes[*j], &v.objects.child, outline, page)
    {
        reveal = g.envelope();
        outline_box(ui.painter(), g.rect, g.angle, Stroke::new(1.7, GREEN));
    }
    if std::mem::take(&mut v.objects.reveal_find) && !v.fit {
        ui.scroll_to_rect(reveal.expand(10.), None);
    }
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
        let cursor = resize_cursor(axis);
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
        drag(ui, slide, v, &hit, [x, y], page, limit);
    }
}

pub(super) fn interact(
    ui: &mut Pane,
    v: &mut View,
    slide: &mut Slide,
    page: Rect,
    limit: Delta,
) -> Option<Action> {
    let mut cmd = None;
    for j in 0..slide.shapes.len() {
        let obj = &slide.shapes[j];
        if !selectable(obj) || v.editing && v.selection == Some(j) {
            continue;
        }
        let r = v
            .objects
            .preview(j, page, v.zoom)
            .unwrap_or_else(|| object_rect(obj, page, v.zoom));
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
            .on_hover_cursor(if v.objects.brush.is_some() && obj.editable {
                Cursor::PointingHand
            } else {
                Cursor::Grab
            });
        if hit.clicked()
            && let Some(brush) = v.objects.brush
        {
            if !obj.editable {
                v.message("请选择文本框或普通形状，Esc 取消格式刷");
                continue;
            }
            if brush.apply(&mut slide.shapes[j]) {
                v.edit();
            }
            select(v, Some(j));
            ui.ctx().request_repaint();
            continue;
        }
        let active = selected(v, j);
        if hit.hovered() && !active {
            outline_box(ui.painter(), r, g.angle, Stroke::new(1., rgb(0x61ad9d)));
        }
        let in_panel = v.graphic.target == Some(graphic::Target::Slide(v.index, j));
        let table = match obj.graphic() {
            Some(qingban::office::slides::Graphic::Table(t)) => Some(t),
            _ => None,
        };
        // Press does not change selection. A short command-click toggles it,
        // a drag previews a copy. Active table editors reserve this gesture
        // for moving the whole table instead of selecting its cells.
        if v.objects.intent == Some(DragIntent::Cancelled) {
            continue;
        }
        if !(in_panel && table.is_some())
            && v.objects.drag.is_none()
            && ui.input(|i| i.modifiers.command)
            && (hit.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down())
                || hit.primary_drag_began())
        {
            v.objects.intent = Some(DragIntent::Copy(j));
        }
        if v.objects.intent == Some(DragIntent::Copy(j)) && (hit.dragged() || hit.drag_stopped()) {
            drag(ui, slide, v, &hit, [0, 0], page, limit);
            ui.ctx().set_cursor_icon(Cursor::Grabbing);
            continue;
        }
        let (selecting_cells, resized) = if let Some(t) = table
            && (in_panel || v.objects.table_drag.is_some())
        {
            table::interact(ui, v, t, &hit, g, page)
        } else {
            (false, None)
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
            || !active
                && (hit.secondary_clicked()
                    || hit.drag_started_by(PointerButton::Primary)
                    || hit.drag_stopped())
        {
            select(v, Some(j));
        }
        let edit = |v: &mut View| {
            select(v, Some(j));
            v.editing = true;
            v.focus = Some(obj.text.chars().count());
            ui.ctx().request_repaint();
        };
        if hit.double_clicked() && !ui.input(|i| i.modifiers.command || i.modifiers.shift) {
            if obj.graphic().is_some() {
                open_graphic(v, j);
                pick(v, false);
                v.graphic.focus();
                ui.ctx().request_repaint();
            } else if obj.is_group() {
                let path = hit
                    .interact_pointer_pos()
                    .and_then(|p| inspector::member_at(obj, g, page, p));
                inspector::edit_group(v, j, path.unwrap_or_default());
                ui.ctx().request_repaint();
            } else if obj.can_crop_picture() {
                inspector::open_picture(v, j);
                ui.ctx().request_repaint();
            } else if obj.media.is_some() {
                v.media.request = Some(j);
            } else if obj.editable_member_text() {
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
            if obj.editable_member_text() && menus::item(u, "编辑文字", "↵", true) {
                edit(v);
            }
            if obj.editable && !v.objects.multiple() && menus::item(u, "格式刷", "", true) {
                text_tools::FormatBrush::toggle(v, obj);
            }
            if !v.objects.multiple() && obj.can_crop_picture() {
                if let Some(pic) = obj.image.clone()
                    && menus::item(u, "用原图设置背景", "", true)
                {
                    background::from_picture(v, pic);
                }
                if obj.can_replace_picture() && menus::item(u, "替换图片", "", true) {
                    picture::replace(v);
                }
                if menus::item(u, "裁剪图片", "双击", true) {
                    inspector::open_picture(v, j);
                }
            }
            if obj.is_group() && !v.objects.multiple() && menus::item(u, "编辑组内文字", "↵", true)
            {
                inspector::edit_group(v, j, vec![]);
            }
            if !obj.text.is_empty() && menus::item(u, "复制文字", "", true) {
                u.ctx().copy_text(obj.text.clone());
            }
            cmd = actions(u, v.objects.selected_count(), obj.is_group());
        });
        if let Some(data) = resized {
            match slide.shapes[j].set_graphic(data) {
                Ok(()) => v.edit(),
                Err(e) => v.message(format!("表格尺寸未更改 · {e}")),
            }
        } else if (hit.dragged() || hit.drag_stopped()) && !selecting_cells {
            drag(ui, slide, v, &hit, [0, 0], page, limit);
            ui.ctx().set_cursor_icon(Cursor::Grabbing);
        }
    }
    handles(ui, slide, v, page, limit);
    if let Some(d) = &v.objects.drag {
        for (axis, guide) in d.guides.iter().enumerate() {
            if let Some(g) = guide {
                g.draw(ui, page, v.zoom, axis == 1);
            }
        }
    }
    if !ui.input(|i| i.pointer.primary_down()) {
        v.objects.drag = None;
        v.objects.intent = None;
        v.objects.drag_anchor = None;
        v.objects.table_drag = None;
        v.objects.turn = None;
    }
    cmd
}
