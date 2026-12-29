//! Flow paragraphs and tables into printable lines. The writer measures the same
//! fonts that it draws. Each page stores vector instructions, not a bitmap.
use super::*;
use crate::{
    Picture,
    office::word::{
        Drawing, Exclusions, Graphic, ListState, NoteArea, Pagination, ParagraphMeasure,
        PlacedImage, TableRow,
    },
};
use anyhow::Context;
use std::collections::{HashMap, VecDeque};
use unicode_segmentation::UnicodeSegmentation;

mod diagram;
mod markdown;
mod markdown_table;
mod rounded;
pub(super) use markdown::markdown;

const MAX_LAYOUT_PAGES: usize = 50_000;

#[derive(Default)]
pub(super) struct Document(pub Vec<Vec<Placed>>, Vec<usize>);
#[derive(Clone)]
pub(super) struct Placed {
    rect: [f32; 4],
    content: Ink,
}
#[derive(Clone)]
enum Ink {
    Text(String, Style, Option<f32>),
    Picture(Picture),
    Drawing(Drawing),
    Diagram(Arc<crate::markdown::diagram::mc::Scene>),
    MarkdownGrid(Box<markdown_table::Grid>),
    BlockBorder(markdown::Border),
    Fill(u32),
}
impl Document {
    pub fn append(&mut self, other: Self) -> Result<()> {
        let base = self.0.len();
        ensure!(
            base + other.0.len() <= MAX_LAYOUT_PAGES,
            "文档页数超过排版上限"
        );
        self.1
            .extend(other.1.into_iter().map(|page| base.saturating_add(page)));
        self.0.extend(other.0);
        Ok(())
    }
    pub fn page_for(&self, paragraph: usize) -> usize {
        self.1.get(paragraph).copied().unwrap_or(0)
    }
    pub fn draw(
        &self,
        page: usize,
        out: &mut Writer,
        borders: MarkdownBorders,
        stop: &AtomicBool,
    ) -> Result<()> {
        for item in &self.0[page] {
            check(stop)?;
            match &item.content {
                Ink::Text(text, style, baseline) => out.line_at(text, item.rect, *style, *baseline),
                Ink::Picture(pic) => out.picture(&pic.bytes, item.rect),
                Ink::Diagram(scene) => diagram::draw(out, scene, item.rect, stop)?,
                Ink::MarkdownGrid(grid) => grid.draw(out, item.rect),
                Ink::BlockBorder(kind) => kind.draw(out, item.rect, borders),
                Ink::Drawing(d) => match &d.content {
                    Graphic::Reference(note) => out.line(&note.label, item.rect, note.marker),
                    Graphic::Image(pic) => out.picture(&pic.bytes, item.rect),
                    Graphic::Chart(obj) | Graphic::SmartArt(obj) => {
                        slides::draw_embedded(out, obj, item.rect, item.rect)
                    }
                    Graphic::Equation(s) => {
                        slides::draw_slide(out, s, item.rect, item.rect[2] / d.size[0])
                    }
                },
                Ink::Fill(color) => out.geom(0, item.rect, *color),
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct Line {
    height: f32,
    pieces: Vec<Placed>,
    page_break: bool,
}
impl Line {
    fn put(self, page: &mut Vec<Placed>, x: f32, y: f32) {
        for mut p in self.pieces {
            p.rect[0] += x;
            p.rect[1] += y;
            page.push(p)
        }
    }
}

struct Metrics {
    font: Writer,
    cache: HashMap<(String, u32, u8, Option<&'static str>), f32>,
}
impl Metrics {
    fn width(&mut self, text: &str, mut st: Style) -> f32 {
        st.size = st.effects.script.metrics(st.size).0;
        if text.len() > 24 {
            return self.font.advance(text, st);
        }
        let traits = st.bold as u8 + 2 * st.italic as u8;
        let key = (text.to_owned(), st.size.to_bits(), traits, st.font);
        if let Some(&w) = self.cache.get(&key) {
            return w;
        }
        let w = self.font.advance(text, st);
        if self.cache.len() < 8192 {
            self.cache.insert(key, w);
        }
        w
    }
}

struct Part {
    drawing: Option<usize>,
    text: String,
    style: Style,
    width: f32,
}
struct Wrapper<'a> {
    p: &'a Paragraph,
    indent: f32,
    first: f32,
    width: f32,
    marker: String,
    parts: Vec<Part>,
    used: f32,
    max_size: f32,
    lines: Vec<Line>,
    new_page: bool,
    justify: bool,
    y: f32,
    cuts: Exclusions,
}

fn alignment(align: Align, space: f32) -> f32 {
    match align {
        Align::Left => 0.,
        Align::Center => space * 0.5,
        Align::Right => space,
    }
    .max(0.)
}
impl Wrapper<'_> {
    fn skip_to(&mut self, x: f32, style: Style) {
        let width = x - self.first - self.used;
        if width > 0. {
            self.parts.push(Part {
                drawing: None,
                text: String::new(),
                style,
                width,
            });
            self.used += width;
        }
    }
    fn finish(&mut self) {
        let align = self.p.inline_alignment();
        let mut x =
            self.indent + self.first + alignment(align, self.width - self.first - self.used);
        self.first = 0.;
        let size = if self.max_size > 0. {
            self.max_size
        } else {
            self.p.style.size
        };
        let picture_height = |i: usize, width: f32| {
            let [w, h] = self.p.drawings[i].size;
            width * h / w
        };
        let height = self
            .parts
            .iter()
            .filter_map(|part| part.drawing.map(|i| picture_height(i, part.width)))
            .fold(self.p.line_height(size), f32::max);
        let bottom = self
            .parts
            .iter()
            .filter_map(|p| p.drawing)
            .any(|i| self.p.drawings[i].on_baseline());
        let baseline = if bottom {
            Some((height - size * 0.2).max(size * 0.9))
        } else if self.parts.iter().any(|p| p.drawing.is_some()) {
            None
        } else {
            self.p.grid_baseline(size)
        };
        let mut pieces = Vec::with_capacity(self.parts.len() + 1);
        if !self.marker.is_empty() {
            let style = Style {
                align: self.p.marker_align(),
                ..self.p.style
            };
            let x = if style.align == Align::Right {
                0.
            } else {
                self.p.indent.min(self.indent)
            };
            pieces.push(Placed {
                rect: [x, 0., (self.indent - x - 2.).max(1.), height],
                content: Ink::Text(std::mem::take(&mut self.marker), style, baseline),
            });
        }
        for part in self.parts.drain(..) {
            if let Some(i) = part.drawing {
                let h = picture_height(i, part.width);
                pieces.push(Placed {
                    rect: [
                        x,
                        (height - h)
                            * if matches!(self.p.drawings[i].content, Graphic::Reference(_)) {
                                0.
                            } else if bottom {
                                1.
                            } else {
                                0.5
                            },
                        part.width,
                        h,
                    ],
                    content: Ink::Drawing(self.p.drawings[i].clone()),
                });
                x += part.width;
                continue;
            }
            if part.text.is_empty() {
                x += part.width;
                continue;
            }
            // Scripts shrink individual glyphs, never the containing line.
            // Use the same nominal line metrics for editing, PDF and printing.
            let source_size = part.style.size;
            let effects = part.style.effects;
            let (drawn, shift) = effects.script.metrics(source_size);
            let style = Style {
                align: Align::Left,
                size: drawn,
                ..part.style
            };
            let top = (size - source_size).max(0.) + (height - size * 1.26).max(0.) * 0.35;
            let origin = baseline.unwrap_or(top + source_size) + shift;
            let baseline = if shift == 0. {
                baseline
            } else {
                Some(origin.max(0.))
            };
            let dy = if baseline.is_some() { 0. } else { top };
            let remaining = (self.width + self.indent - x).max(0.1);
            let w = (part.width + drawn * 0.22).min(remaining);
            let run_width = part.width.min(remaining);
            if let Some(color) = effects.highlight.rgb() {
                let y = (origin - drawn).max(0.);
                let h = (origin + drawn * 0.25).min(height) - y;
                if h > 0. {
                    pieces.push(Placed {
                        rect: [x, y, run_width, h],
                        content: Ink::Fill(color),
                    });
                }
            }
            pieces.push(Placed {
                rect: [x, dy, w.max(0.1), height - dy],
                content: Ink::Text(part.text, style, baseline),
            });
            let lines: &[f32] = match effects.strike {
                crate::Strike::None => &[],
                crate::Strike::Single => &[0.33],
                crate::Strike::Double => &[0.27, 0.4],
            };
            for delta in lines {
                let y = origin - drawn * delta;
                if (0.0..height).contains(&y) {
                    pieces.push(Placed {
                        rect: [x, y, run_width, (drawn * 0.055).max(0.45).min(height - y)],
                        content: Ink::Fill(style.color),
                    });
                }
            }
            x += part.width;
        }
        self.lines.push(Line {
            height,
            pieces,
            page_break: std::mem::take(&mut self.new_page),
        });
        self.y += height;
        self.used = 0.;
        self.max_size = 0.;
    }
    /// Only soft-wrapped lines change spacing. Keep the last line and explicit breaks
    /// intact, and distribute extra advance between words, never in glyphs.
    fn soft_break(&mut self, metrics: &mut Metrics) {
        if self.justify && self.parts.iter().all(|p| p.drawing.is_none()) {
            let mut parts = Vec::new();
            let mut gaps = Vec::new();
            let mut word = false;
            let mut space = false;
            let mut width = 0.;
            for p in &self.parts {
                let mut start = 0;
                for (at, c) in p.text.char_indices() {
                    if !c.is_whitespace() {
                        if space && word {
                            if start != at {
                                parts.push((&p.text[start..at], p.style));
                                start = at;
                            }
                            gaps.push(parts.len());
                        }
                        word = true;
                    }
                    space = c == ' ';
                }
                parts.push((&p.text[start..], p.style));
            }
            if !gaps.is_empty() {
                let mut next = Vec::with_capacity(parts.len());
                let mut trim = true;
                for (text, style) in parts.into_iter().rev() {
                    let text = if trim {
                        text.trim_end_matches(' ')
                    } else {
                        text
                    };
                    trim &= text.is_empty();
                    let advance = metrics.width(text, style);
                    width += advance;
                    next.push(Part {
                        drawing: None,
                        text: text.into(),
                        style,
                        width: advance,
                    });
                }
                let slack = self.width - self.first - width;
                if slack.abs() > 0.001 {
                    next.reverse();
                    let extra = slack / gaps.len() as f32;
                    for gap in gaps {
                        next[gap - 1].width += extra;
                    }
                    self.parts = next;
                    self.used = self.width - self.first;
                }
            }
        }
        self.finish();
    }
    fn tab(&mut self, metrics: &mut Metrics, following: &str, style: Style) {
        let pen = self.indent + self.first + self.used;
        let mut leader = None;
        let stop = if let Some(tab) = self.p.tabs.iter().find(|t| t.pos > pen + 0.01) {
            let suffix = following
                .split(['\t', '\n', '\r'])
                .next()
                .unwrap_or_default();
            let measure = if tab.align != Align::Left && suffix.len() < 8192 {
                metrics.width(suffix, style)
            } else {
                0.
            };
            leader = tab.leader;
            tab.target(measure)
        } else {
            let interval = self.p.tab_interval();
            ((pen / interval).floor() + 1.) * interval
        };
        let width = (stop.min(self.indent + self.width) - pen).max(0.);
        let text = if let Some(c) = leader {
            let s = c.to_string();
            let unit = metrics.width(&s, style).max(0.5);
            s.repeat(((width / unit).floor() as usize).min(4096))
        } else {
            String::new()
        };
        self.parts.push(Part {
            drawing: None,
            text,
            width,
            style,
        });
        self.used += width;
    }
    /// A punctuation mark has a different advance when drawn in isolation.
    /// Measure each actual line fragment, including contextual shaping, before
    /// committing it. Keep closing punctuation with the preceding word.
    fn span(
        &mut self,
        metrics: &mut Metrics,
        source: &str,
        style: Style,
        stop: &AtomicBool,
    ) -> Result<()> {
        if source.is_empty() {
            return Ok(());
        }
        let text = source;
        let mut ends = Vec::new();
        for (idx, (i, token)) in text.split_word_bound_indices().enumerate() {
            if idx % 512 == 0 {
                check(stop)?
            }
            if i > 0
                && !token
                    .starts_with(|c: char| "。，、？！：；）》〉】」』’”％,.:;!?)%]".contains(c))
                && !text[..i].ends_with(|c: char| "（《〈【「『‘“([".contains(c))
            {
                ends.push(i)
            }
        }
        ends.push(text.len());
        let mut start = 0;
        let mut next = 0;
        while start < text.len() {
            check(stop)?;
            let (pen, end_x, next_slot) = self.cuts.slot(
                self.first + self.used,
                self.y,
                self.width,
                self.p.line_height(style.size),
            );
            let room = end_x - pen;
            if room <= 0.001 && !self.cuts.is_empty() {
                self.finish();
                continue;
            }
            self.skip_to(pen, style);
            // Only consider a bounded prefix at each step, even for a
            // paragraph containing millions of characters or a single URL.
            let limit =
                start + ((self.width / style.size.max(1.) * 6.).ceil() as usize + 64).min(8192);
            let upper = next + ends[next..].partition_point(|&end| end <= limit);
            let fit = |metrics: &mut Metrics, candidates: &[usize]| {
                let mut result = None;
                let (mut lo, mut hi) = (0, candidates.len());
                while lo < hi {
                    let j = if lo == 0 && hi == candidates.len() {
                        hi - 1
                    } else {
                        (lo + hi) / 2
                    };
                    let end = candidates[j];
                    let fragment = &text[start..end];
                    let w = metrics.width(fragment, style);
                    // A justified line may take one more complete word by
                    // reducing inter-word spaces. Do not scale the glyphs.
                    let shrink = if self.justify
                        && w > room
                        && text.as_bytes().get(end) == Some(&b' ')
                        && self.parts.iter().all(|part| part.drawing.is_none())
                    {
                        let spaces = fragment
                            .split(' ')
                            .filter(|s| !s.is_empty())
                            .count()
                            .saturating_sub(1);
                        spaces as f32
                            * metrics.width(" ", style)
                            * crate::office::word::MAX_SPACE_SHRINK
                    } else {
                        0.
                    };
                    if w <= room + shrink + 0.001 {
                        result = Some((end, w));
                        lo = j + 1;
                    } else {
                        hi = j
                    }
                }
                result
            };
            let (mut end, width) = if let Some(fitted) = fit(metrics, &ends[next..upper]) {
                fitted
            } else if let Some(x) = next_slot {
                self.skip_to(x, style);
                continue;
            } else if !self.parts.is_empty() {
                self.soft_break(metrics);
                continue;
            } else {
                let glyphs = text[start..ends[next]]
                    .grapheme_indices(true)
                    .map(|(i, g)| start + i + g.len())
                    .take_while(|&n| n <= limit)
                    .collect::<Vec<_>>();
                fit(metrics, &glyphs)
                    .ok_or_else(|| anyhow::anyhow!("文字宽于可打印区域，请更换纸张或减小边距"))?
            };
            // Spaces at an automatic line break remain on that line in
            // Word, even when their advance extends past the right margin.
            if end < text.len() && text.as_bytes()[end] == b' ' {
                end = text.len() - text[end..].trim_start_matches(' ').len();
            }
            self.parts.push(Part {
                drawing: None,
                text: text[start..end].to_owned(),
                style,
                width,
            });
            self.used += width;
            self.max_size = self.max_size.max(style.size);
            start = end;
            next += ends[next..].partition_point(|&n| n <= end);
            if end < text.len() {
                if let Some(x) = next_slot {
                    self.skip_to(x, style)
                } else {
                    self.soft_break(metrics)
                }
            }
        }
        Ok(())
    }
}

fn wrap(
    p: &Paragraph,
    marker: String,
    width: f32,
    room: f32,
    cuts: Exclusions,
    metrics: &mut Metrics,
    stop: &AtomicBool,
) -> Result<Vec<Line>> {
    let indent = p.inset().clamp(0., (width - 20.).max(0.));
    let available = (width - indent - p.right_indent()).max(1.);
    let mut b = Wrapper {
        p,
        indent,
        first: p.first_indent().clamp(-indent, (available - 1.).max(0.)),
        width: available,
        marker,
        parts: vec![],
        used: 0.,
        max_size: 0.,
        lines: Vec::new(),
        new_page: false,
        justify: p.justified() && cuts.is_empty() && !p.text.contains('\t'),
        y: 0.,
        cuts,
    };
    for pic in p.block_images() {
        let k = (b.width / pic.width).min(room / pic.height).min(1.);
        let (w, h) = (k * pic.width, k * pic.height);
        let x = indent + alignment(p.style.align, b.width - w);
        b.lines.push(Line {
            height: h,
            pieces: vec![Placed {
                rect: [x, 0., w, h],
                content: Ink::Picture(pic.clone()),
            }],
            page_break: false,
        });
    }
    let mut start = 0;
    let full = p.text.as_str();
    let mut rest = full;
    let break_after = p.break_after();
    let mut objects = p.drawings.iter().enumerate().peekable();
    loop {
        check(stop)?;
        let style = p.style_at(start);
        while let Some((i, d)) = objects.next_if(|(_, d)| d.at <= start || rest.is_empty()) {
            let [w, h] = d.size;
            let width = w * (b.width / w).min(room / h).min(1.);
            if b.used + width > b.width - b.first + 0.01 && !b.parts.is_empty() {
                b.finish();
            }
            b.parts.push(Part {
                drawing: Some(i),
                width,
                style,
                text: String::new(),
            });
            b.used += width;
        }
        if rest.is_empty() {
            break;
        }
        let end_run = p
            .runs
            .get(p.runs.partition_point(|r| r.end <= start))
            .map_or(usize::MAX, |r| r.end);
        let end = objects.peek().map_or(end_run, |(_, d)| d.at.min(end_run));
        let bytes = if end == usize::MAX {
            rest.len()
        } else {
            rest.char_indices()
                .nth(end - start)
                .map_or(rest.len(), |(i, _)| i)
        };
        let (part, next) = rest.split_at(bytes);
        rest = next;
        let mut plain = 0;
        let mut cr = false;
        for (i, c) in part.char_indices() {
            if c == '\t' {
                b.span(metrics, &part[plain..i], style, stop)?;
                let next = full.len() - rest.len() - part.len() + i + 1;
                b.tab(metrics, &full[next..], p.style_at(start + 1));
                plain = i + 1;
            } else if matches!(c, '\r' | '\n' | '\u{c}') {
                b.span(metrics, &part[plain..i], style, stop)?;
                if !(cr && c == '\n') {
                    let page_mark = p.page_break_at(start + 1);
                    let page = c == '\u{c}' || page_mark;
                    if !page || !b.parts.is_empty() || page_mark {
                        b.finish()
                    }
                    if page {
                        b.new_page = true
                    }
                }
                plain = i + c.len_utf8();
            }
            cr = c == '\r';
            start += 1;
        }
        b.span(metrics, &part[plain..], style, stop)?;
    }
    if !break_after
        && (!b.parts.is_empty()
            || !b.marker.is_empty()
            || p.block_images().is_empty()
            || b.new_page)
    {
        b.finish()
    }
    ensure!(
        b.lines.iter().all(|l| l.height <= room + 0.01),
        "文字大于可打印高度，请减小字号或调整页边距"
    );
    Ok(b.lines)
}

struct Flow<'a> {
    pagination: Pagination,
    f: Frame,
    column: usize,
    columns: usize,
    stride: f32,
    y: f32,
    doc: Document,
    numbering: &'a mut ListState,
    floating: Vec<PlacedImage>,
    page_layout: Option<&'a PageLayout>,
    notes: NoteArea,
    overflow: NoteArea,
    metrics: Metrics,
    figures: HashMap<usize, Line>,
    headings: Vec<Placed>,
    heading_height: f32,
}

impl Flow<'_> {
    fn page(&mut self) -> &mut Vec<Placed> {
        self.doc.0.last_mut().unwrap()
    }
    fn space(&self) -> f32 {
        self.f.y + self.f.h - self.y
    }
    fn emit_notes(&mut self, area: NoteArea, y: f32) {
        for item in area.items(self.f.x, y, self.f.w) {
            let content = match item.content {
                PageContent::Text(s, st) => Ink::Text(s, st, None),
                PageContent::Rule(c) => Ink::Fill(c),
                PageContent::Image(pic) => Ink::Picture(pic),
            };
            self.page().push(Placed {
                rect: item.rect,
                content,
            });
        }
    }
    fn flush_notes(&mut self) {
        if self.notes.is_empty() {
            return;
        }
        let area = std::mem::take(&mut self.notes);
        let height = area.height();
        self.emit_notes(area, self.f.y + self.f.h);
        self.f.h += height;
    }
    fn reserve_notes(&mut self, area: NoteArea, needed: f32) {
        if area.is_empty() {
            return;
        }
        self.overflow.append(area);
        let part = self.overflow.take(self.space() - needed);
        let h = self.notes.height();
        self.notes.append(part);
        self.f.h -= self.notes.height() - h;
    }
    fn finish_notes(&mut self, mut end: NoteArea, stop: &AtomicBool) -> Result<()> {
        while !self.overflow.is_empty() {
            check(stop)?;
            self.next(true)?;
            let part = self.overflow.take(self.f.h);
            ensure!(!part.is_empty(), "脚注超出可打印区域");
            self.emit_notes(part, self.f.y);
            self.y = self.f.y + self.f.h;
        }
        while !end.is_empty() {
            check(stop)?;
            let part = end.take(self.space());
            if part.is_empty() {
                ensure!(
                    self.y > self.f.y || !self.notes.is_empty(),
                    "尾注超出可打印区域"
                );
                self.next(false)?;
                continue;
            }
            let height = part.height();
            self.emit_notes(part, self.y);
            self.y += height;
        }
        self.flush_notes();
        Ok(())
    }
    fn next(&mut self, page_break: bool) -> Result<()> {
        self.flush_notes();
        if self.y <= self.f.y + 0.001
            && self.column == 0
            && self.doc.0.last().is_some_and(Vec::is_empty)
        {
            return Ok(());
        }
        if !page_break && self.column + 1 < self.columns {
            self.f.x += self.stride;
            self.column += 1;
            self.y = self.f.y;
            return Ok(());
        }
        self.f.x -= self.column as f32 * self.stride;
        self.column = 0;
        ensure!(self.doc.0.len() < MAX_LAYOUT_PAGES, "文档页数超过排版上限");
        self.doc.0.push(vec![]);
        self.floating.clear();
        self.y = self.f.y;
        Ok(())
    }
    fn paragraph(&mut self, all: &[Paragraph], i: usize, stop: &AtomicBool) -> Result<()> {
        let p = &all[i];
        let (before, after) = Paragraph::spacing_at(all, i);
        if p.page_break {
            self.next(true)?;
        }
        let marker = self.numbering.advance(p);
        let prepare = |flow: &mut Self| -> Result<_> {
            if let Some(line) = flow.figures.remove(&i) {
                return Ok((Vec::new(), false, vec![line]));
            }
            let (images, cuts) = p.anchors_on_page(
                &flow.floating,
                [flow.f.x, flow.f.y, flow.f.w],
                flow.y + before,
                flow.page_layout,
            );
            let has_cuts = !cuts.is_empty();
            let lines = wrap(
                p,
                marker.clone(),
                flow.f.w,
                flow.f.h,
                cuts,
                &mut flow.metrics,
                stop,
            )?;
            Ok((images, has_cuts, lines))
        };
        let (mut added, has_cuts, mut lines) = prepare(self)?;
        let notes = NoteArea::collect(std::slice::from_ref(p), self.f.w, false);
        let note_height = notes.height().min(self.f.h * 0.6);
        let start = self.pagination.required(
            all,
            i,
            [self.f.w, self.f.h - note_height],
            ParagraphMeasure::read(lines.iter().map(|l| (l.height, l.page_break))),
            |j, width| {
                if let Some(line) = self.figures.get(&j) {
                    return Some(ParagraphMeasure::read([(line.height, false)]));
                }
                let preview = wrap(
                    &all[j],
                    String::new(),
                    width,
                    self.f.h,
                    Exclusions::default(),
                    &mut self.metrics,
                    stop,
                )
                .ok()?;
                Some(ParagraphMeasure::read(
                    preview.iter().map(|l| (l.height, l.page_break)),
                ))
            },
        );
        if start > 0. && self.space() + 0.01 < start + note_height {
            self.next(false)?;
            if has_cuts || !added.is_empty() || !self.floating.is_empty() {
                (added, _, lines) = prepare(self)?;
            }
        }
        self.reserve_notes(notes, before + lines[0].height);
        for image in added {
            self.page().push(Placed {
                rect: image.rect,
                content: Ink::Picture(image.pic.clone()),
            });
            self.floating.push(image);
        }
        if self.space() >= before + lines[0].height {
            self.y += before;
        }
        let mut lines = lines.into_iter().peekable();
        let mut first = true;
        while let Some(line) = lines.next() {
            let remaining = self.space();
            let orphan = p.widow_control()
                && lines.len() == 1
                && lines.peek().is_some_and(|l| {
                    !l.page_break
                        && Pagination::move_pair(remaining, self.f.h, line.height, l.height)
                });
            if line.page_break || line.height > remaining + 0.01 || orphan {
                self.next(line.page_break)?
            }
            if first {
                self.doc.1[i] = self.doc.0.len() - 1;
                first = false;
            }
            let (x, y) = (self.f.x, self.y);
            self.y += line.height;
            line.put(self.page(), x, y);
        }
        self.y += after;
        if p.break_after() {
            self.next(true)?;
        }
        Ok(())
    }
    fn table_page(&mut self, required: f32) -> Result<()> {
        self.next(false)?;
        if self.heading_height + required <= self.f.h + 0.01 {
            let page = self.doc.0.last_mut().unwrap();
            let x = self.f.x;
            page.extend(self.headings.iter().cloned().map(|mut part| {
                part.rect[0] += x;
                part
            }));
            self.y += self.heading_height;
        }
        Ok(())
    }
    fn table_row(
        &mut self,
        row: &[Paragraph],
        offset: usize,
        layout: TableRow,
        mut table: Option<&mut markdown_table::Cursor>,
        stop: &AtomicBool,
    ) -> Result<()> {
        let cols = layout.columns.len();
        ensure!(cols > 0 && cols <= 1024, "文档表格列数超出范围");
        let mut cells = Vec::with_capacity(cols);
        cells.resize_with(cols, VecDeque::new);
        for (index, p) in row.iter().enumerate() {
            let col = p.cell.unwrap().col;
            let column = layout.columns.get(col).context("表格列索引无效")?;
            let mut lines = wrap(
                p,
                self.numbering.advance(p),
                column.inner_width(),
                self.f.h - column.padding[0] - column.padding[2],
                Exclusions::default(),
                &mut self.metrics,
                stop,
            )?;
            let (before, after) = Paragraph::spacing_at(row, index);
            if let Some(start) = lines.first_mut() {
                start.page_break |= p.page_break;
                for part in &mut start.pieces {
                    part.rect[1] += before;
                }
                start.height += before;
            }
            if let Some(end) = lines.last_mut() {
                end.height += after;
            }
            cells[col].extend(lines.into_iter().map(|line| (offset + index, line)));
        }
        let mut first = true;
        while cells.iter().any(|c| !c.is_empty()) {
            check(stop)?;
            let full = if self.heading_height < self.f.h {
                self.f.h - self.heading_height
            } else {
                self.f.h
            };
            let part = layout.take(&mut cells, first, self.space(), full, |(_, l)| {
                (l.height, l.page_break)
            });
            let h = part.height;
            ensure!(h > 0. && h <= self.f.h + 0.02, "表格行无法放入当前纸张");
            if part.new_page {
                self.table_page(h)?;
            }
            let remember = layout.header && first && self.heading_height + h <= self.f.h * 0.75;
            let begin = self.page().len();
            let y = self.y;
            let page = self.doc.0.len() - 1;
            if let Some(cursor) = table.as_deref_mut() {
                cursor.place(&mut self.doc, [self.f.x, y, self.f.w, h], &layout, first);
            }
            for (column, (mut dy, items)) in layout.columns.iter().zip(part.cells) {
                let x = self.f.x + column.x;
                if let Some(color) = column.fill {
                    self.page().push(Placed {
                        rect: [x, y, column.width, h + column.extra],
                        content: Ink::Fill(color),
                    });
                }
                for (index, line) in items {
                    if self.doc.1[index] == usize::MAX {
                        self.doc.1[index] = page;
                    }
                    let height = line.height;
                    line.put(self.page(), x + column.padding[3], y + dy);
                    dy += height;
                }
            }
            if table.is_none() {
                for column in &layout.columns {
                    for ([left, top, w, t], color) in column.rules(h) {
                        let rect = [self.f.x + left, y + top, w, t];
                        self.page().push(Placed {
                            rect,
                            content: Ink::Fill(color),
                        });
                    }
                }
            }
            if remember && cells.iter().all(VecDeque::is_empty) {
                let dy = self.f.y + self.heading_height - y;
                let mut items = self.page()[begin..].to_vec();
                for item in &mut items {
                    item.rect[0] -= self.f.x;
                    item.rect[1] += dy;
                }
                self.headings.extend(items);
                self.heading_height += h;
            }
            self.y += h;
            first = false;
        }
        Ok(())
    }
}

pub(super) fn paginate(lines: &[Paragraph], f: Frame, stop: &AtomicBool) -> Result<Document> {
    paginate_columns(
        lines,
        f,
        (1, f.w, f.w),
        None,
        &mut ListState::default(),
        &[],
        stop,
    )
}

pub(super) fn paginate_columns(
    lines: &[Paragraph],
    f: Frame,
    columns: (usize, f32, f32),
    page_layout: Option<&PageLayout>,
    numbering: &mut ListState,
    endnotes: &[Paragraph],
    stop: &AtomicBool,
) -> Result<Document> {
    let mut flow = Flow::new(f, columns, numbering)?;
    flow.page_layout = page_layout;
    flow.paginate(lines, endnotes, markdown::Marks::default(), stop)
}

impl<'a> Flow<'a> {
    fn new(
        mut f: Frame,
        (columns, width, stride): (usize, f32, f32),
        numbering: &'a mut ListState,
    ) -> Result<Self> {
        f.w = width;
        Ok(Self {
            pagination: Pagination::default(),
            f,
            column: 0,
            columns,
            stride,
            y: f.y,
            doc: Document(vec![vec![]], Vec::new()),
            numbering,
            floating: vec![],
            page_layout: None,
            notes: Default::default(),
            overflow: Default::default(),
            headings: vec![],
            heading_height: 0.,
            figures: HashMap::new(),
            metrics: Metrics {
                font: Writer::new()?,
                cache: HashMap::new(),
            },
        })
    }

    fn paginate(
        mut self,
        lines: &[Paragraph],
        endnotes: &[Paragraph],
        marks: markdown::Marks,
        stop: &AtomicBool,
    ) -> Result<Document> {
        self.doc.1.resize(lines.len(), usize::MAX);
        let mut table = None;
        let mut i = 0;
        while i < lines.len() {
            check(stop)?;
            let p = &lines[i];
            if p.cell.is_some() {
                if marks.table_headers.binary_search(&i).is_ok() {
                    table = Some(markdown_table::Cursor::default());
                }
                if i == 0 || !lines[i - 1].same_table(p) {
                    self.headings.clear();
                    self.heading_height = 0.;
                }
                let group = TableRow::group(
                    lines,
                    i,
                    self.f.w,
                    self.f.h - self.heading_height,
                    |j, col| {
                        let (before, after) = Paragraph::spacing_at(lines, j);
                        let wrapped = wrap(
                            &lines[j],
                            String::new(),
                            col.inner_width(),
                            self.f.h,
                            Exclusions::default(),
                            &mut self.metrics,
                            stop,
                        );
                        wrapped.map_or(f32::INFINITY, |items| {
                            before + after + items.iter().map(|l| l.height).sum::<f32>()
                        })
                    },
                );
                for (range, layout) in group {
                    let notes = NoteArea::collect(&lines[range.clone()], self.f.w, false);
                    self.reserve_notes(notes, 36.);
                    self.table_row(
                        &lines[range.clone()],
                        range.start,
                        layout,
                        table.as_mut(),
                        stop,
                    )?;
                    i = range.end;
                }
            } else {
                table = None;
                if let Some(&border) = marks.code.get(&i) {
                    self.code_block(p, i, border, stop)?;
                } else {
                    self.paragraph(lines, i, stop)?;
                }
                i += 1;
            }
        }
        self.finish_notes(NoteArea::collect(endnotes, self.f.w, true), stop)?;
        Ok(self.doc)
    }
}

#[cfg(test)]
#[test]
fn word_effects_pdf_keeps_colored_text_and_script_baselines() -> Result<()> {
    use crate::{FontScript, Highlight, Kind, Strike, native::Pdf};
    let mut body = Body::read(Kind::Word, Kind::Word.template().to_vec())?;
    let Body::Word(ref mut d) = body else {
        unreachable!()
    };
    let p = &mut d.lines[0];
    p.text = "H2O x9 Demo".into();
    let size = p.style.size;
    p.change_effects(1..2, |f| f.script = FontScript::Subscript);
    p.change_effects(5..6, |f| f.script = FontScript::Superscript);
    p.change_effects(7..11, |f| {
        f.strike = Strike::Single;
        f.highlight = Highlight::Yellow;
    });
    let stop = AtomicBool::new(false);
    let plan = Plan::create(
        Source::capture(&body, None, SheetView::default())?,
        Settings::for_body(&body),
        "Test".into(),
        &stop,
    )?;
    let Layout::Text(layout) = &plan.layout else {
        unreachable!()
    };
    let position = |target: &str| {
        layout.0[0]
            .iter()
            .find_map(|piece| match &piece.content {
                Ink::Text(s, st, baseline) if s == target => {
                    Some((piece.rect[1] + baseline.unwrap_or(st.size), st.size))
                }
                _ => None,
            })
            .unwrap()
    };
    let (sub_y, small) = position("2");
    let (super_y, _) = position("9");
    assert!(super_y < position("H").0 && sub_y > position("H").0 && small < size);
    let pdf = Pdf::read(&plan.render(&[0], &stop, |_| {})?)?;
    let (_, rgba) = pdf.pages[0].render(900)?;
    assert!(
        rgba.chunks_exact(4)
            .filter(|p| p[1] > 240 && p[0].max(p[2]) > 240 && p[0].min(p[2]) < 40)
            .count()
            > 50
    );
    assert!(pdf.pages[0].text().contains("Demo"));
    Ok(())
}

#[test]
fn word_formatting_keeps_titles_with_widow_control_and_table_on_printed_page() -> Result<()> {
    use crate::{Kind, office::word::LineSpacing};
    let p = |text: &str, keep: bool| {
        let mut p = Paragraph::default();
        p.text = text.into();
        p.set_keep_next(keep);
        p.set_widow_control(true);
        p.set_line_rule(LineSpacing::Exactly(16.));
        p.before = 0.;
        p.after = 0.;
        p
    };
    let frame = Frame {
        x: 0.,
        y: 0.,
        w: 300.,
        h: 88.,
    };
    let stop = &AtomicBool::new(false);
    let mut lines = vec![
        p("a\nb", false),
        p("Heading", true),
        p("Subtitle", true),
        p("One\nTwo\nThree", false),
    ];
    let doc = paginate(&lines, frame, stop)?;
    assert_eq!(doc.1, [0, 1, 1, 1]);
    assert_eq!(doc.0.len(), 2);
    lines[3].set_widow_control(false);
    assert_eq!(paginate(&lines, frame, stop)?.1, [0, 0, 0, 0]);
    lines[3].set_keep_lines(true);
    assert_eq!(paginate(&lines, frame, stop)?.1, [0, 1, 1, 1]);
    lines[3].page_break = true;
    assert_eq!(paginate(&lines, frame, stop)?.1, [0, 0, 0, 1]);

    let Body::Word(mut word) = Body::read(Kind::Word, Kind::Word.template().to_vec())? else {
        unreachable!()
    };
    word.insert_table_from_text(0, "A\tB\nC\tD")?;
    lines.truncate(2);
    lines[0] = p("a\nb\nc\nd", false);
    lines.extend(word.lines.iter().filter(|p| p.cell.is_some()).cloned());
    let doc = paginate(&lines, frame, stop)?;
    assert_eq!(doc.1[..4], [0, 1, 1, 1]);
    Ok(())
}
