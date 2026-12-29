//! Text editing on the active GPUI document surface. Each field stores only
//! selection, scroll and caret state. The editable string and undo history
//! belong to the corresponding worksheet, paragraph or note.
use super::*;
use std::cmp::Ordering;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

/// Provisional system text. Indices here use the document's scalar offsets.
/// Only the displayed paragraph changes, never the selection or the model.
#[derive(Clone)]
pub struct Preedit {
    pub text: Arc<str>,
    pub selection: Range<usize>,
}
impl Preedit {
    fn preview(&self, original: &str, selected: Range<usize>) -> String {
        let mut text = original.to_owned();
        text.replace_range(bytes(original, selected), &self.text);
        text
    }
    pub fn cursor(&self, layout: &ParagraphLayout, start: usize) -> Rect {
        layout.pos_from_cursor(TextOffset::new(start + self.selection.end))
    }
    pub fn paint(&self, brush: &Brush, origin: Location, layout: &ParagraphLayout, start: usize) {
        let end = start + self.text.chars().count();
        widgets::selection(
            brush,
            origin,
            layout,
            start + self.selection.start..start + self.selection.end,
        );
        for row in &layout.rows[layout.row_for(TextOffset::new(start))..] {
            if row.start() >= end {
                break;
            }
            let y = row.y + row.height - 1.;
            brush.line_segment(
                [
                    origin + vec2(row.x_for(start), y),
                    origin + vec2(row.x_for(end), y),
                ],
                Stroke::new(1.25, Ink::pair(0x087a68, 0x66d9bc)),
            );
        }
    }
}

#[derive(Default, Clone, Copy)]
struct FieldState {
    selection: TextRange,
    unit_drag: Option<UnitDrag>,
    scroll: f32,
    preferred_x: Option<f32>,
    blink_start: f64,
}
pub fn set_selection(ctx: &CanvasContext, id: Id, start: usize, end: usize) {
    ctx.data_mut(|s| {
        let mut state = s.get_temp::<FieldState>(id).unwrap_or_default();
        state.selection = TextRange::two(TextOffset::new(start), TextOffset::new(end));
        state.preferred_x = None;
        s.insert_temp(id, state);
    });
}
fn byte(s: &str, at: usize) -> usize {
    s.char_indices().nth(at).map_or(s.len(), |p| p.0)
}
fn bytes(s: &str, r: Range<usize>) -> Range<usize> {
    let lo = byte(s, r.start);
    lo..lo + byte(&s[lo..], r.len())
}
fn neighbor(s: &str, at: usize, right: bool, word: bool) -> usize {
    let split = byte(s, at);
    if right {
        let rest = &s[split..];
        if word {
            rest.unicode_word_indices()
                .next()
                .map_or(s.chars().count(), |(i, w)| {
                    at + rest[..i + w.len()].chars().count()
                })
        } else {
            at + rest.graphemes(true).next().map_or(0, |g| g.chars().count())
        }
    } else {
        let left = &s[..split];
        if word {
            left.unicode_word_indices()
                .next_back()
                .map_or(0, |(i, _)| left[..i].chars().count())
        } else {
            at.saturating_sub(
                left.graphemes(true)
                    .next_back()
                    .map_or(0, |g| g.chars().count()),
            )
        }
    }
}
// Keep both edges of the originally clicked word or paragraph. A drag that
// reverses direction must switch anchors without dropping the first unit.
#[derive(Clone, Copy)]
pub(crate) struct UnitDrag {
    first: TextRange,
    paragraph: bool,
}
fn word_at(s: &str, at: usize, paragraph: bool) -> TextRange {
    // Only a hard newline separates paragraphs. Limit word segmentation to
    // that paragraph, especially when editing a long Markdown document.
    let mut i = byte(s, at);
    if s[..i].ends_with('\r') && s[i..].starts_with('\n') {
        i -= 1;
    }
    let start = s[..i].rfind(['\r', '\n']).map_or(0, |n| n + 1);
    let end = s[i..].find(['\r', '\n']).map_or(s.len(), |n| i + n);
    let r = if paragraph {
        start..end
    } else {
        let w = qingban::word_range(&s[start..end], i - start);
        start + w.start..start + w.end
    };
    let from = s[..r.start].chars().count();
    let to = from + s[r].chars().count();
    TextRange::two(TextOffset::new(from), TextOffset::new(to))
}
impl UnitDrag {
    pub(crate) fn extend(self, text: &str, at: usize, field_order: Ordering) -> TextRange {
        let next = word_at(text, at, self.paragraph);
        let backwards = field_order
            .then_with(|| next.secondary.index.cmp(&self.first.secondary.index))
            .is_lt();
        if backwards {
            TextRange::two(self.first.primary, next.secondary)
        } else {
            TextRange::two(self.first.secondary, next.primary)
        }
    }
}
impl FieldState {
    fn clamp(&mut self, len: usize) {
        self.selection.primary.index = self.selection.primary.index.min(len);
        self.selection.secondary.index = self.selection.secondary.index.min(len);
    }
    fn move_to(&mut self, index: usize, extend: bool) {
        self.selection.primary = TextOffset::new(index);
        if !extend {
            self.selection.secondary = self.selection.primary
        }
    }
    fn replace(&mut self, text: &mut String, value: &str, limit: usize) -> bool {
        let range = self.selection.as_sorted_char_range();
        let n = limit.saturating_sub(text.chars().count().saturating_sub(range.len()));
        let value = if n >= value.len() {
            value
        } else {
            &value[..byte(value, n)]
        };
        let target = bytes(text, range.clone());
        let changed = &text[target.clone()] != value;
        text.replace_range(target, value);
        self.move_to(range.start + value.chars().count(), false);
        self.preferred_x = None;
        changed
    }
    fn navigate(&mut self, s: &str, block: &ParagraphLayout, k: Key, m: Modifiers) {
        use Key::*;
        let caret = self.selection.primary;
        let selected = self.selection.as_sorted_char_range();
        let line = block.row_for(caret);
        let row = &block.rows[line];
        let at = match k {
            ArrowLeft | ArrowRight => {
                let right = k == ArrowRight;
                if m.command && cfg!(target_os = "macos") {
                    if right { row.end() } else { row.start() }
                } else if !m.shift && !selected.is_empty() {
                    if right { selected.end } else { selected.start }
                } else {
                    neighbor(s, caret.index, right, m.alt || m.ctrl)
                }
            }
            ArrowUp | ArrowDown => {
                let down = k == ArrowDown;
                if m.command {
                    if down { s.chars().count() } else { 0 }
                } else {
                    let x = *self
                        .preferred_x
                        .get_or_insert_with(|| row.x_for(caret.index) - block.column_x(line));
                    if let Some(next) = block.vertical_neighbor(line, down) {
                        block.rows[next].at_x(x + block.column_x(next))
                    } else if down {
                        s.chars().count()
                    } else {
                        0
                    }
                }
            }
            Home => {
                if m.command {
                    0
                } else {
                    row.start()
                }
            }
            End => {
                if m.command {
                    s.chars().count()
                } else {
                    row.end()
                }
            }
            _ => return,
        };
        if !matches!(k, ArrowDown | ArrowUp) {
            self.preferred_x = None
        }
        self.move_to(at, m.shift);
    }
}
type LayoutText<'a> = dyn FnMut(&Pane, &str, f32) -> Arc<ParagraphLayout> + 'a;
type EditKey = fn(&mut String, usize, usize, Key, bool) -> Option<(usize, usize, bool)>;
pub struct TextField<'a> {
    text: &'a mut String,
    id: Option<Id>,
    salt: Option<Id>,
    multi: bool,
    rows: usize,
    width: Option<f32>,
    minimum: Delta,
    align: Align2,
    padding: Delta,
    interactive: bool,
    frame: bool,
    face: Typeface,
    color: Ink,
    hint: String,
    limit: usize,
    selection_highlight: Option<Range<usize>>,
    custom: Option<&'a mut LayoutText<'a>>,
    edit_key: Option<EditKey>,
}
pub struct FieldResult {
    pub response: Hit,
    pub paragraph: Arc<ParagraphLayout>,
    pub paragraph_pos: Location,
    pub cursor_range: Option<TextRange>,
}
impl<'a> TextField<'a> {
    pub fn singleline(text: &'a mut String) -> Self {
        Self {
            text,
            id: None,
            salt: None,
            multi: false,
            rows: 1,
            width: None,
            minimum: Delta::ZERO,
            align: Align2::LEFT_CENTER,
            padding: vec2(6., 4.),
            interactive: true,
            frame: true,
            face: Typeface::default(),
            color: Ink::pair(0x243336, 0xe1eaec),
            hint: String::new(),
            limit: usize::MAX,
            selection_highlight: None,
            custom: None,
            edit_key: None,
        }
    }
    pub fn multiline(text: &'a mut String) -> Self {
        Self {
            multi: true,
            rows: 3,
            align: Align2::LEFT_TOP,
            ..Self::singleline(text)
        }
    }
    pub fn range(ctx: &CanvasContext, id: Id) -> Option<TextRange> {
        ctx.data(|s| s.get_temp::<FieldState>(id))
            .map(|s| s.selection)
    }
    /// Keep the original unit when a gesture crosses into another field.
    pub(crate) fn unit_drag(ctx: &CanvasContext, id: Id) -> Option<UnitDrag> {
        ctx.data(|s| s.get_temp::<FieldState>(id))?.unit_drag
    }
    /// A caret hit snaps to the nearest edge. Multi-clicks should target the
    /// glyph under the pointer even on the right half of a word's last letter.
    pub(crate) fn unit_index(layout: &ParagraphLayout, delta: Delta, at: TextOffset) -> usize {
        let row = &layout.rows[layout.row_for(at)];
        if at.index > 0
            && (delta.x < row.x_for(at.index) && at.index > row.start()
                || delta.y < row.y && at.index == row.start())
        {
            at.index - 1
        } else {
            at.index
        }
    }
    /// Move the active end of a selection whose anchor belongs to a different
    /// field, using exactly the same grapheme, word and row rules.
    pub(crate) fn next_offset(
        layout: &ParagraphLayout,
        index: usize,
        key: Key,
        mods: Modifiers,
    ) -> usize {
        let mut state = FieldState {
            selection: TextRange::one(TextOffset::new(index)),
            ..Default::default()
        };
        state.navigate(layout.text(), layout, key, mods);
        state.selection.primary.index
    }
    pub fn id(mut self, v: Id) -> Self {
        self.id = Some(v);
        self
    }
    pub fn id_salt(mut self, key: impl Hash) -> Self {
        self.salt = Some(Id::new(key));
        self
    }
    pub fn frame(mut self, v: bool) -> Self {
        self.frame = v;
        self
    }
    pub fn char_limit(mut self, v: usize) -> Self {
        self.limit = v;
        self
    }
    /// Paint a document selection spanning multiple independent fields.
    /// Native cursor and IME state still belong only to the focused field.
    pub fn selection_highlight(mut self, range: Option<Range<usize>>) -> Self {
        self.selection_highlight = range;
        self
    }
    pub fn interactive(mut self, v: bool) -> Self {
        self.interactive = v;
        self
    }
    pub fn desired_rows(mut self, v: usize) -> Self {
        self.rows = v;
        self
    }
    pub fn desired_width(mut self, v: f32) -> Self {
        self.width = Some(v);
        self
    }
    pub fn min_size(mut self, v: Delta) -> Self {
        self.minimum = v;
        self
    }
    pub fn margin(mut self, v: impl Into<Margin>) -> Self {
        self.padding = v.into().0;
        self
    }
    pub fn vertical_align(mut self, v: Align) -> Self {
        self.align.1 = v;
        self
    }
    pub fn horizontal_align(mut self, v: Align) -> Self {
        self.align.0 = v;
        self
    }
    pub fn font(mut self, v: Typeface) -> Self {
        self.face = v;
        self
    }
    pub fn text_color(mut self, v: Ink) -> Self {
        self.color = v;
        self
    }
    pub fn hint_text(mut self, v: impl Into<String>) -> Self {
        self.hint = v.into();
        self
    }
    pub fn layouter(mut self, v: &'a mut LayoutText<'a>) -> Self {
        self.custom = Some(v);
        self
    }
    /// Run document-specific editing commands in event order, only after
    /// composition ends. A handled key returns the new anchor and caret.
    pub(crate) fn edit_key(mut self, f: EditKey) -> Self {
        self.edit_key = Some(f);
        self
    }
    fn measure(&mut self, u: &Pane, width: f32, preview: Option<&str>) -> Arc<ParagraphLayout> {
        let text = preview.unwrap_or(self.text);
        if let Some(custom) = self.custom.as_mut() {
            custom(u, text, width)
        } else {
            u.painter().layout(
                text.to_owned(),
                self.face,
                self.color,
                if self.multi { width } else { f32::INFINITY },
            )
        }
    }
    fn events(
        &mut self,
        u: &Pane,
        hit: &Hit,
        state: &mut FieldState,
        layout: &ParagraphLayout,
    ) -> bool {
        let mut changed = false;
        u.input(|i| {
            for e in &i.events {
                match e {
                    Event::Copy | Event::Cut => {
                        let range = state.selection.as_sorted_char_range();
                        if !range.is_empty() {
                            u.ctx()
                                .copy_text(self.text[bytes(self.text, range)].to_owned());
                            if matches!(e, Event::Cut) {
                                changed |= state.replace(self.text, "", self.limit)
                            }
                        }
                    }
                    Event::Text(s) | Event::Paste(s) if !s.is_empty() => {
                        if !self.multi && s.contains(['\r', '\n']) {
                            changed |= state.replace(
                                self.text,
                                &s.replace("\r\n", " ").replace(['\r', '\n'], " "),
                                self.limit,
                            )
                        } else {
                            changed |= state.replace(self.text, s, self.limit)
                        }
                    }
                    Event::Key {
                        key,
                        pressed: true,
                        modifiers: m,
                    } if i.preedit.is_none() => {
                        if !m.command
                            && !m.ctrl
                            && !m.alt
                            && matches!(key, Key::Enter | Key::Tab | Key::Backspace)
                            && let Some(edit) = self.edit_key
                            && let Some((anchor, caret, modified)) = edit(
                                self.text,
                                state.selection.secondary.index,
                                state.selection.primary.index,
                                *key,
                                m.shift,
                            )
                        {
                            state.selection =
                                TextRange::two(TextOffset::new(anchor), TextOffset::new(caret));
                            state.preferred_x = None;
                            changed |= modified;
                            continue;
                        }
                        match key {
                            Key::A if m.command => {
                                state.selection = TextRange::two(
                                    TextOffset::new(0),
                                    TextOffset::new(self.text.chars().count()),
                                );
                            }
                            Key::Enter if self.multi => {
                                changed |= state.replace(self.text, "\n", self.limit)
                            }
                            Key::Tab | Key::Escape | Key::Enter => {
                                hit.surrender_focus();
                                break;
                            }
                            Key::Delete | Key::Backspace => {
                                if state.selection.as_sorted_char_range().is_empty() {
                                    let at = state.selection.primary.index;
                                    let right = *key == Key::Delete;
                                    let end = if m.command && cfg!(target_os = "macos") {
                                        let row =
                                            &layout.rows[layout.row_for(state.selection.primary)];
                                        if right { row.end() } else { row.start() }
                                    } else {
                                        neighbor(self.text, at, right, m.alt || m.ctrl)
                                    };
                                    state.move_to(end, true)
                                }
                                changed |= state.replace(self.text, "", self.limit);
                            }
                            _ => state.navigate(self.text, layout, *key, *m),
                        }
                    }
                    _ => {}
                }
            }
        });
        changed
    }
    fn apply_input(
        &mut self,
        u: &Pane,
        hit: &mut Hit,
        state: &mut FieldState,
        block: &ParagraphLayout,
        origin: Location,
    ) -> bool {
        let enabled = self.interactive && u.enabled;
        let before = state.selection;
        let (p, now, shift, composing) = u.input(|i| {
            (
                i.pointer,
                i.time.unwrap_or(0.),
                i.modifiers.shift,
                i.preedit.is_some(),
            )
        });
        if !p.primary_down() && !p.any_released() || composing {
            state.unit_drag = None;
        }
        if enabled {
            hit.on_hover_cursor(Cursor::Text);
            if let Some(pos) = hit.interact_pointer_pos() {
                if p.down == Some(PointerButton::Primary) {
                    hit.request_focus();
                    state.unit_drag = None;
                    if !composing {
                        let delta = p.origin - origin;
                        let at = block.cursor_from_pos(delta);
                        let clicks = p.primary_click_count();
                        if !shift && matches!(clicks, 2 | 3) {
                            let paragraph = clicks == 3;
                            let index = Self::unit_index(block, delta, at);
                            let first = word_at(self.text, index, paragraph);
                            state.unit_drag = Some(UnitDrag { first, paragraph });
                            state.selection = first;
                        } else {
                            state.move_to(at.index, shift);
                        }
                        state.preferred_x = None;
                    }
                } else if hit.secondary_clicked() {
                    hit.request_focus()
                }
                if !composing && (hit.dragged() || hit.drag_stopped()) {
                    let delta = pos - origin;
                    let at = block.cursor_from_pos(delta);
                    if let Some(drag) = state.unit_drag {
                        state.selection = drag.extend(
                            self.text,
                            Self::unit_index(block, delta, at),
                            Ordering::Equal,
                        );
                    } else {
                        state.move_to(at.index, true);
                    }
                }
            }
            if hit.has_focus() && self.events(u, hit, state, block) {
                state.unit_drag = None;
                hit.changed = true;
                u.ctx().request_repaint();
            }
        }
        let moved = before != state.selection || hit.changed || hit.gained_focus();
        if moved {
            state.blink_start = now
        }
        moved
    }

    /// A single document-wide field with a custom, virtualized paint pass.
    /// Pointer and key events refer to the geometry the user actually saw.
    pub(crate) fn edit_surface(
        mut self,
        u: &Pane,
        previous: Option<(Location, Arc<ParagraphLayout>)>,
    ) -> SurfaceEdit {
        let id = self.id.expect("document surface needs a stable id");
        let mut state = u
            .ctx()
            .data(|s| s.get_temp::<FieldState>(id))
            .unwrap_or_default();
        state.clamp(self.text.chars().count());
        let (origin, block) = previous
            .filter(|(_, g)| !g.rows.is_empty())
            .unwrap_or_else(|| {
                (
                    u.max_rect().min,
                    u.painter()
                        .layout_no_wrap(String::new(), self.face, self.color),
                )
            });
        let mut hit = u.interact(u.max_rect(), id, Interaction::click_and_drag());
        let moved = self.apply_input(u, &mut hit, &mut state, &block, origin);
        let active = hit.has_focus() && u.enabled;
        if active || hit.lost_focus() || hit.changed {
            u.ctx().data_mut(|s| s.insert_temp(id, state))
        }
        SurfaceEdit {
            field: FieldResult {
                response: hit,
                paragraph: block,
                paragraph_pos: origin,
                cursor_range: active.then_some(state.selection),
            },
            moved,
        }
    }

    pub fn show(mut self, u: &mut Pane) -> FieldResult {
        let id = self
            .id
            .or_else(|| self.salt.map(|key| u.id().with(key)))
            .unwrap_or_else(|| u.next_id());
        let mut state = u
            .ctx()
            .data(|s| s.get_temp::<FieldState>(id))
            .unwrap_or_default();
        let len = self.text.chars().count();
        state.clamp(len);
        let available = (u.available_width() - self.padding.x * 2.).max(1.);
        let mut width = self.width.unwrap_or(available);
        if !width.is_finite() {
            width = available
        }
        width = width.max(self.minimum.x - self.padding.x * 2.).max(1.);
        let mut block = self.measure(u, width, None);
        let h = (self.rows as f32 * self.face.size * 1.35).max(block.size().y);
        let r = u.reserve(self.minimum.max(vec2(width, h) + self.padding * 2.));
        let content = r.shrink2(self.padding);
        let enabled = self.interactive && u.enabled;
        let mut hit = u.interact_region(
            r,
            id,
            if enabled {
                Interaction::click_and_drag()
            } else {
                Interaction::hover()
            },
            block.hit_test(content.min),
        );
        let position = move |g: &ParagraphLayout, x: f32| {
            let extra = (content.size() - g.size()).max(Delta::ZERO);
            content.min
                + vec2(
                    self.align.0.offset(extra.x) - x,
                    self.align.1.offset(extra.y),
                )
        };
        let origin = position(&block, state.scroll);
        let moved = self.apply_input(u, &mut hit, &mut state, &block, origin);
        if hit.changed {
            block = self.measure(u, width, None);
        }
        let active = hit.has_focus() && enabled;
        if self.frame {
            let border = if active {
                Ink::pair(0x168879, 0x65d3b7)
            } else if hit.hovered() {
                Ink::pair(0x9cbbb6, 0x659e95)
            } else {
                Ink::pair(0xd8e1e3, 0x445157)
            };
            u.painter().rect(
                r,
                5,
                Ink::PANEL,
                Stroke::new(if active { 1.4 } else { 1. }, border),
                StrokeKind::Inside,
            );
        }
        let selected = state.selection.as_sorted_char_range();
        let preedit = u.input(|i| i.preedit.clone()).filter(|_| active);
        let (display, cursor) = if let Some(mark) = &preedit {
            let preview = mark.preview(self.text, selected.clone());
            let visual = self.measure(u, width, Some(&preview));
            let cursor = mark.cursor(&visual, selected.start);
            (visual, cursor)
        } else {
            (
                block.clone(),
                block.pos_from_cursor(state.selection.primary),
            )
        };
        if active && !self.multi {
            if cursor.right() > state.scroll + width - 1. {
                state.scroll = cursor.right() - width + 1.
            }
            if cursor.left() < state.scroll {
                state.scroll = cursor.left()
            }
            state.scroll = state
                .scroll
                .clamp(0., (display.size().x + 2. - width).max(0.));
        } else {
            state.scroll = 0.
        }
        let mut origin = position(&display, state.scroll);
        if preedit.is_some() {
            // Provisional wrapping cannot repaginate a document. Keep the
            // composed line inside its field until the system commits it.
            origin.y -= (origin.y + cursor.bottom() - content.bottom()).max(0.);
        }
        let brush = u.painter().with_clip_rect(r);
        if let Some(mark) = &preedit {
            mark.paint(&brush, origin, &display, selected.start);
        } else if let Some(range) = &self.selection_highlight {
            widgets::selection(&brush, origin, &block, range.clone());
        } else if active {
            widgets::selection(&brush, origin, &block, selected.clone());
        }
        if display.text().is_empty() && !self.hint.is_empty() {
            let hint = brush.layout_no_wrap(self.hint, self.face, Ink::pair(0x97a4aa, 0x8f9fa7));
            brush.paragraph(position(&hint, 0.), hint)
        } else {
            brush.paragraph(origin, display)
        }
        if active {
            state.draw_caret(
                u,
                &hit,
                &brush,
                cursor.translate(origin.to_vec2()),
                moved,
                selected.is_empty() && self.selection_highlight.is_none() && preedit.is_none(),
            );
        }
        if active || hit.lost_focus() || hit.changed {
            u.ctx().data_mut(|s| s.insert_temp(id, state))
        }
        FieldResult {
            response: hit,
            paragraph_pos: position(&block, state.scroll),
            paragraph: block,
            cursor_range: active.then_some(state.selection),
        }
    }
}
impl FieldState {
    fn draw_caret(
        &self,
        u: &Pane,
        hit: &Hit,
        brush: &Brush,
        caret: Rect,
        moved: bool,
        visible: bool,
    ) {
        if moved {
            // Selecting a paragraph that spans several screens should
            // not jump to its end while the pointer is still inside it.
            if self.unit_drag.is_none() {
                u.scroll_to_rect(caret.expand(4.), None)
            } else if hit.dragged()
                && let Some(pos) = hit.interact_pointer_pos()
            {
                u.scroll_to_rect(Rect::from_min_size(pos, Delta::ZERO).expand(4.), None)
            }
        }
        u.ctx().0.out.borrow_mut().ime = Some(caret);
        if visible && u.input(|i| i.focused) {
            let phase = (u.input(|i| i.time.unwrap_or(0.)) - self.blink_start).rem_euclid(1.1);
            if phase < 0.6 {
                brush.rect_filled(
                    caret.expand2(vec2(0.22, -1.)),
                    0,
                    Ink::pair(0x087a68, 0x66d9bc),
                )
            }
            u.ctx().request_repaint_after(Duration::from_secs_f64(
                (if phase < 0.6 { 0.6 } else { 1.1 }) - phase + 0.005,
            ))
        }
    }
}

pub(crate) struct SurfaceEdit {
    pub field: FieldResult,
    pub moved: bool,
}
impl SurfaceEdit {
    pub fn paint(
        &self,
        u: &Pane,
        origin: Location,
        map: &ParagraphLayout,
        preedit: Option<&Preedit>,
        reveal: bool,
    ) {
        let hit = &self.field.response;
        if !u.is_enabled() || !hit.has_focus() || map.rows.is_empty() {
            return;
        }
        let state = u
            .ctx()
            .data(|s| s.get_temp::<FieldState>(hit.id))
            .unwrap_or_default();
        let selected = state.selection.as_sorted_char_range();
        let brush = u.painter();
        let cursor = if let Some(mark) = preedit {
            mark.paint(brush, origin, map, selected.start);
            mark.cursor(map, selected.start)
        } else {
            widgets::selection(brush, origin, map, selected.clone());
            map.pos_from_cursor(state.selection.primary)
        };
        state.draw_caret(
            u,
            hit,
            brush,
            cursor.translate(origin.to_vec2()),
            reveal,
            selected.is_empty() && preedit.is_none(),
        );
    }
}

impl Widget for TextField<'_> {
    fn show_in(mut self, u: &mut Pane, size: Option<Delta>) -> Hit {
        if let Some(s) = size {
            self.minimum = s
        }
        self.show(u).response
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grapheme_navigation_deletes_the_whole_cluster() {
        let mut s = String::from("汉👩‍💻a\u{301}字");
        let after = s.chars().count() - 1;
        let mut state = FieldState::default();
        state.move_to(after, false);
        state.move_to(neighbor(&s, after, false, false), true);
        state.replace(&mut s, "", usize::MAX);
        assert_eq!(s, "汉👩‍💻字");
        let i = state.selection.primary.index;
        state.move_to(neighbor(&s, i, false, false), true);
        state.replace(&mut s, "中文", usize::MAX);
        assert_eq!(s, "汉中文字");
    }

    #[test]
    fn multiclick_drag_uses_words_and_hard_breaks_in_both_directions() {
        let ctx = CanvasContext::default();
        let id = Id::new("multiline");
        let text = "前段\none alpha three\n末段";
        let show = |events, modifiers, preedit| {
            let mut result = None;
            ctx.run(
                FrameInput {
                    screen_rect: Some(Rect::from_min_size(Location::ZERO, vec2(420., 200.))),
                    focused: true,
                    events,
                    modifiers,
                    preedit,
                    ..Default::default()
                },
                |ctx| {
                    let mut original = text.to_string();
                    let out = TextField::multiline(&mut original)
                        .id(id)
                        .show(&mut Pane::root(ctx));
                    assert_eq!(original, text);
                    assert!(!out.response.changed());
                    result = Some(out);
                },
            );
            result.unwrap()
        };
        let output = show(vec![], Modifiers::NONE, None);
        let point = |i| {
            let row = &output.paragraph.rows[output.paragraph.row_for(TextOffset::new(i))];
            output.paragraph_pos + vec2(row.x_for(i) + 0.5, row.y + row.height * 0.5)
        };
        let button = |pos, pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        let select = |events| show(events, Modifiers::NONE, None).cursor_range.unwrap();
        let pair = |a, b| TextRange::two(TextOffset::new(a), TextOffset::new(b));
        // Right half of the last 'a' before a space still belongs to alpha.
        let last_a = point(12) - vec2(1., 0.);
        assert_eq!(
            select(vec![button(last_a, true), Event::ClickCount(2)]),
            pair(7, 12)
        );
        assert_eq!(select(vec![Event::PointerMoved(point(14))]), pair(7, 18));
        assert_eq!(select(vec![button(point(4), false)]), pair(12, 3));
        let press = || vec![button(point(9), true), Event::ClickCount(3)];
        assert_eq!(select(press()), pair(3, 18));
        assert_eq!(select(vec![Event::PointerMoved(point(0))]), pair(18, 0));
        assert_eq!(select(vec![button(point(20), false)]), pair(3, 21));
        assert_eq!(
            show(press(), Modifiers::SHIFT, None).cursor_range.unwrap(),
            pair(3, 9)
        );
        select(vec![button(point(9), false)]);
        let ime = Preedit {
            text: "候选".into(),
            selection: 2..2,
        };
        assert_eq!(
            show(press(), Modifiers::NONE, Some(ime))
                .cursor_range
                .unwrap(),
            pair(3, 9)
        );
        assert_eq!(word_at("a\r\nb\r\n", 2, true), pair(0, 1));
        assert_eq!(word_at("a\n\nb", 2, true), pair(2, 2));
        assert_eq!(word_at("前 👩‍💻 后", 4, false), pair(2, 5));
    }
}
