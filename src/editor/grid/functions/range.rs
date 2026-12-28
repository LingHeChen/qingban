//! Click or drag a reference while typing a formula. The active cell remains
//! the edit target even when the pointer scrolls it out of view.
use super::*;

pub(in crate::editor::grid) struct Pick {
    cell: Coord,
    formula: String,
    span: Range<usize>,
    pub start: Option<Coord>,
    pub end: Coord,
}
fn insertion(s: &str, cursor: Range<usize>) -> Option<Range<usize>> {
    let a = byte(s, cursor.start);
    let b = byte(s, cursor.end);
    let prefix = s[..a].trim_end();
    if !s.starts_with('=')
        || !prefix.ends_with([
            '=', '(', ',', ';', '+', '-', '*', '/', '^', '&', '<', '>', ':',
        ])
        || quoted(prefix)
    {
        return None;
    }
    let suffix = s[b..].trim_start();
    if !suffix.is_empty()
        && !suffix.starts_with([
            ')', ',', ';', '+', '-', '*', '/', '^', '&', '<', '>', '=', ':', '%',
        ])
    {
        return None;
    }
    if a != b && !s[a..b].split(':').all(|s| parse_address(s).is_some()) {
        return None;
    }
    Some(a..b)
}

pub(in crate::editor::grid) fn begin(u: &Pane, grid: Rect, sh: &Sheet, v: &mut View) {
    if v.grid.original.is_none()
        || !u.is_enabled()
        || Popup::is_any_open(u.ctx())
        || sh.is_csv()
        || !sh.complete()
        || v.grid.projected()
        || v.grid.multiple()
        || v.grid.preparing()
        || v.graphic.target.is_some()
    {
        return;
    }
    let pressed = u.input(|i| i.preedit.is_none() && i.events.iter().any(|e|
        matches!(e,Event::PointerButton{pos,button:PointerButton::Primary,pressed:true, modifiers} if grid.contains(*pos) && !modifiers.command && !modifiers.shift && !modifiers.alt)));
    if !pressed {
        return;
    }
    v.grid.ref_pick = None;
    let cell = v.grid.at;
    for inline in [false, true] {
        let id = field_id(u, v, inline);
        if !u.memory(|m| m.had_focus_last_frame(id)) {
            continue;
        }
        let formula = sh.input(cell);
        if let Some(cursor) = TextField::range(u.ctx(), id)
            && let Some(span) = insertion(&formula, cursor.as_sorted_char_range())
        {
            v.grid.ref_pick = Some(Box::new(Pick {
                cell,
                formula: formula.into_owned(),
                span,
                start: None,
                end: cell,
            }));
            v.grid.drag_time = None;
        }
        break;
    }
}

pub(in crate::editor::grid) fn release(u: &mut Pane, v: &mut View, sh: &mut Sheet) {
    if v.grid.ref_pick.is_none() {
        return;
    }
    let cancel = !u.is_enabled() || u.input(|i| i.key_pressed(Key::Escape));
    if !cancel && u.input(|i| i.pointer.primary_down()) {
        return;
    }
    let Some(pick) = v.grid.ref_pick.take() else {
        return;
    };
    let Some(a) = pick.start else { return };
    let at = pick.cell;
    if v.grid.at != at
        || v.grid.projected()
        || v.grid.preparing()
        || sh.locked(at)
        || sh.input(at) != pick.formula
    {
        return;
    }
    let mut s = pick.formula;
    let (lo, hi) = Area::bounds(a, pick.end);
    let mut caret = s[..pick.span.start].chars().count();
    if !cancel {
        let value = if lo == hi {
            address(lo)
        } else {
            format!("{}:{}", address(lo), address(hi))
        };
        caret += value.len();
        s.replace_range(pick.span, &value);
        prepare::text(v, sh, s);
    }
    v.grid.inline = false;
    v.grid.focus = false;
    v.grid.drag_time = None;
    let id = field_id(u, v, false);
    edit::focus(u, id, caret, caret);
    u.ctx().request_repaint();
}
