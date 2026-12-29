//! Formula editing helpers are keyed to an individual text field. They never
//! consume IME navigation or install a global keyboard handler.
use super::*;
use std::ops::Range;
mod catalog;
pub(super) mod picker;
pub(super) mod range;
use catalog::{CATALOG, Function};

#[derive(Default)]
pub(super) struct Completion {
    field: Option<Id>,
    start: usize,
    choice: usize,
    panel: Option<(Rect, usize)>,
}

fn quoted(s: &str) -> bool {
    let mut quotes = None;
    for c in s.chars() {
        if let Some(mark) = quotes {
            if mark == c {
                quotes = None;
            }
        } else if c == '"' || c == '\'' {
            quotes = Some(c)
        }
    }
    quotes.is_some()
}
fn byte(s: &str, at: usize) -> usize {
    s.char_indices().nth(at).map_or(s.len(), |(i, _)| i)
}
fn token(s: &str, at: usize, test: impl Fn(char) -> bool) -> Range<usize> {
    let left = s[..at].trim_end_matches(&test).len();
    let right = s.len() - s[at..].trim_start_matches(&test).len();
    left..right
}
fn function_char(c: char) -> bool {
    c.is_ascii_alphabetic() || matches!(c, '_' | '.')
}
fn complete(s: &str, cursor: usize) -> Option<(Range<usize>, Vec<Function>)> {
    let end = byte(s, cursor);
    let span = token(s, end, function_char);
    if span.start == end
        || span.end != end
        || s[end..].starts_with(['(', '!'])
        || quoted(&s[..end])
        || s[..span.start].ends_with(['$', ':', '!'])
    {
        return None;
    }
    let name = s[span.clone()].to_ascii_uppercase();
    let choices: Vec<_> = CATALOG
        .iter()
        .filter(|f| f.name.starts_with(&name))
        .copied()
        .collect();
    (!choices.is_empty()).then_some((span, choices))
}
fn finish(s: &mut String, range: Range<usize>, f: Function) -> usize {
    let at = s[..range.start].chars().count() + f.name.len() + 1;
    s.replace_range(range, &format!("{}()", f.name));
    at
}

/// Excel cycles through absolute, row-only, column-only, then relative.
fn cycle(s: &mut String, selection: Range<usize>) -> Option<usize> {
    let (a, b) = (byte(s, selection.start), byte(s, selection.end));
    if quoted(&s[..a]) {
        return None;
    }
    let span = if a == b {
        token(s, a, |c| c.is_ascii_alphanumeric() || c == '$')
    } else {
        a..b
    };
    if s[span.end..].starts_with(['!', '(']) || s[..span.start].ends_with(['.', '_']) {
        return None;
    }
    let mut parts = vec![];
    for cell in s[span.clone()].split(':') {
        let (r, c) = parse_address(cell)?;
        let (col, row) = match (
            cell.starts_with('$'),
            cell.trim_start_matches('$').contains('$'),
        ) {
            (false, false) => ("$", "$"),
            (true, true) => ("", "$"),
            (false, true) => ("$", ""),
            (true, false) => ("", ""),
        };
        parts.push(format!("{col}{}{row}{}", column(c), r + 1));
    }
    let value = parts.join(":");
    let next = s[..span.start].chars().count() + value.len();
    s.replace_range(span, &value);
    Some(next)
}
fn signature(s: &str, cursor: usize) -> Option<(Function, usize)> {
    let mut stack = Vec::new();
    let mut quote = None;
    let prefix = &s[..byte(s, cursor)];
    for (i, c) in prefix.char_indices() {
        if let Some(mark) = quote {
            if c == mark {
                quote = None
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '(' => {
                let head = prefix[..i].trim_end();
                let start = head.trim_end_matches(function_char).len();
                let f = CATALOG
                    .iter()
                    .find(|f| f.name.eq_ignore_ascii_case(&head[start..]))
                    .copied();
                stack.push((f, 1));
            }
            ')' => {
                stack.pop();
            }
            ',' | ';' => {
                if let Some((_, n)) = stack.last_mut() {
                    *n += 1
                }
            }
            _ => {}
        }
    }
    stack.into_iter().rev().find_map(|(f, n)| Some((f?, n)))
}

const LINE_H: f32 = 28.;
const MAX_ITEMS: usize = 6;
impl Completion {
    pub fn before(&mut self, u: &mut Pane, id: Id, val: &mut String) -> bool {
        if !val.starts_with('=')
            || Popup::is_any_open(u.ctx())
            || u.input(|i| i.preedit.is_some())
            || !u.is_enabled()
        {
            return false;
        }
        let Some(range) = TextField::range(u.ctx(), id).map(|r| r.as_sorted_char_range()) else {
            return false;
        };
        let active = u.memory(|m| m.has_focus(id));
        let press = u.input(|i| {
            i.events.iter().find_map(|e| match e {
                Event::PointerButton {
                    pos,
                    pressed: true,
                    button: PointerButton::Primary,
                    ..
                } => Some(*pos),
                _ => None,
            })
        });
        let click = self
            .panel
            .filter(|(rect, _)| self.field == Some(id) && press.is_some_and(|p| rect.contains(p)))
            .and_then(|(r, skip)| press.map(|p| skip + ((p.y - r.top()) / LINE_H) as usize));
        if !active && (!u.memory(|m| m.had_focus_last_frame(id)) || click.is_none()) {
            return false;
        }
        if active && u.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F4)) {
            if let Some(at) = cycle(val, range) {
                edit::focus(u, id, at, at);
                return true;
            }
            return false;
        }
        if !range.is_empty() {
            return false;
        }
        let cursor = range.start;
        // Typing the closing parenthesis inserted by Tab just advances.
        if active
            && val[byte(val, cursor)..].starts_with(')')
            && u.input(|i| {
                i.events
                    .iter()
                    .any(|e| matches!(e,Event::Text(s) if s==")"))
            })
        {
            u.input_mut(|i| i.events.retain(|e| !matches!(e,Event::Text(s) if s==")")));
            edit::focus(u, id, cursor + 1, cursor + 1);
            return false;
        }
        let Some((span, list)) = complete(val, cursor) else {
            return false;
        };
        if self.field != Some(id) || self.start != span.start {
            self.choice = 0;
        }
        self.choice = self.choice.min(list.len() - 1);
        for (key, step) in [(Key::ArrowUp, list.len() - 1), (Key::ArrowDown, 1)] {
            if active && u.input_mut(|i| i.consume_key(Modifiers::NONE, key)) {
                self.choice = (self.choice + step) % list.len();
                u.ctx().request_repaint();
            }
        }
        if let Some(fun) = click.and_then(|i| list.get(i)).or_else(|| {
            (active && u.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab)))
                .then(|| &list[self.choice])
        }) {
            let caret = finish(val, span, *fun);
            edit::focus(u, id, caret, caret);
            self.panel = None;
            self.choice = 0;
            return true;
        }
        false
    }

    pub fn draw(&mut self, u: &Pane, field: Rect, id: Id, val: &str, out: &FieldResult) {
        if self.field == Some(id) {
            self.panel = None;
        }
        if !val.starts_with('=')
            || Popup::is_any_open(u.ctx())
            || !u.is_enabled()
            || u.input(|i| i.preedit.is_some())
        {
            return;
        }
        let Some(range) = out
            .cursor_range
            .map(|r| r.as_sorted_char_range())
            .filter(Range::is_empty)
        else {
            return;
        };
        let cursor = range.start;
        let screen = u.ctx().content_rect().shrink(6.);
        let panel = |height: f32, width: f32| {
            let w = width.min(screen.width().max(1.));
            let y = if field.bottom() + height + 3. < screen.bottom() {
                field.bottom() + 3.
            } else {
                (field.top() - height - 3.).max(screen.top())
            };
            let x = field
                .left()
                .clamp(screen.left(), (screen.right() - w).max(screen.left()));
            Rect::from_min_size(pos2(x, y), vec2(w, height))
        };
        if let Some((span, list)) = complete(val, cursor) {
            if self.field != Some(id) || self.start != span.start {
                self.choice = 0
            }
            self.field = Some(id);
            self.start = span.start;
            self.choice = self.choice.min(list.len() - 1);
            let skip = (self.choice + 1).saturating_sub(MAX_ITEMS);
            let rect = panel(list.len().min(MAX_ITEMS) as f32 * LINE_H + 26., 329.);
            let pane = Pane::suggestions(u.ctx(), id.with("completion"), rect);
            let p = pane.painter();
            frame(p, rect, 6, WHITE, LINE);
            let rows = Rect::from_min_max(rect.min, rect.max - vec2(0., 26.));
            self.panel = Some((rows, skip));
            for (i, f) in list.iter().enumerate().skip(skip).take(MAX_ITEMS) {
                let bounds = Rect::from_min_size(
                    rect.min + vec2(0., (i - skip) as f32 * LINE_H),
                    vec2(rect.width(), LINE_H),
                );
                let hit = pane
                    .interact(bounds, id.with(("choice", i)), Interaction::click())
                    .on_hover_cursor(Cursor::PointingHand);
                if i == self.choice || hit.hovered() {
                    p.rect_filled(bounds.shrink(1.), 4, pair(0xe6f5ef, 0x183f38))
                }
                label(
                    p,
                    bounds.left_center() + vec2(10., 0.),
                    Align2::LEFT_CENTER,
                    f.name,
                    heavy(13.),
                    GREEN,
                );
                label(
                    p,
                    bounds.right_center() - vec2(10., 0.),
                    Align2::RIGHT_CENTER,
                    f.summary,
                    font(12.5),
                    SUB,
                );
            }
            label(
                p,
                rect.left_bottom() + vec2(10., -13.),
                Align2::LEFT_CENTER,
                "↑ ↓ 选择     Tab 补全",
                font(12.),
                SUB,
            );
            label(
                p,
                rect.right_bottom() - vec2(10., 13.),
                Align2::RIGHT_CENTER,
                format!("{} / {}", self.choice + 1, list.len()),
                font(12.),
                SUB,
            );
        } else if let Some((f, n)) = signature(val, cursor) {
            let signature = f.signature();
            let width = u
                .painter()
                .layout_no_wrap(signature.clone(), font(12.5), TEXT)
                .size()
                .x;
            let rect = panel(30., (width + 88.).max(414.));
            let brush = u.ctx().brush(Order::Foreground).with_clip_rect(rect);
            frame(&brush, rect, 5, WHITE, LINE);
            label(
                &brush,
                rect.left_center() + vec2(9., 0.),
                Align2::LEFT_CENTER,
                signature,
                font(12.5),
                TEXT,
            );
            label(
                &brush,
                rect.right_center() - vec2(9., 0.),
                Align2::RIGHT_CENTER,
                format!("参数 {n}"),
                heavy(12.),
                GREEN,
            );
        }
    }
}

#[test]
fn dotted_names_complete_as_a_unit_and_track_the_outer_argument() {
    let mut expression = "=RANK.A".to_string();
    let (span, list) = complete(&expression, expression.len()).unwrap();
    assert_eq!(list.len(), 1);
    let cursor = finish(&mut expression, span, list[0]);
    assert_eq!(expression, "=RANK.AVG()");
    assert_eq!(&expression[..cursor], "=RANK.AVG(");
    let formula = "=NETWORKDAYS.INTL(DATE(2026,1,1),B3,";
    let (f, arg) = signature(formula, formula.len()).unwrap();
    assert_eq!((f.name, arg), ("NETWORKDAYS.INTL", 3));
}

#[test]
fn grid_function_examples_have_local_implementations() {
    let Body::Sheet(mut book) = Body::read(Kind::Sheet, Kind::Sheet.template().to_vec()).unwrap()
    else {
        unreachable!()
    };
    book.sheets[0]
        .paste(
            (1, 0),
            "华东\t90\t1\t华东\t100\t60\n华南\t88\t2\t华南\t110\t20",
        )
        .unwrap();
    let mut calc = Calc::workbook(&book, 0);
    for f in CATALOG {
        let result = calc.preview((500, 20), f.sample);
        assert!(
            !matches!(
                result,
                Err(CalcError::Unsupported
                    | CalcError::Cycle
                    | CalcError::Pending
                    | CalcError::Limit)
            ),
            "{} 无法执行",
            f.sample
        );
    }
}
