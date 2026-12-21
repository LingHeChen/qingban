//! Native clipboard events are sent back through the focused GPUI editor.
//! This keeps IME, undo and file-specific change tracking on the normal path.
use super::*;

pub(super) fn show(response: &Hit, contents: impl FnOnce(&mut Pane)) {
    if !response.enabled() || !(response.secondary_clicked() || response.context_menu_opened()) {
        return;
    }
    response.context_menu(|u| {
        u.set_min_width(166.);
        u.spacing_mut().interact_size.y = 27.;
        u.spacing_mut().item_spacing.y = 2.;
        u.spacing_mut().button_padding = vec2(10., 4.);
        contents(u);
    });
}

pub(super) fn item(u: &mut Pane, name: &str, key: &str, enabled: bool) -> bool {
    let mut button = Button::new(Caption::new(name).size(13.5)).frame_when_inactive(false);
    if !key.is_empty() {
        button = button.shortcut_text(Caption::new(shortcut(key)).size(12.).color(SUB));
    }
    if u.add_enabled(enabled, button).clicked() {
        u.close();
        u.ctx().request_repaint();
        return true;
    }
    false
}

pub(super) fn text(out: &crate::controls::FieldResult, value: &str) {
    text_with(out, value, |_, _| {});
}

pub(super) fn text_with(
    out: &crate::controls::FieldResult,
    value: &str,
    more: impl FnOnce(&mut Pane, std::ops::Range<usize>),
) {
    let response = &out.response;
    // Preserve a selected span on right click. A click outside the span moves the insertion point.
    let key = response.id.with("before-context");
    let secondary = response.secondary_clicked()
        || (response.is_pointer_button_down_on()
            && response
                .ctx
                .input(|i| i.pointer.button_down(PointerButton::Secondary)));
    if secondary {
        use crate::controls::text::{TextOffset, TextRange};
        if let Some(pos) = response.interact_pointer_pos() {
            let at = out.paragraph.cursor_from_pos(pos - out.paragraph_pos).index;
            let next = response
                .ctx
                .data(|d| d.get_temp::<TextRange>(key))
                .filter(|r| {
                    let sel = r.as_sorted_char_range();
                    !sel.is_empty()
                        && (sel.start..=sel.end).contains(&at)
                        && sel.end <= value.chars().count()
                })
                .unwrap_or_else(|| TextRange::one(TextOffset::new(at)));
            set_selection(
                &response.ctx,
                response.id,
                next.secondary.index,
                next.primary.index,
            );
        }
        response.request_focus();
    } else if response.has_focus()
        && let Some(range) = out.cursor_range
    {
        response.ctx.data_mut(|d| d.insert_temp(key, range));
    } else if response.lost_focus() {
        response
            .ctx
            .data_mut(|d| d.remove::<crate::controls::text::TextRange>(key));
    }
    show(response, |u| {
        let selection = TextField::range(u.ctx(), response.id)
            .map(|r| r.as_sorted_char_range())
            .unwrap_or_default();
        let selected = !selection.is_empty();
        if item(u, "剪切", "⌘X", selected) {
            response.request_focus();
            u.ctx().send(HostCommand::RequestCut);
        }
        if item(u, "复制", "⌘C", selected) {
            response.request_focus();
            u.ctx().copy_text(
                value
                    .chars()
                    .skip(selection.start)
                    .take(selection.len())
                    .collect(),
            );
        }
        if item(u, "粘贴", "⌘V", true) {
            response.request_focus();
            u.ctx().send(HostCommand::RequestPaste);
        }
        u.separator();
        if item(u, "全选", "⌘A", !value.is_empty()) {
            edit::focus(u, response.id, 0, value.chars().count());
        }
        more(u, selection);
    });
}
