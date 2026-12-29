//! Markdown transforms use source offsets, never a reconstructed preview.
//! Selection indices on the field boundary count Unicode scalar values.
use super::Key;
use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag};
use std::ops::Range;

type Selection = (usize, usize);
const STEP: &str = "  ";
const SPACE: [char; 2] = [' ', '\t'];

fn bytes(text: &str, anchor: usize, caret: usize) -> Range<usize> {
    let byte = |s: &str, n| s.char_indices().nth(n).map_or(s.len(), |p| p.0);
    let start = byte(text, anchor.min(caret));
    start..start + byte(&text[start..], anchor.abs_diff(caret))
}

fn selection(s: &str, range: Range<usize>, reverse: bool) -> Selection {
    let lo = s[..range.start].chars().count();
    let hi = lo + s[range].chars().count();
    if reverse { (hi, lo) } else { (lo, hi) }
}

fn replace(s: &mut String, range: Range<usize>, value: &str) -> (usize, usize, bool) {
    let at = s[..range.start].chars().count() + value.chars().count();
    let changed = &s[range.clone()] != value;
    if changed {
        s.replace_range(range, value);
    }
    (at, at, changed)
}

// Keep the final quote marker distinct so Enter on "> > " exits one level.
fn quote(line: &str) -> (usize, usize) {
    let mut rest = line;
    let mut last = 0;
    while let Some(tail) = rest.trim_start_matches(SPACE).strip_prefix('>') {
        last = line.len() - tail.len() - 1;
        rest = tail.strip_prefix(SPACE).unwrap_or(tail);
    }
    (last, line.len() - rest.len())
}

struct Item<'a> {
    marker: &'a str,
    width: usize,
    body: &'a str,
    task: bool,
}

fn item(s: &str) -> Option<Item<'_>> {
    let (marker, rest) = s.split_at(s.find(SPACE)?);
    if !matches!(marker, "-" | "*" | "+") {
        let n = marker.strip_suffix(['.', ')'])?;
        if !(1..=9).contains(&n.len()) || !n.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
    } else if marker != "+"
        && s.bytes()
            .all(|b| b == marker.as_bytes()[0] || b == b' ' || b == b'\t')
        && s.matches(marker).count() >= 3
    {
        return None; // thematic break
    }
    let tail = rest.trim_start_matches(SPACE);
    let task = matches!(tail.as_bytes(), [b'[', b' ' | b'x' | b'X', b']', ..])
        && (tail.len() == 3 || tail[3..].starts_with(SPACE));
    Some(Item {
        marker,
        width: s.len() - tail.len(),
        body: if task {
            tail[3..].trim_start_matches(SPACE)
        } else {
            tail
        },
        task,
    })
}

impl Item<'_> {
    fn next(&self, prefix: &str) -> String {
        let mut s = format!("\n{prefix}");
        if self.marker.len() > 1 {
            let (digits, punctuation) = self.marker.split_at(self.marker.len() - 1);
            let next = (digits.parse::<u32>().unwrap() + 1).min(999_999_999);
            s.push_str(&format!("{next:0w$}{punctuation}", w = digits.len()));
        } else {
            s.push_str(self.marker);
        }
        s.push(' ');
        if self.task {
            s.push_str("[ ] ");
        }
        s
    }
}

/// Return the container prefix of the opening fence. A leading ">" inside a
/// plain code block is literal; one in a quoted fence belongs to the quote.
fn fence(text: &str, at: usize) -> Option<&str> {
    let head = &text[..at];
    if !head.contains("```") && !head.contains("~~~") {
        return None;
    }
    Parser::new(text)
        .into_offset_iter()
        .take_while(|(_, range)| range.start < at)
        .find_map(|(event, range)| {
            if matches!(
                event,
                Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_)))
            ) && at <= range.end
            {
                text[..range.start].rsplit('\n').next()
            } else {
                None
            }
        })
}

fn indent(
    text: &mut String,
    start: usize,
    range: Range<usize>,
    out: bool,
    reverse: bool,
) -> (usize, usize, bool) {
    // A selection ending at column zero excludes that next line.
    let end = if !range.is_empty() && text[..range.end].ends_with('\n') {
        range.end
    } else {
        range.end
            + text[range.end..]
                .find('\n')
                .unwrap_or(text.len() - range.end)
    };
    let mut offsets = [range.start - start, range.end - start];
    let mut buf = String::with_capacity(end - start + STEP.len());
    for row in text[start..end].split_inclusive('\n') {
        let (_, mut level) = quote(row);
        // Tab after a compact ">text" inserts two spaces. The quote parser
        // would otherwise mistake one of them for an original separator.
        if out
            && row[..level].ends_with("> ")
            && row[level..].starts_with(' ')
            && !row[level..].starts_with(STEP)
        {
            level -= 1;
        }
        let tail = &row[level..];
        let cut = if !out {
            0
        } else if tail.starts_with('\t') {
            1
        } else {
            tail.bytes().take(2).take_while(|c| *c == b' ').count()
        };
        let put = if out { "" } else { STEP };
        let at = buf.len() + level;
        for offset in &mut offsets {
            if *offset >= at {
                *offset = at + put.len() + (*offset - at).saturating_sub(cut);
            }
        }
        buf.push_str(&row[..level]);
        buf.push_str(put);
        buf.push_str(&tail[cut..]);
    }
    let changed = text[start..end] != buf;
    if changed {
        text.replace_range(start..end, &buf);
    }
    let (anchor, caret) = selection(text, start + offsets[0]..start + offsets[1], reverse);
    (anchor, caret, changed)
}

/// Paragraph breaks should remain visible in reading mode. Lists, quotes,
/// tables and fenced code blocks have their own Enter/Tab behavior.
pub(super) fn live_key(
    text: &mut String,
    anchor: usize,
    caret: usize,
    pressed: Key,
    shift: bool,
) -> Option<(usize, usize, bool)> {
    if matches!(pressed, Key::Tab | Key::Enter) {
        use super::table::{Axis, advance};
        let axis = if pressed == Key::Tab {
            Axis::Row
        } else {
            Axis::Column
        };
        if let Some(next) = advance(text, anchor, caret, shift, axis) {
            return Some(next);
        }
    }
    if let Some(result) = key(text, anchor, caret, pressed, shift) {
        return Some(result);
    }
    if pressed != Key::Enter || shift {
        return None;
    }
    let range = bytes(text, anchor, caret);
    let left = text[..range.start].rsplit('\n').next()?;
    if range.is_empty()
        && text[range.end..].trim().is_empty()
        && let Some(f @ (b'`' | b'~')) = left.as_bytes().first()
        && let n = left.bytes().take_while(|c| c == f).count()
        && n >= 3
        && !left[n..].contains(['`', '~'])
        && fence(text, range.start - left.len()).is_none()
    {
        let close = format!("\n\n{}", &left[..n]);
        text.insert_str(range.start, &close);
        return Some((caret + 1, caret + 1, true));
    }
    if left.trim().is_empty() || fence(text, range.start).is_some() {
        return None;
    }
    Some(replace(text, range, "\n\n"))
}

/// Return None for ordinary field editing, including deletion of a selection.
/// A handled key returns (anchor, caret, changed), even on a no-op outdent.
fn key(
    text: &mut String,
    anchor: usize,
    caret: usize,
    key: Key,
    shift: bool,
) -> Option<(usize, usize, bool)> {
    if !matches!(key, Key::Enter | Key::Tab | Key::Backspace)
        || (key == Key::Backspace && (anchor != caret || shift))
    {
        return None;
    }
    let range = bytes(text, anchor, caret);
    let start = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
    let line = text[start..].split('\n').next()?;
    let at = range.start - start;
    let (last, quoted) = quote(line);
    let rest = line[quoted..].trim_start_matches(SPACE);
    let offset = line.len() - rest.len();
    let entry = item(rest);
    if key == Key::Tab {
        if !shift && range.is_empty() && (entry.is_none() || fence(text, range.start).is_some()) {
            return Some(replace(text, range, STEP));
        }
        return Some(indent(text, start, range, shift, anchor > caret));
    }
    if key == Key::Backspace
        && at != offset
        && entry
            .as_ref()
            .is_none_or(|x| at != line.len() - x.body.len())
    {
        return None;
    }
    let opening = if entry.is_some() || quoted > 0 || shift {
        fence(text, range.start)
    } else {
        None
    };
    let code = opening.is_some();
    let prefix = if opening.is_some_and(|p| !p.contains('>')) {
        &line[..line.len() - line.trim_start_matches(SPACE).len()]
    } else {
        &line[..offset]
    };
    if shift {
        let left = &line[..at];
        let mut next = String::new();
        if !code && !left.trim().is_empty() && !left.ends_with(['\\', '\t']) {
            let spaces = left.len() - left.trim_end_matches(' ').len();
            next.push_str(&STEP[spaces.min(2)..]);
        }
        next.push('\n');
        next.push_str(&prefix[..prefix.len().min(at)]);
        if !code
            && let Some(x) = entry
            && at >= line.len() - x.body.len()
        {
            next.push_str(&" ".repeat(x.width));
        }
        return Some(replace(text, range, &next));
    }
    if !code && let Some(x) = entry {
        let body = line.len() - x.body.len();
        if at == body && range.is_empty() && (key == Key::Backspace || x.body.is_empty()) {
            return Some(replace(text, start + offset..range.start, ""));
        }
        if at >= body && key == Key::Enter {
            return Some(replace(text, range, &x.next(prefix)));
        }
    }
    if !code && quoted > 0 && range.is_empty() && at == offset && rest.is_empty() {
        return Some(replace(text, start + last..range.start, ""));
    }
    if key == Key::Enter && !prefix.is_empty() && at >= prefix.len() {
        return Some(replace(text, range, &format!("\n{prefix}")));
    }
    None
}

// Use source ranges from the parser rather than stripping punctuation. This
// matters for escaped stars, combined emphasis and adjacent formatted spans.
fn unmark(s: &mut String, selected: Range<usize>, token: &str, reverse: bool) -> Option<Selection> {
    let marks = ['*', '_', '`'];
    if !s[..selected.start]
        .trim_end_matches([' ', '\n'])
        .ends_with(marks)
        && !s[selected.clone()].starts_with(marks)
    {
        return None;
    }
    let (outer, inner) = Parser::new(s)
        .into_offset_iter()
        .find_map(|(event, outer)| {
            if outer.start > selected.start || outer.end < selected.end {
                return None;
            }
            let n = match (token, event) {
                ("*", Event::Start(Tag::Emphasis)) => 1,
                ("**", Event::Start(Tag::Strong)) => 2,
                ("`", Event::Code(_)) => {
                    let run = s[outer.clone()].bytes().take_while(|b| *b == b'`').count();
                    let body = &s[outer.start + run..outer.end - run];
                    run + usize::from(
                        body.starts_with([' ', '\n'])
                            && body.ends_with([' ', '\n'])
                            && !body.trim_matches([' ', '\n']).is_empty(),
                    )
                }
                _ => return None,
            };
            let inner = outer.start + n..outer.end - n;
            let combined = token == "*"
                && selected.start == inner.start + 2
                && selected.end + 2 == inner.end
                && s[inner.clone()].starts_with("**")
                && s[inner.clone()].ends_with("**");
            (outer == selected || inner == selected || combined).then_some((outer, inner))
        })?;
    let n = inner.start - outer.start;
    let keep = if selected == outer {
        inner.clone()
    } else {
        selected
    };
    s.replace_range(inner.end..outer.end, "");
    s.replace_range(outer.start..inner.start, "");
    Some(selection(s, keep.start - n..keep.end - n, reverse))
}

/// Apply toolbar formatting while keeping selected text (or the inserted
/// placeholder) selected. Block templates always start on their own line.
pub(super) fn wrap(
    text: &mut String,
    anchor: usize,
    caret: usize,
    before: &str,
    after: &str,
    hint: &str,
) -> Selection {
    let mut range = bytes(text, anchor, caret);
    let reverse = anchor > caret;
    let inline = before == after && matches!(before, "*" | "**" | "`");
    if inline && !range.is_empty() {
        let picked = &text[range.clone()];
        if before != "`" && !picked.trim().is_empty() {
            range.start += picked.len() - picked.trim_start().len();
            range.end -= picked.len() - picked.trim_end().len();
        }
        if let Some(result) = unmark(text, range.clone(), before, reverse) {
            return result;
        }
    }
    let block = before.starts_with('\n');
    if (block || after.is_empty()) && text[range.clone()].ends_with('\n') {
        // Keep the boundary between a selected whole line and its successor.
        range.end -= 1;
    }
    let selected = if range.is_empty() {
        hint
    } else {
        &text[range.clone()]
    };
    let mut left = before.to_owned();
    let mut right = after.to_owned();
    if before == "`" && inline {
        let n = selected
            .split(|c| c != '`')
            .map(str::len)
            .max()
            .unwrap_or(0);
        left = "`".repeat(n + 1);
        right.clone_from(&left);
        if selected.starts_with('`')
            || selected.ends_with('`')
            || selected.starts_with(' ') && selected.ends_with(' ') && !selected.trim().is_empty()
        {
            left.push(' ');
            right.insert(0, ' ');
        }
    }
    if block || after.is_empty() {
        if block {
            left.remove(0);
            if right.ends_with('\n') {
                right.pop();
            }
            if left.starts_with("~~~") && right == "\n~~~" && selected.contains("~~~") {
                let longest = selected
                    .lines()
                    .map(|line| {
                        line.trim_start_matches(SPACE)
                            .bytes()
                            .take_while(|b| *b == b'~')
                            .count()
                    })
                    .max()
                    .unwrap_or(0);
                let fence = "~".repeat((longest + 1).max(3));
                left.replace_range(..3, &fence);
                right = format!("\n{fence}");
            }
        }
        let head = &text[..range.start];
        let tail = &text[range.end..];
        if !head.is_empty() && !head.ends_with('\n') {
            left.insert(0, '\n');
        }
        if !tail.is_empty() && !tail.starts_with('\n') {
            right.push('\n');
        }
    }
    let start = range.start + left.len();
    if matches!(before, "> " | "- " | "- [ ] ") {
        for (i, row) in selected.split('\n').enumerate() {
            if i != 0 {
                left.push('\n');
                if !row.is_empty() || before == "> " {
                    left.push_str(before);
                }
            }
            left.push_str(row);
        }
    } else {
        left.push_str(selected);
    }
    let end = range.start + left.len();
    left.push_str(&right);
    text.replace_range(range, &left);
    selection(text, start..end, reverse)
}

#[cfg(test)]
mod tests;
