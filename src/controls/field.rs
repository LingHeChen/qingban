//! Text editing on the active GPUI document surface. Each field stores only
//! selection, scroll and caret state. The editable string and undo history
//! belong to the corresponding worksheet, paragraph or note.
use super::*;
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
                Stroke::new(1.25, Ink(0x087a68ff)),
            );
        }
    }
}

#[derive(Default, Clone, Copy)]
struct FieldState {
    selection: TextRange,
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
pub fn delete_chars(s: &mut String, r: Range<usize>) {
    s.replace_range(bytes(s, r), "")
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
fn word_at(s: &str, at: usize) -> TextRange {
    let mut start = 0;
    for word in s.split_word_bounds() {
        let end = start + word.chars().count();
        if at < end {
            return TextRange::two(TextOffset::new(start), TextOffset::new(end));
        }
        start = end;
    }
    TextRange::one(TextOffset::new(start))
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
                    if down && line + 1 >= block.rows.len() {
                        s.chars().count()
                    } else if !down && line == 0 {
                        0
                    } else {
                        let next = if down { line + 1 } else { line - 1 };
                        block.rows[next].at_x(x + block.column_x(next))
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
    custom: Option<&'a mut LayoutText<'a>>,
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
            color: Ink(0x243336ff),
            hint: String::new(),
            limit: usize::MAX,
            custom: None,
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
                    } if i.preedit.is_none() => match key {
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
                                    let row = &layout.rows[layout.row_for(state.selection.primary)];
                                    if right { row.end() } else { row.start() }
                                } else {
                                    neighbor(self.text, at, right, m.alt || m.ctrl)
                                };
                                state.move_to(end, true)
                            }
                            changed |= state.replace(self.text, "", self.limit);
                        }
                        _ => state.navigate(self.text, layout, *key, *m),
                    },
                    _ => {}
                }
            }
        });
        changed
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
        let before = state.selection;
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
        let (p, now) = u.input(|i| (i.pointer, i.time.unwrap_or(0.)));
        if enabled {
            hit = hit.on_hover_cursor(Cursor::Text);
            if let Some(pos) = hit.interact_pointer_pos() {
                let at = block.cursor_from_pos(pos - position(&block, state.scroll));
                if p.down == Some(PointerButton::Primary) {
                    hit.request_focus();
                    state.move_to(at.index, u.input(|i| i.modifiers.shift));
                    state.preferred_x = None;
                } else if hit.dragged() || hit.drag_stopped() {
                    state.move_to(at.index, true)
                } else if hit.double_clicked() {
                    state.selection = word_at(self.text, at.index)
                } else if hit.secondary_clicked() {
                    hit.request_focus()
                }
            }
            if hit.has_focus() && self.events(u, &hit, &mut state, &block) {
                hit.changed = true;
                block = self.measure(u, width, None);
                u.ctx().request_repaint();
            }
        }
        let active = hit.has_focus() && enabled;
        let moved = before != state.selection || hit.changed || hit.gained_focus();
        if moved {
            state.blink_start = now
        }
        if self.frame {
            let border = if active {
                Ink(0x168879ff)
            } else if hit.hovered() {
                Ink(0x9cbbb6ff)
            } else {
                Ink(0xd8e1e3ff)
            };
            u.painter().rect(
                r,
                5,
                Ink::WHITE,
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
        } else if active {
            widgets::selection(&brush, origin, &block, selected.clone());
        }
        if display.text().is_empty() && !self.hint.is_empty() {
            let hint = brush.layout_no_wrap(self.hint, self.face, Ink(0x97a4aaff));
            brush.paragraph(position(&hint, 0.), hint)
        } else {
            brush.paragraph(origin, display)
        }
        if active {
            let caret = cursor.translate(origin.to_vec2());
            if moved {
                u.scroll_to_rect(caret.expand(4.), None)
            }
            u.ctx().0.out.borrow_mut().ime = Some(caret);
            if selected.is_empty() && preedit.is_none() && u.input(|i| i.focused) {
                let phase = (now - state.blink_start).rem_euclid(1.1);
                if phase < 0.6 {
                    brush.rect_filled(caret.expand2(vec2(0.22, -1.)), 0, Ink(0x087a68ff))
                }
                u.ctx().request_repaint_after(Duration::from_secs_f64(
                    (if phase < 0.6 { 0.6 } else { 1.1 }) - phase + 0.005,
                ))
            }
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
}
