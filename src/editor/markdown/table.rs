//! Work on literal GFM cell slices. An edit must leave alignment, escaped
//! pipes and the exact padding outside the selected cell intact.
use pulldown_cmark::{Event, Options, Parser, Tag};
use std::ops::Range;

const PAD: [char; 2] = [' ', '\t'];

fn content(text: &str, start: usize, end: usize) -> Range<usize> {
    let s = &text[start..end];
    let trimmed = s.trim_matches(PAD);
    let left = if trimmed.is_empty() {
        // The two spaces of a new cell stay on opposite sides of the caret.
        start + s.len() / 2
    } else {
        start + s.len() - s.trim_start_matches(PAD).len()
    };
    left..left + trimmed.len()
}

/// Absolute source byte ranges. A live header can own its separator line;
/// only the first physical line contains cells. If the parser padded a short
/// row or hid excess cells, leave that row in the ordinary source editor.
pub(super) fn cells(
    text: &str,
    start: usize,
    end: usize,
    count: usize,
) -> Option<Vec<Range<usize>>> {
    split_cells(text, start, end, count, false)
}

fn split_cells(
    text: &str,
    start: usize,
    end: usize,
    count: usize,
    separator: bool,
) -> Option<Vec<Range<usize>>> {
    let line = text.get(start..end)?.split(['\r', '\n']).next()?;
    let row = line.trim_matches(PAD);
    if count == 0 || row.is_empty() || row.starts_with('>') {
        return None;
    }
    if !separator
        && let Some((marker, _)) = row.split_once(PAD)
        && (matches!(marker, "-" | "+" | "*")
            || marker.strip_suffix(['.', ')']).is_some_and(|s| {
                (1..=9).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_digit())
            }))
    {
        return None;
    }
    let begin = start + line.len() - line.trim_start_matches(PAD).len();
    let mut left = usize::from(row.starts_with('|'));
    let mut result = Vec::with_capacity(count.min(64));
    for (at, _) in row.match_indices('|') {
        // pulldown-cmark removes the backslash before an escaped pipe
        // before interpreting inline code, links or Markdown escapes.
        if at == 0 || row.as_bytes()[at - 1] == b'\\' {
            continue;
        }
        if result.len() == count {
            return None;
        }
        result.push(content(text, begin + left, begin + at));
        left = at + 1;
    }
    if left < row.len() {
        result.push(content(text, begin + left, begin + row.len()));
    }
    (result.len() == count).then_some(result)
}

// Confirm the current table with the same parser as preview. Never treat a
// diagram, fenced example or an adjacent table as the active table.
fn table_at(text: &str, at: usize) -> Option<(Range<usize>, usize)> {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_FOOTNOTES;
    let mut depth = 0;
    for (event, span) in Parser::new_ext(text, options).into_offset_iter() {
        if span.start > at {
            break;
        }
        match event {
            Event::Start(Tag::Table(cols)) if at <= span.end => {
                return (depth == 0).then_some((span, cols.len()));
            }
            Event::Start(_) => depth += 1,
            Event::End(_) => depth -= 1,
            _ => {}
        }
    }
    None
}

fn select(text: &str, target: &Range<usize>) -> (usize, usize, bool) {
    let start = text[..target.start].chars().count();
    (start, start + text[target.clone()].chars().count(), false)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Axis {
    Row,
    Column,
}

#[derive(Clone, Copy)]
pub(super) enum Insert {
    Above,
    Below,
    Left,
    Right,
}

struct Current {
    table: Range<usize>,
    header: usize,
    separator: usize,
    body: usize,
    line: usize,
    next: usize,
    row: Vec<Range<usize>>,
    col: usize,
}

fn current(text: &str, anchor: usize, caret: usize) -> Option<Current> {
    let byte = |n| {
        text.char_indices()
            .map(|(i, _)| i)
            .chain([text.len()])
            .nth(n)
    };
    let lo = byte(anchor.min(caret))?;
    let hi = if anchor == caret {
        lo
    } else {
        byte(anchor.max(caret))?
    };
    let start = |at: usize| text[..at].rfind('\n').map_or(0, |n| n + 1);
    let after = |at: usize| text[at..].find('\n').map_or(text.len(), |n| at + n + 1);
    let line = start(lo);
    let next = after(line);
    if hi > next || !text[line..next].contains('|') || text[lo..hi].contains('\n') {
        return None;
    }
    let (table, count) = table_at(text, lo)?;
    let header = start(table.start);
    let separator = after(header);
    let body = after(separator);
    if line == separator || line >= table.end {
        return None;
    }
    let row = cells(text, line, next, count)?;
    // Home/End can leave a collapsed caret outside the optional outer pipes.
    // A non-empty selection must stay strictly within a single cell.
    let col = if lo == hi && lo <= row.first()?.start {
        0
    } else if lo == hi && lo >= row.last()?.end {
        count - 1
    } else {
        row.iter().position(|r| {
            (r.start <= lo || text[lo..r.start].trim_matches(PAD).is_empty())
                && (hi <= r.end || text[r.end..hi].trim_matches(PAD).is_empty())
        })?
    };
    Some(Current {
        table,
        header,
        separator,
        body,
        line,
        next,
        row,
        col,
    })
}

/// The field uses Unicode scalar positions. Tab follows reading order and
/// Enter keeps the column, so neither key splits a Markdown row in half.
pub(super) fn advance(
    text: &mut String,
    anchor: usize,
    caret: usize,
    backwards: bool,
    axis: Axis,
) -> Option<(usize, usize, bool)> {
    let here = current(text, anchor, caret)?;
    let Current {
        header,
        body,
        line,
        next,
        col,
        ..
    } = here;
    let row = &here.row;
    let count = row.len();
    if axis == Axis::Row && backwards && col > 0 {
        return Some(select(text, &row[col - 1]));
    }
    if axis == Axis::Row && !backwards && col + 1 < count {
        return Some(select(text, &row[col + 1]));
    }
    let target = if backwards {
        if line == header {
            return Some((anchor, caret, false));
        }
        if line == body {
            header
        } else {
            text[..line - 1].rfind('\n').map_or(0, |n| n + 1)
        }
    } else if line == header {
        body
    } else {
        next
    };
    let dest = if axis == Axis::Column {
        col
    } else if backwards {
        count - 1
    } else {
        0
    };
    if target < here.table.end {
        let adjacent = cells(text, target, here.table.end, count)?;
        return Some(select(text, adjacent.get(dest)?));
    }
    let cursor = add_row(text, &here, here.table.end, dest);
    Some((cursor, cursor, true))
}

fn add_row(text: &mut String, here: &Current, before: usize, col: usize) -> usize {
    // Insert before the original EOL, keeping even a missing final newline.
    let end = text[..before].trim_end_matches(['\n', '\r']).len();
    let eol = if text[..here.separator].ends_with("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let pad = &text[here.header..here.table.start];
    let prefix = format!("{eol}{pad}|");
    let cursor = text[..end].chars().count() + prefix.chars().count() + 1 + col * 3;
    text.insert_str(end, &(prefix + &"  |".repeat(here.row.len())));
    cursor
}

/// Insert one row or column, moving the caret to the new cell in the
/// same column or row. Reject ambiguous selections before editing anything.
pub(super) fn insert(
    text: &mut String,
    anchor: usize,
    caret: usize,
    action: Insert,
) -> Option<(usize, usize)> {
    let here = current(text, anchor, caret)?;
    let at = match action {
        Insert::Above if here.line == here.header => return None,
        Insert::Above => add_row(text, &here, here.line, here.col),
        Insert::Below => {
            let next = if here.line == here.header {
                here.body
            } else {
                here.next
            };
            add_row(text, &here, next, here.col)
        }
        Insert::Left | Insert::Right => {
            let col = here.col + usize::from(matches!(action, Insert::Right));
            add_column(text, &here, col)?
        }
    };
    Some((at, at))
}

fn add_column(text: &mut String, here: &Current, col: usize) -> Option<usize> {
    let count = here.row.len();
    let span = here.header..here.table.end;
    // Stage only the affected table. Never add half a column if a later
    // row is short, truncated, or has no unambiguous source delimiter.
    let mut output = String::with_capacity(span.len());
    let mut line = here.header;
    let mut caret = None;
    for raw in text[span.clone()].split_inclusive('\n') {
        let row = raw.trim_end_matches(['\n', '\r']);
        let alignment = line == here.separator;
        let fields = split_cells(row, 0, row.len(), count, alignment)?;
        // Without a blank line GFM can absorb a second table into the
        // first. Never silently edit both or cut through a second divider.
        if !row.contains('|')
            || line > here.separator
                && fields.iter().all(|r| {
                    let value = row[r.clone()].trim_matches(':');
                    !value.is_empty() && value.bytes().all(|c| c == b'-')
                })
        {
            return None;
        }
        // Only add an outside pipe if an empty first/last cell would
        // otherwise disappear. Original byte ranges are copied verbatim.
        let (cut, token) = if col == 0 && !row.trim_start_matches(PAD).starts_with('|') {
            (
                fields.first()?.start,
                if alignment { "--- |" } else { "|  |" },
            )
        } else {
            let from = if col == 0 { 0 } else { fields[col - 1].end };
            if let Some(skip) = row[from..].find('|') {
                (from + skip + 1, if alignment { " --- |" } else { "  |" })
            } else if col == count {
                (
                    row.len(),
                    if alignment {
                        "| ---"
                    } else if row.ends_with('\\') {
                        " |  |"
                    } else {
                        "|  |"
                    },
                )
            } else {
                return None;
            }
        };
        let start = output.len();
        output.push_str(&raw[..cut]);
        output.push_str(token);
        output.push_str(&raw[cut..]);
        if line == here.line {
            let next = cells(&output, start, output.len(), count + 1)?;
            let target = next.get(col)?;
            caret = target.is_empty().then_some(target.start);
        }
        line += raw.len();
    }
    let caret = text[..here.header].chars().count() + output[..caret?].chars().count();
    text.replace_range(span, &output);
    Some(caret)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn navigate(
        text: &mut String,
        anchor: usize,
        caret: usize,
        backwards: bool,
    ) -> Option<(usize, usize, bool)> {
        advance(text, anchor, caret, backwards, Axis::Row)
    }

    #[test]
    fn literal_utf8_ranges_ignore_syntax_and_keep_padding() {
        let source = "提示\n   | **姓名** | `a\\|b` |  |\n| :- | :-: | -: |";
        let fields = cells(source, "提示\n".len(), source.len(), 3).unwrap();
        assert_eq!(&source[fields[0].clone()], "**姓名**");
        assert_eq!(&source[fields[1].clone()], "`a\\|b`");
        let blank = source.find("  |\n").unwrap() + 1;
        assert_eq!(fields[2], blank..blank);
        for line in ["甲 | 乙", "甲 | 乙 |", " | 甲 | 乙", "| 甲 | 乙 | "] {
            let r = cells(line, 0, line.len(), 2).unwrap();
            assert_eq!((&line[r[0].clone()], &line[r[1].clone()]), ("甲", "乙"));
        }
        for line in ["| 甲 |", "甲|乙|丙", "> 甲 | 乙", "- 甲 | 乙", "1. 甲 | 乙"] {
            assert!(cells(line, 0, line.len(), 2).is_none());
        }
    }

    #[test]
    fn tab_skips_separator_and_grows_only_this_table() {
        let source = "🙂\n\n姓名|活动\n---|---\n甲|**远足**\n\n另|表\n-|-\n末|尾\n";
        let mut text = source.to_owned();
        let mut sel = (3, 3, false);
        for (backwards, word) in [
            (true, ""),
            (false, "活动"),
            (false, "甲"),
            (true, "活动"),
            (false, "甲"),
            (false, "**远足**"),
        ] {
            sel = navigate(&mut text, sel.1, sel.0, backwards).unwrap();
            assert_eq!(text, source);
            assert!(!sel.2);
            assert_eq!(
                text.chars()
                    .skip(sel.0)
                    .take(sel.1 - sel.0)
                    .collect::<String>(),
                word
            );
        }
        let (a, b, changed) = navigate(&mut text, sel.0, sel.1, false).unwrap();
        assert!(changed && a == b);
        assert_eq!(text, source.replace("\n\n另", "\n|  |  |\n\n另"));
        assert_eq!(
            a,
            "🙂\n\n姓名|活动\n---|---\n甲|**远足**\n| ".chars().count()
        );
        assert_eq!(
            navigate(&mut text, a, a, false),
            Some((a + 3, a + 3, false))
        );
    }

    #[test]
    fn tab_does_not_reinterpret_other_text_or_a_selection() {
        for (source, needle) in [
            ("~~~md\n| 甲 | 乙 |\n| - | - |\n~~~", "甲"),
            ("> 甲 | 乙\n> - | -", "甲"),
            ("- 甲 | 乙\n  - | -", "甲"),
            ("甲|乙\n---|---", "-"),
            ("甲|乙\n\n丙|丁", "甲"),
            ("甲|乙\n---|---", "甲|乙"),
        ] {
            let mut text = source.to_owned();
            let a = source[..source.find(needle).unwrap()].chars().count();
            let b = a + needle.chars().count();
            assert_eq!(navigate(&mut text, a, b, false), None, "{source:?}");
            assert_eq!(text, source);
        }
        for eol in ["\n", "\r\n"] {
            let mut text = format!("甲|乙{eol}-|-");
            let original = text.clone();
            assert!(navigate(&mut text, 3, 3, false).unwrap().2);
            assert_eq!(text, format!("{original}{eol}|  |  |"));
        }
    }

    fn check_insert(source: &str, needle: &str, action: Insert, expected: &str) {
        let mut text = source.to_string();
        let pos = source[..source.find(needle).unwrap()].chars().count();
        let mark = expected.find('¦').unwrap();
        let cursor = expected[..mark].chars().count();
        assert_eq!(
            insert(&mut text, pos, pos, action),
            Some((cursor, cursor)),
            "{text:?}"
        );
        assert_eq!(text, expected.replace('¦', ""));
        let here = current(&text, cursor, cursor).expect("the new cell must stay editable");
        assert_eq!(here.row[here.col], mark..mark);
    }

    #[test]
    fn inserts_rows_on_both_sides_without_splitting_header_or_eol() {
        let source = "🙂\n\n| 甲 | 乙 |\n| :- | -: |\n| a | b |";
        let expected = "🙂\n\n| 甲 | 乙 |\n| :- | -: |\n|  | ¦ |\n| a | b |";
        check_insert(source, "乙", Insert::Below, expected);
        check_insert(source, "b", Insert::Above, expected);
        check_insert(source, "a", Insert::Below, &format!("{source}\n| ¦ |  |"));
        check_insert(
            "甲|乙\r\n--|--\r\n",
            "甲",
            Insert::Below,
            "甲|乙\r\n--|--\r\n| ¦ |  |\r\n",
        );
    }

    #[test]
    fn insert_columns_keep_original_cells_alignment_and_neighbors() {
        let source = "甲 | 乙\n:-- | --:\n中\\|文 | **🙂**\n\n另|表\n-|-\n末|尾\n";
        let middle = "甲 |  | 乙\n:-- | --- | --:\n中\\|文 | ¦ | **🙂**\n\n另|表\n-|-\n末|尾\n";
        check_insert(source, "中", Insert::Right, middle);
        check_insert(source, "🙂", Insert::Left, middle);
        check_insert(
            "甲|乙\n---|---\na|b",
            "甲",
            Insert::Left,
            "| ¦ |甲|乙\n--- |---|---\n|  |a|b",
        );
        check_insert(
            "甲|乙\n---|---\na|b",
            "b",
            Insert::Right,
            "甲|乙|  |\n---|---| ---\na|b| ¦ |",
        );
        check_insert(
            "|a|b|\n|-|-|\n|x|y|",
            "y",
            Insert::Right,
            "|a|b|  |\n|-|-| --- |\n|x|y| ¦ |",
        );
    }

    #[test]
    fn unsafe_insertions_are_atomic() {
        for (source, action) in [
            ("甲|乙\n--|--\na|b", Insert::Above),
            ("甲|乙\n--|--\na|b\n|c|", Insert::Right),
            ("甲|乙\n--|--\na|b|c", Insert::Left),
            ("甲|乙\n--|--\na|b\n|邻|表|\n|-|-|", Insert::Left),
        ] {
            let mut text = source.to_string();
            assert_eq!(insert(&mut text, 0, 0, action), None);
            assert_eq!(text, source);
        }
    }
}
