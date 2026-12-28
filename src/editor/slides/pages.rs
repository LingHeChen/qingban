//! Selection in the thumbnail rail is independent of object selection. Index
//! changes and history restores clear it through View::goto / Tools::clear.
use super::*;
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Selection {
    anchor: Option<usize>,
    others: BTreeSet<usize>,
    cancelled: bool,
    pub(super) dragged: Option<usize>,
    pub(super) reveal: bool,
}

pub(super) fn includes(v: &View, i: usize) -> bool {
    v.index == i || v.objects.pages.others.contains(&i)
}

pub(super) fn count(v: &View) -> usize {
    v.objects.pages.others.len() + 1
}

pub(super) fn indices(v: &View) -> BTreeSet<usize> {
    let mut selected = v.objects.pages.others.clone();
    selected.insert(v.index);
    selected
}

fn focus(v: &mut View, page: usize, anchor: usize, mut ids: BTreeSet<usize>) {
    ids.remove(&page);
    v.goto(page);
    v.objects.pages.anchor = Some(anchor);
    v.objects.pages.others = ids;
    v.objects.pages.reveal = true;
}

pub(super) fn select_inserted(v: &mut View, start: usize, len: usize) {
    focus(v, start, start, (start..start + len).collect());
    v.edit();
}

pub(super) fn select_range(v: &mut View, pages: std::ops::Range<usize>) {
    if !pages.is_empty() {
        focus(v, pages.start, pages.start, pages.collect());
    }
}

pub(super) fn pick(v: &mut View, i: usize, m: Modifiers) {
    let custom = v.inspector.custom.take();
    let anchor = v.objects.pages.anchor.unwrap_or(v.index);
    if m.shift {
        let mut ids = if m.command {
            indices(v)
        } else {
            BTreeSet::new()
        };
        ids.extend(anchor.min(i)..=anchor.max(i));
        focus(v, i, anchor, ids);
    } else if m.command {
        let mut ids = indices(v);
        let active = if ids.len() > 1 && ids.remove(&i) {
            if v.index == i {
                *ids.last().unwrap()
            } else {
                v.index
            }
        } else {
            i
        };
        focus(v, active, active, ids);
    } else {
        focus(v, i, i, BTreeSet::new());
    }
    v.inspector.custom = custom;
}

pub(super) fn duplicate(d: &mut Deck, v: &mut View) {
    let last = *indices(v).last().unwrap();
    place(d, v, last + 1, d.section_at(last), true);
}

pub(super) fn delete(d: &mut Deck, v: &mut View) {
    if count(v) >= d.slides.len() {
        v.message("至少保留一页幻灯片");
        return;
    }
    let ids = indices(v);
    let first = *ids.first().unwrap();
    match d.remove_pages(&ids) {
        Ok(0) => {}
        Ok(count) => v.message(format!("已同时移除 {count} 个空放映方案")),
        Err(e) => {
            v.message(e.to_string());
            return;
        }
    }
    let active = first.min(d.slides.len() - 1);
    focus(v, active, active, BTreeSet::new());
    v.edit();
}

pub(super) fn hidden(d: &Deck, v: &View) -> bool {
    d.slides[v.index].scene.hidden
        && v.objects
            .pages
            .others
            .iter()
            .all(|&i| d.slides[i].scene.hidden)
}

pub(super) fn toggle_hidden(d: &mut Deck, v: &mut View) {
    let hide = !hidden(d, v);
    for i in indices(v) {
        if d.slides[i].scene.hidden != hide {
            d.slides[i].set_hidden(hide);
        }
    }
    v.edit();
}

// Move the original slides (including their relationships and notes), not
// duplicates. Only the changed interval needs slide-number field updates.
fn reorder(d: &mut Deck, v: &mut View, order: Vec<usize>) {
    if let Err(error) = d.check_sections() {
        return v.message(error.to_string());
    }
    let Some(first) = order.iter().enumerate().position(|(i, &old)| i != old) else {
        return;
    };
    let last = order
        .iter()
        .enumerate()
        .rposition(|(i, &old)| i != old)
        .unwrap();
    let active = order.iter().position(|&old| old == v.index).unwrap();
    let ids = order
        .iter()
        .enumerate()
        .filter_map(|(i, &old)| includes(v, old).then_some(i))
        .collect();
    let mut slides: Vec<_> = std::mem::take(&mut d.slides)
        .into_iter()
        .map(Some)
        .collect();
    d.slides = order
        .into_iter()
        .map(|old| slides[old].take().unwrap())
        .collect();
    d.refresh_numbers(first..last + 1);
    focus(v, active, active, ids);
    v.edit();
}

pub(super) fn move_to(d: &mut Deck, v: &mut View, slot: usize) {
    place(d, v, slot, None, false);
}

pub(super) fn place(d: &mut Deck, v: &mut View, slot: usize, section: Option<usize>, copy: bool) {
    let ids = indices(v);
    match d.place_pages(&ids, slot, section, copy) {
        Ok(Some(pages)) => {
            let active = pages.start
                + if copy {
                    0
                } else {
                    ids.range(..v.index).count()
                };
            focus(v, active, active, pages.collect());
            v.edit();
        }
        Ok(None) => {}
        Err(error) => v.message(error.to_string()),
    }
}

pub(super) fn step(d: &mut Deck, v: &mut View, down: bool) {
    // Move contiguous selections into the adjacent section without changing
    // the section of the slide that was passed over.
    if !d.sections().is_empty() {
        let ids = indices(v);
        let first = *ids.first().unwrap();
        let last = *ids.last().unwrap();
        if last + 1 - first == ids.len() {
            let adjacent = if down {
                last + 1
            } else {
                first.saturating_sub(1)
            };
            if adjacent < d.slides.len() {
                place(
                    d,
                    v,
                    adjacent + usize::from(down),
                    d.section_at(adjacent),
                    false,
                );
            }
            return;
        }
    }
    let mut order: Vec<_> = (0..d.slides.len()).collect();
    if down {
        for i in (1..order.len()).rev() {
            if includes(v, order[i - 1]) && !includes(v, order[i]) {
                order.swap(i - 1, i);
            }
        }
    } else {
        for i in 1..order.len() {
            if includes(v, order[i]) && !includes(v, order[i - 1]) {
                order.swap(i - 1, i);
            }
        }
    }
    reorder(d, v, order);
}

pub(super) fn can_step(d: &Deck, v: &View, down: bool) -> bool {
    let n = count(v);
    if n == d.slides.len() {
        return false;
    }
    let start = if down { d.slides.len() - n } else { 0 };
    !(start..start + n).all(|i| includes(v, i))
}

pub(super) fn keyboard(ui: &Pane, d: &mut Deck, v: &mut View) -> bool {
    if v.selection.is_some()
        || (!v.objects.sorter.active() && (v.objects.pages.anchor.is_none() || !v.sidebar))
    {
        return false;
    }
    let key = |k| ui.input(|i| i.key_pressed(k));
    let m = ui.input(|i| i.modifiers);
    let len = d.slides.len();
    if m.command && key(Key::A) {
        focus(v, v.index, v.index, (0..len).collect());
    } else if m.command && key(Key::D) {
        duplicate(d, v);
    } else if key(Key::Delete) || key(Key::Backspace) {
        delete(d, v);
    } else if key(Key::Enter) && !m.command {
        apply(ui.ctx(), d, v, SlideAction::New);
    } else if key(Key::Home) || key(Key::End) {
        pick(v, if key(Key::Home) { 0 } else { len - 1 }, m);
    } else if key(Key::ArrowDown) || key(Key::ArrowUp) {
        let down = key(Key::ArrowDown);
        // At a boundary, placing a selection spanning several sections can
        // regroup it even when the slide order would stay unchanged. Only an
        // explicit drop may change sections without moving the pages.
        if m.command && !can_step(d, v, down) {
            return true;
        }
        if m.command && m.shift {
            move_to(d, v, if down { len } else { 0 });
        } else if m.command {
            step(d, v, down);
        } else {
            let i = if down {
                (v.index + 1).min(len - 1)
            } else {
                v.index.saturating_sub(1)
            };
            pick(v, i, m);
        }
    } else {
        return false;
    }
    true
}

pub(super) fn drag_pointer(u: &Pane, v: &mut View, i: usize, hit: &Hit) -> Option<Location> {
    if !hit.dragged() && !hit.drag_stopped() {
        return None;
    }
    if !includes(v, i) || v.selection.is_some() {
        pick(v, i, Modifiers::NONE);
        v.jump = false;
        v.objects.pages.reveal = false;
    }
    v.objects.pages.dragged = (!hit.drag_stopped()).then_some(i);
    if hit.primary_drag_began() {
        v.objects.pages.cancelled = false;
    }
    v.objects.pages.cancelled |=
        u.input_mut(|input| input.consume_key(input.modifiers, Key::Escape));
    if v.objects.pages.cancelled {
        if hit.drag_stopped() {
            v.objects.pages.cancelled = false;
        }
        return None;
    }
    let pointer = hit.interact_pointer_pos()?;
    let rail = u.clip_rect();
    // Allow a small overshoot into the toolbar while holding. Dropping
    // outside the rail still cancels, and only the scroller schedules ticks.
    if rail.height() <= 2.
        || !rail
            .expand2(vec2(9., if hit.drag_stopped() { 9. } else { 44. }))
            .contains(pointer)
    {
        return None;
    }
    let y = pointer.y.clamp(rail.top(), rail.bottom());
    if hit.drag_stopped() {
        return Some(pointer);
    }
    u.ctx().set_cursor_icon(Cursor::Grabbing);
    if y < rail.top() + 18. || y > rail.bottom() - 18. {
        u.scroll_to_rect(
            Rect::from_center_size(pos2(pointer.x, y), vec2(1., 38.)),
            None,
        );
    }
    Some(pos2(pointer.x, y))
}
