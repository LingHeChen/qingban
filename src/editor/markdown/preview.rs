use super::*;

#[derive(Default)]
pub(super) struct Positions {
    size: Delta,
    y: Vec<f32>,
    overflow: f32,
    offset: Delta,
    gutter: f32,
    lengths: Vec<usize>,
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
fn spacing(b: &Block) -> (f32, f32) {
    if matches!(b.kind, BlockKind::Row { .. }) {
        (0., 0.)
    } else if b.indent != 0 {
        (2., 3.)
    } else if matches!(b.kind, BlockKind::Heading(_)) {
        (17., 10.)
    } else if b.quote != 0 {
        (8., 8.)
    } else {
        (3., 11.)
    }
}
fn point(b: &Block) -> f32 {
    match b.kind {
        BlockKind::Heading(n) => [30., 22., 18., 16., 15., 14.][(n - 1) as usize],
        BlockKind::Code(_) => 14.,
        BlockKind::Row { .. } => 14.5,
        _ => 16.,
    }
}
impl Positions {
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
        if self.size == size && self.y.len() == blocks.len() + 1 {
            return;
        }
        self.size = size;
        self.y.clear();
        self.overflow = 0.;
        if self.lengths.len() != blocks.len() {
            self.lengths = blocks
                .iter()
                .map(|b| match b.kind {
                    BlockKind::Code(_) => b.content.text.lines().count().max(1),
                    _ => b.content.text.chars().count(),
                })
                .collect();
        }
        let mut y = 18.;
        for (block, &len) in blocks.iter().zip(&self.lengths) {
            let pt = point(block) * z;
            let (top, bottom) = spacing(block);
            let h = match &block.kind {
                BlockKind::Image(_) => 140.,
                BlockKind::Rule => 12.,
                BlockKind::Row { .. } => {
                    self.overflow = self.overflow.max(table_width(block, width, z) - width);
                    pt * 1.65 + 14. * z
                }
                BlockKind::Code(_) => len as f32 * pt * 1.55 + 48. * z,
                _ => (len as f32 * pt * 0.8 / width).ceil().max(1.) * pt * 1.65,
            };
            self.y.push(y);
            y += (top + bottom) * z + h;
        }
        self.y.push(y);
    }
}

fn paragraph(ui: &Pane, content: &Rich, b: &Block, w: f32, z: f32) -> Arc<ParagraphLayout> {
    let mut job = text::AttributedText::default();
    job.width = w.max(5.);
    let size = point(b) * z;
    let heading = matches!(b.kind, BlockKind::Heading(_));
    let code = matches!(b.kind, BlockKind::Code(_));
    let weight = heading || matches!(b.kind, BlockKind::Row { header: true, .. });
    let muted = b.task == Some(true);
    let len = if code {
        content.text.trim_end_matches('\n').len()
    } else {
        content.text.len()
    };
    for (range, style) in &content.spans {
        if range.start >= len {
            continue;
        }
        let fg = if style.link.is_some() {
            GREEN
        } else if style.code {
            rgb(0x944859)
        } else if code {
            rgb(0x28475b)
        } else if heading || weight || style.bold {
            INK
        } else if muted {
            SUB
        } else if b.quote > 0 {
            rgb(0x355e56)
        } else {
            rgb(0x303a3d)
        };
        let typeface = if style.code || code {
            Typeface::monospace(if code { size } else { size * 0.94 })
        } else if weight || style.bold {
            heavy(size)
        } else {
            font(size)
        };
        let format = TextFormat {
            font_id: typeface,
            baseline_shift: 0.,
            color: fg,
            italics: style.italic,
            line_height: Some(
                size * if code {
                    1.55
                } else if heading {
                    1.38
                } else {
                    1.7
                },
            ),
            strikethrough: if style.strike || muted {
                Stroke::new(1.0_f32, fg)
            } else {
                Stroke::NONE
            },
            underline: if style.link.is_some() {
                Stroke::new(1.0_f32, rgb(0xa2c9c1))
            } else {
                Stroke::NONE
            },
            background: if style.code { rgb(0xf5f1f2) } else { CLEAR },
        };
        job.append(&content.text[range.start..range.end.min(len)], format)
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
    edit: &mut bool,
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
            *edit = true;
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
        p.rect_filled(r, 4, rgb(0xf1f8f6));
        p.rect_filled(
            Rect::from_min_size(r.min, vec2(3., r.height())),
            1,
            rgb(0x61a896),
        );
    }
    let center = pos2(r.left() - 15. * z, r.top() + point(b) * 0.85 * z);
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
        p.circle_filled(center, 2.7 * z, GREEN);
    } else if !b.marker.is_empty() {
        label(
            p,
            center,
            Align2::CENTER_CENTER,
            &b.marker,
            font(14.5 * z),
            GREEN,
        );
    }
}

struct Surface<'a> {
    zoom: f32,
    images: &'a mut HashMap<String, Option<Picture>>,
    path: Option<&'a Path>,
    clicked: Option<String>,
    edit: Option<usize>,
}
impl Surface<'_> {
    fn draw(&mut self, ui: &mut Pane, r: Rect, b: &Block, v: &mut View, idx: usize) -> f32 {
        let z = self.zoom;
        let (top, bottom) = spacing(b);
        let left = (b.indent.min(8) as f32 * 26. * z).min(r.width() * 0.42);
        let origin = r.min + vec2(left, top * z);
        let width = (r.width() - left).max(10.);
        let pt = point(b) * z;
        let p = ui.painter().clone();
        let mut link = None;
        let mut edit = false;
        let mut search = false;
        let height = match &b.kind {
            BlockKind::Rule => {
                line(&p, origin + vec2(0., 6.), origin + vec2(width, 6.), LINE);
                12.
            }
            BlockKind::Row { header, columns } => {
                let n = b.cells.len().max(1);
                let cell_w = width / n as f32;
                let pad = (12. * z).min(cell_w * 0.15);
                let mut height = pt * 1.65;
                let galleys: Vec<_> = b
                    .cells
                    .iter()
                    .map(|cell| {
                        let g = paragraph(ui, cell, b, cell_w - pad * 2., z);
                        height = height.max(g.size().y);
                        g
                    })
                    .collect();
                height += 14. * z;
                let rr = Rect::from_min_size(origin, vec2(width, height));
                p.rect_filled(rr, 0, if *header { rgb(0xeff4f4) } else { WHITE });
                for (i, g) in galleys.into_iter().enumerate() {
                    let x = cell_w * i as f32;
                    let offset = match columns.get(i) {
                        Some(Justify::Center) => (cell_w - g.size().x) * 0.5,
                        Some(Justify::Right) => cell_w - g.size().x - pad,
                        _ => pad,
                    };
                    let cell = Rect::from_min_size(origin + vec2(x, 0.), vec2(cell_w, height));
                    if v.find.matches(&b.cells[i].text) {
                        p.rect_filled(cell, 0, rgb(0xfff1ba));
                    }
                    if i > 0 {
                        line(&p, cell.left_top(), cell.left_bottom(), LINE);
                    }
                    let pos = cell.left_center() + vec2(offset, -g.size().y * 0.5);
                    link = paint_text(ui, pos, g, &b.cells[i], i, "复制单元格", &mut edit).or(link);
                }
                p.rect_stroke(rr, 0, Stroke::new(1.0_f32, LINE), StrokeKind::Inside);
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
            _ => {
                let code = matches!(b.kind, BlockKind::Code(_));
                let xpad = if code || b.quote > 0 { 17. * z } else { 0. };
                let before = if code {
                    36. * z
                } else if b.quote > 0 {
                    11. * z
                } else {
                    0.
                };
                let after = if code || b.quote > 0 { 12. * z } else { 0. };
                let g = paragraph(ui, &b.content, b, width - xpad * 2., z);
                let h = g.size().y.max(pt) + before + after;
                let rr = Rect::from_min_size(origin, vec2(width, h));
                marker(&p, rr, b, z);
                if let BlockKind::Code(lang) = &b.kind {
                    frame(&p, rr, 7, rgb(0xf5f7f8), LINE);
                    label(
                        &p.with_clip_rect(rr),
                        origin + vec2(xpad, 18. * z),
                        Align2::LEFT_CENTER,
                        if lang.is_empty() {
                            "代码"
                        } else {
                            lang.as_str()
                        },
                        font(12. * z),
                        SUB,
                    );
                    let copy = Rect::from_center_size(
                        rr.right_top() + vec2(-36. * z, 18. * z),
                        vec2(60., 26.) * z,
                    );
                    let resp = hit(ui, copy, "copy-code");
                    let fg = if resp.hovered() { GREEN } else { SUB };
                    on_center(
                        &p,
                        Icon::Copy,
                        copy.center() - vec2(17. * z, 0.),
                        13. * z,
                        fg,
                    );
                    label(
                        &p,
                        copy.center() + vec2(7. * z, 0.),
                        Align2::CENTER_CENTER,
                        "复制",
                        font(12. * z),
                        fg,
                    );
                    if resp.clicked() {
                        ui.ctx().copy_text(b.content.text.clone());
                        v.message("代码已复制");
                    }
                }
                if v.find.matches(&b.content.text) {
                    p.rect_filled(rr, 3, rgb(0xfff3c5));
                    search = true;
                }
                link = paint_text(
                    ui,
                    origin + vec2(xpad, before),
                    g,
                    &b.content,
                    0,
                    if code { "复制代码" } else { "复制段落" },
                    &mut edit,
                );
                h
            }
        };
        if v.find.open
            && v.index == idx
            && (search || b.cells.iter().any(|c| v.find.matches(&c.text)))
        {
            p.rect_filled(
                Rect::from_min_size(origin - vec2(6., 0.), vec2(3., height)),
                1,
                rgb(0xe8ac40),
            );
        }
        if edit {
            self.edit = Some(idx);
        }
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

pub(super) fn show(ui: &mut Pane, m: &mut State, v: &mut View, cmd: &mut Command) {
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
            m.set_mode(Mode::Source, ui.ctx());
        }
        return;
    }
    let z = v.zoom.clamp(0.6, 3.);
    let pad = if m.mode == Mode::Split { 23. } else { 35. };
    let width = (area.width() - pad * 2.).min(780. * z.max(1.)).max(80.);
    let gutter = (area.width() - width) * 0.5;
    let anchor = if m.layout.size != vec2(width, z) && m.jump.is_none() && !m.layout.y.is_empty() {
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
        images: &mut m.images,
        path: m.base.as_deref(),
        clicked: None,
        edit: None,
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
        let start = y
            .partition_point(|&v| v <= viewport.top())
            .saturating_sub(1)
            .min(m.blocks.len() - 1);
        let mut delta = 0.;
        let mut end = start;
        for i in start..m.blocks.len() {
            if y[i] > viewport.bottom() + 35. {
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
    if let Some(i) = surface.edit {
        if m.mode == Mode::Preview {
            m.set_mode(Mode::Source, ui.ctx());
        }
        m.caret = None;
        m.focus = true;
        m.go(i);
        ui.ctx().request_repaint();
    } else if let Some(url) = surface.clicked {
        follow(m, v, ui, &url, cmd);
    }
}
fn ui_keys(ui: &Pane, mode: Mode) -> bool {
    ui.is_enabled() && mode == Mode::Preview && !ui.ctx().wants_keyboard_input()
}
