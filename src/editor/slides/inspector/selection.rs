//! The list and the property editor own separate viewports. Selecting an
//! overlapping picture must not move its row out from under the pointer.
use super::*;
use objects::Action;

const ROW: f32 = 31.;

#[derive(Default)]
pub(super) struct State {
    pub(super) focus_name: bool,
    last: Option<usize>,
    anchor: Option<usize>,
    dragging: Option<usize>,
    cancelled: bool,
    query: String,
}
fn kind(o: &Object) -> &'static str {
    if o.design.locked && !o.object_locked() {
        "只读"
    } else if o.media.is_some() {
        "媒体"
    } else if o.image.is_some() {
        "图片"
    } else if let Some(g) = o.graphic() {
        g.label()
    } else if o.is_group() {
        "组合"
    } else if o.text.is_empty() {
        "图形"
    } else {
        "文字"
    }
}
fn controls(ui: &mut Pane, r: Rect, d: &mut Deck, v: &mut View) {
    let mut bar = strip(ui, r, "selection-tools");
    bar.spacing_mut().item_spacing.x = 2.;
    insert_shape(&mut bar, d, v);
    let selected = v.selection.is_some();
    let mut action = None;
    for (icon, tip, key) in [
        (Icon::Up, "上移一层", Action::Raise),
        (Icon::Down, "下移一层", Action::Lower),
        (Icon::Duplicate, "复制所选对象", Action::Duplicate),
        (Icon::Trash, "删除所选对象", Action::Delete),
    ] {
        if button(&mut bar, icon, tip, false, selected) {
            action = Some(key);
        }
    }
    let mut restore = false;
    let mut unlock = false;
    edit::dropdown_width(&mut bar, "更多", 158., |u| {
        if menus::item(u, "置于顶层", "", selected) {
            action = Some(Action::Front);
        }
        if menus::item(u, "置于底层", "", selected) {
            action = Some(Action::Back);
        }
        u.separator();
        if menus::item(u, "隐藏所选对象", "", selected) {
            action = Some(Action::Hide);
        }
        let hidden = d.slides[v.index]
            .shapes
            .iter()
            .any(|o| o.can_toggle_visibility() && o.design.hidden);
        restore = menus::item(u, "显示全部对象", "", hidden);
        u.separator();
        if menus::item(u, "锁定所选对象", "⌘L", selected) {
            action = Some(Action::Lock);
        }
        unlock = menus::item(
            u,
            "解锁全部对象",
            "",
            d.slides[v.index].shapes.iter().any(Object::object_locked),
        );
    });
    if let Some(cmd) = action {
        objects::apply(ui.ctx(), d, v, cmd);
    } else if restore || unlock {
        let mut changed = false;
        for o in &mut d.slides[v.index].shapes {
            changed |= if restore {
                o.set_object_hidden(false)
            } else {
                o.set_object_locked(false)
            };
        }
        if changed {
            v.edit();
            ui.ctx().request_repaint();
        }
    }
}

fn reorder(
    ui: &Pane,
    v: &mut View,
    hit: &Hit,
    index: usize,
    top: f32,
    count: usize,
) -> Option<Action> {
    if !hit.dragged() && !hit.drag_stopped() {
        return None;
    }
    if !objects::selected(v, index) {
        objects::select(v, Some(index));
    }
    let state = &mut v.inspector.selection;
    state.dragging = Some(index);
    state.cancelled |= ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
    let pt = hit.interact_pointer_pos()?;
    let bounds = ui.clip_rect();
    if state.cancelled || bounds.height() < 3. || !bounds.expand(6.).contains(pt) {
        return None;
    }
    let slot = (((pt.y - top) / ROW).round() as usize).min(count);
    if hit.drag_stopped() {
        return Some(Action::Move(count - slot));
    }
    ui.ctx().set_cursor_icon(Cursor::Grabbing);
    let y = (top + slot as f32 * ROW).clamp(bounds.top() + 1., bounds.bottom() - 1.);
    ui.painter().line_segment(
        [pos2(bounds.left(), y), pos2(bounds.right() - 9., y)],
        Stroke::new(2., GREEN),
    );
    if pt.y < bounds.top() + 15. || pt.y > bounds.bottom() - 15. {
        ui.scroll_to_rect(Rect::from_center_size(pt, vec2(1., 36.)), None);
        ui.ctx().request_repaint();
    }
    None
}

fn list(ui: &mut Pane, r: Rect, d: &mut Deck, v: &mut View) {
    let page = &d.slides[v.index];
    let query = v.inspector.selection.query.trim().to_lowercase();
    let matches = (!query.is_empty()).then(|| {
        page.shapes
            .iter()
            .enumerate()
            .filter_map(|(j, o)| {
                (o.object_name().to_lowercase().contains(&query)
                    || o.text.to_lowercase().contains(&query)
                    || kind(o).contains(&query))
                .then_some(j)
            })
            .collect::<Vec<_>>()
    });
    let count = matches.as_ref().map_or(page.shapes.len(), Vec::len);
    let index = |n: usize| {
        matches
            .as_ref()
            .map_or(count - 1 - n, |list| list[count - 1 - n])
    };
    let mut panel = sub(ui, r, ("selection-list", v.index));
    let mut action = None;
    let mut toggle = None;
    let mut lock = None;
    let state = &mut v.inspector.selection;
    let reveal = if state.last != v.selection && state.dragging.is_none() {
        v.selection
    } else {
        None
    };
    state.last = v.selection;
    if count == 0 {
        note(
            &mut panel,
            if query.is_empty() {
                "此页没有独立对象。"
            } else {
                "没有匹配的对象。"
            },
        );
        return;
    }
    Scroller::vertical()
        .id_salt("layers")
        .auto_shrink([false, false])
        .show_viewport(&mut panel, |u, viewport| {
            let width = (r.width() - 10.).max(1.);
            let origin = u.max_rect().min;
            u.set_min_size(vec2(width, ROW * count as f32));
            let row = |n: usize| {
                Rect::from_min_size(origin + vec2(0., n as f32 * ROW), vec2(width, ROW - 1.))
            };
            if let Some(j) = reveal.filter(|&j| j < page.shapes.len())
                && query.is_empty()
            {
                u.scroll_to_rect(row(count - 1 - j), None);
            }
            let first = (viewport.top() / ROW).floor() as usize;
            let end = ((viewport.bottom() / ROW).ceil() as usize + 1).min(count);
            // Keep the initiating hit target alive during edge autoscroll.
            let active = v
                .inspector
                .selection
                .dragging
                .filter(|&j| j < count && query.is_empty())
                .map(|j| count - 1 - j)
                .filter(|n| !(first..end).contains(n));
            for n in (first..end).chain(active) {
                let j = index(n);
                let o = &page.shapes[j];
                let rect = row(n);
                let eye_left = (rect.right() - 41.).max(rect.left());
                let split = (eye_left - 41.).max(rect.left());
                let label_rect = Rect::from_min_max(rect.min, pos2(split, rect.bottom()));
                let movable = objects::selectable(o);
                let draggable = movable && query.is_empty();
                let hit = u.interact(
                    label_rect,
                    u.id().with(("layer", j)),
                    if draggable {
                        Interaction::click_and_drag()
                    } else {
                        Interaction::click()
                    },
                );
                if draggable && let Some(cmd) = reorder(u, v, &hit, j, origin.y, count) {
                    action = Some(cmd);
                }
                if !u.is_rect_visible(rect) {
                    continue;
                }
                if hit.clicked() && movable {
                    let mods = u.input(|i| i.modifiers);
                    if mods.shift {
                        // Anchor the range at the initial row, independent of
                        // stacking order or the most recent range endpoint.
                        let in_list = |at: usize| {
                            matches
                                .as_ref()
                                .is_none_or(|list| list.binary_search(&at).is_ok())
                        };
                        let anchor = v
                            .inspector
                            .selection
                            .anchor
                            .filter(|&at| objects::selected(v, at))
                            .or(v.selection)
                            .filter(|&at| at < page.shapes.len() && in_list(at))
                            .unwrap_or(j);
                        let mut ids = if mods.command {
                            objects::indices(v, page)
                        } else {
                            Vec::new()
                        };
                        ids.extend(
                            (anchor.min(j)..=anchor.max(j))
                                .filter(|&i| in_list(i) && objects::selectable(&page.shapes[i])),
                        );
                        objects::set(v, ids);
                        v.inspector.selection.anchor = Some(anchor);
                    } else if mods.command {
                        objects::toggle(v, j);
                        v.inspector.selection.anchor = v.selection;
                    } else if hit.double_clicked() && o.can_edit_metadata() {
                        objects::select(v, Some(j));
                        v.inspector.selection.anchor = Some(j);
                        v.inspector.selection.focus_name = true;
                    } else {
                        objects::select(v, Some(j));
                        v.inspector.selection.anchor = Some(j);
                    }
                }
                let picked = objects::selected(v, j);
                let bg = if picked {
                    MINT
                } else if hit.hovered() {
                    HOVER
                } else {
                    WHITE
                };
                let fg = if !movable {
                    SUB
                } else if picked {
                    GREEN
                } else {
                    TEXT
                };
                u.painter().rect_filled(rect.shrink(1.), 4, bg);
                let title = if o.design.name.is_empty() {
                    name(o)
                } else {
                    short(o.object_name(), 16)
                };
                let p = u.painter().with_clip_rect(label_rect);
                label(
                    &p,
                    label_rect.left_center() + vec2(6., 0.),
                    Align2::LEFT_CENTER,
                    kind(o),
                    font(12.),
                    SUB,
                );
                label(
                    &p,
                    label_rect.left_center() + vec2(47., 0.),
                    Align2::LEFT_CENTER,
                    short(&title, 11),
                    font(13.),
                    fg,
                );
                let tip = if o.object_locked() {
                    "对象已锁定，解锁后可选择和编辑".to_string()
                } else if o.design.hidden && !o.can_edit_metadata() {
                    "原稿已隐藏的只读对象".to_string()
                } else if o.design.hidden {
                    "此对象已隐藏，请先显示".to_string()
                } else if !movable {
                    "只读对象".to_string()
                } else if !query.is_empty() {
                    "清空搜索后可拖动排序".to_string()
                } else {
                    format!("{}  {}", short(o.object_name(), 24), short(&o.text, 24))
                };
                hit.on_hover_cursor(if draggable {
                    Cursor::Grab
                } else {
                    Cursor::PointingHand
                })
                .on_hover_text(tip);
                if o.can_lock_object() {
                    let button =
                        Rect::from_min_max(pos2(split, rect.top()), pos2(eye_left, rect.bottom()));
                    let locked = o.object_locked();
                    let hit = u
                        .interact(button, u.id().with(("lock", j)), Interaction::click())
                        .on_hover_cursor(Cursor::PointingHand)
                        .on_hover_text(if locked {
                            "解锁后可选中并编辑"
                        } else {
                            "防止误选或修改，放映时仍可见"
                        });
                    label(
                        u.painter(),
                        button.center(),
                        Align2::CENTER_CENTER,
                        if locked { "解锁" } else { "锁定" },
                        font(12.),
                        if locked || hit.hovered() { GREEN } else { SUB },
                    );
                    if hit.clicked() {
                        lock = Some(j);
                    }
                }
                if o.can_toggle_visibility() {
                    let eye = Rect::from_min_max(pos2(eye_left, rect.top()), rect.max);
                    let toggle_hit = u
                        .interact(eye, u.id().with(("visibility", j)), Interaction::click())
                        .on_hover_cursor(Cursor::PointingHand);
                    label(
                        u.painter(),
                        eye.center(),
                        Align2::CENTER_CENTER,
                        if o.design.hidden { "显示" } else { "隐藏" },
                        font(12.),
                        if o.design.hidden || toggle_hit.hovered() {
                            GREEN
                        } else {
                            SUB
                        },
                    );
                    if toggle_hit.clicked() {
                        toggle = Some(j);
                    }
                }
            }
        });
    if !ui.input(|i| i.pointer.primary_down()) {
        v.inspector.selection.dragging = None;
        v.inspector.selection.cancelled = false;
    }
    if let Some(cmd) = action {
        objects::apply(ui.ctx(), d, v, cmd);
    } else if let Some(j) = lock.or(toggle) {
        let o = &mut d.slides[v.index].shapes[j];
        let changed = if lock.is_some() {
            o.set_object_locked(!o.object_locked())
        } else {
            o.set_object_hidden(!o.design.hidden)
        };
        if changed {
            if !objects::selectable(o) && objects::selected(v, j) {
                v.graphic.close();
                objects::toggle(v, j);
            }
            if objects::selectable(o) {
                objects::select(v, Some(j));
            }
            v.edit();
            ui.ctx().request_repaint();
        }
    }
}

pub(super) fn show(ui: &mut Pane, mut r: Rect, d: &mut Deck, v: &mut View) {
    controls(ui, Rect::from_min_size(r.min, vec2(r.width(), 31.)), d, v);
    r.min.y += 35.;
    let count = d.slides[v.index].shapes.len();
    if count >= 10 && r.height() >= 262. {
        let mut search = strip(
            ui,
            Rect::from_min_size(r.min, vec2(r.width(), 30.)),
            "find-layer",
        );
        let query = &mut v.inspector.selection.query;
        let hit = TextField::singleline(query)
            .hint_text("搜索名称、文字和类型")
            .desired_width((r.width() - 55.).max(28.))
            .font(font(13.))
            .show(&mut search);
        menus::text(&hit, query);
        if !query.is_empty() && tool(&mut search, Icon::Close, "清空搜索") {
            query.clear();
        }
        r.min.y += 36.;
    } else {
        v.inspector.selection.query.clear();
    }
    let height = (count.max(1) as f32 * ROW)
        .min((r.height() * 0.43).clamp(62., 254.))
        .min((r.height() - 213.).max(62.));
    list(
        ui,
        Rect::from_min_size(r.min, vec2(r.width(), height)),
        d,
        v,
    );
    r.min.y += height + 4.;
    line(ui.painter(), r.left_top(), r.right_top(), LINE);
    r.min.y += 6.;
    if r.height() <= 1. {
        return;
    }
    let mut panel = sub(ui, r, ("object-properties", v.index, v.selection));
    Scroller::vertical()
        .id_salt("properties")
        .show(&mut panel, |u| {
            u.set_width((r.width() - 7.).max(1.));
            u.spacing_mut().item_spacing.y = 6.;
            u.spacing_mut().interact_size.y = 28.;
            layer_properties(u, d, v);
            u.add_space(8.);
        });
}
