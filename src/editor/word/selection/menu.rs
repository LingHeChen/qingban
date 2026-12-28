use super::*;

pub(in crate::editor::word) enum Action {
    Copy(TextSpan),
    Cut,
    Paste(Paste),
    All,
    Format(TextSpan, RunStyle, RunStyle),
    Effect(TextSpan, formatting::effects::Change),
    Table(usize, TableAction),
    Cells(cells::Action),
    CopyAll,
    Paint(TextSpan),
    Clear(TextSpan),
    Review(review::Mode, TextSpan),
}
impl Action {
    pub(in crate::editor::word) fn apply(
        self,
        ui: &mut Pane,
        d: &mut Word,
        v: &mut View,
        base: Id,
    ) -> Option<(usize, TableAction)> {
        let id = base.with(("paragraph", v.revision, v.index));
        ui.memory_mut(|m| m.request_focus(id));
        match self {
            Action::Copy(span) => copy(ui.ctx(), d, span),
            Action::Cut => ui.ctx().send(HostCommand::RequestCut),
            Action::Paste(mode) => mode.request(ui.ctx(), v),
            Action::All => {
                focus(v, d, (0, 0), navigation::edge(d, v, true));
            }
            Action::Format(span, old, new) => apply_style(d, v, span, old, new),
            Action::Effect(span, change) => change.apply(d, v, span),
            Action::Table(i, action) => return Some((i, action)),
            Action::Cells(action) => action.apply(ui.ctx(), d, v),
            Action::CopyAll => copy_document(ui.ctx(), d, v),
            Action::Paint(span) => {
                if let Some(brush) = v.word_brush.take() {
                    brush.apply(d, v, span);
                } else {
                    FormatBrush::start(d, v, span);
                }
            }
            Action::Clear(span) => FormatBrush::clear(d, v, span),
            Action::Review(mode, span) => mode.open(d, v, span),
        }
        None
    }
}

pub(in crate::editor::word) fn paste_menu(u: &mut Pane, allow: bool, rich: bool) -> Option<Paste> {
    if menus::item(u, "粘贴", "⌘V", allow) {
        return Some(Paste::Source);
    }
    if !allow {
        return None;
    }
    // The local fragment is only a hint for the menu. The host must still
    // verify the live clipboard marker before its formatting can be applied.
    if !rich || u.ctx().local_copy::<WordFragment>().is_none() {
        return menus::item(u, "粘贴为纯文本", "⇧⌘V", true).then_some(Paste::Text);
    }
    let mut choice = None;
    u.menu_with_width("粘贴选项", 184., |u| {
        for (label, key, mode) in [
            ("保留源格式", "⌘V", Paste::Source),
            ("匹配目标格式", "", Paste::Match),
            ("粘贴为纯文本", "⇧⌘V", Paste::Text),
        ] {
            if menus::item(u, label, key, true) {
                choice = Some(mode);
            }
        }
    });
    choice
}

/// Resolve right clicks against the whole document selection, even on a
/// different page from the caret. A click outside it starts a local caret.
pub(in crate::editor::word) fn show(
    out: &mut FieldResult,
    p: &Paragraph,
    j: usize,
    v: &mut View,
    paper: &Paper,
) -> Option<Action> {
    let hit = &out.response;
    if !(hit.secondary_clicked() || hit.context_menu_opened()) {
        return None;
    }
    let count = p.text.chars().count();
    let mut local = TextField::range(&hit.ctx, hit.id)
        .map(|c| c.as_sorted_char_range())
        .unwrap_or_default();
    if hit.secondary_clicked()
        && let Some(pos) = hit.interact_pointer_pos()
    {
        let at = out.paragraph.cursor_from_pos(pos - out.paragraph_pos).index;
        if !v
            .word_selection
            .cells
            .is_some_and(|range| range.contains(j))
            && !v
                .word_selection
                .span()
                .and_then(|s| s.range(j, count))
                .is_some_and(|r| (r.start..=r.end).contains(&at))
        {
            let in_local = v.word_selection.span().is_none()
                && j == v.index
                && !local.is_empty()
                && (local.start..=local.end).contains(&at);
            v.word_selection = Selection::default();
            if !in_local {
                local = at..at;
                set_selection(&hit.ctx, hit.id, at, at);
                out.cursor_range = Some(TextRange::one(TextOffset::new(at)));
            }
            hit.request_focus();
        } else {
            restore_focus(v);
        }
    }
    let span = v
        .word_selection
        .span()
        .unwrap_or_else(|| TextSpan::new((j, local.start), (j, local.end)));
    let selected = span.start != span.end;
    let allow = if v.word_tracking {
        span.start.0 == span.end.0 && p.can_record()
    } else {
        !v.word_selection.protected
    };
    let mut action = None;
    menus::show(hit, |u| {
        if v.word_selection.cells.is_some() {
            action = cells::menu(u, j, p, v.word_selection.cells, Some(paper)).map(Action::Cells);
            return;
        }
        if menus::item(u, "剪切", "⌘X", selected && allow) {
            action = Some(Action::Cut);
        }
        if menus::item(u, "复制", "⌘C", selected) {
            action = Some(Action::Copy(span));
        }
        if let Some(mode) = paste_menu(u, allow, !v.word_tracking && p.can_paste_format()) {
            action = Some(Action::Paste(mode));
        }
        u.separator();
        if menus::item(u, "全选", "⌘A", true) {
            action = Some(Action::All);
        }
        if !selected {
            let name = if p.cell.is_some() {
                "复制单元格文字"
            } else {
                "复制本段"
            };
            if menus::item(u, name, "", count > 0) {
                action = Some(Action::Copy(TextSpan::new((j, 0), (j, count))));
            }
        } else if allow && !v.word_tracking {
            let old = p.style_at(span.range(j, count).map_or(0, |r| r.start));
            let mut style = old;
            if menus::item(u, if old.bold { "取消加粗" } else { "加粗" }, "⌘B", true) {
                style.bold = !old.bold;
            }
            if menus::item(u, if old.italic { "取消斜体" } else { "斜体" }, "⌘I", true) {
                style.italic = !old.italic;
            }
            if old != style {
                action = Some(Action::Format(span, old, style));
            }
        }
        if v.word_tracking {
            if menus::item(u, "修订记录", "", true) {
                action = Some(Action::Review(review::Mode::Revision, span));
            }
            return;
        }
        if allow {
            u.menu_button("文字效果", |u| {
                let current = p
                    .style_at(span.range(j, count).map_or(0, |r| r.start))
                    .effects;
                if let Some(change) = formatting::effects::draw(u, current) {
                    action = Some(Action::Effect(span, change));
                }
            });
            let label = if v.word_brush.is_some() {
                "应用格式"
            } else {
                "格式刷"
            };
            if menus::item(u, label, "", true) {
                action = Some(Action::Paint(span));
            }
            if menus::item(u, "清除格式", "", true) {
                action = Some(Action::Clear(span));
            }
        }
        if menus::item(u, "超链接", "⌘K", span.start.0 == span.end.0) {
            action = Some(Action::Review(review::Mode::Link, span));
        }
        if menus::item(u, "批注", "", span.start.0 == span.end.0) {
            action = Some(Action::Review(review::Mode::Comment, span));
        }
        if menus::item(u, "复制全文", "", true) {
            action = Some(Action::CopyAll);
        }
        if p.cell.is_some() && allow {
            u.separator();
            if let Some(a) = cells::menu(u, j, p, None, Some(paper)) {
                action = Some(Action::Cells(a));
            }
            if p.regular_table() {
                u.separator();
                if let Some(a) = table_items(u, p) {
                    action = Some(Action::Table(j, a));
                }
            }
        }
    });
    action
}
