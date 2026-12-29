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
    /// Offset of the ink relative to the surrounding baseline in logical
    /// pixels, positive down. Keep the paragraph's line spacing unchanged.
    pub baseline_shift: f32,
}
impl Default for TextFormat {
    fn default() -> Self {
        Self {
            font_id: Typeface::default(),
            color: Ink::fixed(0x283334ff),
            italics: false,
            underline: Stroke::NONE,
            strikethrough: Stroke::NONE,
            background: Ink::TRANSPARENT,
            line_height: None,
            baseline_shift: 0.,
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
    pub dy: f32,
    pub line: ShapedLine,
    pub format: TextFormat,
    pub synthetic_bold: bool,
}
pub struct Row {
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub parts: Vec<Fragment>,
    pub(crate) objects: Vec<(usize, f32, Delta)>,
    word_spaces: f32,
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
            objects: vec![],
            word_spaces: 0.,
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
    pub(super) fn at_x(&self, x: f32) -> usize {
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
struct TextRegion {
    lines: Range<usize>,
    rect: Rect,
    cell_column: Option<usize>,
}
#[derive(Default)]
pub struct ParagraphLayout {
    text: String,
    pub rows: Vec<Row>,
    // Each page/column is monotone in y. Logical text order stays unchanged.
    regions: Vec<TextRegion>,
    size: Delta,
}
impl ParagraphLayout {
    /// Append only the caret stops from a visible paragraph. The document
    /// keeps its own text and paints the actual shaped glyphs separately.
    pub(crate) fn map_paragraph(
        &mut self,
        bounds: Rect,
        at: Location,
        paragraph: &Self,
        mut source: impl FnMut(usize) -> usize,
    ) {
        let first = self.rows.len();
        for row in &paragraph.rows {
            self.rows.push(Row {
                y: row.y + at.y,
                width: row.width,
                height: row.height,
                stops: row
                    .stops
                    .iter()
                    .map(|&(i, x)| (source(i), at.x + x))
                    .collect(),
                parts: Vec::new(),
                objects: Vec::new(),
                word_spaces: 0.,
            });
        }
        self.regions.push(TextRegion {
            lines: first..self.rows.len(),
            rect: bounds,
            cell_column: None,
        });
    }

    pub(crate) fn mark_cell_column(&mut self, column: usize) {
        if let Some(region) = self.regions.last_mut() {
            region.cell_column = Some(column);
        }
    }

    pub(crate) fn map_object(&mut self, bounds: Rect, source: Range<usize>) {
        let first = self.rows.len();
        let mut row = Row::new(bounds.top(), source.start, bounds.height());
        row.stops[0].1 = bounds.left();
        if !source.is_empty() {
            row.stops.push((source.end, bounds.right()));
        }
        self.rows.push(row);
        self.regions.push(TextRegion {
            lines: first..first + 1,
            rect: bounds,
            cell_column: None,
        });
    }

    pub(crate) fn keep_terminal_break_on_page(&mut self) {
        if self.rows.len() > 1
            && self
                .rows
                .last()
                .is_some_and(|r| r.end() == r.start() && r.objects.is_empty())
        {
            self.size.y = self.rows.pop().unwrap().y;
        }
    }
    /// Retain one editable selection even when a paragraph crosses paper edges.
    /// The text field uses these same row coordinates for painting and IME hits.
    pub(crate) fn position_rows(
        &mut self,
        starts: &[(usize, Delta)],
        width: f32,
        align: Align,
        baseline: Option<f32>,
    ) {
        let mut shift = Delta::ZERO;
        let mut starts = starts.iter().peekable();
        let mut extent = Delta::ZERO;
        for (index, row) in self.rows.iter_mut().enumerate() {
            if let Some((_, offset)) = starts.next_if(|(n, _)| *n == index) {
                shift = *offset - vec2(0., row.y);
                self.regions.push(TextRegion {
                    lines: index..index,
                    rect: Rect::from_min_size(Location::ZERO + *offset, vec2(width, 0.)),
                    cell_column: None,
                });
            }
            row.y += shift.y;
            let measure = if let Some(region) = self.regions.last_mut() {
                region.lines.end = index + 1;
                region.rect.max.y = row.y + row.height;
                extent = extent.max(region.rect.max.to_vec2());
                width
            } else {
                self.size.x
            };
            if let Some(b) = baseline
                && row.objects.is_empty()
            {
                for part in &mut row.parts {
                    // GPUI centres the font ascent + descent in the line box.
                    part.dy = b + part.format.baseline_shift
                        - (row.height + f32::from(part.line.ascent) - f32::from(part.line.descent))
                            * 0.5;
                }
            }
            let dx = shift.x + align.offset((measure - row.width).max(0.));
            if dx > 0. {
                row.objects.iter_mut().for_each(|o| o.1 += dx);
                row.parts.iter_mut().for_each(|p| p.x += dx);
                row.stops.iter_mut().for_each(|p| p.1 += dx);
                row.width += dx;
            }
        }
        if !self.regions.is_empty() {
            self.size = extent;
        }
    }
    pub(crate) fn visible_rows(&self, top: f32, bottom: f32) -> impl Iterator<Item = &Row> {
        self.regions
            .iter()
            .map(|region| &self.rows[region.lines.clone()])
            .chain(self.regions.is_empty().then_some(&self.rows[..]))
            .flat_map(move |rows| {
                let first = rows.partition_point(|row| row.y + row.height < top);
                rows[first..].iter().take_while(move |r| r.y <= bottom)
            })
    }
    pub(super) fn hit_test(&self, origin: Location) -> Option<super::HitTest> {
        if self.regions.is_empty() {
            return None;
        }
        let rects: Vec<_> = self
            .regions
            .iter()
            .map(|r| r.rect.translate(origin.to_vec2()))
            .collect();
        Some(std::rc::Rc::new(move |at| {
            rects.iter().any(|r| r.contains(at))
        }))
    }
    pub(super) fn column_x(&self, row: usize) -> f32 {
        let i = self.regions.partition_point(|r| r.lines.end <= row);
        self.regions.get(i).map_or(0., |r| r.rect.left())
    }
    /// Wrapped lines within a cell are consecutive. On leaving the cell,
    /// Up/Down should reach the same column in the adjacent table row.
    pub(super) fn vertical_neighbor(&self, row: usize, down: bool) -> Option<usize> {
        let mut next = if down { row + 1 } else { row.checked_sub(1)? };
        let i = self.regions.partition_point(|r| r.lines.end <= row);
        if let Some(region) = self.regions.get(i)
            && let Some(column) = region.cell_column
            && !region.lines.contains(&next)
        {
            let matches = |r: &&TextRegion| r.cell_column.is_none_or(|c| c == column);
            next = if down {
                self.regions[i + 1..].iter().find(matches)?.lines.start
            } else {
                self.regions[..i]
                    .iter()
                    .rev()
                    .find(matches)?
                    .lines
                    .end
                    .checked_sub(1)?
            };
        }
        (next < self.rows.len()).then_some(next)
    }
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
        let at = Location::ZERO + delta;
        let rows = self
            .regions
            .iter()
            .min_by(|a, b| {
                a.rect
                    .distance_sq_to_pos(at)
                    .total_cmp(&b.rect.distance_sq_to_pos(at))
            })
            .map_or(&self.rows[..], |block| &self.rows[block.lines.clone()]);
        let n = rows
            .partition_point(|r| r.y + r.height <= delta.y)
            .min(rows.len() - 1);
        TextOffset::new(rows[n].at_x(delta.x))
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
    fn families(&self) -> Option<&'static std::collections::HashMap<String, String>> {
        use std::{collections::HashMap, sync::OnceLock};
        static FAMILIES: OnceLock<HashMap<String, String>> = OnceLock::new();
        let ts = self.0.as_ref()?;
        Some(FAMILIES.get_or_init(|| {
            ts.all_font_names()
                .into_iter()
                .map(|n| (n.to_lowercase(), n))
                .collect()
        }))
    }

    /// Ask for an exact installed family, without the display substitutions below.
    pub fn installed_family(&self, requested: &str) -> Option<&'static str> {
        self.families()?
            .get(&requested.trim().to_lowercase())
            .map(String::as_str)
    }

    pub fn installed_families(&self) -> impl Iterator<Item = &'static str> {
        self.families()
            .into_iter()
            .flat_map(|names| names.values().map(String::as_str))
    }

    pub fn family(&self, requested: &str) -> Option<&'static str> {
        let families = self.families()?;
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
    fn fragment(&self, line: ShapedLine, format: TextFormat, x: f32) -> Fragment {
        // Several CJK families have just a regular face. GPUI returns that
        // same face for a bold request. Thicken the ink without changing the
        // measured advances, caret stops, or the original document font.
        let synthetic_bold = format.font_id.bold
            && format.font_id.family.is_some()
            && self.0.as_ref().is_some_and(|ts| {
                let mut face = format.run(0).font;
                let bold = ts.resolve_font(&face);
                face.weight = gpui::FontWeight::NORMAL;
                ts.resolve_font(&face) == bold
            });
        Fragment {
            x,
            dy: format.baseline_shift,
            line,
            format,
            synthetic_bold,
        }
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
                    } else if style.font_id.mono || style.font_id.family == Some("Courier New") {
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
        let compress = settings.justify
            && settings.hanging_spaces
            && settings.cuts.is_empty()
            && settings.inline.is_empty()
            && !job.text.contains('\t');
        let initial = job.spans.first().map_or(19., |s| s.1.height());
        let mut row = settings.row(true, width, 0., 0, initial);
        let mut first = 0;
        let mut index = 0;
        let advance = |row: &mut Row, rows: &mut Vec<Row>, at: usize, h: f32| {
            let next = settings.row(false, width, row.y + row.height, at, h);
            rows.push(std::mem::replace(row, next));
        };
        let mut inline = settings.inline.iter().enumerate().peekable();
        for (end, style) in job.spans {
            while let Some((i, &(_, size))) = inline.next_if(|(_, (at, _))| *at <= index) {
                let size = size * (width / size.x.max(1.)).min(1.);
                if row.width + size.x > width + 0.01
                    && (row.end() > row.start() || !row.objects.is_empty())
                {
                    advance(&mut row, &mut rows, index, style.height());
                }
                row.objects.push((i, row.width, size));
                row.width += size.x;
                row.height = row.height.max(size.y);
                row.stops.last_mut().unwrap().1 = row.width;
            }
            let source = &job.text[first..end];
            first = end;
            if settings.tab_interval > 0. && source == "\t" {
                index += 1;
                if let Some(tab) = settings.word_tabs.iter().find(|t| t.pos > row.width + 0.01) {
                    let measure = |s: &str| {
                        let shape = self.shape(s, style);
                        shape.as_ref().map_or_else(
                            || self.clusters(s, style, None).last().map_or(0., |c| c.x),
                            |l| f32::from(l.width),
                        )
                    };
                    let tail = job.text[end..]
                        .split(['\t', '\r', '\n'])
                        .next()
                        .unwrap_or_default();
                    let width_after = if tail.len() < 8192 && tab.align != qingban::Align::Left {
                        measure(tail)
                    } else {
                        0.
                    };
                    let to = tab.target(width_after).min(width).max(row.width);
                    if let Some(leader) = tab.leader {
                        let unit = leader.to_string();
                        let n = ((to - row.width) / measure(&unit).max(0.5)).floor() as usize;
                        if n > 0
                            && let Some(line) = self.shape(&unit.repeat(n.min(4096)), style)
                        {
                            row.parts.push(self.fragment(line, style, row.width));
                        }
                    }
                    row.width = to;
                    row.stops.push((index, to));
                } else {
                    settings.tab(&mut row, index, width);
                }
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
                    let (pen, limit, slot) =
                        settings.cuts.slot(row.width, row.y, width, row.height);
                    if pen >= limit && !settings.cuts.is_empty() {
                        advance(
                            &mut row,
                            &mut rows,
                            index + clusters[a].scalar,
                            style.height(),
                        );
                        continue;
                    }
                    if pen > row.width {
                        row.width = pen;
                        row.stops.last_mut().unwrap().1 = pen;
                    }
                    let start_x = clusters[a].x;
                    let mut b = a;
                    let mut soft = None;
                    while b < last && row.width + clusters[b + 1].x - start_x <= limit + 0.01 {
                        if clusters[b].soft_break {
                            soft = Some(b + 1)
                        }
                        b += 1;
                    }
                    if compress
                        && a == 0
                        && b < last
                        && s.ends_with(' ')
                        && last > 1
                        && row.width + clusters[last - 1].x
                            <= limit
                                + row.word_spaces * qingban::office::word::MAX_SPACE_SHRINK
                                + 0.01
                    {
                        b = last;
                    }
                    // A word that fits at the margin is still on this row
                    // when only its trailing space goes beyond the measure.
                    if (settings.justify || settings.hanging_spaces) && b > a {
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
                    if (b == a || next_word)
                        && let Some(x) = slot
                    {
                        row.width = x;
                        row.stops.last_mut().unwrap().1 = x;
                        continue;
                    }
                    if (b == a || next_word) && (row.end() > row.start() || !row.objects.is_empty())
                    {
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
                        row.parts.push(self.fragment(line, style, row.width));
                    }
                    if compress && b == last && b > a + 1 && s.ends_with(' ') {
                        row.word_spaces += (clusters[b].x - clusters[b - 1].x).max(0.);
                    }
                    row.width += used;
                    a = b;
                    if a < last {
                        if let Some(x) = slot {
                            row.width = x;
                            row.stops.last_mut().unwrap().1 = x;
                            continue;
                        }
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
        if settings.justify && settings.cuts.is_empty() {
            paragraph::justify(&mut rows, &job.text, width);
        }
        let size = vec2(rows.iter().map(|r| r.width).fold(0., f32::max), height);
        Arc::new(ParagraphLayout {
            text: job.text,
            regions: vec![],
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
