//! The same GPUI shaped runs drive glyph painting, line breaks, mouse hits
//! and caret positions. Public offsets count Unicode scalars as in the Office
//! engine. Byte indices are local to this module and the text editing code.
use super::geometry::*;
use gpui::{ShapedLine, TextRun, WindowTextSystem, font, px};
use std::{ops::Range, sync::Arc};
use unicode_segmentation::UnicodeSegmentation;
mod paragraph;
pub(crate) use paragraph::ParagraphFormat;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Typeface {
    pub size: f32,
    pub bold: bool,
    pub mono: bool,
    pub family: Option<&'static str>,
}
impl Typeface {
    pub fn family_name(self) -> &'static str {
        self.family.unwrap_or(match (cfg!(windows), self.mono) {
            (true, false) => "Microsoft YaHei",
            (true, true) => "Consolas",
            (false, true) => "Menlo",
            (false, false) => "PingFang SC",
        })
    }
    pub fn proportional(size: f32) -> Self {
        Self {
            size,
            bold: false,
            mono: false,
            family: None,
        }
    }
    pub fn bold(size: f32) -> Self {
        Self {
            bold: true,
            ..Self::proportional(size)
        }
    }
    pub fn monospace(size: f32) -> Self {
        Self {
            mono: true,
            family: None,
            ..Self::proportional(size)
        }
    }
}
impl Default for Typeface {
    fn default() -> Self {
        Self::proportional(14.)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextFormat {
    pub font_id: Typeface,
    pub color: Ink,
    pub italics: bool,
    pub underline: Stroke,
    pub strikethrough: Stroke,
    pub background: Ink,
    pub line_height: Option<f32>,
}
impl Default for TextFormat {
    fn default() -> Self {
        Self {
            font_id: Typeface::default(),
            color: Ink(0x283334ff),
            italics: false,
            underline: Stroke::NONE,
            strikethrough: Stroke::NONE,
            background: Ink::TRANSPARENT,
            line_height: None,
        }
    }
}
impl TextFormat {
    fn height(self) -> f32 {
        self.line_height.unwrap_or(self.font_id.size * 1.35).max(1.)
    }
    fn run(self, len: usize) -> TextRun {
        let mut face = font(self.font_id.family_name());
        if self.font_id.bold {
            face.weight = gpui::FontWeight::BOLD
        }
        if self.italics {
            face.style = gpui::FontStyle::Italic
        }
        TextRun {
            len,
            font: face,
            color: self.color.native(),
            background_color: self.background.visible().then(|| self.background.native()),
            underline: (self.underline.width > 0.).then(|| gpui::UnderlineStyle {
                thickness: px(self.underline.width),
                color: Some(self.underline.color.native()),
                wavy: false,
            }),
            strikethrough: (self.strikethrough.width > 0.).then(|| gpui::StrikethroughStyle {
                thickness: px(self.strikethrough.width),
                color: Some(self.strikethrough.color.native()),
            }),
        }
    }
}
pub struct AttributedText {
    text: String,
    spans: Vec<(usize, TextFormat)>,
    pub width: f32,
}
impl Default for AttributedText {
    fn default() -> Self {
        Self {
            text: String::new(),
            spans: vec![],
            width: f32::INFINITY,
        }
    }
}
impl AttributedText {
    pub fn append(&mut self, s: &str, format: TextFormat) {
        self.text.push_str(s);
        if let Some(last) = self.spans.last_mut()
            && last.1 == format
        {
            last.0 = self.text.len();
        } else {
            self.spans.push((self.text.len(), format))
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextOffset {
    pub index: usize,
}
impl TextOffset {
    pub fn new(index: usize) -> Self {
        Self { index }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextRange {
    pub primary: TextOffset,
    pub secondary: TextOffset,
}
impl TextRange {
    pub fn two(anchor: TextOffset, caret: TextOffset) -> Self {
        Self {
            primary: caret,
            secondary: anchor,
        }
    }
    pub fn one(c: TextOffset) -> Self {
        Self::two(c, c)
    }
    pub fn as_sorted_char_range(self) -> Range<usize> {
        let (a, b) = (self.primary.index, self.secondary.index);
        a.min(b)..a.max(b)
    }
}
pub struct Fragment {
    pub x: f32,
    pub line: ShapedLine,
    pub format: TextFormat,
}
pub struct Row {
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub parts: Vec<Fragment>,
    // Character index, x in row. Never split grapheme clusters for caret hits.
    stops: Vec<(usize, f32)>,
}
impl Row {
    fn new(y: f32, at: usize, h: f32) -> Self {
        Self {
            y,
            width: 0.,
            height: h,
            parts: vec![],
            stops: vec![(at, 0.)],
        }
    }
    pub fn rect(&self) -> Rect {
        Rect::from_min_size(pos2(0., self.y), vec2(self.width, self.height))
    }
    pub fn start(&self) -> usize {
        self.stops[0].0
    }
    pub fn end(&self) -> usize {
        self.stops.last().unwrap().0
    }
    pub fn x_for(&self, index: usize) -> f32 {
        let n = self
            .stops
            .partition_point(|p| p.0 <= index)
            .saturating_sub(1);
        self.stops[n].1
    }
    fn at_x(&self, x: f32) -> usize {
        let n = self.stops.partition_point(|p| p.1 < x);
        if n == 0 {
            self.start()
        } else if n == self.stops.len() || x < (self.stops[n - 1].1 + self.stops[n].1) * 0.5 {
            self.stops[n - 1].0
        } else {
            self.stops[n].0
        }
    }
}
pub struct ParagraphLayout {
    text: String,
    pub rows: Vec<Row>,
    size: Delta,
}
impl ParagraphLayout {
    pub fn size(&self) -> Delta {
        self.size
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn row_for(&self, cursor: TextOffset) -> usize {
        self.rows
            .partition_point(|r| r.start() <= cursor.index)
            .saturating_sub(1)
    }
    pub fn pos_from_cursor(&self, c: TextOffset) -> Rect {
        let row = &self.rows[self.row_for(c)];
        Rect::from_min_size(pos2(row.x_for(c.index), row.y), vec2(1., row.height))
    }
    pub fn cursor_from_pos(&self, delta: Delta) -> TextOffset {
        let n = self
            .rows
            .partition_point(|r| r.y + r.height <= delta.y)
            .min(self.rows.len() - 1);
        TextOffset::new(self.rows[n].at_x(delta.x))
    }
}

#[derive(Default)]
pub struct Typesetter(pub(super) Option<Arc<WindowTextSystem>>);
struct Cluster {
    byte: usize,
    scalar: usize,
    x: f32,
    soft_break: bool,
}

// A preferred break may put a closing mark at the start of a line or leave
// an opening mark behind. Look at grapheme boundaries only, and always
// allow a single cluster on an extremely narrow canvas.
fn wrap_end(text: &str, clusters: &[Cluster], start: usize, preferred: usize) -> usize {
    let mut end = preferred;
    while end > start + 1 {
        let (left, right) = text.split_at(clusters[end].byte);
        let opening = left.ends_with(['（', '【', '《', '〈', '「', '『', '“', '‘', '(', '[', '{']);
        let closing = right.starts_with([
            '，', '。', '、', '；', '：', '？', '！', '）', '】', '》', '〉', '」', '』', '”', '’',
            '…', ',', '.', ')', ']', '}', ':', ';', '!', '?',
        ]);
        if !opening && !closing {
            return end;
        }
        end -= 1;
    }
    end
}

impl Typesetter {
    /// Only retain names provided by the OS. Never intern document strings.
    pub fn family(&self, requested: &str) -> Option<&'static str> {
        use std::{collections::HashMap, sync::OnceLock};
        static FAMILIES: OnceLock<HashMap<String, String>> = OnceLock::new();
        let ts = self.0.as_ref()?;
        let families = FAMILIES.get_or_init(|| {
            ts.all_font_names()
                .into_iter()
                .map(|n| (n.to_lowercase(), n))
                .collect()
        });
        let key = requested.trim().to_lowercase();
        if let Some(f) = families.get(&key) {
            return Some(f.as_str());
        }
        let substitute = match key.as_str() {
            "calibri" | "calibri light" | "aptos" | "aptos display" => "carlito",
            "corbel" | "candara" => "gill sans",
            "lucida sans unicode" => "lucida grande",
            "franklin gothic medium" | "franklin gothic book" => "avenir next condensed",
            "cambria" => "caladea",
            _ => "",
        };
        if !substitute.is_empty()
            && let Some(f) = families.get(substitute)
        {
            return Some(f.as_str());
        }
        Some(match key.as_str() {
            "cambria" | "constantia" | "times" | "times new roman" => "Times New Roman",
            "consolas" | "courier new" | "courier" => {
                if cfg!(windows) {
                    "Consolas"
                } else {
                    "Menlo"
                }
            }
            "宋体" | "simsun" | "华文宋体" => {
                if cfg!(windows) {
                    "SimSun"
                } else {
                    "Songti SC"
                }
            }
            "楷体" | "kaiti" | "华文楷体" => {
                if cfg!(windows) {
                    "KaiTi"
                } else {
                    "Kaiti SC"
                }
            }
            "黑体" | "simhei" | "微软雅黑" | "microsoft yahei" | "等线" | "dengxian" => {
                return None;
            }
            "" => return None,
            _ => "Arial",
        })
    }
    pub fn plain(
        &self,
        s: String,
        font_id: Typeface,
        color: Ink,
        width: f32,
    ) -> Arc<ParagraphLayout> {
        let format = TextFormat {
            font_id,
            color,
            ..Default::default()
        };
        let len = s.len();
        self.layout_job(AttributedText {
            text: s,
            spans: vec![(len, format)],
            width,
        })
    }
    fn shape(&self, s: &str, style: TextFormat) -> Option<ShapedLine> {
        let ts = self.0.as_ref()?;
        let visible = if s.contains(['\t', '\r', '\0']) {
            s.replace('\t', "    ").replace(['\r', '\0'], " ")
        } else {
            s.to_owned()
        };
        let run = style.run(visible.len());
        Some(ts.shape_line(visible.into(), px(style.font_id.size.max(1.)), &[run], None))
    }
    fn clusters(&self, s: &str, style: TextFormat, line: Option<&ShapedLine>) -> Vec<Cluster> {
        let mut glyphs = line
            .into_iter()
            .flat_map(|l| &l.runs)
            .flat_map(|run| &run.glyphs)
            .peekable();
        let mut out = Vec::with_capacity(s.len().min(1024) + 1);
        let mut at = 0;
        let mut rendered = 0;
        let mut x = 0f32;
        for (byte, g) in s.grapheme_indices(true) {
            out.push(Cluster {
                byte,
                scalar: at,
                x,
                soft_break: false,
            });
            at += g.chars().count();
            rendered += if g == "\t" { 4 } else { g.len() };
            if let Some(l) = line {
                while glyphs.peek().is_some_and(|v| v.index < rendered) {
                    glyphs.next();
                }
                x = x.max(
                    glyphs
                        .peek()
                        .map_or(f32::from(l.width), |v| v.position.x.into()),
                );
            } else {
                // Windowless unit tests use deterministic metrics. The desktop
                // always supplies the active GPUI window's text system.
                x += style.font_id.size
                    * if g == "\t" {
                        2.4
                    } else if !g.is_ascii() {
                        1.
                    } else if style.font_id.mono {
                        0.6
                    } else if g == " " {
                        0.3
                    } else {
                        0.55
                    };
            }
            out.last_mut().unwrap().soft_break = g == " " || g == "-" || g == "\t" || !g.is_ascii();
        }
        out.push(Cluster {
            byte: s.len(),
            scalar: at,
            x,
            soft_break: true,
        });
        out
    }
    pub fn layout_job(&self, job: AttributedText) -> Arc<ParagraphLayout> {
        self.layout_paragraph(job, ParagraphFormat::default())
    }
    pub(crate) fn layout_paragraph(
        &self,
        mut job: AttributedText,
        settings: ParagraphFormat,
    ) -> Arc<ParagraphLayout> {
        let width = job.width.max(1.);
        let mut rows = vec![];
        settings.prepare(&mut job);
        let initial = job.spans.first().map_or(19., |s| s.1.height());
        let mut row = settings.row(true, width, 0., 0, initial);
        let mut first = 0;
        let mut index = 0;
        let advance = |row: &mut Row, rows: &mut Vec<Row>, at: usize, h: f32| {
            let next = settings.row(false, width, row.y + row.height, at, h);
            rows.push(std::mem::replace(row, next));
        };
        for (end, style) in job.spans {
            let source = &job.text[first..end];
            first = end;
            if settings.tab_interval > 0. && source == "\t" {
                index += 1;
                settings.tab(&mut row, index, width);
                continue;
            }
            for (n, s) in source.split('\n').enumerate() {
                if n != 0 {
                    index += 1;
                    advance(&mut row, &mut rows, index, style.height());
                }
                if s.is_empty() {
                    continue;
                }
                let mut line = self.shape(s, style);
                let clusters = self.clusters(s, style, line.as_ref());
                let mut a = 0;
                let last = clusters.len() - 1;
                while a < last {
                    let start_x = clusters[a].x;
                    let mut b = a;
                    let mut soft = None;
                    while b < last && row.width + clusters[b + 1].x - start_x <= width + 0.01 {
                        if clusters[b].soft_break {
                            soft = Some(b + 1)
                        }
                        b += 1;
                    }
                    // A word that fits at the margin is still on this row
                    // when only its trailing space goes beyond the measure.
                    if settings.justify && b > a {
                        while b < last && s[clusters[b].byte..].starts_with(' ') {
                            b += 1;
                            soft = Some(b);
                        }
                    }
                    // A bold/italic/color change often starts a word right at
                    // the margin. Do not put the first letter on the old line
                    // if we can still break at the space in the previous run.
                    let next_word = a == 0
                        && b < last
                        && soft.is_none()
                        && s.starts_with(|c: char| c.is_ascii_alphanumeric())
                        && job.text[..end - source.len()].ends_with(char::is_whitespace);
                    if (b == a || next_word) && row.end() > row.start() {
                        advance(
                            &mut row,
                            &mut rows,
                            index + clusters[a].scalar,
                            style.height(),
                        );
                        continue;
                    }
                    if b < last {
                        b = wrap_end(s, &clusters, a, soft.unwrap_or(b.max(a + 1)))
                    }
                    let mut piece = if a == 0 && b == last {
                        line.take()
                    } else {
                        self.shape(&s[clusters[a].byte..clusters[b].byte], style)
                    };
                    let natural = clusters[b].x - start_x;
                    let used = piece.as_ref().map_or(natural, |l| l.width.into());
                    let scale = if natural > 0. { used / natural } else { 1. };
                    for c in &clusters[a + 1..=b] {
                        row.stops
                            .push((index + c.scalar, row.width + (c.x - start_x) * scale));
                    }
                    row.height = row.height.max(style.height());
                    if let Some(line) = piece.take() {
                        row.parts.push(Fragment {
                            x: row.width,
                            line,
                            format: style,
                        });
                    }
                    row.width += used;
                    a = b;
                    if a < last {
                        advance(
                            &mut row,
                            &mut rows,
                            index + clusters[a].scalar,
                            style.height(),
                        )
                    }
                }
                index += clusters[last].scalar;
            }
        }
        let height = row.y + row.height;
        rows.push(row);
        if settings.justify {
            paragraph::justify(&mut rows, &job.text, width);
        }
        let size = vec2(rows.iter().map(|r| r.width).fold(0., f32::max), height);
        Arc::new(ParagraphLayout {
            text: job.text,
            rows,
            size,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keep_next_word_together_across_a_format_change_at_the_margin() {
        let typesetter = Typesetter::default();
        let plain = TextFormat::default();
        let before = "yang bersifat ";
        let next = "irreversible";
        let width = typesetter
            .plain(
                format!("{before}i"),
                plain.font_id,
                plain.color,
                f32::INFINITY,
            )
            .rows[0]
            .width;
        let mut job = AttributedText {
            width,
            ..Default::default()
        };
        job.append(before, plain);
        job.append(
            next,
            TextFormat {
                italics: true,
                ..plain
            },
        );
        let lines = typesetter.layout_job(job);
        assert_eq!(lines.rows.len(), 2);
        assert_eq!(lines.rows[0].end(), before.len());
        assert_eq!(lines.rows[1].start(), before.len());
        assert_eq!(lines.rows[1].end(), before.len() + next.len());
    }
    #[test]
    fn wrapped_chinese_keeps_punctuation_with_its_neighbour() {
        for (text, ends) in [
            ("发送模型。", &[3, 5][..]),
            ("请选中“好”", &[3, 6][..]),
            ("说明如下。", &[3, 5][..]),
            ("表格中甲）、乙", &[3, 7][..]),
        ] {
            let layout = Typesetter::default().plain(
                text.into(),
                Typeface::proportional(10.),
                Ink::BLACK,
                40.,
            );
            assert_eq!(
                layout.rows.iter().map(Row::end).collect::<Vec<_>>(),
                ends,
                "{text}"
            );
            for i in 0..=text.chars().count() {
                let pos = layout.pos_from_cursor(TextOffset::new(i));
                assert_eq!(layout.cursor_from_pos(pos.left_center().to_vec2()).index, i);
            }
        }
        let narrow =
            Typesetter::default().plain("字。".into(), Typeface::proportional(10.), Ink::BLACK, 1.);
        assert_eq!(narrow.rows.len(), 2);
    }
    #[test]
    fn scalar_offsets_tabs_combining_marks_and_empty_lines() {
        let layout = Typesetter::default().plain(
            "甲a\u{301}\t乙\n\n𠮷".into(),
            Typeface::proportional(14.),
            Ink::BLACK,
            200.,
        );
        assert_eq!(layout.rows.len(), 3);
        for i in [0, 1, 3, 4, 5, 6, 7, 8] {
            let rect = layout.pos_from_cursor(TextOffset::new(i));
            assert_eq!(
                layout.cursor_from_pos(rect.left_center().to_vec2()).index,
                i
            )
        }
    }
    #[test]
    fn wrapped_row_uses_following_line_for_shared_caret_boundary() {
        let layout = Typesetter::default().plain(
            "行内换行".into(),
            Typeface::proportional(14.),
            Ink::BLACK,
            30.,
        );
        assert_eq!(layout.rows.len(), 2);
        assert_eq!(
            layout.pos_from_cursor(TextOffset::new(2)).top(),
            layout.rows[1].y
        );
    }
}
