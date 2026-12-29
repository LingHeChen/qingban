//! Rectangular Word selection uses the same quoted TSV as the spreadsheet.
//! Only the document selection handles cell operations. A single caret keeps
//! ordinary text editing and Shift+Paste available.
use super::*;
use qingban::office::word::{CellFormat, CellRange, CellSize, ChooseCells};
mod appearance;
pub(super) mod dimensions;

#[derive(Clone, Copy)]
pub(super) enum Action {
    Select(usize, ChooseCells),
    Style(usize, CellFormat),
    Size(usize, CellSize),
    Merge(CellRange),
    Split(usize),
    Copy,
    Cut,
    Clear,
    Paste,
    Insert,
}

// Keep the same commands and keyboard hints in the narrower context menu.
// The toolbar flyout can fit related commands side by side without scrolling.
fn actions(u: &mut Pane, items: &[(&str, &str, Action)], columns: usize) -> Option<Action> {
    if u.available_width() < 280. {
        return items
            .iter()
            .find_map(|&(name, key, action)| menus::item(u, name, key, true).then_some(action));
    }
    for row in items.chunks(columns) {
        let selected = u.columns(row.len(), |cells| {
            cells
                .iter_mut()
                .zip(row)
                .find_map(|(cell, &(name, key, action))| {
                    cell.spacing_mut().button_padding.x = 4.;
                    menus::item(cell, name, key, true).then_some(action)
                })
        });
        if selected.inner.is_some() {
            return selected.inner;
        }
    }
    None
}

pub(super) fn menu(
    u: &mut Pane,
    at: usize,
    p: &Paragraph,
    selected: Option<CellRange>,
    paper: Option<&Paper>,
) -> Option<Action> {
    use Action::*;
    if p.merged_cell() && menus::item(u, "拆分单元格", "", true) {
        return Some(Split(at));
    }
    if let Some(range) = selected {
        if range.size() != [1, 1] && menus::item(u, "合并单元格", "", true) {
            return Some(Merge(range));
        }

        if let Some(action) = actions(
            u,
            &[
                ("剪切单元格", "⌘X", Cut),
                ("复制单元格", "⌘C", Copy),
                ("粘贴到选区", "⌘V", Paste),
                ("清空内容", "Delete", Clear),
            ],
            2,
        ) {
            return Some(action);
        }
        u.separator();
    }
    if p.regular_table()
        && let Some(layout) = paper
        && let Some(action) = dimensions::menu(u, at, p, layout)
    {
        return Some(action);
    }
    if let Some(style) = appearance::menu(u, p.regular_table()) {
        return Some(Style(at, style));
    }
    if p.merged_cell() {
        return None;
    }
    u.separator();
    if !p.regular_table() {
        return menus::item(u, "选择当前行", "", true).then_some(Select(at, ChooseCells::Row));
    }
    actions(
        u,
        &[
            ("选择当前行", "", Select(at, ChooseCells::Row)),
            ("选择当前列", "", Select(at, ChooseCells::Column)),
            ("选择整张表格", "", Select(at, ChooseCells::Table)),
        ],
        3,
    )
}

fn select(d: &Word, v: &mut View, range: CellRange, changed: bool) {
    v.goto(range.first());
    v.jump = false;
    v.focus = Some(0);
    v.word_selection.set_cells(d, range);
    if changed {
        v.revision += 1;
        v.edit();
    }
}
impl Action {
    pub(super) fn apply(self, ctx: &CanvasContext, d: &mut Word, v: &mut View) {
        use Action::*;
        match self {
            Select(i, choose) => match d.cell_range(i, choose) {
                Ok(range) => select(d, v, range, false),
                Err(e) => v.message(e.to_string()),
            },
            Merge(_) | Split(_) => {
                let result = match self {
                    Merge(range) => d.merge_cells(range),
                    Split(i) => d.split_cell(i),
                    _ => unreachable!(),
                };
                match result {
                    Ok(i) => {
                        v.goto(i);
                        v.focus = Some(0);
                        v.revision += 1;
                        v.edit();
                    }
                    Err(e) => v.message(e.to_string()),
                }
            }
            Size(at, size) => match d.resize_cell(at, size) {
                Ok(changed) => {
                    // Geometry alone keeps paragraph IDs and selections valid.
                    // A later-page handle must not reveal an old offscreen caret.
                    if changed {
                        v.edit();
                    }
                    if v.index == at && v.word_selection.cells.is_none() {
                        selection::restore_focus(v);
                    }
                    v.jump = false;
                }
                Err(e) => v.message(e.to_string()),
            },
            Style(at, style) => {
                let result = if d.lines[at].merged_cell() {
                    d.format_merged_cell(at, style)
                } else {
                    v.word_selection
                        .cells
                        .filter(|r| r.contains(at))
                        .map_or_else(|| d.cell_range(at, ChooseCells::Through(at)), Ok)
                        .and_then(|r| d.format_cells(r, style))
                };
                match result {
                    Ok(changed) => {
                        if changed {
                            v.revision += 1;
                            v.edit();
                        }
                        selection::restore_focus(v);
                    }
                    Err(e) => v.message(e.to_string()),
                }
            }
            Insert | Paste => {
                let mode = if matches!(self, Insert) {
                    selection::Paste::Table
                } else {
                    selection::Paste::Source
                };
                selection::restore_focus(v);
                mode.request(ctx, v);
            }
            Copy | Cut | Clear => {
                let Some(r) = v.word_selection.cells else {
                    return;
                };
                let text = if matches!(self, Clear) {
                    None
                } else {
                    match d.copy_cells(r) {
                        Ok(text) => Some(text),
                        Err(e) => {
                            v.message(e.to_string());
                            return;
                        }
                    }
                };
                if !matches!(self, Copy) {
                    if let Err(e) = d.paste_cells(v.index, Some(r), "") {
                        v.message(e.to_string());
                        return;
                    }
                    select(d, v, r, true);
                } else {
                    selection::restore_focus(v);
                }
                if let Some(text) = text {
                    ctx.copy_text(text);
                }
            }
        }
        ctx.request_repaint();
    }
}

pub(super) fn event(
    ui: &Pane,
    d: &mut Word,
    v: &mut View,
    event: &Event,
    paste: selection::Paste,
) -> bool {
    let selected = v.word_selection.cells;
    let insert = paste == selection::Paste::Table;
    let action = match event {
        Event::Paste(text)
            if insert
                || selected.is_some()
                || (d.lines[v.index].cell.is_some()
                    && text.contains('\t')
                    && paste == selection::Paste::Source
                    && ui
                        .ctx()
                        .local_paste::<qingban::office::word::WordFragment>()
                        .is_none()) =>
        {
            let result = if insert {
                d.insert_table_from_text(v.index, text)
            } else {
                d.paste_cells(v.index, selected, text)
            };
            match result {
                Ok(range) => {
                    select(d, v, range, true);
                    v.jump = insert;
                }
                Err(e) => v.message(e.to_string()),
            }
            return true;
        }
        _ if selected.is_none() => return false,
        Event::Copy => Action::Copy,
        Event::Cut => Action::Cut,
        Event::Key {
            key,
            pressed: true,
            modifiers,
        } if ui.input(|i| i.preedit.is_none()) => {
            use Key::*;
            match key {
                Delete | Backspace => Action::Clear,
                Escape => {
                    v.word_selection = Selection::default();
                    return true;
                }
                ArrowLeft | ArrowRight | ArrowUp | ArrowDown | Home | End | Tab | Enter
                    if !modifiers.shift =>
                {
                    v.word_selection = Selection::default();
                    return false;
                }
                _ => return false,
            }
        }
        Event::Text(_) => {
            v.word_selection = Selection::default();
            return false;
        }
        _ => return false,
    };
    action.apply(ui.ctx(), d, v);
    true
}
