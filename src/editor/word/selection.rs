//! The field under the caret owns IME and single paragraph selections.
//! The document owns the anchor only while selecting across paragraphs.
use super::*;
use qingban::office::word::{CellRange, ChooseCells, TextSpan, WordFragment};

type Point = (usize, usize);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(in crate::editor) struct Selection {
    cross: Option<(Point, Point)>,
    pub(super) cells: Option<CellRange>,
    pending_paste: Option<(Paste, u64)>,
    dragging: Option<(Point, bool)>,
    protected: bool,
    preferred_x: Option<i32>,
}
impl Selection {
    pub(super) fn span(self) -> Option<TextSpan> {
        self.cross
            .filter(|_| self.cells.is_none())
            .map(|(a, b)| TextSpan::new(a, b))
    }
    pub(in crate::editor) fn print_excerpt(&self, doc: &Word) -> Option<Vec<Paragraph>> {
        if let Some(range) = self.cells {
            let mut lines = vec![];
            for (n, i) in range.indices().enumerate() {
                if n % range.size()[1] == 0 {
                    lines.push(Paragraph::default());
                } else {
                    lines.last_mut()?.text.push('\t');
                }
                lines.last_mut()?.text.push_str(&doc.lines.get(i)?.text);
            }
            return Some(lines);
        }
        let span = self.span()?;
        let mut lines = span.fragment(doc)?.into_paragraphs();
        if span.end.1 == 0 {
            lines.pop();
        }
        if let Some(p) = lines.first_mut() {
            p.before = 0.;
        }
        (!lines.is_empty()).then_some(lines)
    }
}

pub(super) mod menu;
mod navigation;
mod pointer;
pub(super) use pointer::Drag;
const PROTECTED: &str = "选区含表格、域或对象，仅可复制文字。请分段编辑";
const PASTE_BYTES: usize = 8 * 1024 * 1024;
const PASTE_LINES: usize = 50_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Paste {
    Source,
    Match,
    Text,
    Table,
}
impl Paste {
    pub(super) fn request(self, ctx: &CanvasContext, v: &mut View) {
        // The OS clipboard is read by the host, after this layout. An empty
        // clipboard must not leave a sticky choice for a later ordinary paste.
        v.word_selection.pending_paste =
            matches!(self, Self::Match | Self::Table).then(|| (self, ctx.frame_id() + 4));
        ctx.send(match self {
            Self::Text | Self::Match => HostCommand::RequestPasteValues,
            _ => HostCommand::RequestPaste,
        });
    }
    fn take(ui: &Pane, v: &mut View) -> Self {
        let request = v
            .word_selection
            .pending_paste
            .take()
            .filter(|&(_, deadline)| ui.ctx().frame_id() <= deadline)
            .map(|(mode, _)| mode);
        match (ui.input(|i| i.paste_values_only), request) {
            (true, Some(Self::Match)) => Self::Match,
            (true, _) => Self::Text,
            (false, Some(Self::Table)) => Self::Table,
            _ => Self::Source,
        }
    }
}

impl Selection {
    pub(super) fn protected(self) -> bool {
        self.protected
    }
    pub(super) fn highlight(self, i: usize, p: &Paragraph) -> Option<std::ops::Range<usize>> {
        let span = self.span()?;
        let mut r = span.range(i, p.text.chars().count())?;
        // Include the paragraph mark, even for a selection of only the break.
        if i < span.end.0 {
            r.end += 1;
        }
        Some(r)
    }
    pub(super) fn set_cells(&mut self, doc: &Word, range: CellRange) {
        if self.cells != Some(range) {
            self.cells = Some(range);
            self.protected = range.check_editable(doc).is_err();
        }
    }
    fn set(&mut self, doc: &Word, anchor: Point, head: Point) {
        self.cross = (anchor.0 != head.0).then_some((anchor, head));
        if let Some((a, b)) = self.cross
            && let Ok(r) = doc.cell_range(a.0, ChooseCells::Through(b.0))
        {
            self.set_cells(doc, r);
        } else {
            self.cells = None;
            self.protected = self.span().is_some_and(|s| !s.editable(doc));
        }
    }
}

fn focus(v: &mut View, d: &Word, anchor: Point, head: Point) -> TextRange {
    v.word_selection.set(d, anchor, head);
    let a = if anchor.0 == head.0 { anchor.1 } else { head.1 };
    v.jump |= v.index != head.0;
    v.index = head.0;
    v.focus = Some(head.1);
    v.word_range = None;
    // edit::focus takes the anchor first; keep reverse selections directional.
    v.word_reveal = Some(a..head.1);
    TextRange::two(TextOffset::new(a), TextOffset::new(head.1))
}

pub(super) fn copy(ctx: &CanvasContext, d: &Word, span: TextSpan) {
    if let Some(text) = span.text(d) {
        if text.len() <= PASTE_BYTES
            && span.end.0 - span.start.0 < PASTE_LINES
            && let Some(fragment) = span.fragment(d)
        {
            ctx.copy_local(text, fragment);
        } else {
            ctx.copy_text(text);
        }
    }
}

// Preserve the input order for batched shortcut + paste events. Events which
// need only a single native field (ordinary typing, IME, within-line motion)
// continue down the normal TextField path.
pub(super) fn keys(ui: &mut Pane, d: &mut Word, v: &mut View, cw: f32, scale: f32) {
    let id = text_id(ui, v, v.index);
    if !ui.is_enabled() || !ui.memory(|m| m.has_focus(id)) || ui.input(|i| i.events.is_empty()) {
        return;
    }
    let Some(mut cursor) = TextField::range(ui.ctx(), id) else {
        return;
    };
    let mut events = ui.input_mut(|input| std::mem::take(&mut input.events));
    let mut native = false;
    events.retain(|event| {
        // Only the field's single-paragraph path can produce a tracked edit.
        // Never route a cut, paste, or backspace through a structural command.
        if v.word_tracking
            && matches!(
                event,
                Event::Cut
                    | Event::Paste(_)
                    | Event::Text(_)
                    | Event::Key {
                        key: Key::Backspace | Key::Delete | Key::Enter,
                        pressed: true,
                        ..
                    }
            )
        {
            if v.word_selection.cross.is_some() || !d.lines[v.index].can_record() {
                v.message("文字修订仅支持在同一普通段落内修改，原文已保留");
                return false;
            }
            if let Event::Key {
                key: Key::Enter,
                modifiers,
                ..
            } = event
                && !modifiers.shift
                && ui.input(|inp| inp.preedit.is_none())
            {
                v.message("文字修订中可用 Shift+Enter 换行，另起一段请先结束修订");
                return false;
            }
            if let Event::Paste(text) = event
                && text.len() > PASTE_BYTES
            {
                v.message("内容较长，请分批粘贴");
                return false;
            }
            native = true;
            return true;
        }
        if native {
            return true;
        }
        let paste = if matches!(event, Event::Paste(_)) {
            Paste::take(ui, v)
        } else {
            Paste::Source
        };
        if cells::event(ui, d, v, event, paste) {
            return false;
        }
        let i = v.index;
        let range = cursor.as_sorted_char_range();
        let cross = v.word_selection.span();
        let span = cross.unwrap_or_else(|| TextSpan::new((i, range.start), (i, range.end)));
        let changed = match event {
            Event::Copy | Event::Cut
                if span.start != span.end && (cross.is_some() || d.lines[i].can_paste_format()) =>
            {
                if matches!(event, Event::Copy) {
                    copy(ui.ctx(), d, span);
                    return false;
                }
                if cross.is_some() && !span.editable(d) {
                    v.message(PROTECTED);
                    return false;
                }
                copy(ui.ctx(), d, span);
                span.replace_text(d, "")
            }
            Event::Paste(text) if !text.is_empty() => {
                let local = (paste != Paste::Text)
                    .then(|| ui.ctx().local_paste::<WordFragment>())
                    .flatten();
                if cross.is_none()
                    && (!d.lines[i].can_paste_format()
                        || (paste == Paste::Source
                            && local.is_none()
                            && !text.contains(['\r', '\n'])))
                {
                    native = true;
                    return true;
                }
                if text.len() > PASTE_BYTES
                    || text
                        .match_indices(['\r', '\n'])
                        .filter(|&(i, c)| c == "\n" || !text[i + 1..].starts_with('\n'))
                        .nth(PASTE_LINES - 1)
                        .is_some()
                {
                    v.message("内容较长，请分批粘贴");
                    return false;
                }
                if let Some(clip) = local {
                    if paste == Paste::Match {
                        span.paste_matching(d, &clip)
                    } else {
                        span.paste(d, &clip)
                    }
                } else {
                    span.replace_text(d, text)
                }
            }
            Event::Text(s) if !s.is_empty() && cross.is_some() => span.replace_text(d, s),
            Event::Key {
                key,
                pressed: true,
                modifiers: m,
            } if ui.input(|input| input.preedit.is_none()) => {
                use Key::*;
                match *key {
                    A if m.command && d.lines.len() > 1 => {
                        cursor = focus(v, d, (0, 0), navigation::edge(d, v, true));
                        return false;
                    }
                    L if m.command && m.shift && !m.alt && !v.word_tracking => {
                        let rows = paragraphs(span);
                        let all = d.lines[rows.clone()]
                            .iter()
                            .all(|p| p.list == Some(List::Bullet));
                        list_result(v, d.set_list(rows, (!all).then_some(List::Bullet)));
                        return false;
                    }
                    Tab if !m.command
                        && !m.ctrl
                        && !m.alt
                        && !v.word_tracking
                        && d.lines[span.start.0].list.is_some()
                        && d.lines[span.start.0].cell.is_none() =>
                    {
                        list_result(v, d.change_list_level(paragraphs(span), !m.shift));
                        return false;
                    }
                    Escape | Tab if cross.is_some() => {
                        let at = (i, cursor.primary.index);
                        cursor = focus(v, d, at, at);
                        return false;
                    }
                    Tab if !m.command && !m.ctrl && !m.alt && d.lines[i].cell.is_some() => {
                        if let Some(j) = navigation::tab(d, v, m.shift) {
                            cursor = focus(v, d, (j, 0), (j, d.lines[j].text.chars().count()));
                        }
                        return false;
                    }
                    ArrowLeft | ArrowRight | ArrowUp | ArrowDown | Home | End => {
                        if let Some((a, b)) =
                            navigation::move_to(ui, d, v, (cw, scale), cursor, *key, *m)
                        {
                            cursor = focus(v, d, a, b);
                            return false;
                        }
                        native = true;
                        return true;
                    }
                    Enter if m.command && (cross.is_some() || d.can_split(i)) => {
                        span.replace_with_page_break(d)
                    }
                    Enter if cross.is_some() || (*m == Modifiers::NONE && d.can_split(i)) => {
                        if cross.is_none()
                            && d.lines[i].list.is_some()
                            && d.lines[i].text.is_empty()
                        {
                            list_result(v, d.set_list(i..i + 1, None));
                            return false;
                        }
                        span.replace_with_break(d, m.shift)
                    }
                    Delete | Backspace if cross.is_some() => span.replace_text(d, ""),
                    Backspace
                        if *m == Modifiers::NONE
                            && range.end == 0
                            && d.lines[i].list.is_some()
                            && d.can_split(i) =>
                    {
                        list_result(v, d.change_list_level(i..i + 1, false));
                        return false;
                    }
                    Backspace
                        if *m == Modifiers::NONE
                            && range.end == 0
                            && i > 0
                            && d.can_split(i)
                            && d.can_split(i - 1) =>
                    {
                        d.join(i).map(|at| (i - 1, at))
                    }
                    Delete
                        if *m == Modifiers::NONE
                            && range.start == d.lines[i].text.chars().count()
                            && d.can_split(i)
                            && d.can_split(i + 1) =>
                    {
                        d.join(i + 1).map(|at| (i, at))
                    }
                    Delete | Backspace | Enter => {
                        native = true;
                        return true;
                    }
                    _ => return true,
                }
            }
            Event::Text(_) => {
                native = true;
                return true;
            }
            _ => return true,
        };
        if let Some(pos) = changed {
            v.word_selection = Selection::default();
            v.edit();
            v.revision += 1;
            cursor = focus(v, d, pos, pos);
            v.jump = true;
        } else {
            v.message(PROTECTED);
        }
        false
    });
    ui.input_mut(|input| input.events = events);
}

pub(super) fn list_result(v: &mut View, result: anyhow::Result<bool>) {
    match result {
        Ok(true) => {
            v.edit();
            restore_focus(v);
        }
        Ok(false) => {}
        Err(err) => v.message(err.to_string()),
    }
}

pub(super) fn selected(v: &View) -> TextSpan {
    v.word_selection.span().unwrap_or_else(|| {
        let range = v
            .word_range
            .as_ref()
            .filter(|(i, _)| *i == v.index)
            .map(|(_, r)| r.clone())
            .unwrap_or_default();
        TextSpan::new((v.index, range.start), (v.index, range.end))
    })
}
pub(super) fn paragraphs(span: TextSpan) -> std::ops::Range<usize> {
    let end = if span.end.1 == 0 && span.end.0 > span.start.0 {
        span.end.0
    } else {
        span.end.0 + 1
    };
    span.start.0..end
}

pub(super) fn targets(v: &View, span: TextSpan) -> impl Iterator<Item = usize> + use<> {
    let selected = v.word_selection.cells;
    selected.into_iter().flat_map(CellRange::indices).chain(
        selected
            .is_none()
            .then(|| paragraphs(span))
            .into_iter()
            .flatten(),
    )
}

pub(super) fn apply_style(
    d: &mut Word,
    v: &mut View,
    span: TextSpan,
    old: RunStyle,
    new: RunStyle,
) {
    if v.word_selection.protected {
        v.message(PROTECTED);
        return;
    }
    let mut changed = false;
    for i in targets(v, span) {
        let p = &mut d.lines[i];
        let r = if v.word_selection.cells.is_some() {
            0..0
        } else if let Some(r) = span.range(i, p.text.chars().count()) {
            r
        } else {
            continue;
        };
        let mut style = new;
        // Color or emphasis must never reset alignment in other paragraphs.
        if old.align == new.align {
            style.align = p.style.align;
        }
        if span.start != span.end && r.is_empty() && !p.text.is_empty() {
            if style.align != p.style.align {
                p.style.align = style.align;
                changed = true;
            }
            continue;
        }
        p.format(r, old, style);
        changed = true;
    }
    if changed {
        v.edit();
        restore_focus(v);
    }
}

pub(super) fn restore_focus(v: &mut View) {
    if let Some((_, head)) = v.word_selection.cross {
        v.focus = Some(head.1);
    } else {
        let span = selected(v);
        v.word_reveal = Some(span.start.1..span.end.1);
        v.focus = Some(span.end.1);
    }
}
