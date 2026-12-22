//! Position text in document points. Only the final rectangles are scaled to
//! device-independent pixels, so a zoom change cannot move an empty line.
use super::*;
use qingban::office::word::{
    Exclusions, NoteArea, PageContent, PageItem, PageLayout, PlacedImage, TableRow,
};
use std::{collections::VecDeque, ops::Range, sync::Arc};

pub(crate) struct Paper {
    pub(super) geometry: [f32; 3],
    pub(super) rows: Vec<Row>,
    pub(super) pages: Vec<Page>,
    pub(super) characters: usize,
    pub(super) width: f32,
}
#[derive(Default)]
pub(super) struct Row {
    pub page: usize,
    pub index: usize,
    pub rect: Rect,
    pub marker: String,
    pub covered: bool,
    pub cuts: Exclusions,
    pub starts: Vec<(usize, Delta)>,
    pub line_width: f32,
    last: Location,
}
// Repeated rows reference the original cells. Painting a second text field
// would give the same paragraph two carets, two IDs and two edit histories.
#[derive(Clone)]
struct Heading {
    source_page: usize,
    fills: Range<usize>,
    paragraphs: Range<usize>,
    shift: Delta,
}
pub(super) struct Page {
    pub rect: Rect,
    pub indices: Vec<usize>,
    first: usize,
    floating: Vec<PlacedImage>,
    annotations: Vec<PageItem>,
    bands: Arc<PageLayout>,
    fills: Vec<(Rect, u32)>,
    headings: Vec<Heading>,
}

pub(super) fn dimensions(d: &Word) -> ([f32; 2], [f32; 4]) {
    page_dimensions(d.page_size, d.margins)
}
fn page_dimensions(size: Option<[f32; 2]>, margins: Option<[f32; 4]>) -> ([f32; 2], [f32; 4]) {
    let [w, h] = size.unwrap_or([595., 842.]);
    let mut margins = margins.unwrap_or([61.; 4]);
    if margins[0] + margins[2] + 72. > h || margins[1] + margins[3] + 72. > w {
        margins = [(w.min(h) * 0.1).min(61.); 4];
    }
    ([w, h], margins)
}

fn scaled(origin: Location, [x, y, w, h]: [f32; 4], s: f32) -> Rect {
    Rect::from_min_size(origin + vec2(x, y) * s, vec2(w, h) * s)
}
impl Paper {
    pub(super) fn repeated_at(&self, pos: Location) -> Option<usize> {
        let page = self
            .pages
            .get(self.pages.partition_point(|p| p.rect.bottom() < pos.y))?;
        for head in &page.headings {
            let pt = pos - head.shift;
            if let Some(i) = head
                .paragraphs
                .clone()
                .find(|&i| self.rows[i].rect.contains(pt))
            {
                return Some(i);
            }
        }
        None
    }
    pub(super) fn paint(&self, ui: &mut Pane, v: &mut View, d: &Word, page: usize, origin: Delta) {
        let sheet = &self.pages[page];
        let r = sheet.rect.translate(origin);
        frame(ui.painter(), r, 1, WHITE, LINE);
        let s = self.geometry[1];
        for image in &sheet.floating {
            edit::image(ui, v, &image.pic, scaled(r.min, image.rect, s));
        }
        for item in sheet
            .bands
            .items_in_section(page, sheet.first)
            .iter()
            .chain(&sheet.annotations)
        {
            let rect = scaled(r.min, item.rect, s);
            if !ui.is_rect_visible(rect) {
                continue;
            }
            match &item.content {
                PageContent::Image(pic) => edit::image(ui, v, pic, rect),
                PageContent::Rule(col) => ui.painter().rect_filled(rect, 0, rgb(*col)),
                PageContent::Text(text, style) => {
                    let (pt, a) = match style.align {
                        Justify::Left => (rect.left_center(), Align2::LEFT_CENTER),
                        Justify::Center => (rect.center(), Align2::CENTER_CENTER),
                        Justify::Right => (rect.right_center(), Align2::RIGHT_CENTER),
                    };
                    label(
                        &ui.painter().with_clip_rect(rect.intersect(ui.clip_rect())),
                        pt,
                        a,
                        PageLayout::text(text, page, self.pages.len()),
                        face(*style, s),
                        rgb(style.color),
                    );
                }
            }
        }
        for heading in &sheet.headings {
            let shift = origin + heading.shift;
            for (rect, color) in &self.pages[heading.source_page].fills[heading.fills.clone()] {
                let rect = rect.translate(shift);
                if ui.is_rect_visible(rect) {
                    ui.painter().rect_filled(rect, 0, rgb(*color));
                }
            }
            for i in heading.paragraphs.clone() {
                let mut rect = self.rows[i].rect.translate(shift);
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                let p = &d.lines[i];
                paint_pictures(ui, v, p, &mut rect, s);
                if !p.text.is_empty() || !p.drawings.is_empty() {
                    let block =
                        rich_layout(ui, &p.text, &p.runs, Format::new(p), rect.width(), s, &[]);
                    let dx =
                        edit::align(p.style.align).offset((rect.width() - block.size().x).max(0.));
                    let origin = rect.min + vec2(dx, 0.);
                    paint_inline(ui, i, v, p, &block, origin);
                    ui.painter().paragraph(origin, block);
                }
            }
        }
        for (rect, color) in &sheet.fills {
            let r = rect.translate(origin);
            if ui.is_rect_visible(r) {
                ui.painter().rect_filled(r, 0, rgb(*color));
            }
        }
    }
}

struct Cursor {
    paper: Paper,
    scale: f32,
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    y: f32,
    column: usize,
    columns: usize,
    stride: f32,
    headings: Vec<Heading>,
    heading_height: f32,
    notes: NoteArea,
    overflow: NoteArea,
}
struct Unit {
    index: usize,
    line: usize,
    height: f32,
    before: f32,
    after: f32,
    page_break: bool,
}
fn units(
    ui: &Pane,
    doc: &Word,
    index: usize,
    width: f32,
    s: f32,
    cuts: Option<&Exclusions>,
) -> Vec<Unit> {
    let p = &doc.lines[index];
    let (before, after) = Paragraph::spacing_at(&doc.lines, index);
    let width = (width - p.inset() - p.right_indent()).max(1.);
    let mut format = Format::new(p);
    format.cuts = cuts;
    let layout = rich_layout(ui, &p.text, &p.runs, format, width * s, s, &[]);
    let images = p
        .block_images()
        .iter()
        .map(|im| im.height * (width / im.width).min(1.))
        .sum::<f32>();
    let end = layout.rows.len() - 1;
    layout
        .rows
        .iter()
        .enumerate()
        .map(|(line, row)| {
            let before = if line == 0 { before } else { 0. };
            let after = if line == end { after } else { 0. };
            let h = if p.text.is_empty() && images > 0. {
                0.
            } else {
                row.height / s
            };
            Unit {
                index,
                line,
                before,
                after,
                height: h + before + after + if line == 0 { images } else { 0. },
                page_break: p.page_break_at(row.start()),
            }
        })
        .collect()
}
impl Cursor {
    fn emit_notes(&mut self, area: NoteArea, y: f32) {
        let x = self.left + self.stride * self.column as f32;
        self.paper
            .pages
            .last_mut()
            .unwrap()
            .annotations
            .extend(area.items(x, self.top + y, self.width));
    }
    fn flush_notes(&mut self) {
        if self.notes.is_empty() {
            return;
        }
        let area = std::mem::take(&mut self.notes);
        let height = area.height();
        self.emit_notes(area, self.height);
        self.height += height;
    }
    fn reserve_notes(&mut self, area: NoteArea, needed: f32) {
        if area.is_empty() {
            return;
        }
        self.overflow.append(area);
        let part = self.overflow.take(self.height - self.y - needed);
        let h = self.notes.height();
        self.notes.append(part);
        self.height -= self.notes.height() - h;
    }
    fn finish_notes(&mut self, mut end: NoteArea) {
        while !self.overflow.is_empty() {
            self.next(true);
            let part = self.overflow.take(self.height);
            if part.is_empty() {
                break;
            }
            self.emit_notes(part, 0.);
            self.y = self.height;
        }
        while !end.is_empty() {
            let part = end.take(self.height - self.y);
            if part.is_empty() {
                if self.y <= 0. && self.notes.is_empty() {
                    break;
                }
                self.next(false);
                continue;
            }
            let h = part.height();
            self.emit_notes(part, self.y);
            self.y += h;
        }
        self.flush_notes();
    }
    fn next(&mut self, force_page: bool) {
        self.flush_notes();
        self.y = 0.;
        if !force_page && self.column + 1 < self.columns {
            self.column += 1;
            return;
        }
        self.column = 0;
        let prev = self.paper.pages.last().unwrap();
        let rect = prev.rect.translate(vec2(0., prev.rect.height() + 20.));
        self.paper.pages.push(Page {
            rect,
            bands: prev.bands.clone(),
            first: prev.first,
            annotations: vec![],
            floating: vec![],
            indices: vec![],
            fills: vec![],
            headings: vec![],
        });
    }
    fn origin(&self) -> Location {
        self.paper.pages.last().unwrap().rect.min
            + vec2(self.left + self.stride * self.column as f32, self.top) * self.scale
    }
    fn place(&mut self, p: &Paragraph, u: &Unit, x: f32, y: f32, w: f32) {
        let start = self.origin() + vec2(x + p.inset(), y + u.before) * self.scale;
        let height = (u.height - u.before - u.after) * self.scale;
        let width = (w - p.inset() - p.right_indent()).max(1.) * self.scale;
        let page = self.paper.pages.len() - 1;
        let indices = &mut self.paper.pages[page].indices;
        if indices.last() != Some(&u.index) {
            indices.push(u.index);
        }
        let row = &mut self.paper.rows[u.index];
        if u.line == 0 {
            row.page = page;
            row.index = u.index;
            row.rect = Rect::from_min_size(start, vec2(width, height));
            row.line_width = width;
        } else {
            if (row.last.y - start.y).abs() > 0.1 || (row.last.x - start.x).abs() > 0.1 {
                if row.starts.is_empty() {
                    row.starts.push((0, row.rect.min.to_vec2()));
                }
                row.starts.push((u.line, start.to_vec2()));
            }
            row.rect = row
                .rect
                .union(Rect::from_min_size(start, vec2(width, height)));
        }
        row.last = start + vec2(0., height);
    }
    fn paragraph(&mut self, ui: &Pane, doc: &Word, i: usize) {
        let p = &doc.lines[i];
        if p.page_break && (self.y > 0. || self.column > 0) {
            self.next(true);
        }
        let before = Paragraph::spacing_at(&doc.lines, i).0;
        let prepare = |cursor: &Self| {
            let left = cursor.left + cursor.stride * cursor.column as f32;
            let page = cursor.paper.pages.last().unwrap();
            let (images, cuts) = p.anchors(
                &page.floating,
                [left, cursor.top, cursor.width],
                cursor.top + cursor.y + before,
            );
            let parts = units(ui, doc, i, cursor.width, cursor.scale, Some(&cuts));
            (images, cuts, parts)
        };
        let (mut images, mut cuts, mut parts) = prepare(self);
        let next = Paragraph::following_height(&doc.lines, i);
        let keep = if p.keep_lines() || next > 0. {
            parts.len()
        } else {
            1 + usize::from(p.widow_control())
        };
        let notes = NoteArea::collect(std::slice::from_ref(p), self.width, false);
        let start = next
            + notes.height().min(self.height * 0.6)
            + parts
                .iter()
                .take(keep)
                .take_while(|u| !u.page_break)
                .map(|u| u.height - u.after)
                .sum::<f32>();
        if self.y > 0. && start <= self.height && self.y + start > self.height + 0.01 {
            self.next(false);
            if !images.is_empty()
                || !cuts.is_empty()
                || !self.paper.pages.last().unwrap().floating.is_empty()
            {
                (images, cuts, parts) = prepare(self);
            }
        }
        self.paper.pages.last_mut().unwrap().floating.extend(images);
        self.paper.rows[i].cuts = cuts;
        self.reserve_notes(notes, parts[0].height - parts[0].after);
        for (n, u) in parts.iter().enumerate() {
            let orphan = p.widow_control()
                && n + 2 == parts.len()
                && !parts[n + 1].page_break
                && self.y + u.height + parts[n + 1].height - parts[n + 1].after
                    > self.height + 0.01
                && u.height + parts[n + 1].height - parts[n + 1].after <= self.height;
            if self.y > 0.
                && (u.page_break || self.y + u.height - u.after > self.height + 0.01 || orphan)
            {
                self.next(u.page_break);
            }
            self.place(p, u, 0., self.y, self.width);
            self.y += u.height;
        }
        if p.break_after() {
            self.next(true);
        }
    }
    fn table_row(&mut self, ui: &Pane, doc: &Word, range: Range<usize>, row: TableRow) {
        if range.start == 0 || !doc.lines[range.start - 1].same_table(&doc.lines[range.start]) {
            self.heading_height = 0.;
            self.headings.clear();
        }

        let mut cells = Vec::with_capacity(row.columns.len());
        cells.resize_with(row.columns.len(), VecDeque::new);
        for j in range.clone() {
            let p = &doc.lines[j];
            let col = p.cell.unwrap().col;
            cells[col].extend(units(
                ui,
                doc,
                j,
                row.columns[col].inner_width(),
                self.scale,
                None,
            ));
        }
        let mut first = true;
        while cells.iter().any(|c| !c.is_empty()) {
            let full = self.height - self.heading_height;
            let part = row.take(&mut cells, first, self.height - self.y, full, |u| {
                (u.height, u.page_break)
            });
            if part.new_page && self.y > 0. {
                self.next(false);
                if part.height <= full + 0.01 {
                    for mut head in self.headings.iter().cloned() {
                        let start = self.origin();
                        let page = self.paper.pages.last_mut().unwrap();
                        head.shift += start.to_vec2();
                        page.headings.push(head);
                    }
                    self.y = self.heading_height;
                }
            }
            let source_page = self.paper.pages.len() - 1;
            let begin = self.paper.pages[source_page].fills.len();
            let origin = self.origin() + vec2(0., self.y * self.scale);
            for (col, (mut dy, items)) in row.columns.iter().zip(part.cells) {
                if let Some(fill) = col.fill {
                    let rect = scaled(
                        origin,
                        [col.x, 0., col.width, part.height + col.extra],
                        self.scale,
                    );
                    self.paper
                        .pages
                        .last_mut()
                        .unwrap()
                        .fills
                        .push((rect, fill));
                }
                for u in items {
                    self.paper.rows[u.index].covered = col.covered;
                    self.place(
                        &doc.lines[u.index],
                        &u,
                        col.x + col.padding[3],
                        self.y + dy,
                        col.inner_width(),
                    );
                    dy += u.height;
                }
            }
            let fills = &mut self.paper.pages.last_mut().unwrap().fills;
            for col in &row.columns {
                fills.extend(
                    col.rules(part.height)
                        .map(|(r, c)| (scaled(origin, r, self.scale), c)),
                );
            }
            if first
                && row.header
                && self.heading_height + part.height <= self.height * 0.75
                && cells.iter().all(VecDeque::is_empty)
            {
                self.headings.push(Heading {
                    source_page,
                    fills: begin..fills.len(),
                    paragraphs: range.clone(),
                    shift: vec2(0., self.heading_height * self.scale) - origin.to_vec2(),
                });
                self.heading_height += part.height;
            }
            self.y += part.height;
            first = false;
        }
    }
}

pub(super) fn layout_paper(ui: &Pane, d: &Word, geometry: [f32; 3]) -> Paper {
    let scale = geometry[1];
    let mut paper = Paper {
        geometry,
        rows: (0..d.lines.len()).map(|_| Row::default()).collect(),
        pages: vec![],
        width: 0.,
        characters: d
            .lines
            .iter()
            .map(|p| p.text.chars().filter(|c| !c.is_whitespace()).count())
            .sum(),
    };
    let mut numbering = qingban::office::word::ListState::default();
    for (row, p) in paper.rows.iter_mut().zip(&d.lines) {
        row.marker = numbering.advance(p);
    }
    for (range, section) in d.final_section.ranges(&d.lines) {
        let (size, margins) = if range.start == 0 {
            dimensions(d)
        } else {
            page_dimensions(section.page_size, section.margins)
        };
        let [w, h] = size;
        let bands = Arc::new(section.layout(size, margins));
        let [top, right, bottom, left] = bands.margins;
        let y = paper.pages.last().map_or(21., |p| p.rect.bottom() + 20.);
        let rect = Rect::from_min_size(
            pos2(((geometry[0] - w * scale) * 0.5).max(20.), y),
            vec2(w, h) * scale,
        );
        paper.width = paper.width.max(w * scale);
        paper.pages.push(Page {
            first: paper.pages.len(),
            annotations: vec![],
            floating: vec![],
            rect,
            bands,
            indices: vec![],
            fills: vec![],
            headings: vec![],
        });
        let (columns, width, stride) = section.columns(w - left - right);
        let mut cursor = Cursor {
            paper,
            scale,
            left,
            top,
            width,
            height: h - top - bottom,
            y: 0.,
            column: 0,
            columns,
            stride,
            headings: vec![],
            heading_height: 0.,
            notes: Default::default(),
            overflow: Default::default(),
        };
        let mut i = range.start;
        while i < range.end {
            let p = &d.lines[i];
            if p.cell.is_some() {
                let group = TableRow::group(
                    &d.lines[..range.end],
                    i,
                    width,
                    cursor.height - cursor.heading_height,
                    |j, col| {
                        units(ui, d, j, col.inner_width(), scale, None)
                            .iter()
                            .map(|u| u.height)
                            .sum()
                    },
                );
                for (r, row) in group {
                    cursor.reserve_notes(NoteArea::collect(&d.lines[r.clone()], width, false), 36.);
                    i = r.end;
                    cursor.table_row(ui, d, r, row);
                }
            } else {
                cursor.paragraph(ui, d, i);
                i += 1;
            }
        }

        let notes = if range.end == d.lines.len() {
            NoteArea::collect(&d.lines, width, true)
        } else {
            NoteArea::default()
        };
        cursor.finish_notes(notes);
        paper = cursor.paper;
    }
    for row in &mut paper.rows {
        for (_, offset) in &mut row.starts {
            *offset -= row.rect.min.to_vec2();
        }
    }
    paper
}
