//! Render note references separately from editable text. Read only the
//! package-local stories. Separator and continuation records are not notes.
use super::*;
use std::collections::VecDeque;
use unicode_segmentation::UnicodeSegmentation;

pub struct Note {
    pub label: String,
    pub marker: Style,
    body: String,
    style: Style,
    endnote: bool,
}

#[derive(Default)]
pub(super) struct Notes {
    data: [HashMap<u32, (String, Style)>; 2],
    count: [u32; 2],
    format: [String; 2],
}
impl Notes {
    pub fn read(pkg: &Package, styles: &Styles) -> Self {
        let mut notes = Self::default();
        let settings = pkg.xml("word/settings.xml").ok();
        let doc = settings.as_deref().and_then(|s| Document::parse(s).ok());
        for (i, tag_name) in ["footnote", "endnote"].into_iter().enumerate() {
            let Ok(xml) = pkg.xml(&format!("word/{tag_name}s.xml")) else {
                continue;
            };
            let Ok(d) = Document::parse(&xml) else {
                continue;
            };
            let props = doc
                .as_ref()
                .and_then(|d| child(d.root_element(), &format!("{tag_name}Pr")));
            let prop = |key| attr(child(props?, key)?, "val");
            notes.count[i] = prop("numStart").and_then(|v| v.parse().ok()).unwrap_or(1);
            notes.format[i] = prop("numFmt")
                .unwrap_or(if i == 1 { "lowerRoman" } else { "decimal" })
                .into();
            for n in d.root_element().children().filter(|&n| tag(n, tag_name)) {
                if !matches!(attr(n, "type"), None | Some("normal")) {
                    continue;
                }
                let Some(id) = attr(n, "id").and_then(|s| s.parse().ok()) else {
                    continue;
                };
                let mut paragraphs = n.descendants().filter(|&p| paragraph(p)).peekable();
                let Some(&p) = paragraphs.peek() else {
                    continue;
                };
                let mut style = styles.paragraph(p).run;
                style.size = style.size.clamp(5., 36.);
                let body = paragraphs
                    .map(|p| pieces(p).map(piece).collect::<String>())
                    .collect::<Vec<_>>()
                    .join("\n");
                notes.data[i].insert(id, (body, style));
            }
        }
        notes
    }
    pub fn reference(&mut self, n: Node, at: usize, style: Style) -> Option<Drawing> {
        let endnote = tag(n, "endnoteReference");
        let i = usize::from(endnote);
        let id = attr(n, "id")?.parse().ok()?;
        let (body, st) = self.data[i].remove(&id)?;
        let label = numbering::digits(self.count[i], &self.format[i]);
        self.count[i] = self.count[i].saturating_add(1);
        let marker = Style {
            size: (style.size * 0.7).max(5.),
            align: Align::Left,
            ..style
        };
        let size = [
            marker.size * (label.chars().count() as f32 * 0.65 + 0.12),
            marker.size * 1.25,
        ];
        let note = Note {
            label,
            marker,
            body,
            style: st,
            endnote,
        };
        Some(Drawing {
            at,
            size,
            content: Graphic::Reference(Arc::new(note)),
            align: style.align,
        })
    }
}

#[derive(Default)]
pub struct NoteArea {
    lines: VecDeque<(String, Style)>,
    height: f32,
}
const GAP: f32 = 10.;
impl NoteArea {
    pub fn height(&self) -> f32 {
        self.height + if self.lines.is_empty() { 0. } else { GAP }
    }
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }
    pub fn append(&mut self, mut other: Self) {
        self.height += other.height;
        self.lines.append(&mut other.lines);
    }
    pub fn collect(lines: &[Paragraph], width: f32, endnotes: bool) -> Self {
        let mut area = Self::default();
        let metrics = std::cell::OnceCell::new();
        for d in lines.iter().flat_map(|p| &p.drawings) {
            let Graphic::Reference(note) = &d.content else {
                continue;
            };
            if note.endnote != endnotes {
                continue;
            }
            let font = metrics.get_or_init(|| crate::native::Writer::new().ok());
            let st = note.style;
            let mut push = |s: String| {
                area.lines.push_back((s, st));
                area.height += st.size * 1.25;
            };
            let note_text = format!("{}  {}", note.label, note.body.trim());
            for line in note_text.split('\n') {
                let mut s = String::new();
                let mut x = 0.;
                for token in line.split_word_bounds() {
                    let measure = |part: &str| {
                        font.as_ref().map_or_else(
                            || st.size * part.chars().count() as f32,
                            |f| f.advance(part, st),
                        )
                    };
                    let w = measure(token);
                    if x + w > width && x > 0. {
                        push(std::mem::take(&mut s));
                        x = 0.;
                    }
                    if w > width {
                        for c in token.graphemes(true) {
                            let cw = measure(c);
                            if x + cw > width && x > 0. {
                                push(std::mem::take(&mut s));
                                x = 0.;
                            }
                            x += cw;
                            s.push_str(c);
                        }
                    } else if x > 0. || !token.trim().is_empty() {
                        x += w;
                        s.push_str(token);
                    }
                }
                push(s);
            }
        }
        area
    }
    /// Move complete lines into the available area, leaving any continuation
    /// for the next page. Footnotes and endnotes each get their own separator.
    pub fn take(&mut self, room: f32) -> Self {
        let mut out = Self::default();
        while let Some((_, st)) = self.lines.front() {
            let h = st.size * 1.25;
            if GAP + out.height + h > room + 0.01 {
                break;
            }
            out.lines.push_back(self.lines.pop_front().unwrap());
            out.height += h;
            self.height -= h;
        }
        out
    }
    pub fn items(self, x: f32, y: f32, width: f32) -> Vec<pages::PageItem> {
        if self.lines.is_empty() {
            return Vec::new();
        }
        let mut items = vec![pages::PageItem {
            rect: [x, y + 3., width / 3., 0.5],
            content: PageContent::Rule(0),
        }];
        let mut top = y + GAP;
        for (line, st) in self.lines {
            let h = st.size * 1.25;
            items.push(pages::PageItem {
                rect: [x, top, width, h],
                content: PageContent::Text(line, st),
            });
            top += h;
        }
        items
    }
}
