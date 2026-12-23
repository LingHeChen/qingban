use super::*;
use qingban::office::slides::{Deck, Geometry, Shape as Object, Slide};
mod animation;
mod geometry;
mod inspector;
pub(super) use inspector::Inspector;
mod objects;
pub(super) use objects::Tools;
mod paint;

pub(super) fn paint_drawing(ui: &mut Pane, rect: Rect, width: f32, scene: &Slide, v: &mut View) {
    paint::slide(ui, rect, width, scene, v, false, None);
}
pub(super) use paint::embedded as paint_embedded;
mod rich;
mod rotated;
mod show;
pub(super) mod speaker;
mod transition;
pub(super) use show::{Presentation, present};

enum SlideAction {
    New,
    Duplicate,
    Remove,
    Present { windowed: bool },
    Settings,
    Hidden,
    AddText,
}

fn slide_menu(resp: &Hit, can_delete: bool, hidden: bool) -> Option<SlideAction> {
    let mut result = None;
    menus::show(resp, |u| {
        use SlideAction::*;
        if menus::item(u, "从此页放映", "F5", true) {
            result = Some(Present { windowed: false });
        }
        if menus::item(u, "在窗口中放映", "⇧ F5", true) {
            result = Some(Present { windowed: true });
        }
        if menus::item(u, "切换、动画和备注", "", true) {
            result = Some(Settings)
        }
        if menus::item(
            u,
            if hidden {
                "取消隐藏"
            } else {
                "隐藏幻灯片"
            },
            "",
            true,
        ) {
            result = Some(Hidden)
        }
        u.separator();
        if menus::item(u, "添加文本框", "", true) {
            result = Some(AddText);
        }
        if menus::item(u, "新建幻灯片", "", true) {
            result = Some(New);
        }
        if menus::item(u, "复制幻灯片", "", true) {
            result = Some(Duplicate);
        }
        if menus::item(u, "删除幻灯片", "", can_delete) {
            result = Some(Remove);
        }
    });
    result
}
fn apply(ctx: &CanvasContext, d: &mut Deck, v: &mut View, action: SlideAction) {
    match action {
        SlideAction::New | SlideAction::Duplicate => {
            let page = if matches!(action, SlideAction::New) {
                match d.blank_after(v.index) {
                    Ok(page) => page,
                    Err(e) => return v.message(format!("无法新建幻灯片 · {e}")),
                }
            } else {
                d.slides[v.index].duplicate()
            };
            d.slides.insert(v.index + 1, page);
            d.refresh_numbers(v.index + 1..d.slides.len());
            v.goto(v.index + 1);
            v.edit();
        }
        SlideAction::Remove => {
            objects::select(v, None);
            remove(d, v);
        }
        SlideAction::Present { windowed } => v.start_presentation(ctx, windowed),
        SlideAction::Settings => v.inspector.open(),
        SlideAction::Hidden => {
            let page = &mut d.slides[v.index];
            page.set_hidden(!page.scene.hidden);
            v.edit();
        }
        SlideAction::AddText => {
            let objects = &mut d.slides[v.index].shapes;
            objects.push(Object::textbox(
                d.width * 0.25,
                d.height * 0.4,
                d.width * 0.5,
                d.height * 0.2,
                "输入文字",
            ));
            objects::select(v, Some(objects.len() - 1));
            v.editing = true;
            v.focus = Some(4);
            v.edit();
        }
    }
}
pub(super) fn open_graphic(v: &mut View, j: usize) {
    objects::select(v, Some(j));
    if v.inspector.visible() {
        v.inspector.toggle();
    }
    v.graphic
        .open(graphic::Target::Slide(v.index, j), v.revision);
}
fn insert_graphic(d: &mut Deck, v: &mut View, choice: graphic::Create) {
    let (w, h) = match choice {
        graphic::Create::Table(r, c) => (
            (d.width * 0.82).min(120. * c as f32),
            (d.height * 0.76).min(40. * r as f32),
        ),
        _ => (d.width * 0.74, d.height * 0.67),
    };
    let rect = [(d.width - w) / 2., (d.height - h) / 2., w, h];
    match choice.build().and_then(|g| Object::from_graphic(rect, g)) {
        Ok(obj) => {
            let page = &mut d.slides[v.index];
            let j = page.shapes.len();
            page.shapes.push(obj);
            open_graphic(v, j);
            v.edit();
        }
        Err(e) => v.message(e.to_string()),
    }
}
pub fn toolbar(ui: &mut Pane, d: &mut Deck, v: &mut View) {
    let width = ui.ctx().content_rect().width();
    let narrow = width < 1040.;
    if button(ui, Icon::Panel, "显示缩略图", v.sidebar, true) {
        v.sidebar = !v.sidebar
    }
    if tool(ui, Icon::Plus, "在当前页后新建空白幻灯片") {
        apply(ui.ctx(), d, v, SlideAction::New)
    }
    if tool(ui, Icon::Duplicate, "复制幻灯片") {
        apply(ui.ctx(), d, v, SlideAction::Duplicate)
    }
    if button(
        ui,
        Icon::Trash,
        if v.selection.is_some() {
            "删除所选对象"
        } else {
            "删除当前页"
        },
        false,
        v.selection.is_some() || d.slides.len() > 1,
    ) {
        remove(d, v)
    }
    sep(ui);
    if let Some(choice) = graphic::insert_menu(ui, true) {
        insert_graphic(d, v, choice);
    }
    if let Some(j) = v.selection
        && !v.objects.multiple()
        && let Some(g) = d.slides[v.index].shapes.get(j).and_then(Object::graphic)
        && action(ui, None, &format!("编辑{}", g.label()), false)
    {
        open_graphic(v, j);
    }
    if tool(ui, Icon::Text, "添加文本框") {
        apply(ui.ctx(), d, v, SlideAction::AddText)
    }
    if width >= 897. {
        inspector::insert_shape(ui, d, v);
    }
    if tool(ui, Icon::Image, "插入图片") {
        v.pick(panel::IMAGES, |data, v, paths| {
            let Body::Slides(d) = data else { return };
            for path in paths {
                match Picture::from_path(&path) {
                    Ok(pic) => {
                        let objects = &mut d.slides[v.index].shapes;
                        objects.push(Object::image(pic, d.width, d.height));
                        objects::select(v, Some(objects.len() - 1));
                        v.editing = false;
                        v.edit()
                    }
                    Err(e) => v.message(e.to_string()),
                }
            }
        });
    }
    if ui
        .button(if narrow { "媒体" } else { "插入音视频" })
        .on_hover_text("嵌入本地媒体；播放支持范围取决于当前构建")
        .clicked()
    {
        v.media.leave_page();
        v.pick(
            "mp4,mov,m4v,mp3,m4a,aac,wav,wmv,wma,avi",
            |data, v, paths| {
                let Body::Slides(d) = data else { return };
                for path in paths {
                    match d.insert_media(v.index, &path) {
                        Ok(index) => {
                            objects::select(v, Some(index));
                            v.editing = false;
                            v.edit();
                        }
                        Err(e) => v.message(e.to_string()),
                    }
                }
            },
        );
    }
    sep(ui);
    objects::menu(ui, v, d);
    if let Some(i) = v.selection.filter(|&i| {
        i < d.slides[v.index].shapes.len()
            && !v.objects.multiple()
            && d.slides[v.index].shapes[i].editable
    }) {
        let obj = &mut d.slides[v.index].shapes[i];
        let old = obj.style;
        let keys = !v.find.focused(ui.ctx());
        if width < 1200. {
            edit::dropdown(ui, "文字", |u| {
                u.horizontal(|u| edit::format_controls(u, &mut obj.style, true, false));
            });
            if keys {
                for (k, m) in [
                    (Key::B, &mut obj.style.bold),
                    (Key::I, &mut obj.style.italic),
                    (Key::U, &mut obj.style.underline),
                ] {
                    if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, k)) {
                        *m = !*m;
                    }
                }
            }
        } else {
            edit::format_controls(ui, &mut obj.style, true, keys);
        }
        if old != obj.style {
            obj.sync_text();
            v.edit()
        }
    } else if v.selection.is_none() {
        if !narrow {
            ui.label(Caption::new("背景").size(13.).color(SUB));
        }
        let bg = &mut d.slides[v.index].background;
        let old = *bg;
        edit::color_picker(ui, bg, "幻灯片背景");
        if *bg != old {
            v.edit()
        }
        sep(ui);
        edit::page_nav(ui, v, d.slides.len());
    }
}

// Selection changes the width of the formatting controls. Keep both fixed
// actions in a separate hit region, even if the formatting row scrolls.
pub(super) fn presentation_tools(ui: &mut Pane, tools: &mut Rect, d: &Deck, v: &mut View) {
    let narrow = ui.ctx().content_rect().width() < 1040.;
    let mut fixed = *tools;
    fixed.min.x = fixed.max.x - (15. + 32. + show::button_width(narrow));
    tools.max.x = fixed.min.x;
    let mut bar = strip(ui, fixed, "presentation-tools");
    bar.spacing_mut().item_spacing.x = 2.;
    bar.set_height(40.);
    sep(&mut bar);
    if button(
        &mut bar,
        Icon::Note,
        "切换、动画、对象和演讲备注",
        v.inspector.visible(),
        true,
    ) {
        v.inspector.toggle();
    }
    show::button(&mut bar, d, v, narrow);
}
fn remove(d: &mut Deck, v: &mut View) {
    v.media.leave_page();
    if v.selection.is_some() {
        objects::apply(d, v, objects::Action::Delete)
    } else if d.slides.len() > 1 {
        d.slides.remove(v.index);
        d.refresh_numbers(v.index..d.slides.len());
        v.goto(v.index.min(d.slides.len() - 1));
        v.edit()
    }
}
fn object_rect(sh: &Object, page: Rect, s: f32) -> Rect {
    Rect::from_min_size(page.min + vec2(sh.x, sh.y) * s, vec2(sh.w, sh.h) * s)
}
fn draw(ui: &mut Pane, page: Rect, width: f32, slide: &Slide, v: &mut View, active: bool) {
    paint::slide(ui, page, width, slide, v, active, None);
}
fn thumbs(ui: &mut Pane, d: &mut Deck, v: &mut View, area: &mut Rect) {
    let w = if area.width() > 980. { 190. } else { 154. };
    let sidebar = Rect::from_min_size(area.min, vec2(w, area.height()));
    area.min.x += w;
    ui.painter().rect_filled(sidebar, 0, WHITE);
    line(
        ui.painter(),
        sidebar.right_top(),
        sidebar.right_bottom(),
        LINE,
    );
    let bottom = Rect::from_min_size(sidebar.left_bottom() - vec2(0., 43.), vec2(w, 43.));
    let mut rail = sub(
        ui,
        Rect::from_min_max(sidebar.min, bottom.right_top()).shrink2(vec2(11., 7.)),
        "rail",
    );
    let mut action = None;
    Scroller::vertical().show(&mut rail, |u| {
        u.add_space(6.);
        for (i, slide) in d.slides.iter().enumerate() {
            let width = w - 50.;
            let (r, resp) = u.allocate_exact_size(
                vec2(w - 23., width * d.height / d.width + 14.),
                Interaction::click(),
            );
            if v.index == i && v.jump {
                u.scroll_to_rect(r, None);
            }
            if !u.is_rect_visible(r) {
                continue;
            }
            let selected = i == v.index;
            let page = Rect::from_min_size(
                r.min + vec2(21., 5.),
                vec2(width, width * d.height / d.width),
            );
            label(
                u.painter(),
                r.left_top() + vec2(0., 9.),
                Align2::LEFT_TOP,
                i + 1,
                font(11.5),
                if selected { GREEN } else { SUB },
            );
            draw(u, page, d.width, slide, v, false);
            u.painter().rect_stroke(
                page.expand(2.),
                3,
                Stroke::new(
                    if selected { 2.0_f32 } else { 1.0_f32 },
                    if selected {
                        GREEN
                    } else if resp.hovered() {
                        LIGHT
                    } else {
                        LINE
                    },
                ),
                StrokeKind::Outside,
            );
            if slide.scene.hidden {
                let a = r.left_top() + vec2(0., 23.);
                let b = r.left_top() + vec2(15., 9.);
                line(u.painter(), a, b, SUB);
                u.painter().rect_filled(page, 0, WHITE.fade(0.48));
            }
            if let Some(choice) = slide_menu(&resp, d.slides.len() > 1, slide.scene.hidden) {
                action = Some((i, choice));
            }
            if resp.on_hover_cursor(Cursor::PointingHand).clicked() {
                v.goto(i)
            }
        }
    });
    if let Some((i, choice)) = action {
        v.goto(i);
        apply(ui.ctx(), d, v, choice);
    }
    line(ui.painter(), bottom.left_top(), bottom.right_top(), LINE);
    let mut row = strip(ui, bottom.shrink2(vec2((w - 100.) / 2., 0.)), "order");
    if button(&mut row, Icon::Up, "上移一页", false, v.index > 0) {
        d.slides.swap(v.index, v.index - 1);
        d.refresh_numbers(v.index - 1..v.index + 1);
        v.goto(v.index - 1);
        v.edit()
    }
    if button(
        &mut row,
        Icon::Down,
        "下移一页",
        false,
        v.index + 1 < d.slides.len(),
    ) {
        d.slides.swap(v.index, v.index + 1);
        d.refresh_numbers(v.index..v.index + 2);
        v.goto(v.index + 1);
        v.edit()
    }
    if button(&mut row, Icon::Trash, "删除此页", false, d.slides.len() > 1) {
        objects::select(v, None);
        remove(d, v)
    }
}
pub fn show(ui: &mut Pane, d: &mut Deck, v: &mut View) -> String {
    if v.media.key.is_some_and(|(page, _)| page != v.index) {
        v.media.leave_page();
    }
    v.media.poll(ui.ctx());
    // The editor shows decoding errors in its persistent preview strip.
    let mut area = ui.max_rect();
    objects::keyboard(ui, d, v);
    if v.sidebar && ((!v.inspector.visible() && v.graphic.target.is_none()) || area.width() >= 810.)
    {
        thumbs(ui, d, v, &mut area)
    }
    if v.inspector.visible() {
        inspector::show(ui, d, v, &mut area);
    }
    v.jump = false;
    if inspector::preview(ui, d, v, area) {
        return "效果预览      单击画布或按 Esc 结束".into();
    }
    let selected_media = v.selection.filter(|&i| {
        d.slides[v.index]
            .shapes
            .get(i)
            .is_some_and(|s| s.media.is_some())
    });
    let panel = if selected_media.is_some() || v.media.key.is_some() {
        let height = if selected_media.is_some() { 44. } else { 0. }
            + if v.media.key.is_some() { 52. } else { 0. };
        let panel = Rect::from_min_max(pos2(area.left(), area.bottom() - height), area.max);
        area.max.y = panel.top();
        Some(panel)
    } else {
        None
    };
    let mut box_ui = sub(ui, area, "slides");
    if v.fit {
        v.zoom = ((area.width() - 62.) / d.width)
            .min((area.height() - 54.) / d.height)
            .max(0.03)
    }
    let s = v.zoom;
    let size = vec2(d.width, d.height) * s;
    let mut action = None;
    let mut object_action = None;
    let can_delete = d.slides.len() > 1;
    let slide = &mut d.slides[v.index];
    Scroller::both()
        .id_salt("slide-pan")
        .auto_shrink([false, false])
        .show(&mut box_ui, |ui| {
            let extent = (size + Delta::splat(44.)).max(area.size());
            ui.set_min_size(extent);
            let page = Rect::from_center_size(ui.min_rect().min + extent * 0.5, size);
            let bg = ui.interact(
                ui.min_rect(),
                ui.id().with("page"),
                Interaction::click_and_drag(),
            );
            action = slide_menu(&bg, can_delete, slide.scene.hidden);
            if bg.clicked() {
                objects::select(v, None);
                v.editing = false
            }
            draw(ui, page, d.width, slide, v, true);
            let stop = ui.is_enabled() && ui.input(|i| i.key_pressed(Key::Escape));
            let selecting = objects::marquee(ui, &bg, slide, page, v, stop);
            if stop && !selecting {
                if v.editing {
                    v.editing = false
                } else {
                    objects::select(v, None)
                }
            }
            object_action = objects::interact(ui, v, slide, page, vec2(d.width, d.height));
            if let Some(j) = v.selection
                && v.editing
                && let Some(obj) = slide.shapes.get_mut(j).filter(|o| o.editable)
            {
                let r = object_rect(obj, page, s);
                let key = ui.id().with((v.index, j));
                let mut box_rect = r;
                box_rect.min += vec2(obj.inset[0], obj.inset[1]) * s;
                let mut st = obj.style;
                let mut clip = page;
                // Native IME rectangles and caret hits are axis-aligned. Keep
                // a small horizontal editor on screen for tilted or tiny
                // objects. Editing never changes the stored angle or style.
                if obj.design.rotation.abs() > 0.01
                    || obj
                        .rich_text()
                        .is_some_and(|body| body.angle().abs() > 0.01)
                    || box_rect.width() < 42.
                    || box_rect.height() < 16.
                {
                    let limit = area.shrink(14.);
                    if limit.width() > 60. && limit.height() > 28. {
                        clip = limit;
                        let size = vec2(
                            r.width().clamp(180., 480.).min(limit.width()),
                            r.height().clamp(54., 200.).min(limit.height()),
                        );
                        let p = r.center() - size * 0.5;
                        box_rect = Rect::from_min_size(
                            pos2(
                                p.x.clamp(limit.left(), (limit.right() - size.x).max(limit.left())),
                                p.y.clamp(limit.top(), (limit.bottom() - size.y).max(limit.top())),
                            ),
                            size,
                        );
                        frame(ui.painter(), box_rect.expand(7.), 6, WHITE, GREEN);
                        st.color = 0x20292c;
                        st.size = (st.size * s).clamp(14., 30.) / s;
                    }
                }
                let mut u = sub(ui, box_rect.intersect(clip), "object");
                let id = key.with(("content", v.revision));
                let needs_focus = v.focus.is_some();
                if let Some(end) = v.focus.take() {
                    edit::focus(&mut u, id, 0, end)
                }
                let mut lay = |ui: &Pane, buf: &str, w: f32| edit::layout(ui, buf, st, w, s, 1.25);
                let field = TextField::multiline(&mut obj.text)
                    .id(id)
                    .frame(false)
                    .font(font(st.size * s))
                    .margin(0)
                    .desired_rows(1)
                    .desired_width(box_rect.width())
                    .min_size(box_rect.size())
                    .horizontal_align(edit::align(st.align))
                    .layouter(&mut lay)
                    .show(&mut u);
                menus::text(&field, &obj.text);
                let resp = field.response;
                if needs_focus {
                    resp.request_focus();
                }
                if resp.changed() {
                    obj.sync_text();
                    v.typing(j as u64 + 100000 * v.index as u64)
                }
                if resp.lost_focus() && !resp.context_menu_opened() && !resp.has_focus() {
                    v.editing = false
                }
            }
        });
    if let Some(cmd) = object_action {
        objects::apply(d, v, cmd);
    }
    if let Some(choice) = action {
        apply(ui.ctx(), d, v, choice);
    }
    if let Some(j) = v.media.request.take()
        && let Err(e) = v.media.activate(d, v.index, j)
    {
        v.message(e.to_string());
    }
    if let Some(panel) = panel {
        ui.painter().rect_filled(panel, 0, WHITE);
        line(ui.painter(), panel.left_top(), panel.right_top(), LINE);
        let header = Rect::from_min_max(panel.min, pos2(panel.right(), panel.top() + 44.));
        let mut u = strip(ui, header.shrink2(vec2(14., 4.)), "media-settings");
        u.spacing_mut().item_spacing.x = 10.;
        if let Some(index) = v.selection.filter(|&i| {
            d.slides[v.index]
                .shapes
                .get(i)
                .is_some_and(|s| s.media.is_some())
        }) {
            let m = d.slides[v.index].shapes[index].media.as_mut().unwrap();
            let old = m.playback;
            u.label(Caption::new(m.kind.label()).font(heavy(13.)).color(INK));
            let preview = if v.media.key == Some((v.index, index)) {
                let (label, color) = v.media.preview_status(index);
                u.colored_label(color, label);
                false
            } else {
                u.button("播放预览").on_hover_text("在编辑区试播").clicked()
            };
            sep(&mut u);
            if panel.width() >= 572. {
                u.label(Caption::new("放映时").size(13.).color(SUB));
            }
            Choice::from_id_salt("media-start")
                .selected_text(m.playback.start.label())
                .show_ui(&mut u, |u| {
                    for mode in [
                        qingban::office::slides::MediaStart::OnClick,
                        qingban::office::slides::MediaStart::Automatic,
                        qingban::office::slides::MediaStart::OnPageClick,
                    ] {
                        u.selectable_value(&mut m.playback.start, mode, mode.label());
                    }
                });
            u.checkbox(&mut m.playback.looping, "循环播放直到切页")
                .on_hover_text("播放方式和循环设置会保存到演示文稿");
            if m.playback != old {
                v.media.update_looping(index, m.playback.looping);
                v.edit();
            }
            if preview && let Err(e) = v.media.activate(d, v.index, index) {
                v.message(e.to_string());
            }
        }
        v.media.controls(ui, panel, false);
    }
    if let Some(j) = v.selection
        && selected_media.is_none()
        && !v.editing
        && let Some(obj) = d.slides[v.index].shapes.get(j)
    {
        let desc = if v.objects.multiple() {
            format!("已选 {} 个对象", v.objects.selected_count())
        } else {
            format!(
                "X {:.1}  Y {:.1}    {:.1} × {:.1} pt",
                obj.x, obj.y, obj.w, obj.h
            )
        };
        return format!(
            "第 {} 页    {desc}    方向键微调  ·  Shift 多选  ·  Alt 取消吸附",
            v.index + 1
        );
    }
    let hint = if selected_media.is_some() {
        "放映时按 C 显示控制条，K 暂停或继续，M 静音"
    } else {
        "拖动空白处框选，双击编辑文字或播放媒体"
    };
    format!("幻灯片 {} / {}      {hint}", v.index + 1, d.slides.len())
}
