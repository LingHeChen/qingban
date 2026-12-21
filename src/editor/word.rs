use super::*;
use qingban::office::word::{List, Paragraph, Run, TableAction, Word};
pub fn toolbar(ui: &mut Pane, d: &mut Word, v: &mut View) {
    if button(ui, Icon::Panel, "文档大纲", v.sidebar, true) {
        v.sidebar = !v.sidebar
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
        focus = Some((i - 1, d.lines[i - 1].text.chars().count()));
    } else if i + 1 < d.lines.len() && at_end && key(Key::ArrowRight) {
        focus = Some((i + 1, 0))
    } else if range.is_empty()
        && ui.input(|input| input.key_pressed(Key::ArrowUp) || input.key_pressed(Key::ArrowDown))
    {
        let up = ui.input(|input| input.key_pressed(Key::ArrowUp));
        let layout = |p: &Paragraph| {
            let width = p
                .cell
                .map_or(cw, |cell| (cw / cell.cols as f32 - 14. * scale).max(1.));
            rich_layout(
                ui,
                &p.text,
                &p.runs,
                p.style,
                width - p.inset() * scale,
                scale,
                p.line_spacing,
            )
        };
        let from = layout(&d.lines[i]);
        let row = from.row_for(cursor.primary);
        let next = if up {
            i.checked_sub(1)
        } else {
            Some(i + 1).filter(|n| *n < d.lines.len())
        };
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
pub(super) struct Paper {
    geometry: [f32; 3],
    rows: Vec<Row>,
    pages: Vec<Rect>,
    characters: usize,
}
struct Row {
    page: usize,
    index: usize,
    rect: Rect,
    cell: bool,
    marker: String,
}
fn height(ui: &Pane, p: &Paragraph, w: f32, s: f32) -> f32 {
    rich_layout(ui, &p.text, &p.runs, p.style, w, s, p.line_spacing)
        .size()
        .y
        .max(p.style.size * s * p.line_spacing)
        + 2.
}
fn layout_paper(ui: &Pane, d: &Word, geometry: [f32; 3]) -> Paper {
    let scale = geometry[1];
    let pw = 595. * scale;
    let ph = 842. * scale;
    let margin = 61. * scale;
    let cw = pw - 2. * margin;
    let mut rows = Vec::with_capacity(d.lines.len());
    let mut pages = vec![];
    let left = ((geometry[0] - pw) * 0.5).max(20.);
    let mut top = 21.;
    let mut y = top + margin;
    let mut i = 0;
    let mut item = 0;
    while i < d.lines.len() {
        let paragraph = &d.lines[i];
        let table = paragraph.cell;
        let end = table.map_or(i + 1, |cell| {
            i + d.lines[i..]
                .iter()
                .take_while(|l| l.cell.is_some_and(|a| a.row == cell.row))
                .count()
        });
        let n = table.map_or(1, |cell| cell.cols);
        let w = cw / n as f32;
        let width = if table.is_some() {
            (w - 14. * scale).max(1.)
        } else {
            w
        };
        let mut offsets = vec![0f32; n];
        let mut new = vec![];
        for j in i..end {
            let p = &d.lines[j];
            let col = p.cell.map_or(0, |c| c.col);
            item = if p.list == Some(List::Number) {
                item + 1
            } else {
                0
            };
            let inset = p.inset() * scale;
            let width = (width - inset).max(5.);
            let h = height(ui, p, width, scale)
                + p.images
                    .iter()
                    .map(|im| (im.height * scale).min(width * im.height / im.width))
                    .sum::<f32>();
            let x = left + margin + col as f32 * w + inset;
            new.push(Row {
                page: 0,
                index: j,
                rect: Rect::from_min_size(pos2(x, offsets[col]), vec2(w - inset, h)),
                marker: p.marker(item),
                cell: table.is_some(),
            });
            offsets[col] += h;
        }
        let extra = if table.is_some() { 9. * scale } else { 0. };
        let h = offsets.into_iter().fold(0., f32::max) + extra;
        if y > top + margin
            && (paragraph.page_break || y + h + paragraph.before * scale > top + ph - margin)
        {
            let bottom = (top + ph).max(y + margin);
            pages.push(Rect::from_min_max(pos2(left, top), pos2(left + pw, bottom)));
            top = bottom + 20.;
            y = top + margin;
        }
        if table.is_none() {
            y += paragraph.before * scale
        }
        for mut row in new {
            row.page = pages.len();
            if row.cell && row.rect.top() == 0. {
                row.rect.max.y = h;
            }
            row.rect = row.rect.translate(vec2(0., y));
            rows.push(row);
        }
        y += h + if table.is_none() {
            paragraph.after * scale
        } else {
            0.
        };
        i = end;
    }
    let bottom = (top + ph).max(y + margin);
    pages.push(Rect::from_min_max(pos2(left, top), pos2(left + pw, bottom)));
    let count = d
        .lines
        .iter()
        .map(|p| p.text.chars().filter(|c| !c.is_whitespace()).count())
        .sum::<usize>();
    Paper {
        geometry,
        rows,
        pages,
        characters: count,
    }
}
pub fn show(ui: &mut Pane, d: &mut Word, v: &mut View) -> String {
    let mut area = ui.max_rect();
    if v.sidebar {
        outline(ui, d, v, &mut area)
    }
    let mut main = sub(ui, area, "paper");
    if v.fit {
        v.zoom = ((area.width() - 50.) / 762.).clamp(0.4, 2.)
    }
    let zoom = v.zoom;
    let scale = zoom * 1.28;
    let pw = 595. * scale;
    let margin = 61. * scale;
    let cw = pw - margin * 2.;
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
    let bottom = pages.last().unwrap().bottom();
    let mut page = rows[v.index].page + 1;
    let base_id = ui.id();
    let only_one = d.lines.len() == 1;
    let mut table_action = None;
    Scroller::both()
        .id_salt("word")
        .auto_shrink([false, false])
        .show(&mut main, |ui| {
            ui.set_min_size(vec2(pw + 40., bottom + 20.));
            let origin = ui.min_rect().min.to_vec2();
            let mut blank_click = None;
            let mut paste_here = false;
            let mut copy_all = false;
            let clip = ui.clip_rect().translate(-origin).expand(18.);
            let first = pages.partition_point(|p| p.bottom() < clip.top());
            let end = pages.partition_point(|p| p.top() <= clip.bottom());
            let start_row = rows.partition_point(|r| r.page < first);
            let end_row = rows.partition_point(|r| r.page < end);
            let visible = &rows[start_row..end_row];
            if !v.jump && !(first..end).contains(&rows[v.index].page) {
                page = (first + 1).min(pages.len());
            }
            for (page_id, sheet) in pages.iter().enumerate().take(end).skip(first) {
                let rect = sheet.translate(origin);
                if ui.is_rect_visible(rect) {
                    frame(ui.painter(), rect, 1, WHITE, LINE);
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
                && let Some(near) = visible.iter().min_by(|a, b| {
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
            let extra = (!(start_row..end_row).contains(&v.index)).then(|| &rows[v.index]);
            for row in visible.iter().chain(extra) {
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
                if row.cell {
                    frame(
                        ui.painter(),
                        rect,
                        0,
                        if p.style.bold { PALE } else { WHITE },
                        LINE,
                    );
                    rect = rect.shrink2(vec2(7., 4.5) * scale);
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
                for pic in &p.images {
                    let w = (pic.width * scale).min(rect.width());
                    let h = w * pic.height / pic.width;
                    let r = Rect::from_min_size(
                        rect.min + vec2((rect.width() - w) * 0.5, 0.),
                        vec2(w, h),
                    );
                    edit::image(ui, v, pic, r);
                    rect.min.y += h;
                }
                let st = p.style;
                let spacing = p.line_spacing;
                if !row.marker.is_empty() && !row.cell {
                    label(
                        ui.painter(),
                        rect.left_top() + vec2(-6. * scale, st.size * scale * spacing * 0.5),
                        Align2::RIGHT_CENTER,
                        &row.marker,
                        font(st.size * scale),
                        rgb(st.color),
                    );
                }
                let previous = p.tracks_positions().then(|| p.text.clone());
                let mut lay = |u: &Pane, s: &str, width: f32| {
                    rich_layout(u, s, &p.runs, st, width, scale, spacing)
                };
                let mut inner = sub(ui, rect.expand2(vec2(0., 1.)), ("p", j));
                let needs_focus = j == v.index && v.focus.is_some();
                if needs_focus && let Some(pos) = v.focus.take() {
                    edit::focus(&mut inner, id, pos, pos)
                }
                let hint = if only_one && p.images.is_empty() {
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
                    .font(font(st.size * scale))
                    .text_color(rgb(st.color))
                    .horizontal_align(edit::align(st.align))
                    .layouter(&mut lay)
                    .hint_text(hint)
                    .show(&mut inner);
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
fn rich_layout(
    ui: &Pane,
    text: &str,
    spans: &[Run],
    fallback: RunStyle,
    w: f32,
    scale: f32,
    spacing: f32,
) -> std::sync::Arc<ParagraphLayout> {
    if spans.is_empty() || text.is_empty() {
        return edit::layout(ui, text, fallback, w, scale, spacing);
    }
    let mut job = text::AttributedText::default();
    job.width = w.max(1.);
    let mut offset = 0;
    let mut chars = text
        .char_indices()
        .map(|(i, _)| i)
        .chain([text.len()])
        .enumerate()
        .peekable();
    let row_height = spans
        .iter()
        .map(|r| r.style.size)
        .fold(fallback.size, f32::max)
        * scale
        * spacing;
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
                font_id: if style.bold { heavy(size) } else { font(size) },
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
    ui.text_system(|f| f.layout_job(job))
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
