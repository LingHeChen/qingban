use super::*;
mod bar;
pub(super) mod catalog;
mod cells;
mod find;
mod formatting;
pub(super) use formatting::FormatBrush;
mod mail_merge;
pub(super) use mail_merge::{MailMerge, merge_dialog};
mod outline;
pub(super) use outline::{Outline, focused as outline_focused};
mod page;
mod paper;
mod picture;
mod review;
mod ruler;
pub(super) use review::ReviewPanel;
mod selection;
pub(super) use paper::Paper;
use paper::{dimensions, layout_paper};
use qingban::office::word::{List, Paragraph, Run, TableAction, Word};
pub(super) use selection::Selection;

fn insert_picture(d: &mut Word, v: &mut View, pic: Picture) -> Result<()> {
    let i = v.index;
    ensure!(
        d.lines
            .get(i)
            .is_some_and(|p| !p.is_toc() && !p.has_revisions()),
        "请在目录和修订内容之外选择正文段落"
    );
    d.insert_image(i, pic)?;
    // The image and its trailing paragraph shift subsequent text field IDs.
    v.goto(i + 2);
    v.revision += 1;
    v.paper = None;
    v.focus = Some(0);
    v.edit();
    Ok(())
}

pub(super) fn paste_picture(
    ctx: &CanvasContext,
    d: &mut Word,
    v: &mut View,
    pic: Picture,
) -> Result<()> {
    ensure!(
        !v.word_tracking && v.word_review.is_none() && !v.merging(),
        "请先结束修订或关闭审阅、邮件合并面板"
    );
    ensure!(!v.find.open, "请先关闭查找栏，再粘贴图片");
    ensure!(
        !outline::focused(ctx) && v.graphic.target.is_none() && !ctx.input(|i| i.preedit.is_some()),
        "请先结束当前编辑，再点击正文粘贴图片"
    );
    ensure!(
        v.word_selection.cells.is_none() && v.word_selection.span().is_none(),
        "请在一个正文段落内粘贴图片"
    );
    insert_picture(d, v, pic)
}

pub fn toolbar(ui: &mut Pane, d: &mut Word, v: &mut View, width: f32) {
    let plan = bar::Layout::for_width(width);
    ui.spacing_mut().item_spacing.x = 1.;
    ui.spacing_mut().button_padding.x = 5.;
    ui.style_mut().override_font_id = Some(font(13.));
    if v.word_review.is_some() || v.merging() {
        ui.disable();
    }
    if button(ui, Icon::Panel, "文档大纲", v.sidebar, true) {
        v.sidebar = !v.sidebar;
        if !v.sidebar && outline::focused(ui.ctx()) {
            ui.memory_mut(|m| m.stop_text_input());
        }
    }
    if v.word_tracking {
        review::toolbar(ui, d, v);
        if v.word_tracking && ui.button("结束修订").clicked() {
            review::toggle(v);
        }
        if tool(ui, Icon::Copy, "复制全文") {
            copy_document(ui.ctx(), d, v);
        }
        ui.label(
            Caption::new("文字修订中  ·  仅记录普通正文的文字变化")
                .color(GREEN)
                .size(12.5),
        );
        return;
    }
    let mut insert = None;
    bar::menu(ui, "插入", 232., |u| {
        insert = graphic::insert_items(u, false);
    });
    if let Some(choice) = insert {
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
    let is_toc = d.lines[v.index].is_toc();
    let revised = d.lines[v.index].has_revisions();
    bar::divider(ui);
    ui.add_enabled_ui(!is_toc && !revised, |ui| {
        formatting::controls(ui, d, v, plan)
    });
    page::menu(ui, d, v);
    ui.add_enabled_ui(!is_toc, |ui| {
        ui.add_enabled_ui(!revised, |ui| table_controls(ui, d, v));
    });
    review::toolbar(ui, d, v);
    if plan.brush {
        FormatBrush::toolbar(ui, d, v);
    }
    if plan.mail {
        mail_merge::toolbar(ui, d, v);
    }
    let mut image = false;
    let mut copy = false;
    if !plan.extras {
        bar::trigger(ui, "更多", "", 30., 186., false, |u| {
            if !plan.brush
                && menus::item(
                    u,
                    if v.word_brush.is_some() {
                        "取消格式刷"
                    } else {
                        "格式刷"
                    },
                    "",
                    !v.word_selection.protected(),
                )
                && v.word_brush.take().is_none()
            {
                FormatBrush::start(d, v, selection::selected(v));
            }
            image = menus::item(u, "插入图片", "", true);
            copy = menus::item(u, "复制全文", "", true);
            if !plan.mail {
                u.separator();
                if menus::item(u, "邮件合并", "", true) {
                    mail_merge::open(u.ctx(), d, v);
                }
            }
        });
    } else {
        bar::divider(ui);
        image = tool(ui, Icon::Image, "在本段后插入图片");
        copy = tool(ui, Icon::Copy, "复制全文");
    }
    if image {
        v.pick(panel::IMAGES, |data, v, paths| {
            let Body::Word(d) = data else { return };
            for path in paths {
                if let Err(e) = Picture::from_path(&path).and_then(|pic| insert_picture(d, v, pic))
                {
                    v.message(e.to_string());
                    break;
                }
            }
        });
    }
    if copy {
        copy_document(ui.ctx(), d, v);
    }
}
fn copy_document(ctx: &CanvasContext, d: &Word, v: &mut View) {
    let i = d.lines.len() - 1;
    selection::copy(
        ctx,
        d,
        qingban::office::word::TextSpan::new((0, 0), (i, d.lines[i].text.chars().count())),
    );
    v.message("已复制正文");
}
fn text_id(ui: &Pane, v: &View, i: usize) -> Id {
    ui.id().with(("paragraph", v.revision, i))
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
    interactive: bool,
) -> Option<picture::Action> {
    if p.drawings.is_empty() {
        return None;
    }
    let mut action = None;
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
                Graphic::Image(pic) => {
                    edit::image(ui, v, pic, rect);
                    if interactive && let Some(c) = picture::interact(ui, rect, pic, j, i) {
                        action = Some(c);
                    }
                }
                Graphic::Chart(obj) | Graphic::SmartArt(obj) => {
                    graphic::embedded(ui, v, rect, graphic::Target::Word(j, i), obj);
                }
                Graphic::Equation(scene) => {
                    super::slides::paint_drawing(ui, rect, drawing.size[0], scene, v)
                }
            }
        }
    }
    action
}
pub fn show(ui: &mut Pane, d: &mut Word, v: &mut View) -> String {
    let mut area = ui.max_rect();
    let sidebar = v.sidebar.then(|| outline::reserve(ui, &mut area));
    let ruler = ruler::reserve(ui, &mut area, v);
    let mut main = sub(ui, area, "paper");
    let ([w, _], margins) = dimensions(d);
    if v.fit {
        v.zoom = ((area.width() - 50.) / (w * 1.28)).clamp(0.4, 2.)
    }
    v.gesture(ui, area);
    let scale = v.zoom * 1.28;
    let cw = (w - margins[1] - margins[3]) * scale;
    if v.word_review.is_some() || v.merging() {
        main.disable();
    } else {
        selection::keys(ui, d, v, cw, scale);
    }
    // Text shaping and pagination are invalidated by edits or a change of
    // scale, not by a scroll, a hover, a caret blink or switching back to a tab.
    let geometry = [area.width(), scale, ui.ctx().pixels_per_point()];
    let mut paper = v
        .paper
        .take()
        .filter(|p| !v.changed && p.geometry == geometry)
        .unwrap_or_else(|| layout_paper(ui, d, geometry));
    let rows = &paper.rows;
    let pages = &paper.pages;
    let bottom = pages.last().unwrap().rect.bottom();
    let mut page = rows[v.index].page + 1;
    let original = v.index;
    let mut reading = original;
    let base_id = ui.id();
    let only_one = d.lines.len() == 1;
    let native_toc = matches!(
        d.toc_status(),
        qingban::office::word::TocStatus::Editable(_)
    );
    let mut table_action = None;
    let mut picture_action = None;
    Scroller::both()
        .id_salt("word")
        .zoom_anchor(scale, pages[0].rect.min.to_vec2())
        .auto_shrink([false, false])
        .show(&mut main, |ui| {
            ui.set_min_size(vec2(paper.width + 40., bottom + 20.));
            let origin = ui.min_rect().min.to_vec2();
            let mut blank_click = None;
            let mut paste_here = None;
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
            if sidebar.is_some() && !v.jump {
                // Scrolling away from a caret must not move it. Follow the first
                // visible paragraph in the navigation pane instead.
                let viewport = ui.clip_rect().translate(-origin);
                let current = rows[v.index].rect;
                let top = viewport.top() + 8.;
                if (current.bottom() < top || current.top() > viewport.bottom())
                    && let Some(row) = visible
                        .clone()
                        .find(|r| r.rect.bottom() >= top)
                        .or_else(|| visible.clone().next_back())
                {
                    reading = row.index;
                }
            }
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
                        paste_here = selection::menu::paste_menu(
                            u,
                            true,
                            !v.word_tracking && d.lines[v.index].can_paste_format(),
                        );
                        copy_all = menus::item(u, "复制全文", "", true);
                    });
                }
            }
            let mut next = None;
            let mut menu_action = None;
            let mut toc_click = None;
            let mut drag = selection::Drag::begin(ui, v, base_id);
            if blank_click.is_some() {
                v.word_selection = Selection::default();
                v.word_range = None;
            }
            if let Some(pt) = blank_click
                && let Some(index) = paper.repeated_at(pt)
            {
                v.goto(index);
                v.focus = Some(0);
            } else if let Some(pt) = blank_click
                && let Some(near) = visible.clone().min_by(|a, b| {
                    let distance = |row: &paper::Row| {
                        let d = row.rect.distance_sq_to_pos(pt);
                        if row.cell_rect.is_some_and(|r| r.contains(pt)) {
                            -1. / (1. + d)
                        } else {
                            d
                        }
                    };
                    distance(a).total_cmp(&distance(b))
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
            let requested = v.jump.then_some(v.index);
            for row in visible.chain(extra) {
                let j = row.index;
                let p = &mut d.lines[j];
                let id = base_id.with(("paragraph", v.revision, j));
                let mut rect = row.rect.translate(origin);
                let reveal = j == v.index && v.jump;
                if reveal {
                    v.jump = false;
                }
                if !reveal
                    && !ui.is_rect_visible(rect.expand(18.))
                    && !(j == v.index && v.focus.is_some())
                    && !ui.memory(|m| m.has_focus(id))
                {
                    continue;
                }
                if v.word_selection.cells.is_some_and(|r| r.contains(j)) {
                    let area = row.cell_rect.unwrap_or(row.rect).translate(origin);
                    ui.painter().rect_filled(area, 0, GREEN.fade(0.19));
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
                let highlight = v.word_selection.highlight(j, p);
                let record = v.word_tracking && p.can_record();
                let previous = (record || p.tracks_positions()).then(|| p.text.clone());
                let mut lay = |u: &Pane, s: &str, _: f32| {
                    rich_layout(u, s, &p.runs, format, row.line_width, scale, &row.starts)
                };
                let mut inner = sub(ui, rect, ("p", j));
                let needs_focus = j == v.index && v.focus.is_some();
                if needs_focus && let Some(pos) = v.focus.take() {
                    let selection = v.word_reveal.take().unwrap_or(pos..pos);
                    edit::focus(&mut inner, id, selection.start, selection.end)
                }
                let revised = p.has_revisions() && !record;
                let blocked = v.word_tracking && !record;
                let hint = if only_one && !revised && p.images.is_empty() && p.drawings.is_empty() {
                    "开始输入正文…"
                } else {
                    ""
                };
                let is_toc = p.is_toc();
                let mut out = TextField::multiline(&mut p.text)
                    .interactive(!is_toc && !revised && !blocked)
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
                    .selection_highlight(highlight)
                    .hint_text(hint)
                    .show(&mut inner);
                let target = find::highlight(ui, v, j, &out);
                if reveal {
                    ui.scroll_to_rect(target.unwrap_or(rect).expand(16.), None);
                }
                if let Some(a) = paint_inline(
                    ui,
                    j,
                    v,
                    p,
                    &out.paragraph,
                    out.paragraph_pos,
                    !is_toc && !revised && !v.word_tracking,
                ) {
                    picture_action = Some(a);
                }
                if is_toc {
                    let link = native_toc && p.text.contains('\t');
                    let hit = ui.interact(rect, id.with("toc-entry"), Interaction::click());
                    let hit = if link {
                        hit.on_hover_cursor(Cursor::PointingHand)
                            .on_hover_text("跳转到标题")
                    } else {
                        hit
                    };
                    if hit.clicked() {
                        toc_click = Some((j, link));
                    }
                    menus::show(&hit, |u| {
                        if link && menus::item(u, "跳转到标题", "", true) {
                            toc_click = Some((j, true));
                        }
                        if menus::item(u, "复制目录文字", "", true) {
                            u.ctx().copy_text(p.text.clone());
                        }
                    });
                    continue;
                }
                if let Some((mode, span)) = review::marks(ui, j, p, &out) {
                    menu_action = Some(selection::menu::Action::Review(mode, span));
                }
                if revised {
                    if let Some(span) = review::tracked(ui, j, p, &out) {
                        menu_action = Some(selection::menu::Action::Review(
                            review::Mode::Revision,
                            span,
                        ));
                    }
                    continue;
                }
                if blocked {
                    let hit = ui
                        .interact(rect, id.with("tracking-locked"), Interaction::click())
                        .on_hover_text("文字修订只支持普通正文，请先结束修订再编辑此处");
                    if hit.clicked() {
                        v.message("该段落含表格、域或对象，请先结束文字修订");
                    }
                    menus::show(&hit, |u| {
                        if menus::item(u, "复制本段", "", true) {
                            u.ctx().copy_text(p.text.clone());
                        }
                    });
                    continue;
                }
                drag.observe(
                    v,
                    j,
                    &out,
                    ui.clip_rect(),
                    row.cell_rect.map(|r| r.translate(origin)),
                );
                if let Some(action) = selection::menu::show(&mut out, p, j, v, &paper) {
                    menu_action = Some(action);
                }
                // GPUI relinquishes focus on an outside click while creating
                // the text widget. Transfer that click after the widget runs.
                if needs_focus {
                    out.response.request_focus();
                }
                if out.response.clicked() {
                    v.graphic.close();
                }
                if v.word_selection.span().is_none()
                    && v.word_selection.cells.is_none()
                    && (out.response.clicked()
                        || out.response.has_focus() && requested.is_none_or(|at| at == j))
                {
                    v.word_range = out.cursor_range.map(|c| (j, c.as_sorted_char_range()));
                    next = Some(j)
                }
                if out.response.changed() {
                    v.word_selection = Selection::default();
                    if let Some(old) = previous {
                        if record {
                            let caret = out.cursor_range.map_or(usize::MAX, |r| r.primary.index);
                            if let Err(e) = p.record_edit(old, caret, &review::author(ui.ctx())) {
                                v.message(e.to_string());
                                continue;
                            }
                        } else {
                            p.reflow(&old);
                        }
                    }
                    // Tracking must never merge its undo group into ordinary typing.
                    v.typing(j as u64 | (u64::from(record) << 63))
                }
            }
            if let Some((i, link)) = toc_click {
                if link {
                    if let Some(target) = d.toc_target(i) {
                        v.goto(target);
                        v.focus = Some(0);
                    } else {
                        v.message("标题已变化，请在「页面 → 自动目录」中刷新目录");
                    }
                } else {
                    v.goto(i);
                    v.jump = false;
                    v.message(if native_toc {
                        "请在「页面 → 自动目录」中刷新或移除目录"
                    } else {
                        "此目录含外部格式或复杂域，仅可查看"
                    });
                }
            } else if let Some(j) = next {
                v.index = j
            }
            let paint = v.word_brush.is_some() && drag.released(v);
            drag.finish(ui, d, v, base_id);
            if paint && let Some(brush) = v.word_brush.take() {
                brush.apply(d, v, selection::selected(v));
            }
            if let Some(resize) = cells::dimensions::interact(ui, d, v, &paper, &indices, origin) {
                resize.apply(ui.ctx(), d, v);
            }
            if let Some(action) = menu_action {
                table_action = action.apply(ui, d, v, base_id);
            }
            if let Some(mode) = paste_here {
                ui.memory_mut(|m| {
                    m.request_focus(base_id.with(("paragraph", v.revision, v.index)))
                });
                mode.request(ui.ctx(), v);
            }
            if copy_all {
                copy_document(ui.ctx(), d, v);
            }
            if let Some(bar) = &ruler {
                ruler::show(bar, ui, d, v, &paper, origin);
            }
        });
    if let Some(a) = picture_action {
        a.apply(d, v);
    }
    if let Some((j, a)) = table_action {
        change_table(d, v, j, a);
    }
    ReviewPanel::dialog(ui.ctx(), d, v);
    let count = paper.words;
    let page_count = pages.len();
    if let Some(sidebar) = sidebar {
        if v.index != original || v.jump {
            reading = v.index;
        }
        outline::show(sidebar, d, v, &mut paper, reading);
    }
    if v.changed {
        v.word_brush = None;
        ui.ctx().request_repaint();
    } else {
        v.paper = Some(paper);
    }
    if v.word_tracking {
        let note = if d.lines[v.index].can_record() {
            "文字修订中 · Shift+Enter 换行"
        } else {
            "文字修订中 · 此段只读"
        };
        return format!("第 {page} / {page_count} 页      {count} 字      {note}");
    }
    if d.lines[v.index].has_revisions() && v.word_selection.span().is_none() {
        return format!(
            "第 {page} / {page_count} 页      {count} 字      本段有修订 · 单击查看或处理"
        );
    }
    if d.lines[v.index].is_toc() && v.word_selection.span().is_none() {
        let note = if native_toc {
            "在「页面 → 自动目录」中刷新"
        } else {
            "外部目录 · 只读"
        };
        return format!("第 {page} / {page_count} 页      {count} 字      {note}");
    }
    if v.word_brush.is_some() {
        return format!("第 {page} / {page_count} 页      格式刷  ·  单击段落或拖选文字，Esc 取消");
    }
    if let Some(range) = v.word_selection.cells {
        let [r, c] = range.size();
        let note = if v.word_selection.protected() {
            " · 仅可复制文字"
        } else {
            ""
        };
        return format!(
            "第 {page} / {page_count} 页      {count} 字      已选 {r} 行 × {c} 列{note}"
        );
    }
    if let Some(span) = v.word_selection.span() {
        let n = selection::paragraphs(span).len();
        let mode = if v.word_selection.protected() {
            " · 仅可复制文字"
        } else {
            ""
        };
        return format!("第 {page} / {page_count} 页      {count} 字      已选 {n} 段{mode}");
    }
    format!(
        "第 {page} / {} 页      {count} 字      第 {} 段",
        page_count,
        v.index + 1
    )
}

// GPUI clips a field at its left edge. Start at the leftmost of the
// first and subsequent lines, then use positive offsets inside the field.
fn frame_inset(p: &Paragraph) -> f32 {
    (p.inset() + p.first_indent().min(0.)).max(0.)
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
        style.align = p.inline_alignment();
        Self {
            objects,
            tabs,
            inset: frame_inset(p),
            tab_interval: p.tab_interval(),
            terminal_break: p.break_after(),
            cuts: None,
            style,
            first: p.first_indent().max(-p.inset()),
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
        let mut style = run.style;
        let (drawn, shift) = style.effects.script.metrics(style.size);
        // With no explicit baseline GPUI centers each font within the line.
        // Compensate for the smaller font before applying the script offset.
        let center = if format.baseline.is_none() {
            (style.size - drawn) * 0.32
        } else {
            0.
        };
        style.size = drawn;
        let size = (style.size * scale).clamp(1., 512.);
        let stroke = Stroke::new((size * 0.055).max(1.), rgb(style.color));
        job.append(
            &text[offset..end],
            TextFormat {
                font_id: face(style, scale),
                color: rgb(style.color),
                italics: style.italic,
                underline: if style.underline {
                    stroke
                } else {
                    Stroke::NONE
                },
                strikethrough: match style.effects.strike {
                    qingban::Strike::None => Stroke::NONE,
                    qingban::Strike::Single => stroke,
                    qingban::Strike::Double => Stroke::new(stroke.width * 1.65, stroke.color),
                },
                background: style.effects.highlight.rgb().map_or(Ink::TRANSPARENT, rgb),
                baseline_shift: (shift + center) * scale,
                line_height: Some(row_height),
            },
        );
        offset = end;
    }
    let mut layout = ui.text_system(|f| {
        f.layout_paragraph(
            job,
            text::ParagraphFormat {
                first: format.first.max(0.) * scale,
                rest: (-format.first).max(0.) * scale,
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

fn table_items(u: &mut Pane, p: &Paragraph) -> Option<TableAction> {
    use TableAction::*;
    let mut action = None;
    for (name, a) in [
        ("在上方插入行", AddRowAbove),
        ("在下方插入行", AddRow),
        ("在左侧插入列", AddColumnLeft),
        ("在右侧插入列", AddColumn),
    ] {
        if menus::item(u, name, "", true) {
            action = Some(a);
        }
    }
    if let Some(repeated) = p.first_row_header()
        && menus::item(
            u,
            if repeated {
                "取消重复首行"
            } else {
                "跨页重复首行"
            },
            "",
            true,
        )
    {
        action = Some(RepeatHeader(!repeated));
    }
    u.separator();
    for (name, a) in [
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
    let mut cell_action = None;
    bar::menu(ui, "表格", 308., |u| {
        if d.lines[v.index].cell.is_some() {
            let p = &d.lines[v.index];
            cell_action = cells::menu(u, v.index, p, v.word_selection.cells, v.paper.as_ref());
            if p.regular_table() {
                u.separator();
                action = table_items(u, p);
            }
        } else {
            if menus::item(u, "从剪贴板插入表格", "", true) {
                cell_action = Some(cells::Action::Insert);
            }
            u.separator();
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
    } else if let Some(action) = cell_action {
        action.apply(ui.ctx(), d, v);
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
