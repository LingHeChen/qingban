//! A Word position is a paragraph index and a Unicode scalar offset. A paragraph
//! boundary is distinct from a soft break (a newline inside a paragraph).
use super::*;

type Point = (usize, usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextSpan {
    pub start: Point,
    pub end: Point,
}

/// Portable text and formatting only. No XML origins, media, or package IDs
/// can cross from a source document to a second document through this type.
#[derive(Clone)]
pub struct WordFragment(Vec<Paragraph>);

impl Paragraph {
    /// Only ordinary text runs can be spliced without splitting a field,
    /// a revision, an image relationship or a section boundary.
    pub fn can_paste_format(&self) -> bool {
        self.simple
            && self.images.is_empty()
            && self.drawings.is_empty()
            && self.floating.is_empty()
            && self.section_end.is_none()
            && (self.table_format.is_none() || self.cell.is_some())
    }
}

impl WordFragment {
    pub fn into_paragraphs(self) -> Vec<Paragraph> {
        self.0
    }
}

impl TextSpan {
    pub fn new(a: Point, b: Point) -> Self {
        Self {
            start: a.min(b),
            end: a.max(b),
        }
    }
    pub fn range(self, i: usize, len: usize) -> Option<Range<usize>> {
        if !(self.start.0..=self.end.0).contains(&i) {
            return None;
        }
        let a = if i == self.start.0 { self.start.1 } else { 0 };
        let b = if i == self.end.0 { self.end.1 } else { len };
        (a <= b && b <= len).then_some(a..b)
    }
    fn valid(self, doc: &Word) -> bool {
        self.start <= self.end
            && [self.start, self.end].into_iter().all(|(i, at)| {
                doc.lines
                    .get(i)
                    .is_some_and(|p| at <= p.text.chars().count())
            })
    }
    /// Always validate the complete range before changing a single line.
    /// Deleting a cell, a relationship or a section this way would damage XML.
    pub fn editable(self, doc: &Word) -> bool {
        self.valid(doc) && (self.start.0..=self.end.0).all(|i| doc.can_split(i))
    }
    fn inline_cell(self, doc: &Word) -> bool {
        self.start.0 == self.end.0
            && doc
                .lines
                .get(self.start.0)
                .is_some_and(|p| p.cell.is_some() && p.can_paste_format())
            && self.valid(doc)
    }
    pub fn text(self, doc: &Word) -> Option<String> {
        if !self.valid(doc) {
            return None;
        }
        let mut text = String::new();
        for i in self.start.0..=self.end.0 {
            if i != self.start.0 {
                text.push('\n');
            }
            let s = &doc.lines[i].text;
            if i > self.start.0 && i < self.end.0 {
                text.push_str(s);
            } else {
                let r = self.range(i, s.chars().count())?;
                text.extend(s.chars().skip(r.start).take(r.len()));
            }
        }
        Some(text)
    }
    pub fn fragment(self, doc: &Word) -> Option<WordFragment> {
        if self.start == self.end || !(self.inline_cell(doc) || self.editable(doc)) {
            return None;
        }
        let mut lines = Vec::new();
        for i in self.start.0..=self.end.0 {
            let source = &doc.lines[i];
            let range = self.range(i, source.text.chars().count())?;
            let mut p = source.copied_text(range);
            p.page_break = i != self.start.0 && source.page_break;
            lines.push(p);
        }
        numbering::portable_lists(&mut lines);
        Some(WordFragment(lines))
    }

    pub fn replace_text(self, doc: &mut Word, text: &str) -> Option<Point> {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        if self.inline_cell(doc) {
            let line = Paragraph {
                text,
                ..self.typing_style(doc)
            };
            return Some(self.splice(doc, vec![line], false));
        }
        self.plain(doc, text.split('\n'))
    }
    pub fn replace_with_break(self, doc: &mut Word, soft: bool) -> Option<Point> {
        if soft {
            return self.plain(doc, ["\n"]);
        }
        if self.start.0 != self.end.0 {
            return self.plain(doc, ["", ""]);
        }
        // Enter on the end of a heading starts body text, unlike a paste.
        let (i, at) = if self.start == self.end {
            self.valid(doc).then_some(self.start)?
        } else {
            self.plain(doc, [""])?
        };
        doc.split(i, at).then_some((i + 1, 0))
    }
    pub fn replace_with_page_break(self, doc: &mut Word) -> Option<Point> {
        let (line, at) = self.plain(doc, ["\n"])?;
        let breaks = &mut doc.lines[line].page_splits;
        let split = breaks.partition_point(|&n| n < at - 1);
        breaks.insert(split, at - 1);
        Some((line, at))
    }
    fn typing_style(self, doc: &Word) -> Paragraph {
        let (i, at) = self.start;
        let p = &doc.lines[i];
        let before = if self.start == self.end || at == p.text.chars().count() {
            at.saturating_sub(1)
        } else {
            at
        };
        let mut template = p.continuation();
        template.style = p.style_at(before);
        template
    }
    fn plain<'a>(self, doc: &mut Word, lines: impl IntoIterator<Item = &'a str>) -> Option<Point> {
        if !self.editable(doc) {
            return None;
        }
        let template = self.typing_style(doc);
        let parts = lines
            .into_iter()
            .map(|s| Paragraph {
                text: s.into(),
                ..template.clone()
            })
            .collect();
        Some(self.splice(doc, parts, false))
    }
    pub fn paste(self, doc: &mut Word, fragment: &WordFragment) -> Option<Point> {
        self.formatted(doc, fragment, false)
    }
    pub fn paste_matching(self, doc: &mut Word, fragment: &WordFragment) -> Option<Point> {
        self.formatted(doc, fragment, true)
    }
    fn formatted(self, doc: &mut Word, fragment: &WordFragment, matching: bool) -> Option<Point> {
        if self.inline_cell(doc) {
            let template = self.typing_style(doc);
            let mut line = template.joined_text(&fragment.0);
            if matching {
                line = template.matching(&line);
            }
            return Some(self.splice(doc, vec![line], false));
        }
        if !self.editable(doc) {
            return None;
        }
        if matching {
            let template = self.typing_style(doc);
            let lines = fragment.0.iter().map(|p| template.matching(p)).collect();
            return Some(self.splice(doc, lines, false));
        }
        let mut lines = fragment.0.clone();
        numbering::portable_lists(&mut lines);
        // A selection ending at the beginning of the next paragraph contains
        // a break, not that next paragraph's list, heading or page settings.
        if lines.len() > 1
            && let Some(last) = lines.last_mut()
            && last.text.is_empty()
        {
            *last = self.typing_style(doc);
        }
        Some(self.splice(doc, lines, true))
    }

    /// Keep original boundary nodes when their text survives. Middle lines
    /// have no origin and are emitted exactly once by Word::bytes.
    fn splice(self, doc: &mut Word, mut parts: Vec<Paragraph>, rich: bool) -> Point {
        let (a, start) = self.start;
        let (b, end) = self.end;
        let last = parts.len() - 1;
        let suffix = doc.lines[b].split_text(end);
        doc.lines[a].split_text(start);
        let mut prefix = std::mem::take(&mut doc.lines[a]);
        if last > 0 {
            if !suffix.text.is_empty() {
                let mut kept = if a != b {
                    let mut kept = std::mem::take(&mut doc.lines[b]);
                    kept.split_text(0);
                    kept
                } else if start == 0 {
                    // As with Enter at the start, the surviving text keeps
                    // the XML node, named styles, borders and native run data.
                    let new = prefix.continuation();
                    std::mem::replace(&mut prefix, new)
                } else {
                    // The prefix already owns the original node. The suffix
                    // still needs the destination indentation and numbering.
                    suffix.continuation()
                };
                kept.append_text(&parts[last]);
                parts[last] = kept;
            } else if a != b {
                parts[last].origin = doc.lines[b].origin;
            }
        }
        if last == 0 && a < b && start == 0 && (end == 0 || !suffix.text.is_empty()) {
            // A deletion from the beginning of one paragraph to the beginning
            // of another must not impose the deleted paragraph's formatting.
            let mut kept = std::mem::take(&mut doc.lines[b]);
            // If the surviving suffix was newly inserted, reuse the first
            // original node as its XML anchor instead of moving it to EOF.
            kept.origin = kept.origin.or(prefix.origin);
            kept.split_text(0);
            kept.append_text(&parts[0]);
            parts[0] = kept;
        } else if rich && start == 0 && (last > 0 || suffix.text.is_empty()) {
            parts[0].origin = prefix.origin;
            parts[0].page_break = prefix.page_break;
        } else {
            let mut kept = prefix;
            kept.append_text(&parts[0]);
            parts[0] = kept;
        }
        let caret = parts[last].text.chars().count();
        parts[last].append_text(&suffix);
        doc.lines.splice(a..=b, parts);
        (a + last, caret)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Body, Kind};

    fn read(bytes: Vec<u8>) -> Word {
        let Body::Word(d) = Body::read(Kind::Word, bytes).unwrap() else {
            unreachable!()
        };
        d
    }
    fn sample() -> Word {
        let mut d = read(Kind::Word.template().to_vec());
        d.paste_paragraphs(0, 0..0, "前🦀文\n中间内容\n旧后缀\n下一段")
            .unwrap();
        let old = d.lines[0].style;
        d.lines[0].format(0..2, old, Style { bold: true, ..old });
        d.lines[2].format(
            1..3,
            old,
            Style {
                italic: true,
                ..old
            },
        );
        d.lines[2].style.align = Align::Right;
        read(d.bytes().unwrap())
    }
    #[test]
    fn word_span_replaces_across_original_nodes_without_damaging_neighbors() {
        let mut d = sample();
        let span = TextSpan::new((2, 1), (0, 2));
        assert_eq!(span.text(&d).unwrap(), "文\n中间内容\n旧");
        assert_eq!(span.replace_text(&mut d, "新\r\n第二段\n末"), Some((2, 1)));
        let d = read(d.bytes().unwrap());
        assert_eq!(
            d.lines.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(),
            ["前🦀新", "第二段", "末后缀", "下一段"]
        );
        assert!(d.lines[0].style_at(1).bold);
        assert!(!d.lines[0].style_at(2).bold);
        assert!(d.lines[2].style_at(1).italic);
        assert_eq!(d.lines[2].style.align, Align::Right);
    }
    #[test]
    fn word_span_rich_clipboard_and_reopen_preserve_runs_and_soft_breaks() {
        let mut d = sample();
        let s = TextSpan::new((0, 0), (2, 3));
        d.lines[1].text = "软\n换行".into();
        let copy = s.fragment(&d).unwrap();
        let mut dest = read(Kind::Word.template().to_vec());
        TextSpan::new((0, 0), (0, 0))
            .paste(&mut dest, &copy)
            .unwrap();
        let mut dest = read(dest.bytes().unwrap());
        assert_eq!(dest.lines.len(), 3);
        assert_eq!(s.text(&dest), s.text(&d));
        assert!(dest.lines[0].style_at(0).bold);
        assert!(dest.lines[2].style_at(2).italic);
        TextSpan::new((0, 0), (2, 0))
            .replace_text(&mut dest, "")
            .unwrap();
        let dest = read(dest.bytes().unwrap());
        assert_eq!(dest.lines.len(), 1);
        assert_eq!(dest.lines[0].text, "旧后缀");
        assert_eq!(dest.lines[0].style.align, Align::Right);
    }
    #[test]
    fn word_span_deleting_before_a_new_paragraph_does_not_move_it_to_the_end() {
        let mut d = sample();
        assert!(d.split(0, 1));
        TextSpan::new((0, 0), (1, 0))
            .replace_text(&mut d, "")
            .unwrap();
        TextSpan::new((0, 1), (0, 1))
            .replace_with_page_break(&mut d)
            .unwrap();
        let d = read(d.bytes().unwrap());
        assert_eq!(d.lines[0].text, "🦀\n文");
        assert!(d.lines[0].page_break_at(2));
        assert_eq!(d.lines[1].text, "中间内容");
    }

    #[test]
    fn word_span_enter_at_start_preserves_native_paragraph_and_table_boundaries() {
        let heading = r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:pBdr><w:bottom w:val="single" w:sz="12"/></w:pBdr><w:shd w:fill="C5E0B4"/></w:pPr><w:r><w:rPr><w:rStyle w:val="Strong"/><w:lang w:val="en-US"/></w:rPr><w:t>Report</w:t></w:r></w:p>"#;
        let table =
            "<w:tbl><w:tr><w:tc><w:p><w:r><w:t>表内</w:t></w:r></w:p></w:tc></w:tr></w:tbl>";
        let xml = format!(
            r#"<w:document xmlns:w="{W}"><w:body>{heading}<w:p><w:r><w:t>中间</w:t></w:r></w:p>{heading}{table}{heading}<w:p><w:r><w:t>结尾</w:t></w:r></w:p><w:sectPr/></w:body></w:document>"#
        );
        let template = read(Kind::Word.template().to_vec());
        let mut changes = Changes::new();
        changes.insert(PART.into(), xml.clone().into_bytes());
        let mut d = read(template.pkg.save(changes).unwrap());
        for row in [4, 2, 0] {
            let enter = TextSpan::new((row, 0), (row, 0));
            assert_eq!(enter.replace_with_break(&mut d, false), Some((row + 1, 0)));
        }
        let mut d = read(d.bytes().unwrap());
        assert_eq!(
            d.lines.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(),
            [
                "", "Report", "中间", "", "Report", "表内", "", "Report", "结尾"
            ]
        );
        let saved = d.pkg.xml(PART).unwrap();
        assert_eq!(saved.matches(heading).count(), 3);
        assert!(saved.contains(table));
        for row in [7, 4, 1] {
            assert_eq!(d.join(row), Some(0));
        }
        assert_eq!(read(d.bytes().unwrap()).pkg.xml(PART).unwrap(), xml);
    }

    #[test]
    fn word_span_source_and_matching_paste_preserve_runs_and_list_boundaries() {
        let mut source = read(Kind::Word.template().to_vec());
        source
            .paste_paragraphs(0, 0..0, "Alpha beta\nGamma")
            .unwrap();
        source.set_list(0..2, Some(List::Bullet)).unwrap();
        source.change_list_level(1..2, true).unwrap();
        let base = Style {
            font: Some("Georgia"),
            size: 16.,
            color: 0xa32b53,
            align: Align::Center,
            ..Style::default()
        };
        source.lines[0].style = base;
        source.lines[0].format(0..5, base, Style { bold: true, ..base });
        source.lines[0].change_effects(6..10, |e| e.script = crate::FontScript::Superscript);
        source.lines[1].style = Style {
            italic: true,
            ..base
        };
        let source = read(source.bytes().unwrap());
        let clip = TextSpan::new((0, 0), (1, 5)).fragment(&source).unwrap();
        let mut destination = read(Kind::Word.template().to_vec());
        destination.lines[0].style = Style {
            font: Some("Arial"),
            size: 11.,
            color: 0x187962,
            align: Align::Right,
            ..Style::default()
        };
        destination.lines[0].before = 8.;
        destination.set_list(0..1, Some(List::Number)).unwrap();
        let destination = read(destination.bytes().unwrap());
        assert_eq!(destination.lines[0].style.font, Some("Arial"));
        assert_eq!(destination.lines[0].style.color, 0x187962);
        for matching in [false, true] {
            let mut d = destination.clone();
            let at = TextSpan::new((0, 0), (0, 0));
            let pos = if matching {
                at.paste_matching(&mut d, &clip)
            } else {
                at.paste(&mut d, &clip)
            };
            assert_eq!(pos, Some((1, 5)));
            let d = read(d.bytes().unwrap());
            let p = &d.lines[0];
            let style = p.style_at(0);
            assert!(style.bold && !p.style_at(7).bold && d.lines[1].style_at(1).italic);
            assert_eq!(p.style_at(8).effects.script, crate::FontScript::Superscript);
            let expected = if matching {
                &destination.lines[0]
            } else {
                &source.lines[0]
            };
            assert_eq!(style.font, expected.style.font);
            assert_eq!(style.size, expected.style.size);
            assert_eq!(style.color, expected.style.color);
            assert_eq!(style.align, expected.style.align);
            assert_eq!(p.before, expected.before);
            assert_eq!(p.list, expected.list);
            assert_eq!(d.lines[1].list, expected.list);
            assert_eq!(d.lines[1].list_level(), Some(if matching { 1 } else { 2 }));
        }
    }

    #[test]
    fn word_span_paste_at_paragraph_start_keeps_the_original_xml_and_table_geometry() {
        let original = r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:shd w:fill="C5E0B4"/><w:jc w:val="right"/></w:pPr><w:r><w:rPr><w:lang w:val="en-US"/></w:rPr><w:t>Original</w:t></w:r></w:p>"#;
        let table = r#"<w:tbl><w:tr><w:tc><w:tcPr><w:shd w:fill="102030"/></w:tcPr><w:p><w:r><w:t>Before</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Next</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
        let template = read(Kind::Word.template().to_vec());
        let mut changes = Changes::new();
        changes.insert(PART.into(), format!(r#"<w:document xmlns:w="{W}"><w:body>{original}{table}<w:sectPr/></w:body></w:document>"#).into_bytes());
        let mut d = read(template.pkg.save(changes).unwrap());
        let source = sample();
        let clipboard = TextSpan::new((0, 0), (1, 0)).fragment(&source).unwrap();
        TextSpan::new((0, 0), (0, 0))
            .paste(&mut d, &clipboard)
            .unwrap();
        let mut d = read(d.bytes().unwrap());
        let xml = d.pkg.xml(PART).unwrap();
        assert!(xml.contains(original) && xml.contains(table));
        assert_eq!(d.lines[0].text, "前🦀文");
        let clip = TextSpan::new((0, 0), (1, 3)).fragment(&source).unwrap();
        assert_eq!(
            TextSpan::new((2, 0), (2, 6)).paste(&mut d, &clip),
            Some((2, 7))
        );
        let mut d = read(d.bytes().unwrap());
        assert_eq!(d.lines.len(), 4);
        assert_eq!(d.lines[2].text, "前🦀文\n中间内");
        assert!(d.lines[2].style_at(1).bold && !d.lines[2].style_at(2).bold);
        assert_eq!(d.lines[3].text, "Next");
        assert!(
            d.pkg
                .xml(PART)
                .unwrap()
                .contains(r#"<w:tcPr><w:shd w:fill="102030"/></w:tcPr>"#)
        );
        let clip = TextSpan::new((2, 0), (2, 2)).fragment(&d).unwrap();
        TextSpan::new((0, 3), (0, 3)).paste(&mut d, &clip).unwrap();
        let d = read(d.bytes().unwrap());
        assert_eq!(d.lines[0].text, "前🦀文前🦀");
        assert!(d.lines[0].style_at(4).bold && d.can_split(0));
    }

    #[test]
    fn word_span_invalid_offsets_or_crossing_a_table_never_edit_the_document() {
        let mut d = sample();
        d.table(0, TableAction::Insert { rows: 1, cols: 2 })
            .unwrap();
        let bytes = d.bytes().unwrap();
        for s in [
            TextSpan::new((0, 1), (3, 2)),
            TextSpan::new((0, 0), (0, 400)),
            TextSpan::new((0, 0), (99, 0)),
        ] {
            assert!(s.replace_text(&mut d, "替换").is_none());
            assert!(s.fragment(&d).is_none());
            assert_eq!(d.bytes().unwrap(), bytes);
        }
    }
}
