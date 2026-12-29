//! Reading and writing share the same typography. Editing paints the original
//! Markdown between the visible runs, never a reconstruction of the source.
use super::*;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;

pub(super) fn inline(b: &Block, style: &md::Inline, size: f32) -> TextFormat {
    let heading = matches!(b.kind, BlockKind::Heading(_));
    let bold = heading || matches!(b.kind, BlockKind::Row { header: true, .. }) || style.bold;
    let done = b.task == Some(true);
    let color = if style.link.is_some() {
        GREEN
    } else if style.code {
        pair(0x934066, 0xffafcd)
    } else if bold {
        INK
    } else if done {
        SUB
    } else if b.quote > 0 {
        pair(0x325b54, 0xc1e1d6)
    } else {
        pair(0x303a40, 0xd9e3e6)
    };
    TextFormat {
        font_id: if style.code {
            Typeface::monospace(size * 0.93)
        } else if bold {
            heavy(size)
        } else {
            font(size)
        },
        color,
        italics: style.italic,
        line_height: Some(
            size * if heading {
                1.34
            } else if !b.cells.is_empty() {
                1.55
            } else {
                1.74
            },
        ),
        strikethrough: if style.strike || done {
            Stroke::new(1., color)
        } else {
            Stroke::NONE
        },
        underline: if style.link.is_some() {
            Stroke::new(1., pair(0x8abcaf, 0x4b9f8e))
        } else {
            Stroke::NONE
        },
        background: if style.code {
            pair(0xf9eff4, 0x482d39)
        } else {
            CLEAR
        },
        ..Default::default()
    }
}

fn code(job: &mut text::AttributedText, raw: &str, b: &Block, lang: &str, size: f32) {
    let fence = TextFormat {
        font_id: Typeface::monospace(size),
        color: SUB,
        line_height: Some(1.55 * size),
        ..Default::default()
    };
    let mut runs = b.content.source_runs().map(|(_, source)| source);
    if let Some(first) = runs.next() {
        let start = first.start.saturating_sub(b.start);
        let end = runs.last().unwrap_or(first).end.saturating_sub(b.start);
        if let Some(body) = raw.get(start..end) {
            job.append(&raw[..start], fence);
            preview::highlight(job, body, lang, size);
            job.append(&raw[end..], fence);
            return;
        }
    }
    job.append(raw, fence);
}

fn prose(raw: &str, b: &Block, size: f32, mut append: impl FnMut(&str, TextFormat)) {
    let base = inline(b, &md::Inline::default(), size);
    // While the input method is composing, the provisional text and the
    // document's parse tree can differ. The caret always tracks the former.
    if raw.is_empty() || raw.len() != b.end.saturating_sub(b.start) {
        append(raw, base);
        return;
    }
    let heading = matches!(b.kind, BlockKind::Heading(_));
    let syntax = TextFormat {
        font_id: font(if heading { size * 0.74 } else { size }),
        color: if heading || b.quote > 0 {
            pair(0x4f766f, 0x85bfb0)
        } else {
            pair(0x637578, 0x9eb1b6)
        },
        line_height: base.line_height,
        ..Default::default()
    };
    let mut written = 0;
    for rich in std::iter::once(&b.content).chain(&b.cells) {
        // Source runs split on delimiters. Style changes can occur inside a
        // contiguous run, and a single style may cover several source runs.
        let mut spans = rich.spans.iter().peekable();
        for (visible, source) in rich.source_runs() {
            while let Some(&(span, style)) = spans.peek() {
                if span.start >= visible.end {
                    break;
                }
                if span.end <= visible.start {
                    spans.next();
                    continue;
                }
                let mut start = source.start.saturating_sub(b.start);
                let mut end = source.end.saturating_sub(b.start);
                // Entities and escaped characters have an indivisible source
                // spelling. Only literal runs can be split at a style boundary.
                if visible.len() == source.len() {
                    start += span.start.saturating_sub(visible.start);
                    end = end.saturating_sub(visible.end.saturating_sub(span.end));
                }
                if written <= start
                    && let Some(body) = raw.get(start..end)
                {
                    if written < start {
                        append(&raw[written..start], syntax);
                    }
                    append(body, inline(b, style, size));
                    written = end;
                }
                if span.end >= visible.end {
                    break;
                }
                spans.next();
            }
        }
    }
    if written < raw.len() {
        append(&raw[written..], syntax);
    }
}

pub(super) fn layout(
    ui: &Pane,
    raw: &str,
    block: Option<&Block>,
    width: f32,
    z: f32,
) -> Arc<ParagraphLayout> {
    let mut job = text::AttributedText::default();
    job.width = width.max(5.);
    let plain = Block::default();
    let b = block.unwrap_or(&plain);
    let size = preview::point(b) * z;
    if let BlockKind::Code(lang) = &b.kind {
        if raw.len() == b.end.saturating_sub(b.start) {
            code(&mut job, raw, b, lang, size);
        } else {
            preview::highlight(&mut job, raw, lang, size);
        }
    } else {
        prose(raw, b, size, |s, style| job.append(s, style));
    }
    ui.text_system(|f| f.layout_job(job))
}

// Retain explicit source offsets only where punctuation is concealed. The
// surrounding characters map directly, including emoji and Chinese text.
#[derive(Default)]
pub(super) struct Projection(Vec<(usize, usize)>);
impl Projection {
    pub fn source(&self, visible: usize) -> usize {
        let n = self.0.partition_point(|&(at, _)| at <= visible);
        visible + if n == 0 { 0 } else { self.0[n - 1].1 }
    }
}

fn hidden(raw: &str, cursor: usize) -> Vec<Range<usize>> {
    let mut skip = Vec::new();
    let mut link = None;
    let mut label_end = 0;
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    for (event, span) in Parser::new_ext(raw, options).into_offset_iter() {
        if matches!(event, Event::End(TagEnd::Link)) {
            if let Some(start) = link.take()
                && raw[label_end..].starts_with(']')
            {
                skip.push(start..start + 1);
                skip.push(label_end..span.end);
            }
            continue;
        }
        if link.is_some() {
            label_end = span.end;
        }
        if span.contains(&cursor) {
            continue;
        }
        let s = &raw[span.clone()];
        let n = match event {
            Event::Start(Tag::Strong) => 2,
            Event::Start(Tag::Emphasis) => 1,
            Event::Start(Tag::Strikethrough) => {
                if s.starts_with("~~") {
                    2
                } else {
                    1
                }
            }
            Event::Start(Tag::Link { .. }) if s.starts_with('[') => {
                link = Some(span.start);
                label_end = span.start + 1;
                continue;
            }
            Event::Code(_) => s.bytes().take_while(|&b| b == b'`').count(),
            _ => continue,
        };
        if n > 0 && span.len() > 2 * n {
            skip.push(span.start..span.start + n);
            skip.push(span.end - n..span.end);
        }
    }
    skip.sort_unstable_by_key(|s| s.start);
    skip
}

pub(super) fn focused(
    ui: &Pane,
    raw: &str,
    b: &Block,
    width: f32,
    z: f32,
    cursor: Option<usize>,
) -> (Arc<ParagraphLayout>, Projection) {
    let mut projection = Projection::default();
    let split = cursor.filter(|_| {
        matches!(b.kind, BlockKind::Text | BlockKind::Heading(_))
            && b.content
                .spans
                .iter()
                .any(|(_, s)| s.bold || s.italic || s.strike || s.code || s.link.is_some())
    });
    let hidden = split.map_or_else(Vec::new, |i| {
        hidden(raw, raw.char_indices().nth(i).map_or(raw.len(), |x| x.0))
    });
    if hidden.is_empty() {
        return (layout(ui, raw, Some(b), width, z), projection);
    }
    let mut job = text::AttributedText::default();
    job.width = width.max(5.);
    let (mut pos, mut visible, mut omitted) = (0, 0, 0);
    let mut ranges = hidden.into_iter().peekable();
    prose(raw, b, preview::point(b) * z, |slice, style| {
        let end = pos + slice.len();
        while pos < end {
            if let Some(r) = ranges.peek()
                && r.start <= pos
            {
                let next = end.min(r.end);
                if pos < next {
                    omitted += raw[pos..next].chars().count();
                    projection.0.push((visible, omitted));
                    pos = next;
                }
                if r.end <= end {
                    ranges.next();
                }
            } else {
                let next = ranges.peek().map_or(end, |r| r.start.min(end));
                job.append(&raw[pos..next], style);
                visible += raw[pos..next].chars().count();
                pos = next;
            }
        }
    });
    (ui.text_system(|f| f.layout_job(job)), projection)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reveal_only_the_current_span_and_keep_raw_offsets() {
        let ui = Pane::root(&CanvasContext::default());
        let s = "请 **审阅** 和 [地图](海边.md)，再看 `data`。";
        let b = &md::parse(s)[0];
        for (at, expected) in [
            ("请", "请 审阅 和 地图，再看 data。"),
            ("阅", "请 **审阅** 和 地图，再看 data。"),
            ("海", "请 审阅 和 [地图](海边.md)，再看 data。"),
            ("a", "请 审阅 和 地图，再看 `data`。"),
        ] {
            let caret = s[..s.find(at).unwrap()].chars().count();
            let (g, p) = focused(&ui, s, b, 300., 1., Some(caret));
            assert_eq!(g.text(), expected);
            for (n, c) in expected.chars().enumerate() {
                assert_eq!(s.chars().nth(p.source(n)), Some(c));
            }
            assert_eq!(p.source(expected.chars().count()), s.chars().count());
        }
    }

    #[test]
    fn source_and_caret_positions_survive_styling_and_wraps() {
        let ui = Pane::root(&CanvasContext::default());
        let source = concat!(
            "# **出发** 与 *归来*\n\n",
            "> - [x] [周报](./本周.md) &amp; ~~归档~~  \n>   下一行\n\n",
            "| 日期 | `状态` |\n| --- | ---: |\n| 今晚 | 已完成 |\n\n",
            "~~~rust\n\tfn main() {} // 运行\n~~~\n\n",
            "~~~mermaid\nflowchart LR\n    A --> B\n~~~\n",
        );
        for block in md::parse(source) {
            let raw = &source[block.start..block.end];
            let view = layout(&ui, raw, Some(&block), 123., 1.);
            assert_eq!(view.text(), raw);
            for i in 0..=raw.chars().count() {
                let caret = TextOffset::new(i);
                let pos = view.pos_from_cursor(caret).left_center();
                assert_eq!(view.cursor_from_pos(pos.to_vec2()), caret, "{raw:?}");
            }
        }
    }

    #[test]
    fn empty_lines_and_provisional_input_stay_editable() {
        let ui = Pane::root(&CanvasContext::default());
        let parsed = md::parse("序\n\n**a**");
        for raw in ["", "输入\n\n", "🙂x", "组合 e\u{301} 👩‍💻\n", "a\r\nb"] {
            for block in [None, parsed.get(1)] {
                let view = layout(&ui, raw, block, 800., 1.25);
                assert_eq!(view.text(), raw);
                assert_eq!(view.rows.len(), raw.split('\n').count());
                assert_eq!(view.rows.last().unwrap().end(), raw.chars().count());
                assert!(view.rows[0].height > 30.);
            }
        }
    }

    #[test]
    fn table_cell_styles_do_not_color_separators_or_link_destinations() {
        let source = "| 站点 | 状态 | 位置 |\n| - | - | - |\n| **甲** | `302` | [图](map.md) |";
        let blocks = md::parse(source);
        let b = &blocks[1];
        let raw = &source[b.start..b.end];
        let mut runs = vec![];
        prose(raw, b, 14.5, |s, style| runs.push((s.to_owned(), style)));
        let style = |word: &str| runs.iter().find(|(s, _)| s.contains(word)).unwrap().1;
        assert!(style("甲").font_id.bold);
        assert!(style("302").font_id.mono);
        assert_eq!(style("图").color, GREEN);
        assert_eq!(style("map.md").color, style("|").color);
        assert!(!style("**").font_id.bold);
    }
}
