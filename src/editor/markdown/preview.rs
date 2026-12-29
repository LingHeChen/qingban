use super::*;
mod code;
mod edges;
pub(super) use code::highlight;

#[derive(Default)]
pub(super) struct Positions {
    size: Delta,
    y: Vec<f32>,
    overflow: f32,
    offset: Delta,
    gutter: f32,
    lengths: Vec<usize>,
    tables: Vec<Table>,
}

// A fixed scale factor is not enough for reflowing text. Preserve the
// position within the block under the pointer, then adjust once more after
// the visible rows have their real (as opposed to estimated) heights.
#[derive(Clone, Copy)]
struct Anchor {
    block: usize,
    fraction: f32,
    screen: Delta,
    table_x: f32,
}
impl Anchor {
    fn y(self, positions: &[f32]) -> f32 {
        let start = positions[self.block];
        (start + self.fraction * (positions[self.block + 1] - start) - self.screen.y).max(0.)
    }
}
fn table_width(b: &Block, width: f32, z: f32) -> f32 {
    // Wide tables pan horizontally, keeping prose at its reading width.
    width.max(b.cells.len() as f32 * 106. * z)
}

struct Table {
    first: usize,
    last: usize,
    weights: Vec<f32>,
}

impl Table {
    // The same widths must be used even after the header scrolls out of view.
    // Sample a bounded prefix once on parse, never shape an offscreen table.
    fn sample(blocks: &[Block], first: usize) -> Self {
        let mut weights = vec![3.0f32; blocks[first].cells.len()];
        for (n, b) in blocks[first..].iter().take(64).enumerate() {
            if n > 0 && !matches!(b.kind, BlockKind::Row { header: false, .. }) {
                break;
            }
            for (w, cell) in weights.iter_mut().zip(&b.cells) {
                let em = cell
                    .text
                    .chars()
                    .take(48)
                    .map(|c| if c.is_ascii() { 0.55 } else { 1. })
                    .sum::<f32>();
                *w = w.max(em.min(26.));
            }
        }
        let sum = weights.iter().sum::<f32>();
        for w in &mut weights {
            *w /= sum;
        }
        Self {
            first,
            last: first,
            weights,
        }
    }
}
pub(super) fn spacing(b: &Block) -> (f32, f32) {
    match b.kind {
        // Keep the insertion targets away from the preceding paragraph.
        BlockKind::Row { header: true, .. } => (15., 0.),
        BlockKind::Row { .. } => (0., 0.),
        BlockKind::Heading(1) => (12., 18.),
        BlockKind::Heading(2) => (18., 12.),
        BlockKind::Heading(_) => (13., 9.),
        BlockKind::Code(_) | BlockKind::Image(_) => (5., 17.),
        _ if b.indent != 0 => (2., 4.),
        _ if b.quote != 0 => (5., 15.),
        _ => (3., 12.),
    }
}
pub(super) fn point(b: &Block) -> f32 {
    match b.kind {
        BlockKind::Heading(n) => [32., 24., 20., 17.5, 16., 15.][(n - 1) as usize],
        BlockKind::Code(_) => 14.,
        BlockKind::Row { .. } => 14.5,
        _ => 16.5,
    }
}
impl Positions {
    pub(super) fn invalidate(&mut self) {
        // Retain measured positions while typing. In particular, replacing
        // one letter must not roll a long document back to a block boundary.
        self.lengths.clear();
    }
    pub(super) fn reveal_block(&self, i: usize, height: f32, jump: &mut Option<usize>) {
        if self.y.get(i + 1).is_none_or(|y| *y < self.offset.y - 32.)
            || self.y[i] > self.offset.y + height + 28.
        {
            *jump = Some(i);
        }
    }

    fn anchor(&self, screen: Delta) -> Option<Anchor> {
        let last = self.y.len().checked_sub(2)?;
        let y = self.offset.y + screen.y;
        let i = self
            .y
            .partition_point(|&v| v <= y)
            .saturating_sub(1)
            .min(last);
        let span = (self.y[i + 1] - self.y[i]).max(1.);
        Some(Anchor {
            block: i,
            fraction: ((y - self.y[i]) / span).clamp(0., 1.),
            screen,
            table_x: (self.offset.x + screen.x - self.gutter) / self.size.y.max(0.01),
        })
    }
    fn prepare(&mut self, width: f32, z: f32, blocks: &[Block]) {
        let size = vec2(width, z);
        if self.size == size
            && self.y.len() == blocks.len() + 1
            && self.lengths.len() == blocks.len()
        {
            return;
        }
        let keep = if self.size == size {
            self.y
                .partition_point(|&v| v <= self.offset.y)
                .min(blocks.len().saturating_sub(1))
        } else {
            0
        };
        self.size = size;
        self.y.truncate(keep);
        self.overflow = 0.;
        if self.lengths.len() != blocks.len() {
            self.tables.clear();
            self.lengths = blocks
                .iter()
                .enumerate()
                .map(|(i, b)| match b.kind {
                    BlockKind::Row { header, .. } => {
                        if header {
                            self.tables.push(Table::sample(blocks, i));
                        } else if let Some(table) = self.tables.last_mut() {
                            table.last = i;
                        }
                        0
                    }
                    BlockKind::Code(_) => b.content.text.lines().count().max(1),
                    _ => b.content.text.chars().count(),
                })
                .collect();
        }
        let mut y = 22.;
        for (idx, (block, &len)) in blocks.iter().zip(&self.lengths).enumerate() {
            let pt = point(block) * z;
            let (top, bottom) = spacing(block);
            let h = match &block.kind {
                BlockKind::Image(_) => 140.,
                BlockKind::Rule => 12.,
                BlockKind::Row { .. } => {
                    self.overflow = self.overflow.max(table_width(block, width, z) - width);
                    pt * 1.65 + 14. * z
                }
                BlockKind::Code(lang) if lang.eq_ignore_ascii_case("mermaid") => 205. * z,
                BlockKind::Code(_) => len as f32 * pt * 1.55 + 32. * z + 35.,
                BlockKind::Heading(n) => {
                    (len as f32 * pt * 0.8 / width).ceil().max(1.) * pt * 1.34
                        + if *n == 1 { 10. * z } else { 0. }
                }
                _ => (len as f32 * pt * 0.8 / width).ceil().max(1.) * pt * 1.74,
            };
            if idx < keep {
                y = self.y[idx];
            } else {
                self.y.push(y);
            }
            if block.start != block.end || idx + 1 == blocks.len() {
                y += (top + bottom) * z + h;
            }
        }
        self.y.push(y);
    }
}

fn paragraph(ui: &Pane, content: &Rich, b: &Block, w: f32, z: f32) -> Arc<ParagraphLayout> {
    let mut job = text::AttributedText::default();
    job.width = w.max(5.);
    let size = point(b) * z;
    if let BlockKind::Code(lang) = &b.kind {
        code::highlight(&mut job, content.text.trim_end_matches('\n'), lang, size);
        return ui.text_system(|f| f.layout_job(job));
    }
    for (range, style) in &content.spans {
        let format = active_style::inline(b, style, size);
        job.append(&content.text[range.clone()], format)
    }
    ui.text_system(|f| f.layout_job(job))
}

fn paint_text(
    ui: &mut Pane,
    pos: Location,
    g: Arc<ParagraphLayout>,
    rich: &Rich,
    key: usize,
    copy: &str,
    edit: &mut Option<usize>,
) -> Option<String> {
    let r = Rect::from_min_size(pos, g.size() + vec2(2., 1.));
    let mut u = sub(ui, r, ("label", key));
    let response = u.add(
        Label::new(g.clone())
            .selectable(true)
            .sense(Interaction::click_and_drag()),
    );
    menus::show(&response, |u| {
        if menus::item(u, copy, "", !rich.text.is_empty()) {
            u.ctx().copy_text(rich.text.clone());
        }
        if menus::item(u, "编辑此处", "", true) {
            *edit = rich.source_byte(0);
        }
    });
    if let Some(pt) = response
        .hover_pos()
        .filter(|_| response.hovered() || response.clicked())
    {
        let index = g.cursor_from_pos(pt - pos).index;
        let i = g
            .text()
            .char_indices()
            .nth(index)
            .map_or(g.text().len(), |x| x.0);
        if response.double_clicked() {
            *edit = rich.source_byte(i);
            return None;
        }
        if let Some((_, s)) = rich.spans.iter().find(|(range, _)| range.contains(&i))
            && let Some(link) = &s.link
        {
            let click = response
                .on_hover_cursor(Cursor::PointingHand)
                .on_hover_text(link.as_ref())
                .clicked();
            if click {
                return Some(link.to_string());
            }
        }
    }
    None
}
fn marker(p: &Brush, r: Rect, b: &Block, z: f32) {
    if b.quote != 0 {
        p.rect_filled(r, 6, pair(0xf0f8f5, 0x18352e));
        p.rect_filled(
            Rect::from_min_size(r.min, vec2(3., r.height())),
            1,
            pair(0x479d84, 0x65bba3),
        );
    }
    let center = pos2(r.left() - 15. * z, r.top() + point(b) * 0.87 * z);
    if let Some(done) = b.task {
        let box_rect = Rect::from_center_size(center, Delta::splat(15. * z));
        frame(
            p,
            box_rect,
            4,
            if done { GREEN } else { WHITE },
            if done { GREEN } else { LIGHT },
        );
        if done {
            on_center(p, Icon::Check, center, 13. * z, WHITE);
        }
    } else if b.marker == "•" {
        if b.indent > 1 {
            p.circle_stroke(center, 2.3 * z, Stroke::new(1.3 * z, GREEN));
        } else {
            p.circle_filled(center, 2.8 * z, GREEN);
        }
    } else if !b.marker.is_empty() {
        label(
            p,
            center,
            Align2::CENTER_CENTER,
            &b.marker,
            heavy(14.5 * z),
            GREEN,
        );
    }
}

struct Surface<'a> {
    zoom: f32,
    tables: &'a [Table],
    diagrams: &'a mut diagram::Cache,
    show_source: &'a mut HashSet<usize>,
    images: &'a mut HashMap<String, Option<Picture>>,
    path: Option<&'a Path>,
    clicked: Option<String>,
    edit: Option<usize>,
    live: Option<live::Canvas<'a>>,
    edges: edges::Edges,
}
impl Surface<'_> {
    fn draw(&mut self, ui: &mut Pane, r: Rect, b: &Block, v: &mut View, idx: usize) -> f32 {
        let z = self.zoom;
        let cells = self
            .live
            .as_ref()
            .filter(|_| !b.cells.is_empty())
            .map(|live| live.cells(idx, b))
            .unwrap_or_default();
        if let Some(live) = self.live.as_mut()
            && (live.active(idx) && !cells.iter().any(|c| c.active)
                || matches!(b.kind, BlockKind::Text)
                    && b.content.text.is_empty()
                    && b.task.is_none())
        {
            return live.raw(ui, idx, b, r, z, v);
        }
        let (top, bottom) = spacing(b);
        let left = (b.indent.min(8) as f32 * 26. * z).min(r.width() * 0.42);
        let origin = r.min + vec2(left, top * z);
        let width = (r.width() - left).max(10.);
        let pt = point(b) * z;
        let p = ui.painter().clone();
        let mut link = None;
        let mut edit = None;
        let mut search = false;
        let height = match &b.kind {
            BlockKind::Rule => {
                line(&p, origin + vec2(0., 6.), origin + vec2(width, 6.), LINE);
                12.
            }
            BlockKind::Row { header, columns } => {
                let n = b.cells.len().max(1);
                let table = self.tables[..self.tables.partition_point(|t| t.first <= idx)]
                    .last()
                    .filter(|t| idx <= t.last);
                let last = table.is_none_or(|t| idx == t.last);
                let table = table.filter(|t| t.weights.len() == n);
                let base = (0.68 * width / n as f32).min(90. * z);
                let pad = (12. * z).min(base * 0.15);
                let mut height = pt * 1.65;
                let galleys: Vec<_> = b
                    .cells
                    .iter()
                    .enumerate()
                    .map(|(i, cell)| {
                        let weight = table.map_or(1. / n as f32, |t| t.weights[i]);
                        let cell_w = base + (width - base * n as f32) * weight;
                        let width = cell_w - pad * 2.;
                        let g = if let (Some(live), Some(c)) =
                            (&self.live, cells.get(i).filter(|c| c.active))
                        {
                            live.cell_layout(ui, c, b, width, z)
                        } else {
                            paragraph(ui, cell, b, width, z)
                        };
                        height = height.max(g.size().y);
                        (cell_w, g)
                    })
                    .collect();
                height += 14. * z;
                // Paint just this slice of the rounded table. Extend internal
                // ends beyond its clip so only the true first/last rows curve,
                // even when the header or footer is outside the viewport.
                const RADIUS: f32 = 9.;
                const GRID: Ink = pair(0xd7e2e0, 0x42514f);
                let scale = ui.ctx().pixels_per_point().max(1.);
                let px = 1. / scale;
                let snap = |v: f32| (v * scale).round() / scale;
                let row = Rect::from_min_max(
                    pos2(snap(origin.x), snap(origin.y)),
                    pos2(snap(origin.x + width), snap(origin.y + height)),
                );
                if let Some(table) = table
                    && !cells.is_empty()
                    && b.quote == 0
                    && b.indent == 0
                {
                    self.edges.row(table.first, idx, row, &cells, &galleys);
                }
                let band = p.with_clip_rect(row);
                let mut frame = row;
                if !*header {
                    frame.min.y -= RADIUS + 1.;
                }
                if !last {
                    frame.max.y += RADIUS + 1.;
                }
                band.rect_filled(
                    frame,
                    RADIUS,
                    if *header {
                        pair(0xecf5f2, 0x1b3833)
                    } else if table.is_some_and(|t| (idx - t.first).is_multiple_of(2)) {
                        pair(0xf8fafb, 0x242b2e)
                    } else {
                        WHITE
                    },
                );
                let mut x = 0.;
                for (i, (cell_w, g)) in galleys.into_iter().enumerate() {
                    let offset = match columns.get(i) {
                        Some(Justify::Center) => (cell_w - g.size().x) * 0.5,
                        Some(Justify::Right) => cell_w - g.size().x - pad,
                        _ => pad,
                    };
                    let cell = Rect::from_min_size(origin + vec2(x, 0.), vec2(cell_w, height));
                    if v.find.matches(&b.cells[i].text) {
                        let area = Rect::from_min_max(
                            pos2(snap(cell.left()), row.top()),
                            pos2(snap(cell.right()), row.bottom()),
                        );
                        band.with_clip_rect(area).rect_filled(frame, RADIUS, MATCH);
                    }
                    if i > 0 {
                        band.rect_filled(
                            Rect::from_min_size(
                                pos2(snap(cell.left()), row.top()),
                                vec2(px, row.height()),
                            ),
                            0,
                            GRID,
                        );
                    }
                    let pos = cell.left_center() + vec2(offset, -g.size().y * 0.5);
                    if let Some(live) = self.live.as_mut() {
                        if let Some(c) = cells.get(i).filter(|c| c.active || c.bytes.is_empty()) {
                            if c.active {
                                band.rect_stroke(
                                    cell.shrink(1.),
                                    5,
                                    Stroke::new(1.4, GREEN),
                                    StrokeKind::Inside,
                                );
                            }
                            live.edit_map(c.active)
                                .map_paragraph(cell, pos, &g, |n| c.start + n);
                        } else {
                            live.rich(idx, b, &b.cells[i], &g, pos, cell);
                        }
                        live.edit_map(cells.get(i).is_some_and(|c| c.active))
                            .mark_cell_column(i);
                        p.paragraph(pos, g);
                    } else {
                        link = paint_text(ui, pos, g, &b.cells[i], i, "复制单元格", &mut edit)
                            .or(link);
                    }
                    x += cell_w;
                }
                if !*header {
                    band.rect_filled(Rect::from_min_size(row.min, vec2(row.width(), px)), 0, GRID);
                }
                band.rect_stroke(frame, RADIUS, Stroke::new(1., GRID), StrokeKind::Inside);
                height
            }
            BlockKind::Image(url) => {
                if self.images.len() > 64 {
                    self.images.clear();
                }
                let pic = self
                    .images
                    .entry(url.clone())
                    .or_insert_with(|| md::picture(self.path, url));
                if let Some(pic) = pic {
                    let k = (width / pic.width)
                        .min(560. * z / pic.height)
                        .min(z * 4. / 3.);
                    let size = vec2(pic.width, pic.height) * k;
                    let rect = Rect::from_min_size(origin + vec2((width - size.x) * 0.5, 0.), size);
                    edit::image(ui, v, pic, rect);
                    ui.interact(rect, ui.id().with("img"), Interaction::hover())
                        .on_hover_text(&b.content.text);
                    size.y
                } else {
                    let rr = Rect::from_min_size(origin, vec2(width, 43. * z));
                    frame(&p, rr, 5, PALE, LINE);
                    on_center(&p, Icon::Image, rr.left_center() + vec2(22., 0.), 17., SUB);
                    let alt = if b.content.text.is_empty() {
                        "图片"
                    } else {
                        &b.content.text
                    };
                    let why = if url.starts_with("http") {
                        "远程图片未加载"
                    } else {
                        "本地图片不可用"
                    };
                    label(
                        &p.with_clip_rect(rr),
                        rr.left_center() + vec2(42., 0.),
                        Align2::LEFT_CENTER,
                        format!("{alt}    ·    {why}"),
                        font(13. * z),
                        SUB,
                    );
                    ui.interact(rr, ui.id().with("img"), Interaction::hover())
                        .on_hover_text(url);
                    rr.height()
                }
            }
            BlockKind::Code(_) => {
                search = v.find.matches(&b.content.text);
                self.fence(ui, Rect::from_min_size(origin, vec2(width, 1.)), b, v, idx)
            }
            BlockKind::Text | BlockKind::Heading(_) => {
                let quote = b.quote != 0;
                let xpad = if quote {
                    (17. * z).min(width * 0.18)
                } else {
                    0.
                };
                let pad = if quote { 11. * z } else { 0. };
                let g = paragraph(ui, &b.content, b, width - xpad * 2., z);
                let h = g.size().y.max(pt) + 2. * pad;
                let rr = Rect::from_min_size(origin, vec2(width, h));
                marker(&p, rr, b, z);
                if v.find.matches(&b.content.text) {
                    p.rect_filled(rr, 3, MATCH);
                    search = true;
                }
                let pos = origin + vec2(xpad, pad);
                if let Some(live) = self.live.as_mut() {
                    if b.task.is_some() {
                        let center = pos2(rr.left() - 15. * z, rr.top() + pt * 0.87);
                        live.checkbox(ui, b, Rect::from_center_size(center, Delta::splat(21. * z)));
                    }
                    live.rich(idx, b, &b.content, &g, pos, rr);
                    p.paragraph(pos, g);
                } else {
                    link = paint_text(ui, pos, g, &b.content, 0, "复制段落", &mut edit);
                }
                if matches!(b.kind, BlockKind::Heading(1)) && !quote {
                    line(
                        &p,
                        rr.left_bottom() + vec2(0., 10. * z),
                        rr.right_bottom() + vec2(0., 10. * z),
                        LINE,
                    );
                    h + 10. * z
                } else {
                    h
                }
            }
        };
        if v.find.open
            && v.index == idx
            && (search || b.cells.iter().any(|c| v.find.matches(&c.text)))
        {
            p.rect_filled(
                Rect::from_min_size(origin - vec2(6., 0.), vec2(3., height)),
                1,
                pair(0xd09528, 0xeeb357),
            );
        }
        if matches!(b.kind, BlockKind::Image(_) | BlockKind::Rule) {
            let rect = Rect::from_min_size(origin, vec2(width, height));
            if let Some(live) = self.live.as_mut() {
                live.object(idx, b, rect);
            } else if ui
                .interact(rect, ui.id().with("object-edit"), Interaction::click())
                .double_clicked()
            {
                edit = Some(b.start);
            }
        }
        self.edit = edit.or(self.edit);
        self.clicked = link.or(self.clicked.take());
        (top + bottom) * z + height
    }
}

fn follow(m: &mut State, v: &mut View, ui: &Pane, url: &str, cmd: &mut Command) {
    if let Some(fragment) = url.strip_prefix('#') {
        let anchor = md::unescape_path(fragment)
            .unwrap_or_default()
            .to_lowercase();
        let slug = |text: &str| {
            text.to_lowercase()
                .chars()
                .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ' '))
                .collect::<String>()
                .replace(' ', "-")
        };
        if let Some(&(idx, _, _)) = m
            .headings
            .iter()
            .find(|(_, _, s)| slug(s) == anchor || s.to_lowercase() == anchor)
        {
            m.go(idx);
            ui.ctx().request_repaint();
        } else {
            v.message("未找到对应标题");
        }
    } else if url.starts_with("https://") || url.starts_with("http://") {
        ui.ctx().send(HostCommand::OpenLink(url.to_owned()));
    } else if let Some(path) = md::local_file(m.base.as_deref(), url)
        && (Kind::from_path(&path).is_some() || crate::editor::legacy::target(&path).is_some())
    {
        *cmd = Command::Path(path);
    } else {
        v.message("仅支持网页、文内标题和目录内的文档链接");
    }
}

pub(super) fn show(
    ui: &mut Pane,
    d: &mut Markdown,
    m: &mut State,
    v: &mut View,
    cmd: &mut Command,
) {
    let input = (m.mode == Mode::Live).then(|| live::begin(ui, d, m, v));
    let area = ui.max_rect();
    if m.blocks.is_empty() {
        label(
            ui.painter(),
            area.center() - vec2(0., 20.),
            Align2::CENTER_CENTER,
            "空白 Markdown",
            heavy(18.),
            TEXT,
        );
        let rect = Rect::from_center_size(area.center() + vec2(0., 22.), vec2(112., 34.));
        if action(
            &mut strip(ui, rect, "blank"),
            Some(Icon::Text),
            "开始编辑",
            false,
        ) {
            m.set_mode(Mode::Live, ui.ctx());
        }
        return;
    }
    let z = v.zoom.clamp(0.6, 3.);
    let pad = (area.width() * 0.055).clamp(12., 40.);
    let width = (area.width() - pad * 2.).min(786. * z).max(80.);
    let gutter = (area.width() - width) * 0.5;
    let anchor = if m.layout.size != vec2(width, z)
        && m.jump.is_none()
        && m.layout.y.len() == m.blocks.len() + 1
    {
        let pointer = ui
            .input(|i| i.pointer.interact_pos())
            .filter(|p| area.contains(*p) && z != m.layout.size.y)
            .unwrap_or_else(|| area.center_top() + vec2(0., 22.));
        m.layout.anchor(pointer - area.min)
    } else {
        None
    };
    if m.layout.y.is_empty() && m.jump.is_none() && m.top > 0 {
        m.jump = Some(m.top);
    }
    m.layout.prepare(width, z, &m.blocks);
    m.layout.gutter = gutter;
    let mut surface = Surface {
        zoom: z,
        tables: &m.layout.tables,
        diagrams: &mut m.diagrams,
        show_source: &mut m.show_source,
        images: &mut m.images,
        path: m.base.as_deref(),
        clicked: None,
        edit: None,
        live: input.map(|entry| live::Canvas::new(entry, &d.text, &m.live)),
        edges: edges::Edges::default(),
    };
    let mut scroll = Scroller::new([m.layout.overflow > 0., true])
        .id_salt("md-read")
        .auto_shrink([false, false]);
    if let Some(i) = m.jump.take() {
        let y = m.layout.y[i.min(m.blocks.len() - 1)];
        scroll = scroll.vertical_scroll_offset((y - 20.).max(0.));
    } else if let Some(a) = anchor {
        let horizontal = if m.layout.overflow > 0. && !m.blocks[a.block].cells.is_empty() {
            (a.table_x * z + gutter - a.screen.x).clamp(0., m.layout.overflow)
        } else {
            m.layout.offset.x.min(m.layout.overflow)
        };
        scroll = scroll.scroll_offset(vec2(horizontal, a.y(&m.layout.y)));
    }
    let mut changed = false;
    let mut offset = None;
    let mut insert = None;
    let result = scroll.show_viewport(ui, |u, viewport| {
        let origin = u.max_rect().min + vec2(gutter, 0.);
        if m.layout.overflow > 0. {
            u.set_min_width(area.width() + m.layout.overflow);
        }
        let y = &mut m.layout.y;
        if ui_keys(u, m.mode) {
            let page = viewport.height() * 0.85;
            offset = u.input(|i| {
                if i.key_pressed(Key::Home) {
                    Some(0.)
                } else if i.key_pressed(Key::End) {
                    Some(y[m.blocks.len()])
                } else if i.key_pressed(Key::PageDown) || i.key_pressed(Key::Space) {
                    Some(viewport.top() + page)
                } else if i.key_pressed(Key::PageUp) {
                    Some(viewport.top() - page)
                } else if i.key_pressed(Key::ArrowDown) {
                    Some(viewport.top() + 48.)
                } else if i.key_pressed(Key::ArrowUp) {
                    Some(viewport.top() - 48.)
                } else {
                    None
                }
            });
        }
        m.top = y
            .partition_point(|&v| v <= viewport.top() + 22.)
            .saturating_sub(1)
            .min(m.blocks.len() - 1);
        let extra = if surface.live.is_some() { 80. } else { 0. };
        let start = y
            .partition_point(|&v| v <= viewport.top() - extra)
            .saturating_sub(1)
            .min(m.blocks.len() - 1);
        let mut delta = 0.;
        let mut end = start;
        for i in start..m.blocks.len() {
            if y[i] > viewport.bottom() + 35. + extra {
                break;
            }
            let row_width = table_width(&m.blocks[i], width, z);
            let fixed = (viewport.left() - (row_width - width)).max(0.);
            let rect = Rect::from_min_size(origin + vec2(fixed, y[i]), vec2(row_width, 1.));
            let h = u
                .push_id(i, |child| surface.draw(child, rect, &m.blocks[i], v, i))
                .inner;
            let next = y[i] + h;
            delta = next - y[i + 1];
            y[i + 1] = next;
            end = i + 1;
        }
        if delta.abs() > 0.01 {
            for item in &mut y[end + 1..] {
                *item += delta;
            }
            changed = true;
        }
        u.set_min_height(y[m.blocks.len()] + 56.);
        if let Some(live) = &surface.live {
            live.paint(u);
            if live.input.preedit.is_none() {
                insert = surface.edges.show(u);
            }
        }
        if let Some(y) = offset {
            u.scroll_to_rect(
                Rect::from_min_size(
                    u.max_rect().min + vec2(viewport.left(), y.max(0.) - 18.),
                    vec2(1., 1.),
                ),
                Some(Align::Min),
            );
        } else if let Some(a) = anchor
            && (a.y(y) - viewport.top()).abs() > 0.5
        {
            u.scroll_to_rect(
                Rect::from_min_size(
                    u.max_rect().min + vec2(viewport.left(), a.y(y)),
                    vec2(1., 1.),
                ),
                Some(Align::Min),
            );
        }
    });
    m.layout.offset = result.state.offset;
    if changed {
        ui.ctx().request_repaint();
    }
    if let Some(live) = surface.live {
        let task = live.toggle;
        let link = live.clicked_link(ui, &m.blocks);
        if live.input.preedit.is_none() {
            m.live.previous = Some(Arc::new(live.map));
        }
        if let Some((at, action)) = insert {
            if live::insert_at(ui, d, m, v, at..at, action) {
                // This frame's geometry predates the new row or column.
                // Reveal the new caret after the next layout pass.
                m.live.previous = None;
                m.focus = true;
                m.caret = m
                    .selection(ui.ctx())
                    .map(|r| (r.secondary.index, r.primary.index));
            }
        } else if let Some(at) = task
            && live::toggle(d, at)
        {
            m.invalidate();
            v.edit();
            ui.ctx().request_repaint();
        } else if let Some(url) = link {
            follow(m, v, ui, &url, cmd);
        }
        return;
    }
    if let Some(byte) = surface.edit {
        m.edit_at(ui.ctx(), &d.text, byte);
        v.find.stale = true;
    } else if let Some(url) = surface.clicked {
        follow(m, v, ui, &url, cmd);
    }
}
fn ui_keys(ui: &Pane, mode: Mode) -> bool {
    ui.is_enabled() && mode == Mode::Preview && !ui.ctx().wants_keyboard_input()
}
