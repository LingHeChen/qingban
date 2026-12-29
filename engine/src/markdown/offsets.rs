//! Source coordinates for the desktop editor. Printing still uses just the
//! rendered text and its styles. A normal paragraph or table cell stores a
//! single source start, with no per-character index and no extra allocation.
use super::{Block, Builder, Range, Rich};

#[derive(Debug)]
pub(super) struct Run {
    end: usize,
    source: Range<usize>,
}

#[derive(Debug, Default)]
pub(super) enum Offsets {
    #[default]
    Empty,
    Direct(usize),
    Runs(Vec<Run>),
}
impl Offsets {
    pub(super) fn push(&mut self, shown: Range<usize>, source: Range<usize>) {
        let direct = shown.len() == source.len();
        let run = Run {
            end: shown.end,
            source,
        };
        match self {
            _ if shown.start == 0 => {
                *self = if direct {
                    Self::Direct(run.source.start)
                } else {
                    Self::Runs(vec![run])
                };
            }
            Self::Direct(at) if !direct || *at + shown.start != run.source.start => {
                *self = Self::Runs(vec![
                    Run {
                        end: shown.start,
                        source: *at..*at + shown.start,
                    },
                    run,
                ]);
            }
            Self::Runs(runs) => {
                let previous = runs.iter().rev().nth(1).map_or(0, |r| r.end);
                if direct
                    && let Some(last) = runs.last_mut()
                    && last.source.end == run.source.start
                    && last.source.len() == last.end - previous
                {
                    last.source.end = run.source.end;
                    last.end = shown.end;
                } else {
                    runs.push(run);
                }
            }
            _ => {} // Continuation of an unbroken literal.
        }
    }
}

impl Rich {
    /// Convert a caret boundary in this string to an absolute UTF-8 source
    /// byte. At a hidden delimiter prefer the next glyph, except at the end
    /// of the string where the caret stays inside any closing delimiters.
    pub fn source_byte(&self, rendered_byte: usize) -> Option<usize> {
        if !self.text.is_char_boundary(rendered_byte) {
            return None;
        }
        match &self.offsets {
            Offsets::Empty => None,
            Offsets::Direct(at) => Some(at + rendered_byte),
            Offsets::Runs(runs) => {
                let i = runs
                    .partition_point(|r| r.end <= rendered_byte)
                    .min(runs.len() - 1);
                let start = if i == 0 { 0 } else { runs[i - 1].end };
                let run = &runs[i];
                // A decoded entity can represent multiple scalars. Do not
                // place a caret inside its name or numeric escape.
                Some(if rendered_byte == run.end {
                    run.source.end
                } else if run.source.len() == run.end - start {
                    run.source.start + (rendered_byte - start)
                } else {
                    run.source.start
                })
            }
        }
    }

    /// Contiguous rendered byte runs and their absolute source ranges.
    /// A run whose two lengths differ is a single transformed token.
    pub fn source_runs(&self) -> impl Iterator<Item = (Range<usize>, Range<usize>)> + '_ {
        let (direct, runs): (_, &[Run]) = match &self.offsets {
            Offsets::Direct(at) if !self.text.is_empty() => {
                let len = self.text.len();
                (Some((0..len, *at..at + len)), &[])
            }
            Offsets::Runs(runs) => (None, runs),
            _ => (None, &[]),
        };
        let mut start = 0;
        direct.into_iter().chain(runs.iter().map(move |run| {
            let shown = start..run.end;
            start = run.end;
            (shown, run.source.clone())
        }))
    }
}

impl Block {
    pub(super) fn set_extent(&mut self, source: &str, previous: usize, next: usize) {
        // CommonMark ranges omit quote/indent prefixes and may include the
        // prefix of a nested item. Don't rewind past a preceding inline image.
        let next = next.max(previous);
        let start = self.start.clamp(previous, next);
        self.start = source[previous..start]
            .rfind('\n')
            .map_or(previous, |n| previous + n + 1);
        let mut raw = &source[self.start..next];
        while let Some((head, tail)) = raw.rsplit_once('\n') {
            if !tail
                .bytes()
                .all(|c| matches!(c, b' ' | b'\t' | b'\r') || (self.quote != 0 && c == b'>'))
            {
                break;
            }
            raw = head;
        }
        self.end = self.start + raw.len();
        if let Some(at) = self.content.source_byte(self.content.text.len()) {
            self.end = self.end.max(at.min(next));
        }
    }
}

impl Builder<'_> {
    pub(super) fn inline_code(&mut self, text: &str, range: Range<usize>) {
        // The parser's range includes both runs of backticks. CommonMark
        // also strips one paired space unless the content is all spaces.
        let raw = &self.source[range.clone()];
        let ticks = raw.bytes().take_while(|&c| c == b'`').count();
        let Some(inner) = raw.get(ticks..raw.len() - ticks) else {
            return self.normalized(text, range);
        };
        let pad = usize::from(
            inner.len() >= 2
                && inner.starts_with([' ', '\n'])
                && inner.ends_with([' ', '\n'])
                && !text.bytes().all(|c| c == b' '),
        );
        self.normalized(text, range.start + ticks + pad..range.end - ticks - pad);
    }

    // Keep absolute positions across container prefixes in wrapped code,
    // escaped pipes in table code and collapsed whitespace in footnotes.
    fn normalized(&mut self, text: &str, range: Range<usize>) {
        let Range { mut start, end } = range;
        if end - start == text.len() {
            self.text(text, start..end);
            return;
        }
        for (i, c) in text.char_indices() {
            let rest = &self.source[start..end];
            let skip = if c == ' ' {
                rest.find(char::is_whitespace)
            } else {
                rest.find(c)
            };
            if let Some(skip) = skip {
                start += skip;
                let next = start + c.len_utf8();
                self.text(&text[i..i + c.len_utf8()], start..next);
                start = next;
            } else {
                self.text(&text[i..], start..end);
                break;
            }
        }
    }
    pub(super) fn footnote(&mut self, note: &str, range: Range<usize>, definition: bool) {
        let start = range.start;
        let head = &self.source[range];
        // A definition also includes its body. An escaped ']' in the
        // label is not the end of the reference.
        let mut escaped = false;
        let close = head.bytes().position(|c| {
            let closes = !escaped && c == b']';
            escaped = !escaped && c == b'\\';
            closes
        });
        let Some(close) = close.filter(|&i| i >= 2) else {
            let suffix = if definition { " " } else { "" };
            return self.text(&format!("[{note}]{suffix}"), start..start);
        };
        self.text("[", start..start + 1);
        self.normalized(note, start + 2..start + close);
        self.text("]", start + close..start + close + 1);
        if definition {
            let at = start + close + 1;
            self.text(
                " ",
                at..at + usize::from(head[close + 1..].starts_with(':')),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::parse;

    #[test]
    fn rich_carets_follow_visible_utf8_and_skip_delimiters() {
        let source = "# **出发**与[返回](url) \\* &amp; &#128512; ` 代码 `\n";
        let blocks = parse(source);
        let rich = &blocks[0].content;
        assert_eq!(rich.text, "出发与返回 * & 😀 代码");
        for (visible, raw) in [
            ("出", "出"),
            ("与", "与"),
            ("返", "返"),
            ("*", "* &"),
            ("&", "&amp;"),
            ("😀", "&#"),
            ("代码", "代码"),
        ] {
            assert_eq!(
                rich.source_byte(rich.text.find(visible).unwrap()),
                source.find(raw)
            );
        }
        assert_eq!(rich.source_byte(1), None);
        assert_eq!(rich.source_byte(rich.text.len()), source.find(" `\n"));
        assert_eq!(rich.source_byte(rich.text.len() + 1), None);
        let spans: Vec<_> = rich
            .source_runs()
            .map(|(v, r)| (&rich.text[v], &source[r]))
            .collect();
        assert!(spans.contains(&("返回", "返回")));
        assert!(spans.contains(&("😀", "&#128512;")));

        // Normalizing whitespace must not shift a caret into a UTF-8 scalar.
        let source = "[^é  foo\\]x] 正文\n\n[^é  foo\\]x]: 内容";
        for block in parse(source) {
            let label = &block.content;
            assert!(label.text.starts_with("[é foo\\]x]"));
            assert_eq!(label.source_byte(3), Some(block.start + 4));
        }
    }

    #[test]
    fn block_syntax_does_not_consume_adjacent_source() {
        let source = concat!(
            "> - [x] **已办**\n>   - [ ] 待办\n> - 其他\n\n",
            "前![图片](a.png)后\n\n",
            "~~~rust\nfn main() {}\n~~~\n\n",
            "| 名 | 值 |\n| - | - |\n| 甲 | `x\\|😀` |\n| 乙 |\n"
        );
        let blocks = parse(source);
        let raw: Vec<_> = blocks.iter().map(|b| &source[b.start..b.end]).collect();
        assert_eq!(
            raw,
            [
                "> - [x] **已办**",
                ">   - [ ] 待办",
                "> - 其他",
                "前",
                "![图片](a.png)",
                "后",
                "~~~rust\nfn main() {}\n~~~",
                "| 名 | 值 |",
                "| 甲 | `x\\|😀` |",
                "| 乙 |"
            ]
        );
        assert_eq!(blocks[0].task_start, source.find("[x]"));
        assert_eq!(blocks[1].task_start, source.find("[ ]"));
        assert_eq!(blocks[2].task_start, None);
        assert_eq!(blocks[6].content.source_byte(0), source.find("fn"));
        let cell = &blocks[8].cells[1];
        assert_eq!(cell.text, "x|😀");
        assert_eq!(cell.source_byte(2), source.find('😀'));
        assert_eq!(blocks[9].cells[1].source_byte(0), Some(blocks[9].end));
    }

    #[test]
    fn quote_breaks_and_code_fences_use_original_line_offsets() {
        let source = "> 甲\n> 乙  \n> 丙\n\n> `一\n> 二`\n\n> ~~~\n> 左\n> 右\n> ~~~\n";
        let blocks = parse(source);
        for (block, label) in [(0, "甲 乙\n丙"), (1, "一 二"), (2, "左\n右\n")] {
            let rich = &blocks[block].content;
            assert_eq!(rich.text, label);
            for (i, c) in label.char_indices().filter(|(_, c)| !c.is_whitespace()) {
                assert_eq!(rich.source_byte(i), source.find(c));
            }
        }
        assert_eq!(
            blocks[2].content.source_byte("左\n右\n".len()),
            source.rfind("> ~~~")
        );
    }
}
