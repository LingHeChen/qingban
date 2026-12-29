//! All gestures are measured in visible PDF points, relative to the original
//! press, not by accumulating screen-space deltas. Only pointer-up edits the PDF.
use super::*;

#[derive(Clone, Copy)]
struct Page {
    paper: Rect,
    zoom: f32,
    extent: [f32; 2],
}
impl Page {
    fn point(self, p: Location) -> Location {
        let d = (p - self.paper.min) / self.zoom;
        pos2(d.x.clamp(0., self.extent[0]), d.y.clamp(0., self.extent[1]))
    }
    fn rect(self, item: &Item) -> Rect {
        self.bounds(item.rect)
    }
    fn bounds(self, [x, y, w, h]: [f32; 4]) -> Rect {
        Rect::from_min_size(
            self.paper.min + vec2(x, y) * self.zoom,
            vec2(w, h) * self.zoom,
        )
    }
    fn background(self, item: &Item) -> bool {
        matches!(item.id, ItemId::OriginalImage(_))
            && item.rect[2] * item.rect[3] > self.extent[0] * self.extent[1] * 0.7
    }
}

fn corners(rect: Rect) -> [Location; 4] {
    [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ]
}
fn handles(rect: Rect) -> [Location; 4] {
    // Keep grips outside the letters even when a small word is only a few
    // pixels tall at Fit zoom. The centre stays available for moving it.
    corners(rect.expand(3.5))
}
fn handle(rect: Rect, pt: Location) -> Option<usize> {
    let mut nearest = None;
    let mut distance = 6.5 * 6.5;
    for (i, corner) in handles(rect).into_iter().enumerate() {
        let delta = pt - corner;
        let squared = delta.x * delta.x + delta.y * delta.y;
        if squared < distance {
            distance = squared;
            nearest = Some(i);
        }
    }
    nearest
}
fn at(rect: Rect, [x, y]: [f32; 2]) -> Location {
    rect.min + vec2(x * rect.width(), y * rect.height())
}
fn near(p: Location, a: Location, b: Location, d: f32) -> bool {
    let v = b - a;
    let w = p - a;
    let t = ((w.x * v.x + w.y * v.y) / (v.x * v.x + v.y * v.y).max(0.01)).clamp(0., 1.);
    let gap = w - v * t;
    gap.x * gap.x + gap.y * gap.y <= d * d
}
fn contains(page: Page, it: &Item, pt: Location) -> bool {
    let rect = page.rect(it);
    let d = (it.size * page.zoom * 0.5 + 3.).max(4.);
    match &it.content {
        Content::Rectangle => rect.expand(d).contains(pt) && !rect.shrink(d).contains(pt),
        Content::Arrow([a, b]) => near(pt, at(rect, *a), at(rect, *b), d),
        Content::Ink(points) => {
            rect.expand(d).contains(pt)
                && points
                    .windows(2)
                    .any(|pair| near(pt, at(rect, pair[0]), at(rect, pair[1]), d))
        }
        Content::Strike | Content::Underline if rect.height() > rect.width() => near(
            pt,
            rect.center_top(),
            rect.center_bottom(),
            d + rect.width() * 0.5,
        ),
        Content::Strike => near(pt, rect.left_center(), rect.right_center(), d),
        Content::Underline => near(pt, rect.left_bottom(), rect.right_bottom(), d),
        _ => rect.expand(1.).contains(pt),
    }
}
fn pick(page: Page, items: &[Item], pt: Location) -> Option<&Item> {
    // A large scan, watermark or background image should not steal a text
    // click. Prefer smaller images when several pictures cover the same point.
    let mut mark = None;
    let mut image = None;
    let mut image_area = f32::INFINITY;
    for it in items.iter().rev() {
        match it.content {
            Content::Text(_) if contains(page, it, pt) => return Some(it),
            Content::EmbeddedImage { .. } | Content::Image(_) => {
                let area = it.rect[2] * it.rect[3];
                if area < image_area && contains(page, it, pt) {
                    image = Some(it);
                    image_area = area;
                }
            }
            Content::Text(_) => {}
            _ if mark.is_none() && contains(page, it, pt) => mark = Some(it),
            _ => {}
        }
    }
    mark.or_else(|| {
        items
            .iter()
            .rev()
            .find(|it| matches!(it.content, Content::Rectangle) && page.rect(it).contains(pt))
    })
    .or(image)
}
fn decorate(p: &Brush, rect: Rect, grips: bool) {
    p.rect_stroke(rect, 1, Stroke::new(1.3, GREEN), StrokeKind::Outside);
    if grips {
        for at in handles(rect) {
            frame(
                p,
                Rect::from_center_size(at, Delta::splat(7.)),
                1,
                PAPER,
                GREEN,
            )
        }
    }
}

pub(super) enum Gesture {
    Move(Item, Location),
    Scale(Item, usize, Delta),
    Draw(Location),
    Pen(Vec<Location>),
}

fn resized(base: &Item, corner: usize, at: Location, page: Page, free: bool) -> Item {
    let mut next = base.clone();
    let [x, y, w, h] = base.rect;
    let [pw, ph] = page.extent;
    let anchor = corners(Rect::from_min_size(pos2(x, y), vec2(w, h)))[(corner + 2) % 4];
    let left = corner == 0 || corner == 3;
    let top = corner < 2;
    let (sx, sy) = (if left { -1. } else { 1. }, if top { -1. } else { 1. });
    let max_w = if left { anchor.x } else { pw - anchor.x };
    let max_h = if top { anchor.y } else { ph - anchor.y };
    let mut width = ((at.x - anchor.x) * sx).max(2.).min(max_w);
    let mut height = ((at.y - anchor.y) * sy).max(2.).min(max_h);
    if Tool::from_content(&base.content) == Tool::Image && !free {
        let k = ((width * w + height * h) / (w * w + h * h))
            .min(max_w / w)
            .min(max_h / h);
        width = w * k;
        height = h * k;
    }
    next.rect = [
        anchor.x + if left { -width } else { 0. },
        anchor.y + if top { -height } else { 0. },
        width,
        height,
    ];
    next
}

// Give perfectly horizontal or vertical strokes a nonzero PDF bounding box.
fn range(lo: f32, hi: f32, limit: f32, min: f32) -> (f32, f32) {
    let width = (hi - lo).max(min).min(limit);
    let origin = ((lo + hi - width) * 0.5).clamp(0., limit - width);
    (origin, width)
}
fn bounds(a: Location, b: Location, [pw, ph]: [f32; 2]) -> [f32; 4] {
    let (x, w) = range(a.x.min(b.x), a.x.max(b.x), pw, 0.5);
    let (y, h) = range(a.y.min(b.y), a.y.max(b.y), ph, 0.5);
    [x, y, w, h]
}
fn relative([x, y, w, h]: [f32; 4], p: Location) -> [f32; 2] {
    [((p.x - x) / w).clamp(0., 1.), ((p.y - y) / h).clamp(0., 1.)]
}
fn create(
    ed: &Editor,
    page: Page,
    origin: Location,
    end: Location,
    pen: &[Location],
) -> Option<Item> {
    let [pw, ph] = page.extent;
    let mut rect = bounds(origin, end, page.extent);
    let mut color = ed.line_color;
    let mut size = ed.line_size;
    let content = match ed.tool {
        Tool::Select | Tool::Image => return None,
        Tool::Text => {
            color = ed.text_color;
            size = ed.text_size;
            let w = if rect[2] < 8. {
                (pw * 0.44)
                    .min(260.)
                    .min(pw - rect[0])
                    .max((size * 1.5).min(pw))
            } else {
                rect[2]
            };
            let h = rect[3]
                .max(size * f32::from(ed.text_style.leading) * 0.01)
                .min(ph);
            rect = [rect[0].min(pw - w), rect[1].min(ph - h), w, h];
            Content::Text(String::new())
        }
        Tool::Rectangle => Content::Rectangle,
        Tool::Arrow => Content::Arrow([relative(rect, origin), relative(rect, end)]),
        Tool::Highlight => {
            color = ed.highlight;
            if rect[3] < 3. {
                (rect[1], rect[3]) = range(rect[1], rect[1] + rect[3], ph, 14.);
            }
            Content::Highlight
        }
        Tool::Underline | Tool::Strike => {
            (rect[1], rect[3]) = range(rect[1], rect[1] + rect[3], ph, size);
            if ed.tool == Tool::Underline {
                Content::Underline
            } else {
                Content::Strike
            }
        }
        Tool::Ink => {
            let mut min = origin;
            let mut max = origin;
            for p in pen {
                min.x = min.x.min(p.x);
                min.y = min.y.min(p.y);
                max.x = max.x.max(p.x);
                max.y = max.y.max(p.y);
            }
            rect = bounds(min, max, page.extent);
            Content::Ink(pen.iter().map(|&p| relative(rect, p)).collect())
        }
    };
    Some(Item {
        id: ItemId::New,
        rect,
        content,
        color,
        size,
        style: if ed.tool == Tool::Text {
            ed.text_style
        } else {
            TextStyle::default()
        },
    })
}

fn preview(ui: &Pane, page: Page, item: &Item) {
    let r = page.rect(item);
    let p = ui.painter().with_clip_rect(page.paper);
    let c = rgb(item.color);
    let s = Stroke::new((item.size * page.zoom).max(0.8), c);
    match &item.content {
        Content::Image(_) | Content::EmbeddedImage { .. } => p.rect_filled(r, 1, GREEN.fade(0.12)),
        Content::Text(text) => {
            if text.trim().is_empty() {
                p.rect_filled(r, 1, MINT.fade(0.8));
                if r.width() > 95. && r.height() > 11. {
                    label(
                        &p,
                        r.left_center() + vec2(4., 0.),
                        Align2::LEFT_CENTER,
                        "在右侧输入文字",
                        font(11.),
                        GREEN,
                    );
                }
            } else {
                let size = (item.size * page.zoom).clamp(1., 512.);
                let mut face = match item.style.face {
                    PdfFace::Auto | PdfFace::Sans => font(size),
                    PdfFace::Mono => Typeface::monospace(size),
                    PdfFace::Serif => Typeface {
                        family: Some(if cfg!(windows) { "SimSun" } else { "Songti SC" }),
                        ..font(size)
                    },
                };
                face.bold = item.style.bold;
                let mut job = text::AttributedText::default();
                job.width = r.width().max(1.);
                job.append(
                    text,
                    TextFormat {
                        font_id: face,
                        color: c,
                        italics: item.style.italic,
                        line_height: Some(size * f32::from(item.style.leading) * 0.01),
                        ..Default::default()
                    },
                );
                let mut layout = ui.text_system(|ts| ts.layout_job(job));
                if let Some(block) = std::sync::Arc::get_mut(&mut layout) {
                    let align = match item.style.align {
                        TextAlign::Left => Align::Min,
                        TextAlign::Center => Align::Center,
                        TextAlign::Right => Align::Max,
                    };
                    block.position_rows(&[(0, Delta::ZERO)], r.width(), align, None);
                }
                p.with_clip_rect(r).paragraph(r.min, layout);
            }
        }
        Content::Highlight => p.rect_filled(r, 0, c.fade(0.4)),
        Content::Rectangle => p.rect_stroke(r, 0, s, StrokeKind::Middle),
        Content::Strike => p.line_segment([r.left_center(), r.right_center()], s),
        Content::Underline => {
            let dy = vec2(0., s.width.min(r.height()) * 0.5);
            p.line_segment([r.left_bottom() - dy, r.right_bottom() - dy], s);
        }
        Content::Arrow([a, b]) => {
            let (a, b) = (at(r, *a), at(r, *b));
            let v = b - a;
            let len = v.x.hypot(v.y).max(0.01);
            let head = v * ((s.width * 4.).max(6. * page.zoom).min(len * 0.6) / len);
            let side = vec2(-head.y, head.x) * 0.45;
            p.line_segment([a, b - head * 0.5], s);
            p.add(Primitive::convex_polygon(
                vec![b, b - head + side, b - head - side],
                c,
                Stroke::NONE,
            ));
        }
        Content::Ink(points) => p.add(Primitive::line(
            points.iter().map(|&p| at(r, p)).collect(),
            s,
        )),
    }
}

fn start(d: &mut Pdf, v: &mut View, page: Page, point: Location) -> Option<Gesture> {
    let origin = page.point(point);
    let ed = &v.pdf.editor;
    match ed.tool {
        Tool::Select => {
            if let Some(draft) = &ed.draft {
                let r = page.bounds(draft.displayed_rect());
                if let Some(i) = handle(r, point) {
                    let offset = page.point(corners(r)[i]) - origin;
                    return Some(Gesture::Scale(draft.displayed_item(), i, offset));
                }
                if r.contains(point)
                    && (Tool::from_content(&draft.item.content) != Tool::Image
                        || pick(page, d.items(v.index).ok()?, point)
                            .is_some_and(|hit| hit.id == draft.item.id))
                {
                    return Some(Gesture::Move(draft.displayed_item(), origin));
                }
            }
            if !content::flush(d, v) {
                return None;
            }
            let item = pick(page, d.items(v.index).ok()?, point)?;
            if page.background(item) {
                // Do not move a full-page background on an unintentional drag.
                v.pdf.editor.select(Some(item.clone()), false);
                return None;
            }
            Some(Gesture::Move(item.clone(), origin))
        }
        Tool::Ink => Some(Gesture::Pen(vec![origin])),
        _ => Some(Gesture::Draw(origin)),
    }
}

fn extend(points: &mut Vec<Location>, page: Page, p: Location) {
    if points.len() < 65536
        && let Some(prev) = points.last()
    {
        let d = p - *prev;
        if (d.x * d.x + d.y * d.y) * page.zoom * page.zoom >= 0.4 {
            points.push(p);
        }
    }
}

fn drag(ui: &Pane, resp: &Hit, page: Page, d: &mut Pdf, v: &mut View) {
    let (Some(range), Some(last)) = (resp.drag_rect(), resp.interact_pointer_pos()) else {
        return;
    };
    let origin = range.min + (range.max - last);
    let Some(mut gesture) = v
        .pdf
        .editor
        .gesture
        .take()
        .or_else(|| start(d, v, page, origin))
    else {
        v.pdf.editor.cancelled = true;
        return;
    };
    let pt = page.point(last);
    let finished = resp.drag_stopped();
    let next = match &mut gesture {
        Gesture::Move(item, from) => {
            let mut next = item.clone();
            content::offset(&mut next, pt - *from, page.extent);
            next
        }
        Gesture::Scale(item, i, offset) => resized(
            item,
            *i,
            pt + *offset,
            page,
            ui.input(|i| i.modifiers.shift),
        ),
        Gesture::Draw(from) => {
            let Some(item) = create(&v.pdf.editor, page, *from, pt, &[]) else {
                return;
            };
            item
        }
        Gesture::Pen(points) => {
            ui.input(|i| {
                for event in &i.events {
                    if let Event::PointerMoved(p) = event {
                        extend(points, page, page.point(*p))
                    }
                }
            });
            extend(points, page, pt);
            let Some(item) = create(&v.pdf.editor, page, points[0], pt, points) else {
                return;
            };
            item
        }
    };
    if !finished {
        // Existing text is already present on the page. Draw only the
        // destination frame while dragging to avoid duplicated glyphs.
        if next.id == ItemId::New || !matches!(next.content, Content::Text(_)) {
            preview(ui, page, &next);
        }
        if !matches!(gesture, Gesture::Pen(_)) {
            decorate(ui.painter(), page.rect(&next), false);
            // Ink follows the device path. Moving the paper underneath a
            // stationary pen would record strokes the user did not draw.
            reveal_drag(ui, last, Delta::ZERO);
        }
        v.pdf.editor.gesture = Some(gesture);
        return;
    }
    if next.id == ItemId::New
        && matches!(next.content, Content::Text(_))
        && matches!(gesture, Gesture::Draw(_))
    {
        v.pdf.editor.select(Some(next), true);
    } else if let Gesture::Scale(it, ..) | Gesture::Move(it, _) = &gesture {
        if next.rect != it.rect {
            content::reposition(d, v, next);
        }
    } else {
        let ink = matches!(gesture, Gesture::Pen(_));
        if !matches!(next.content, Content::Ink(ref points) if points.len() < 2) {
            content::update(d, v, next);
        }
        if ink {
            v.pdf.editor.select(None, false);
            v.pdf.editor.tool = Tool::Ink;
        }
    }
    ui.ctx().request_repaint();
}

fn clicked(page: Page, pos: Location, d: &mut Pdf, v: &mut View, secondary: bool) {
    if let Some(draft) = &mut v.pdf.editor.draft
        && (draft.item.id == ItemId::New
            || draft.dirty()
            || secondary && matches!(draft.item.id, ItemId::Paragraph { .. }))
        && page.bounds(draft.displayed_rect()).contains(pos)
    {
        draft.focus = !secondary;
        return;
    }
    if !content::flush(d, v) {
        return;
    }
    let editor = &mut v.pdf.editor;
    if !secondary && editor.tool == Tool::Text {
        let at = page.point(pos);
        editor.select(create(editor, page, at, at, &[]), true);
        return;
    }
    if !secondary && editor.tool != Tool::Select {
        return;
    }
    let item = d
        .items(v.index)
        .ok()
        .and_then(|items| pick(page, items, pos))
        .cloned();
    editor.select(item, !secondary);
}

fn context(resp: &Hit, d: &mut Pdf, v: &mut View) {
    if !resp.secondary_clicked() && !resp.context_menu_opened() {
        return;
    }
    menus::show(resp, |u| {
        if let Some(draft) = &v.pdf.editor.draft {
            if let Content::Text(s) = &draft.item.content {
                if menus::item(u, "编辑文字", "", true) {
                    if let Some(draft) = &mut v.pdf.editor.draft {
                        draft.focus = true;
                    }
                    return;
                }
                if draft.paragraph(d, v.index).is_some() && menus::item(u, "整段编辑", "", true)
                {
                    content::select_paragraph(d, v);
                    return;
                }
                if menus::item(u, "复制文字", "⌘C", d.pages[v.index].copyable()) {
                    u.ctx().copy_text(s.clone());
                }
            }
            if matches!(draft.item.id, ItemId::Added(_)) && menus::item(u, "复制一份", "⌘D", true)
            {
                content::duplicate(d, v);
                return;
            }
            if Tool::from_content(&draft.item.content) == Tool::Image
                && menus::item(u, "裁切图片…", "", true)
            {
                crop::start(u.ctx(), d, v);
                return;
            }
            if Tool::from_content(&draft.item.content) == Tool::Image
                && menus::item(u, "替换图片…", "", true)
            {
                content::replace_image(v);
                return;
            }
            if menus::item(u, "删除对象", "Delete", true) {
                content::delete(d, v);
            }
        } else {
            if menus::item(u, "添加文字", "", true) {
                content::choose(d, v, Tool::Text);
            }
            if menus::item(u, "插入图片…", "", true) {
                content::choose(d, v, Tool::Image);
            }
            if menus::item(u, "完成编辑", "", true) && content::flush(d, v) {
                v.pdf.editor.disable()
            }
        }
    });
}

pub(super) fn show(ui: &mut Pane, rect: Rect, d: &mut Pdf, v: &mut View) {
    if v.pdf.editor.page_error.is_some() {
        return;
    }
    let page = Page {
        paper: rect,
        zoom: v.zoom,
        extent: d.pages[v.index].size(),
    };
    let hit = ui.interact(
        rect.expand(5.),
        ui.id().with("pdf-edit-page"),
        Interaction::click_and_drag(),
    );
    if !ui.input(|i| i.pointer.primary_down()) && !hit.drag_stopped() {
        v.pdf.editor.cancelled = false;
        v.pdf.editor.gesture = None;
    }
    if (hit.clicked() || hit.secondary_clicked())
        && let Some(pos) = hit.interact_pointer_pos()
    {
        clicked(page, pos, d, v, hit.secondary_clicked());
        if hit.double_clicked()
            && v.pdf.editor.draft.as_ref().is_some_and(|draft| {
                Tool::from_content(&draft.item.content) == Tool::Image
                    && page.bounds(draft.item.rect).contains(pos)
            })
        {
            content::replace_image(v);
        }
        ui.ctx().request_repaint();
    }
    context(&hit, d, v);
    if hit.dragged() || hit.drag_stopped() {
        if !v.pdf.editor.cancelled {
            drag(ui, &hit, page, d, v);
        }
        return;
    }
    let ed = &mut v.pdf.editor;
    let painter = ui.painter();
    if let Some(sel) = &ed.draft {
        let item = &sel.item;
        let selected = page.bounds(sel.displayed_rect());
        if std::mem::take(&mut ed.reveal) {
            ui.scroll_to_rect(selected.expand(12.), None);
        }
        if item.id == ItemId::New {
            preview(ui, page, item)
        }
        decorate(painter, selected, true);
    }
    if let Some(pos) = hit.hover_pos() {
        let pointer = if ed.tool != Tool::Select {
            Cursor::Crosshair
        } else if let Some(sel) = &ed.draft
            && let Some(i) = handle(page.bounds(sel.displayed_rect()), pos)
        {
            if i % 2 == 0 {
                Cursor::ResizeNwSe
            } else {
                Cursor::ResizeNeSw
            }
        } else if let Some(sel) = &ed.draft
            && sel.preview.rect().is_some()
            && page.bounds(sel.displayed_rect()).contains(pos)
        {
            Cursor::Text
        } else if let Some(item) = d
            .items(v.index)
            .ok()
            .and_then(|items| pick(page, items, pos))
        {
            if !ed.includes(item.id) {
                frame(
                    painter,
                    page.rect(item).expand(1.),
                    1,
                    if page.background(item) {
                        CLEAR
                    } else {
                        GREEN.fade(0.06)
                    },
                    GREEN.fade(0.55),
                );
            }
            if matches!(item.id, ItemId::Original(_)) {
                Cursor::Text
            } else {
                if Tool::from_content(&item.content) == Tool::Image && !page.background(item) {
                    hit.on_hover_text("双击替换图片，拖动调整位置");
                }
                Cursor::Grab
            }
        } else {
            Cursor::Default
        };
        ui.ctx().set_cursor_icon(pointer);
    }
}

#[test]
fn pdf_drag_targets_text_above_images_without_resizing_font() -> Result<()> {
    let mut doc = Pdf::read(Kind::Pdf.example().1)?;
    let mut v = View::new(Kind::Pdf);
    let title = doc
        .items(0)?
        .iter()
        .find(|it| matches!(&it.content, Content::Text(s) if s == "徒步手册"))
        .context("示例标题不可选")?
        .clone();
    let [w, h] = doc.pages[0].size();
    let image = Item {
        id: ItemId::OriginalImage(0),
        rect: [0., 0., w, h],
        content: Content::EmbeddedImage {
            width: 900,
            height: 1200,
        },
        color: 0,
        size: 1.,
        style: TextStyle::default(),
    };
    let page = Page {
        paper: Rect::from_min_size(pos2(76., 51.), vec2(w, h) * 0.35),
        zoom: 0.35,
        extent: [w, h],
    };
    let r = page.rect(&title);
    let pt = r.center();
    assert_eq!(
        pick(page, &[title.clone(), image], pt).map(|it| it.id),
        Some(title.id)
    );
    focus_item(&doc, &mut v, title.id);
    assert_eq!(handle(r, handles(r)[2]), Some(2));
    let Some(Gesture::Move(mut next, from)) = start(&mut doc, &mut v, page, pt) else {
        anyhow::bail!("无法拖动原文")
    };
    content::offset(
        &mut next,
        page.point(pt + vec2(2.1, 0.)) - from,
        page.extent,
    );
    content::apply(&mut doc, &mut v, next)?;
    let placed = &v
        .pdf
        .editor
        .draft
        .as_ref()
        .context("移动后无法定位文字")?
        .item;
    assert!((placed.rect[0] - title.rect[0] - 6.).abs() < 0.05);
    assert_eq!(placed.size, title.size);
    assert_eq!(placed.content, title.content);
    Ok(())
}
