use super::*;
mod paper;
pub(super) use paper::Paper;
use paper::{dimensions, layout_paper};
use qingban::office::word::{List, Paragraph, Run, TableAction, Word};
pub fn toolbar(ui: &mut Pane, d: &mut Word, v: &mut View) {
    if button(ui, Icon::Panel, "文档大纲", v.sidebar, true) {
        v.sidebar = !v.sidebar
    }
    if let Some(choice) = graphic::insert_menu(ui, false) {
        match choice.build().and_then(|g| d.insert_graphic(v.index, g)) {
            Ok(i) => {
                v.goto(i);
                v.graphic.open(graphic::Target::Word(i, 0), v.revision);
                v.paper = None;
                v.edit();
            }
            Err(e) => v.message(e.to_string()),
        }
    }
    let p = &mut d.lines[v.index];
    let selected = v
        .word_range
        .as_ref()
        .filter(|(i, r)| *i == v.index && !r.is_empty())
        .map(|(_, r)| r.clone())
        .unwrap_or_default();
    let initial = p.style;
    let mut old = initial;
    let title = if old.size >= 22. {
        "大标题"
    } else if old.size >= 16. {
        "小标题"
    } else {
        "正文"
    };
    edit::dropdown(ui, title, |u| {
        for (name, size, bold) in [
            ("正文", 12., false),
            ("大标题", 26., true),
            ("小标题", 17., true),
        ] {
            if u.selectable_label(title == name, name).clicked() {
                let mut st = p.style;
                st.size = size;
                st.bold = bold;
                p.format(0..0, initial, st);
                v.edit();
                u.close()
            }
        }
    });
    if !selected.is_empty() {
        old = p.style_at(selected.start);
    } else {
        old = p.style;
    }
    let mut style = old;
    edit::format_controls(ui, &mut style, true, !v.find.focused(ui.ctx()));
    if style != old {
        p.format(selected.clone(), old, style);
        v.edit();
    }
    paragraph_controls(ui, p, v);
    table_controls(ui, d, v);
    sep(ui);
    if tool(ui, Icon::Image, "在本段后插入图片") {
        v.pick(panel::IMAGES, |data, v, paths| {
            let Body::Word(d) = data else { return };
            let mut index = v.index;
            for path in paths {
                match Picture::from_path(&path).and_then(|pic| d.insert_image(index, pic)) {
                    Ok(()) => {
                        index += 2;
                        v.goto(index);
                        v.edit()
                    }
                    Err(e) => {
                        v.message(e.to_string());
                        break;
                    }
                }
            }
        });
    }
    if tool(ui, Icon::Copy, "复制全文") {
        copy_document(ui.ctx(), d, v);
    }
}
fn copy_document(ctx: &CanvasContext, d: &Word, v: &mut View) {
    ctx.copy_text(
        d.lines
            .iter()
            .map(|p| p.text.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
    );
    v.message("已复制正文");
}
fn text_id(ui: &Pane, v: &View, i: usize) -> Id {
    ui.id().with(("paragraph", v.revision, i))
}
fn keys(ui: &mut Pane, d: &mut Word, v: &mut View, cw: f32, scale: f32) {
    let i = v.index;
    let id = text_id(ui, v, i);
    if !ui.is_enabled() || !ui.memory(|m| m.has_focus(id)) || ui.input(|inp| inp.preedit.is_some())
    {
        return;
    }
    let Some(cursor) = TextField::range(ui.ctx(), id) else {
        return;
    };
    let range = cursor.as_sorted_char_range();
    let paste = d
        .can_split(i)
        .then(|| {
            ui.input_mut(|input| {
                let index = input
                    .events
                    .iter()
                    .position(|e| matches!(e, Event::Paste(s) if s.contains(['\r','\n'])))?;
                if let Event::Paste(s) = input.events.remove(index) {
                    Some(s)
                } else {
                    None
                }
            })
        })
        .flatten();
    let at_end = range.start == d.lines[i].text.chars().count();
    let at_start = range.end == 0;
    let key = |k| ui.input_mut(|inp| inp.consume_key(Modifiers::NONE, k));
    let mut focus = None;
    // A continuation of a vertically merged cell is an XML placeholder.
    // Entering it would leave keyboard focus on an invisible field.
    let adjacent = |backward: bool| {
        let visible = |&n: &usize| {
            v.paper
                .as_ref()
                .and_then(|paper| paper.rows.get(n))
                .is_none_or(|row| !row.covered)
        };
        if backward {
            (0..i).rev().find(visible)
        } else {
            (i + 1..d.lines.len()).find(visible)
        }
    };
    if let Some(text) = paste {
        if text.len() > 8 * 1024 * 1024 || text.lines().count() > 50_000 {
            v.message("内容较长，请分批粘贴");
            return;
        }
        focus = d.paste_paragraphs(i, range, &text);
        if focus.is_some() {
            v.edit();
        }
    } else if ui.input(|i| i.modifiers != Modifiers::NONE) {
        // Leave Shift+Enter (line break) and selection shortcuts to TextField.
        return;
    } else if d.can_split(i) && key(Key::Enter) {
        if d.lines[i].list.is_some() && d.lines[i].text.is_empty() {
            d.lines[i].list = None;
            v.edit();
            return;
        }
        if !range.is_empty() {
            let p = &mut d.lines[i];
            let old = p.text.clone();
            delete_chars(&mut p.text, range.clone());
            p.reflow(&old);
        }
        if d.split(i, range.start) {
            focus = Some((i + 1, 0));
            v.edit()
        }
    } else if at_start && i > 0 && d.can_split(i) && d.can_split(i - 1) && key(Key::Backspace) {
        if let Some(pos) = d.join(i) {
            focus = Some((i - 1, pos));
            v.edit()
        }
    } else if at_end && d.can_split(i) && d.can_split(i + 1) && key(Key::Delete) {
        if let Some(pos) = d.join(i + 1) {
            focus = Some((i, pos));
            v.edit()
        }
    } else if i > 0 && at_start && key(Key::ArrowLeft) {
        focus = adjacent(true).map(|j| (j, d.lines[j].text.chars().count()));
    } else if i + 1 < d.lines.len() && at_end && key(Key::ArrowRight) {
        focus = adjacent(false).map(|j| (j, 0));
    } else if range.is_empty()
        && ui.input(|input| input.key_pressed(Key::ArrowUp) || input.key_pressed(Key::ArrowDown))
    {
        let up = ui.input(|input| input.key_pressed(Key::ArrowUp));
        let layout = |p: &Paragraph| {
            let width = p
                .table_row(cw / scale)
                .and_then(|r| r.columns.get(p.cell?.col).map(|c| c.inner_width() * scale))
                .unwrap_or(cw);
            rich_layout(
                ui,
                &p.text,
                &p.runs,
                Format::new(p),
                (width - (p.inset() + p.right_indent()) * scale).max(1.),
                scale,
                &[],
            )
        };
        let from = layout(&d.lines[i]);
        let row = from.row_for(cursor.primary);
        let next = adjacent(up);
        if let Some(j) = next
            && (if up {
                row == 0
            } else {
                row + 1 == from.rows.len()
            })
        {
            let x = from.pos_from_cursor(cursor.primary).left();
            let to = layout(&d.lines[j]);
            let row = if up { to.rows.last() } else { to.rows.first() };
            let y = row.map_or(0., |r| r.rect().center().y);
            if key(if up { Key::ArrowUp } else { Key::ArrowDown }) {
                focus = Some((j, to.cursor_from_pos(vec2(x, y)).index));
            }
        }
    }
    if let Some((j, at)) = focus {
        v.word_range = None;
        v.index = j;
        v.focus = Some(at);
        v.jump = true;
        v.revision += 1;
    }
}
fn outline(ui: &mut Pane, d: &Word, v: &mut View, area: &mut Rect) {
    let sidebar = Rect::from_min_size(area.min, vec2(200., area.height()));
    area.min.x += 200.;
    ui.painter().rect_filled(sidebar, 0, WHITE);
    line(
        ui.painter(),
        sidebar.right_top(),
        sidebar.right_bottom(),
        LINE,
    );
    let mut ui = sub(ui, sidebar.shrink2(vec2(13., 18.)), "outline");
    ui.label(Caption::new("文档大纲").font(heavy(14.)));
    ui.add_space(8.);
    Scroller::vertical().show(&mut ui, |ui| {
        let mut empty = true;
        for (i, p) in d
            .lines
            .iter()
            .enumerate()
            .filter(|(_, p)| p.style.size >= 16. && !p.text.trim().is_empty())
        {
            empty = false;
            let (rect, resp) =
                ui.allocate_exact_size(vec2(ui.available_width(), 30.), Interaction::click());
            if i == v.index || resp.hovered() {
                ui.painter()
                    .rect_filled(rect, 5, if i == v.index { MINT } else { PALE });
            }
            label(
                ui.painter(),
                rect.left_center() + vec2(if p.style.size >= 22. { 7. } else { 18. }, 0.),
                Align2::LEFT_CENTER,
                truncate(&p.text, 11),
                font(13.),
                if v.index == i { GREEN } else { TEXT },
            );
            if resp.on_hover_cursor(Cursor::PointingHand).clicked() {
                v.goto(i)
            }
        }
        if empty {
            ui.label(
                Caption::new("将段落设为标题后，会在这里列出。")
                    .size(13.)
                    .color(SUB),
            );
        }
    });
}
fn paint_pictures(ui: &Pane, v: &mut View, p: &Paragraph, rect: &mut Rect, scale: f32) {
    for pic in p.block_images() {
        let w = (pic.width * scale).min(rect.width());
        let h = w * pic.height / pic.width;
        let dx = edit::align(p.style.align).offset(rect.width() - w);
        let r = Rect::from_min_size(rect.min + vec2(dx, 0.), vec2(w, h));
        edit::image(ui, v, pic, r);
        rect.min.y += h;
    }
}

fn paint_inline(
    ui: &mut Pane,
    j: usize,
    v: &mut View,
    p: &Paragraph,
    layout: &ParagraphLayout,
    origin: Location,
) {
    if p.drawings.is_empty() {
        return;
    }
    for row in &layout.rows {
        for &(i, x, size) in &row.objects {
            let drawing = &p.drawings[i];
            let align = if drawing.on_baseline() { 1. } else { 0.5 };
            let rect = Rect::from_min_size(
                origin + vec2(x, row.y + (row.height - size.y) * align),
                size,
            );
            use qingban::office::word::Graphic;
            match &drawing.content {
                Graphic::Reference(note) => {
                    let s = size.y / drawing.size[1];
                    label(
                        ui.painter(),
                        origin + vec2(x, row.y + size.y * 0.5),
                        Align2::LEFT_CENTER,
                        &note.label,
                        face(note.marker, s),
                        rgb(note.marker.color),
                    );
                }
                Graphic::Image(pic) => edit::image(ui, v, pic, rect),
                Graphic::Chart(obj) | Graphic::SmartArt(obj) => {
                    graphic::embedded(ui, v, rect, graphic::Target::Word(j, i), obj);
                }
                Graphic::Equation(scene) => {
                    super::slides::paint_drawing(ui, rect, drawing.size[0], scene, v)
                }
            }
        }
    }
}
pub fn show(ui: &mut Pane, d: &mut Word, v: &mut View) -> String {
    let mut area = ui.max_rect();
    if v.sidebar {
        outline(ui, d, v, &mut area)
    }
    let mut main = sub(ui, area, "paper");
    let ([w, _], margins) = dimensions(d);
    if v.fit {
        v.zoom = ((area.width() - 50.) / (w * 1.28)).clamp(0.4, 2.)
    }
    let scale = v.zoom * 1.28;
    let cw = (w - margins[1] - margins[3]) * scale;
    keys(ui, d, v, cw, scale);
    // Text shaping and pagination are invalidated by edits or a change of
    // scale, not by a scroll, a hover, a caret blink or switching back to a tab.
    let geometry = [area.width(), scale, ui.ctx().pixels_per_point()];
    let paper = v
        .paper
        .take()
        .filter(|p| !v.changed && p.geometry == geometry)
        .unwrap_or_else(|| layout_paper(ui, d, geometry));
    let rows = &paper.rows;
    let pages = &paper.pages;
    let bottom = pages.last().unwrap().rect.bottom();
    let mut page = rows[v.index].page + 1;
    let base_id = ui.id();
    let only_one = d.lines.len() == 1;
    let mut table_action = None;
    Scroller::both()
        .id_salt("word")
        .auto_shrink([false, false])
        .show(&mut main, |ui| {
            ui.set_min_size(vec2(paper.width + 40., bottom + 20.));
            let origin = ui.min_rect().min.to_vec2();
            let mut blank_click = None;
            let mut paste_here = false;
            let mut copy_all = false;
            let clip = ui.clip_rect().translate(-origin).expand(18.);
            let first = pages.partition_point(|p| p.rect.bottom() < clip.top());
            let end = pages.partition_point(|p| p.rect.top() <= clip.bottom());
            let mut indices: Vec<_> = pages[first..end]
                .iter()
                .flat_map(|p| p.indices.iter().copied())
                .collect();
            indices.sort_unstable();
            indices.dedup();
            let visible = indices.iter().map(|&i| &rows[i]).filter(|r| !r.covered);
            if !v.jump && !(first..end).contains(&rows[v.index].page) {
                page = (first + 1).min(pages.len());
            }
            for (page_id, sheet) in pages.iter().enumerate().take(end).skip(first) {
                let rect = sheet.rect.translate(origin);
                if ui.is_rect_visible(rect) {
                    paper.paint(ui, v, d, page_id, origin);
                    let page_response = ui
                        .interact(rect, ui.id().with(("page", page_id)), Interaction::click())
                        .on_hover_cursor(Cursor::Text);
                    if page_response.clicked() || page_response.secondary_clicked() {
                        blank_click = page_response.interact_pointer_pos().map(|pt| pt - origin);
                    }
                    menus::show(&page_response, |u| {
                        paste_here = menus::item(u, "粘贴", "⌘V", true);
                        copy_all = menus::item(u, "复制全文", "", true);
                    });
                }
            }
            let mut next = None;
            if let Some(pt) = blank_click
                && let Some(index) = paper.repeated_at(pt)
            {
                v.goto(index);
                v.focus = Some(0);
            } else if let Some(pt) = blank_click
                && let Some(near) = visible.clone().min_by(|a, b| {
                    a.rect
                        .distance_sq_to_pos(pt)
                        .total_cmp(&b.rect.distance_sq_to_pos(pt))
                })
            {
                v.index = near.index;
                let end = if pt.y < near.rect.top() {
                    0
                } else {
                    d.lines[near.index].text.chars().count()
                };
                v.focus = Some(end)
            }
            // Still service an off-screen focused editor or an explicit jump.
            let extra = indices
                .binary_search(&v.index)
                .is_err()
                .then(|| &rows[v.index]);
            for row in visible.chain(extra) {
                let j = row.index;
                let p = &mut d.lines[j];
                let id = base_id.with(("paragraph", v.revision, j));
                let mut rect = row.rect.translate(origin);
                if j == v.index && v.jump {
                    ui.scroll_to_rect(rect.expand(16.), None);
                    v.jump = false
                }
                if !ui.is_rect_visible(rect.expand(18.))
                    && !(j == v.index && v.focus.is_some())
                    && !ui.memory(|m| m.has_focus(id))
                {
                    continue;
                }
                if v.find.matches(&p.text) {
                    ui.painter().rect_filled(
                        rect.expand(2.),
                        2,
                        if v.index == j {
                            rgb(0xffedb4)
                        } else {
                            rgb(0xfff8dc)
                        },
                    );
                }
                paint_pictures(ui, v, p, &mut rect, scale);
                let st = p.style;
                let mut format = Format::with_objects(p, &p.drawings, &p.tabs);
                format.cuts = Some(&row.cuts);
                let spacing = format.height / st.size;
                if !row.marker.is_empty() {
                    let dx = p.inset() - p.indent;
                    let (x, anchor) = match p.marker_align() {
                        qingban::Align::Left => (-dx, Align2::LEFT_CENTER),
                        qingban::Align::Center => (-dx * 0.5, Align2::CENTER_CENTER),
                        qingban::Align::Right => (-2., Align2::RIGHT_CENTER),
                    };
                    label(
                        ui.painter(),
                        rect.left_top() + vec2(x * scale, st.size * scale * spacing * 0.5),
                        anchor,
                        &row.marker,
                        font(st.size * scale),
                        rgb(st.color),
                    );
                }
                let previous = p.tracks_positions().then(|| p.text.clone());
                let mut lay = |u: &Pane, s: &str, _: f32| {
                    rich_layout(u, s, &p.runs, format, row.line_width, scale, &row.starts)
                };
                let mut inner = sub(ui, rect, ("p", j));
                let needs_focus = j == v.index && v.focus.is_some();
                if needs_focus && let Some(pos) = v.focus.take() {
                    let selection = v.word_reveal.take().unwrap_or(pos..pos);
                    edit::focus(&mut inner, id, selection.start, selection.end)
                }
                let hint = if only_one && p.images.is_empty() && p.drawings.is_empty() {
                    "开始输入正文…"
                } else {
                    ""
                };
                let out = TextField::multiline(&mut p.text)
                    .id(id)
                    .frame(false)
                    .margin(0)
                    .desired_width(rect.width())
                    .desired_rows(1)
                    .min_size(vec2(rect.width(), st.size * scale * spacing))
                    .font(face(st, scale))
                    .text_color(rgb(st.color))
                    .horizontal_align(edit::align(format.style.align))
                    .layouter(&mut lay)
                    .hint_text(hint)
                    .show(&mut inner);
                paint_inline(ui, j, v, p, &out.paragraph, out.paragraph_pos);
                let mut style_change = None;
                menus::text_with(&out, &p.text, |u, range| {
                    u.separator();
                    if range.is_empty() {
                        if menus::item(
                            u,
                            if p.cell.is_some() {
                                "复制单元格文字"
                            } else {
                                "复制本段"
                            },
                            "",
                            !p.text.is_empty(),
                        ) {
                            u.ctx().copy_text(p.text.clone());
                        }
                    } else {
                        let old = p.style_at(range.start);
                        let mut st = old;
                        if menus::item(u, if old.bold { "取消加粗" } else { "加粗" }, "⌘B", true)
                        {
                            st.bold = !old.bold;
                        }
                        if menus::item(u, if old.italic { "取消斜体" } else { "斜体" }, "⌘I", true)
                        {
                            st.italic = !old.italic;
                        }
                        if st != old {
                            style_change = Some((range, old, st));
                        }
                    }
                    if menus::item(u, "复制全文", "", true) {
                        copy_all = true;
                    }
                    if p.cell.is_some() {
                        u.separator();
                        if let Some(a) = table_items(u) {
                            table_action = Some((j, a));
                        }
                    }
                });
                if let Some((range, old, st)) = style_change {
                    p.format(range, old, st);
                    v.edit();
                    out.response.request_focus();
                }
                // GPUI relinquishes focus on an outside click while creating
                // the text widget. Transfer that click after the widget runs.
                if needs_focus {
                    out.response.request_focus();
                }
                if out.response.clicked() {
                    v.graphic.close();
                }
                if out.response.has_focus() || out.response.clicked() {
                    v.word_range = out.cursor_range.map(|c| (j, c.as_sorted_char_range()));
                    next = Some(j)
                }
                if out.response.changed() {
                    if let Some(old) = previous {
                        p.reflow(&old);
                    }
                    v.typing(j as u64)
                }
            }
            if let Some(j) = next {
                v.index = j
            }
            if paste_here {
                ui.memory_mut(|m| {
                    m.request_focus(base_id.with(("paragraph", v.revision, v.index)))
                });
                ui.ctx().send(HostCommand::RequestPaste);
            }
            if copy_all {
                copy_document(ui.ctx(), d, v);
            }
        });
    if let Some((j, a)) = table_action {
        change_table(d, v, j, a);
    }
    let count = paper.characters;
    let page_count = pages.len();
    if v.changed {
        ui.ctx().request_repaint();
    } else {
        v.paper = Some(paper);
    }
    format!(
        "第 {page} / {} 页      {count} 字      第 {} 段",
        page_count,
        v.index + 1
    )
}

fn paragraph_controls(ui: &mut Pane, p: &mut Paragraph, v: &mut View) {
    let old = (
        p.indent,
        p.line_spacing,
        p.before,
        p.after,
        p.list,
        p.page_break,
    );
    ui.menu_button("段落", |ui| {
        if p.cell.is_none() {
            ui.horizontal(|u| {
                u.label("列表");
                for (style, caption) in [
                    (None, "无"),
                    (Some(List::Bullet), "•  项目符号"),
                    (Some(List::Number), "1.  编号"),
                ] {
                    u.selectable_value(&mut p.list, style, caption);
                }
            });
            ui.separator();
            ui.horizontal(|u| {
                u.label("左缩进");
                if tool(u, Icon::Minus, "减少缩进") {
                    p.indent = (p.indent - 18.).max(0.);
                }
                u.add(
                    DragValue::new(&mut p.indent)
                        .range(0.0..=280.)
                        .suffix(" pt"),
                );
                if tool(u, Icon::Plus, "增加缩进") {
                    p.indent = (p.indent + 18.).min(280.);
                }
            });
        }
        ui.horizontal(|u| {
            u.label("行距");
            for s in [1., 1.15, 1.5, 2.] {
                u.selectable_value(&mut p.line_spacing, s, s.to_string());
            }
            u.add(
                DragValue::new(&mut p.line_spacing)
                    .speed(0.05)
                    .range(1.0..=3.0),
            );
        });
        if p.cell.is_none() {
            ui.horizontal(|u| {
                u.label("段前");
                u.add(
                    DragValue::new(&mut p.before)
                        .range(0.0..=100.)
                        .suffix(" pt"),
                );
                u.label("段后");
                u.add(DragValue::new(&mut p.after).range(0.0..=100.).suffix(" pt"));
            });
            ui.checkbox(&mut p.page_break, "段前分页");
        }
    });
    if p.line_spacing != old.1 {
        p.set_multiple_spacing(p.line_spacing);
    }
    if old
        != (
            p.indent,
            p.line_spacing,
            p.before,
            p.after,
            p.list,
            p.page_break,
        )
    {
        v.edit();
    }
}
#[derive(Clone, Copy)]
struct Format<'a> {
    objects: &'a [qingban::office::word::Drawing],
    tabs: &'a [qingban::office::word::TabStop],
    tab_interval: f32,
    inset: f32,
    terminal_break: bool,
    cuts: Option<&'a qingban::office::word::Exclusions>,
    style: RunStyle,
    first: f32,
    height: f32,
    justify: bool,
    baseline: Option<f32>,
}
impl<'a> Format<'a> {
    fn new(p: &'a Paragraph) -> Self {
        Self::with_objects(p, &p.drawings, &p.tabs)
    }
    fn with_objects(
        p: &Paragraph,
        objects: &'a [qingban::office::word::Drawing],
        tabs: &'a [qingban::office::word::TabStop],
    ) -> Self {
        let mut style = p.style;
        if p.text.is_empty()
            && let Some(d) = objects.first()
        {
            style.align = d.align;
        }
        Self {
            objects,
            tabs,
            inset: p.inset(),
            tab_interval: p.tab_interval(),
            terminal_break: p.break_after(),
            cuts: None,
            style,
            first: p.first_indent(),
            height: p.line_height(p.largest_size()),
            baseline: p.grid_baseline(p.largest_size()),
            justify: p.justified(),
        }
    }
}
fn face(style: RunStyle, scale: f32) -> Typeface {
    let mut f = if style.bold {
        heavy(style.size * scale)
    } else {
        font(style.size * scale)
    };
    f.family = style.font;
    f
}

fn rich_layout(
    ui: &Pane,
    text: &str,
    spans: &[Run],
    format: Format<'_>,
    w: f32,
    scale: f32,
    starts: &[(usize, Delta)],
) -> std::sync::Arc<ParagraphLayout> {
    let fallback = format.style;
    let mut job = text::AttributedText::default();
    job.width = w.max(1.);
    let row_height = format.height * scale;
    if text.is_empty() {
        job.append(
            "",
            TextFormat {
                font_id: face(fallback, scale),
                line_height: Some(row_height),
                ..Default::default()
            },
        );
    }
    let mut offset = 0;
    let mut chars = text
        .char_indices()
        .map(|(i, _)| i)
        .chain([text.len()])
        .enumerate()
        .peekable();
    for run in spans.iter().copied().chain([Run {
        end: usize::MAX,
        style: fallback,
    }]) {
        while chars.peek().is_some_and(|(i, _)| *i < run.end) {
            chars.next();
        }
        let end = chars.peek().map_or(text.len(), |(_, b)| *b);
        if end <= offset {
            continue;
        }
        let style = run.style;
        let size = (style.size * scale).clamp(1., 512.);
        job.append(
            &text[offset..end],
            TextFormat {
                font_id: face(style, scale),
                color: rgb(style.color),
                italics: style.italic,
                underline: if style.underline {
                    Stroke::new((size * 0.055).max(1.), rgb(style.color))
                } else {
                    Stroke::NONE
                },
                line_height: Some(row_height),
                ..Default::default()
            },
        );
        offset = end;
    }
    let mut layout = ui.text_system(|f| {
        f.layout_paragraph(
            job,
            text::ParagraphFormat {
                first: format.first * scale,
                justify: format.justify,
                hanging_spaces: true,
                tab_interval: format.tab_interval * scale,
                tab_origin: -format.inset * scale,
                word_tabs: format
                    .tabs
                    .iter()
                    .map(|t| qingban::office::word::TabStop {
                        pos: (t.pos - format.inset) * scale,
                        ..*t
                    })
                    .collect(),
                cuts: format.cuts.map(|c| c.scaled(scale)).unwrap_or_default(),
                inline: format
                    .objects
                    .iter()
                    .map(|d| (d.at, vec2(d.size[0], d.size[1]) * scale))
                    .collect(),
                ..Default::default()
            },
        )
    });
    if let Some(block) = std::sync::Arc::get_mut(&mut layout) {
        if format.terminal_break {
            block.keep_terminal_break_on_page();
        }
        block.position_rows(
            starts,
            w,
            edit::align(fallback.align),
            format.baseline.map(|v| v * scale),
        );
        for row in &mut block.rows {
            if row
                .objects
                .iter()
                .any(|(i, _, _)| format.objects[*i].on_baseline())
            {
                let dy = (row.height - row_height).max(0.) * 0.5;
                row.parts.iter_mut().for_each(|part| part.dy += dy);
            }
        }
    }
    layout
}

fn table_items(u: &mut Pane) -> Option<TableAction> {
    use TableAction::*;
    let mut action = None;
    for (name, a) in [
        ("在下方插入行", AddRow),
        ("在右侧插入列", AddColumn),
        ("删除当前行", DeleteRow),
        ("删除当前列", DeleteColumn),
        ("删除表格", Remove),
    ] {
        if menus::item(u, name, "", true) {
            action = Some(a);
        }
    }
    action
}
fn table_controls(ui: &mut Pane, d: &mut Word, v: &mut View) {
    use qingban::office::word::TableAction::*;
    let mut action = None;
    ui.menu_button("表格", |u| {
        if d.lines[v.index].cell.is_some() {
            action = table_items(u);
        } else {
            let (rows, cols) = v.table_shape.get_or_insert((3, 3));
            u.horizontal(|u| {
                u.add(DragValue::new(rows).range(1..=50).suffix(" 行"));
                u.add(DragValue::new(cols).range(1..=20).suffix(" 列"));
            });
            if u.button("在本段后插入表格").clicked() {
                action = Some(Insert {
                    rows: *rows,
                    cols: *cols,
                });
                u.close();
            }
        }
    });
    if let Some(action) = action {
        change_table(d, v, v.index, action);
    }
}

fn change_table(d: &mut Word, v: &mut View, at: usize, action: TableAction) {
    match d.table(at, action) {
        Ok(idx) => {
            v.goto(idx);
            v.focus = Some(0);
            v.revision += 1;
            v.edit();
        }
        Err(e) => v.message(e.to_string()),
    }
}
