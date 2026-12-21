//! Flow paragraphs and tables into printable lines. The writer measures the same
//! fonts that it draws. Each page stores vector instructions, not a bitmap.
use super::*;
use crate::{Picture, office::word::List};
use std::collections::{HashMap, VecDeque};
use unicode_segmentation::UnicodeSegmentation;

const CELL_PAD: f32 = 5.;
const MAX_LAYOUT_PAGES: usize = 50_000;

pub(super) struct Document(pub Vec<Vec<Placed>>, Vec<usize>);
#[derive(Clone)]
pub(super) struct Placed {
    rect: [f32; 4],
    content: Ink,
}
#[derive(Clone)]
enum Ink {
    Text(String, Style),
    Picture(Picture),
    Border,
}
impl Document {
    pub fn page_for(&self, paragraph: usize) -> usize {
        self.1.get(paragraph).copied().unwrap_or(0)
    }
    pub fn draw(&self, page: usize, out: &mut Writer, stop: &AtomicBool) -> Result<()> {
        for item in &self.0[page] {
            check(stop)?;
            match &item.content {
                Ink::Text(text, style) => out.line(text, item.rect, *style),
                Ink::Picture(pic) => out.picture(&pic.bytes, item.rect),
                Ink::Border => out.geom(4, item.rect, 0xb8c7c9),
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
    cache: HashMap<(String, u32, bool), f32>,
}
impl Metrics {
    fn width(&mut self, text: &str, st: Style) -> f32 {
        if text.len() > 24 {
            return self.font.advance(text, st);
        }
        let key = (text.to_owned(), st.size.to_bits(), st.bold);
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
    text: String,
    style: Style,
    width: f32,
}
struct Wrapper<'a> {
    p: &'a Paragraph,
    indent: f32,
    width: f32,
    marker: String,
    parts: Vec<Part>,
    used: f32,
    max_size: f32,
    lines: Vec<Line>,
    new_page: bool,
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
    fn finish(&mut self) {
        let mut x = self.indent + alignment(self.p.style.align, self.width - self.used);
        let size = if self.max_size > 0. {
            self.max_size
        } else {
            self.p.style.size
        };
        let height = size * self.p.line_spacing.clamp(1.3, 4.);
        let mut pieces = Vec::with_capacity(self.parts.len() + 1);
        if !self.marker.is_empty() {
            let style = Style {
                align: Align::Right,
                ..self.p.style
            };
            pieces.push(Placed {
                rect: [0., 0., (self.indent - 3.).max(1.), height],
                content: Ink::Text(std::mem::take(&mut self.marker), style),
            });
        }
        for part in self.parts.drain(..) {
            let style = Style {
                align: Align::Left,
                ..part.style
            };
            let dy = (size - style.size).max(0.) + (height - size * 1.26).max(0.) * 0.35;
            let w = (part.width + style.size * 0.22).min(self.width + self.indent - x);
            pieces.push(Placed {
                rect: [x, dy, w.max(0.1), height - dy],
                content: Ink::Text(part.text, style),
            });
            x += part.width;
        }
        self.lines.push(Line {
            height,
            pieces,
            page_break: std::mem::take(&mut self.new_page),
        });
        self.used = 0.;
        self.max_size = 0.;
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
        let expanded;
        let text = if source.contains('\t') {
            expanded = source.replace('\t', "    ");
            &expanded
        } else {
            source
        };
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
            let room = self.width - self.used;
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
                    let w = metrics.width(&text[start..end], style);
                    if w <= room + 0.001 {
                        result = Some((end, w));
                        lo = j + 1;
                    } else {
                        hi = j
                    }
                }
                result
            };
            let (end, width) = if let Some(fitted) = fit(metrics, &ends[next..upper]) {
                fitted
            } else if !self.parts.is_empty() {
                self.finish();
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
            self.parts.push(Part {
                text: text[start..end].to_owned(),
                style,
                width,
            });
            self.used += width;
            self.max_size = self.max_size.max(style.size);
            start = end;
            next += ends[next..].partition_point(|&n| n <= end);
            if end < text.len() {
                self.finish()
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
    metrics: &mut Metrics,
    stop: &AtomicBool,
) -> Result<Vec<Line>> {
    let indent = p.inset().clamp(0., (width - 20.).max(0.));
    let mut b = Wrapper {
        p,
        indent,
        width: (width - indent).max(1.),
        marker,
        parts: vec![],
        used: 0.,
        max_size: 0.,
        lines: Vec::new(),
        new_page: false,
    };
    for pic in &p.images {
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
    let mut rest = p.text.as_str();
    while !rest.is_empty() {
        check(stop)?;
        let style = p.style_at(start);
        let bytes = if let Some(run) = p.runs.get(p.runs.partition_point(|r| r.end <= start)) {
            rest.char_indices()
                .nth(run.end - start)
                .map_or(rest.len(), |(i, _)| i)
        } else {
            rest.len()
        };
        let (part, next) = rest.split_at(bytes);
        rest = next;
        let mut plain = 0;
        let mut cr = false;
        for (i, c) in part.char_indices() {
            if matches!(c, '\r' | '\n' | '\u{c}') {
                b.span(metrics, &part[plain..i], style, stop)?;
                if !(cr && c == '\n') {
                    let page = c == '\u{c}' || p.page_splits.binary_search(&start).is_ok();
                    if !page || !b.parts.is_empty() {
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
    if !b.parts.is_empty() || !b.marker.is_empty() || p.images.is_empty() || b.new_page {
        b.finish()
    }
    ensure!(
        b.lines.iter().all(|l| l.height <= room + 0.01),
        "文字大于可打印高度，请减小字号或调整页边距"
    );
    Ok(b.lines)
}

struct Flow {
    f: Frame,
    y: f32,
    doc: Document,
    number: usize,
    metrics: Metrics,
    headings: Vec<Placed>,
    heading_height: f32,
}

impl Flow {
    fn page(&mut self) -> &mut Vec<Placed> {
        self.doc.0.last_mut().unwrap()
    }
    fn space(&self) -> f32 {
        self.f.y + self.f.h - self.y
    }
    fn next(&mut self) -> Result<()> {
        if self.y <= self.f.y + 0.001 && self.doc.0.last().is_some_and(Vec::is_empty) {
            return Ok(());
        }
        ensure!(self.doc.0.len() < MAX_LAYOUT_PAGES, "文档页数超过排版上限");
        self.doc.0.push(vec![]);
        self.y = self.f.y;
        Ok(())
    }
    fn paragraph(&mut self, p: &Paragraph, i: usize, stop: &AtomicBool) -> Result<()> {
        self.number = if p.list == Some(List::Number) {
            self.number + 1
        } else {
            0
        };
        let lines = wrap(
            p,
            p.marker(self.number),
            self.f.w,
            self.f.h,
            &mut self.metrics,
            stop,
        )?;
        let start_height = lines
            .iter()
            .take(2)
            .take_while(|l| !l.page_break)
            .map(|l| l.height)
            .sum::<f32>();
        if p.page_break || (self.space() < p.before + start_height && start_height <= self.f.h) {
            self.next()?
        }
        if self.space() >= p.before + lines[0].height {
            self.y += p.before;
        }
        let mut lines = lines.into_iter().peekable();
        let mut first = true;
        while let Some(line) = lines.next() {
            let remaining = self.space();
            let orphan = lines.len() == 1
                && lines.peek().is_some_and(|l| {
                    !l.page_break
                        && remaining < line.height + l.height
                        && line.height + l.height <= self.f.h
                });
            if line.page_break || line.height > remaining + 0.01 || orphan {
                self.next()?
            }
            if first {
                self.doc.1[i] = self.doc.0.len() - 1;
                first = false;
            }
            let (x, y) = (self.f.x, self.y);
            self.y += line.height;
            line.put(self.page(), x, y);
        }
        self.y += p.after;
        Ok(())
    }
    fn table_page(&mut self, required: f32) -> Result<()> {
        self.next()?;
        if self.heading_height + required <= self.f.h + 0.01 {
            let page = self.doc.0.last_mut().unwrap();
            page.extend(self.headings.iter().cloned());
            self.y += self.heading_height;
        }
        Ok(())
    }
    fn table_row(
        &mut self,
        row: &[Paragraph],
        offset: usize,
        cols: usize,
        stop: &AtomicBool,
    ) -> Result<()> {
        self.number = 0;
        ensure!(cols > 0 && cols <= 1024, "文档表格列数超出范围");
        let format = row[0].table_format.as_ref();
        let is_heading =
            format.is_some_and(|fmt| fmt.headers.binary_search(&row[0].cell.unwrap().row).is_ok());
        let mut widths = vec![self.f.w / cols as f32; cols];
        if let Some(fmt) = format
            && fmt.widths.len() == cols
        {
            let ratio = self.f.w / fmt.widths.iter().sum::<f32>();
            if fmt.widths.iter().all(|w| w * ratio >= 28.) {
                for (w, weight) in widths.iter_mut().zip(&fmt.widths) {
                    *w = weight * ratio
                }
            }
        }
        let mut x = self.f.x;
        let columns = widths
            .into_iter()
            .map(|w| {
                let start = x;
                x += w;
                (start, w, CELL_PAD.min(w * 0.12))
            })
            .collect::<Vec<_>>();
        let mut cells = vec![];
        cells.resize_with(cols, VecDeque::new);
        for p in row {
            let col = p.cell.unwrap().col;
            ensure!(col < cols, "表格列索引无效");
            let (_, width, pad) = columns[col];
            let inner = (width - 2. * pad).max(1.);
            let lines = wrap(
                p,
                String::new(),
                inner,
                self.f.h - 2. * CELL_PAD,
                &mut self.metrics,
                stop,
            )?;
            cells[col].extend(lines);
        }
        let height = cells
            .iter()
            .map(|cell| cell.iter().map(|l| l.height).sum::<f32>())
            .fold(0., f32::max)
            + 2. * CELL_PAD;
        let break_before =
            row[0].page_break || (height <= self.f.h && height > self.space() + 0.01);
        let mut first = true;
        while cells.iter().any(|cell| !cell.is_empty()) {
            check(stop)?;
            let min_height = cells
                .iter()
                .filter_map(|cell| cell.front())
                .map(|l| l.height)
                .fold(0., f32::max);
            if !first || break_before || self.space() + 0.01 < min_height + 2. * CELL_PAD {
                self.table_page(min_height + 2. * CELL_PAD)?
            }
            let remember = is_heading
                && first
                && height <= self.space() + 0.01
                && self.heading_height + height <= self.f.h * 0.75;
            let begin = self.page().len();
            if first {
                self.doc.1[offset..offset + row.len()].fill(self.doc.0.len() - 1);
                first = false;
            }
            let available = self.space() - 2. * CELL_PAD;
            let mut height = 0_f32;
            let y = self.y;
            for (col, cell) in cells.iter_mut().enumerate() {
                let mut used = 0.;
                let (x, _, pad) = columns[col];
                while cell.front().is_some_and(|l| {
                    used + l.height <= available + 0.02 && (used == 0. || !l.page_break)
                }) {
                    let line = cell.pop_front().unwrap();
                    let h = line.height;
                    line.put(self.page(), x + pad, y + CELL_PAD + used);
                    used += h;
                }
                height = height.max(used);
            }
            ensure!(height > 0., "表格行无法放入当前纸张");
            let h = height + 2. * CELL_PAD;
            for &(x, width, _) in &columns {
                self.page().push(Placed {
                    rect: [x, y, width, h],
                    content: Ink::Border,
                });
            }
            if remember && cells.iter().all(|c| c.is_empty()) {
                let dy = self.f.y + self.heading_height - y;
                let mut items = self.page()[begin..].to_vec();
                for item in &mut items {
                    item.rect[1] += dy;
                }
                self.headings.extend(items);
                self.heading_height += h;
            }
            self.y += h;
        }
        Ok(())
    }
}

pub(super) fn paginate(lines: &[Paragraph], f: Frame, stop: &AtomicBool) -> Result<Document> {
    let mut flow = Flow {
        f,
        y: f.y,
        doc: Document(vec![vec![]], vec![0; lines.len()]),
        number: 0,
        headings: vec![],
        heading_height: 0.,
        metrics: Metrics {
            font: Writer::new()?,
            cache: HashMap::new(),
        },
    };
    let mut i = 0;
    while i < lines.len() {
        check(stop)?;
        let p = &lines[i];
        if let Some(cell) = p.cell {
            if i == 0
                || !lines[i - 1]
                    .table_format
                    .as_ref()
                    .zip(p.table_format.as_ref())
                    .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
            {
                flow.headings.clear();
                flow.heading_height = 0.;
            }
            let n = lines[i..]
                .iter()
                .take_while(|p| p.cell.is_some_and(|c| c.row == cell.row))
                .count();
            flow.table_row(&lines[i..i + n], i, cell.cols, stop)?;
            i += n;
        } else {
            flow.paragraph(p, i, stop)?;
            i += 1;
        }
    }
    Ok(flow.doc)
}
