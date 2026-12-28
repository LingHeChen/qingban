use super::*;
use qingban::office::slides::{Deck, Geometry, Shape as Object, Slide};
mod animation;
mod background;
pub(super) mod catalog;
mod clipboard;
mod custom;
mod fonts;
mod footers;
mod geometry;
mod guides;
mod inspector;
mod layout;
mod links;
pub(super) use inspector::Inspector;
mod objects;
pub(super) use objects::Tools;
mod pages;
mod paint;
mod picture;
mod reuse;

pub(super) fn paint_drawing(ui: &mut Pane, rect: Rect, width: f32, scene: &Slide, v: &mut View) {
    paint::slide(ui, rect, width, scene, v, false, None);
}
pub(super) use paint::embedded as paint_embedded;
mod rich;
mod rotated;
mod show;
mod sorter;
pub(super) mod speaker;
mod text_tools;
mod transition;
pub(super) use show::{Presentation, present};

enum SlideAction {
    New,
    Layout,
    Reuse,
    Duplicate,
    Remove,
    First,
    Last,
    Present { windowed: bool },
    Settings,
    Layers,
    Footer,
    Background,
    Notes,
    Hidden,
    AddText,
    Section,
}

fn slide_menu(
    resp: &Hit,
    can_delete: bool,
    hidden: bool,
    count: usize,
    heading: bool,
) -> Option<SlideAction> {
    let mut result = None;
    menus::show(resp, |u| {
        use SlideAction::*;
        if count > 1 {
            u.label(
                Caption::new(format!("已选 {count} 页"))
                    .size(12.)
                    .color(SUB),
            );
            if menus::item(u, "移到开头", "⇧⌘↑", true) {
                result = Some(First);
            }
            if menus::item(u, "移到末尾", "⇧⌘↓", true) {
                result = Some(Last);
            }
            if menus::item(
                u,
                if hidden {
                    "取消隐藏所选页"
                } else {
                    "隐藏所选页"
                },
                "",
                true,
            ) {
                result = Some(Hidden);
            }
            u.separator();
            if menus::item(u, "设置背景", "", true) {
                result = Some(Background);
            }
            if menus::item(u, "复制所选页", "⌘D", true) {
                result = Some(Duplicate);
            }
            if menus::item(u, "删除所选页", "Delete", can_delete) {
                result = Some(Remove);
            }
            return;
        }
        if menus::item(u, "从此页放映", "F5", true) {
            result = Some(Present { windowed: false });
        }
        if menus::item(u, "在窗口中放映", "⇧ F5", true) {
            result = Some(Present { windowed: true });
        }
        if menus::item(u, "切换、动画和备注", "", true) {
            result = Some(Settings)
        }
        if menus::item(u, "选择窗格", "", true) {
            result = Some(Layers)
        }
        if menus::item(u, "演讲者备注", "", true) {
            result = Some(Notes)
        }
        if menus::item(u, "页脚与页码", "", true) {
            result = Some(Footer)
        }
        if menus::item(u, "设置背景", "", true) {
            result = Some(Background)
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
        clipboard::paste_menu(u);
        if menus::item(u, "添加文本框", "", true) {
            result = Some(AddText);
        }
        if menus::item(u, "新建幻灯片", "", true) {
            result = Some(New);
        }
        if menus::item(
            u,
            if heading {
                "重命名节…"
            } else {
                "新增节…"
            },
            "",
            true,
        ) {
            result = Some(Section);
        }
        if menus::item(u, "幻灯片版式…", "", true) {
            result = Some(Layout);
        }
        if menus::item(u, "复用幻灯片…", "", true) {
            result = Some(Reuse);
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
        SlideAction::New => {
            if let Err(e) = d.insert_blank_after(v.index) {
                return v.message(format!("无法新建幻灯片 · {e}"));
            }
            pages::select_inserted(v, v.index + 1, 1);
        }
        SlideAction::Section => sorter::name_at_page(d, v),
        SlideAction::Layout => layout::open(v, d),
        SlideAction::Layers => inspector::open_layers(v),
        SlideAction::Footer => footers::open(v, d),
        SlideAction::Background => background::open(v, d),
        SlideAction::Reuse => reuse::pick(v),
        SlideAction::Duplicate => pages::duplicate(d, v),
        SlideAction::Remove => pages::delete(d, v),
        SlideAction::First => pages::move_to(d, v, 0),
        SlideAction::Last => pages::move_to(d, v, d.slides.len()),
        SlideAction::Present { windowed } => v.start_presentation(ctx, windowed),
        SlideAction::Settings => v.inspector.open(),
        SlideAction::Notes => {
            objects::select(v, None);
            v.inspector.open_notes();
        }
        SlideAction::Hidden => pages::toggle_hidden(d, v),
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
pub(super) fn reveal_find(v: &mut View, j: usize, path: &[usize]) {
    objects::select(v, Some(j));
    v.objects.child.extend_from_slice(path);
    v.objects.reveal_find = true;
    v.objects.pages.reveal = true;
}
fn insert_picture(d: &mut Deck, v: &mut View, pic: Picture) -> Result<()> {
    let slide = d.slides.get_mut(v.index).context("请先选择幻灯片")?;
    slide.shapes.push(Object::image(pic, d.width, d.height));
    v.media.leave_page();
    objects::select(v, Some(slide.shapes.len() - 1));
    v.objects.reveal_find = true;
    v.edit();
    Ok(())
}

pub(super) fn paste_picture(
    ctx: &CanvasContext,
    d: &mut Deck,
    v: &mut View,
    pic: Picture,
) -> Result<()> {
    ensure!(
        v.presentation.is_none() && !v.objects.sorter.active() && pages::count(v) == 1,
        "请在普通编辑视图中选择一页幻灯片"
    );
    ensure!(!v.find.open, "请先关闭查找栏，再粘贴图片");
    ensure!(
        v.inspector.accepts_picture_paste(),
        "请先关闭备注面板或结束效果预览"
    );
    ensure!(
        !v.editing
            && !ctx.wants_keyboard_input()
            && !ctx.input(|i| i.preedit.is_some())
            && v.graphic.target.is_none(),
        "请先结束当前编辑，再点击幻灯片画布粘贴图片"
    );
    insert_picture(d, v, pic)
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
    if v.objects.sorter.active() {
        return sorter::toolbar(ui, d, v);
    }
    // Undoing “show” may leave a valid index pointing at a hidden shape.
    if v.selection.is_some_and(|j| {
        d.slides[v.index]
            .shapes
            .get(j)
            .is_none_or(|o| o.design.hidden || o.design.locked)
    }) {
        objects::select(v, None);
    }
    let width = ui.ctx().content_rect().width();
    let narrow = width < 1040.;
    if button(ui, Icon::Panel, "显示缩略图", v.sidebar, true) {
        v.sidebar = !v.sidebar;
        v.objects.pages = Default::default();
    }
    if tool(ui, Icon::Plus, "在当前页后新建空白幻灯片") {
        apply(ui.ctx(), d, v, SlideAction::New)
    }
    if tool(
        ui,
        Icon::Duplicate,
        if pages::count(v) > 1 {
            "复制所选页"
        } else {
            "复制幻灯片"
        },
    ) {
        apply(ui.ctx(), d, v, SlideAction::Duplicate)
    }
    if button(
        ui,
        Icon::Trash,
        if v.selection.is_some() {
            "删除所选对象"
        } else if pages::count(v) > 1 {
            "删除所选页"
        } else {
            "删除当前页"
        },
        false,
        v.selection.is_some() || d.slides.len() > pages::count(v),
    ) {
        remove(ui, d, v)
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
                if let Err(e) = Picture::from_path(&path).and_then(|pic| insert_picture(d, v, pic))
                {
                    v.message(e.to_string());
                }
            }
        });
    }
    sep(ui);
    objects::menu(ui, v, d);
    if let Some(j) = v.selection.filter(|_| !v.objects.multiple())
        && let Some(item) = d.slides[v.index].shapes.get(j)
        && item.can_edit_link()
        && button(
            ui,
            Icon::Link,
            "设置超链接 · 放映时单击跳转   ⌘K",
            item.design.jump.is_some(),
            true,
        )
    {
        links::open(v, d);
    }
    if !v.objects.multiple()
        && let Some(j) = v.selection
        && let Some(obj) = d.slides[v.index]
            .shapes
            .get(j)
            .filter(|s| s.can_crop_picture())
    {
        if obj.can_replace_picture()
            && ui
                .button("替换图片")
                .on_hover_text("保持图框、旋转和层次，按原比例居中裁剪")
                .clicked()
        {
            picture::replace(v);
        }
        if ui.button("裁剪").clicked() {
            inspector::open_picture(v, j);
        }
    }
    if let Some(i) = v.selection.filter(|&i| {
        i < d.slides[v.index].shapes.len()
            && !v.objects.multiple()
            && d.slides[v.index].shapes[i].editable
    }) {
        let obj = &mut d.slides[v.index].shapes[i];
        if action(ui, None, "格式刷", v.objects.brush.is_some()) {
            text_tools::FormatBrush::toggle(v, obj);
        }
        let old = obj.style;
        let keys = !v.find.focused(ui.ctx());
        if width < 1200. {
            edit::dropdown_width(ui, "文字", 346., |u| {
                u.horizontal(|u| edit::format_controls(u, &mut obj.style, true, false));
                u.separator();
                text_tools::options(u, obj, v, i);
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
            edit::dropdown_width(ui, "字体与段落", 279., |u| {
                text_tools::options(u, obj, v, i)
            });
        }
        if old != obj.style {
            obj.sync_text();
            v.edit()
        }
    } else if v.selection.is_none() {
        if ui
            .button("选择窗格")
            .on_hover_text("选择被遮挡的对象、调整顺序和显示状态")
            .clicked()
        {
            inspector::open_layers(v);
        }
        if ui
            .button("版式")
            .on_hover_text("按母版新建页面或更换本页版式")
            .clicked()
        {
            layout::open(v, d);
        }
        if ui
            .button(if narrow { "页脚" } else { "页脚与页码" })
            .on_hover_text("设置日期、页脚文字和自动编号")
            .clicked()
        {
            footers::open(v, d);
        }
        if ui
            .button(if narrow { "复用" } else { "复用幻灯片" })
            .on_hover_text("选取其他 PPTX 的页面，保留母版和可编辑对象")
            .clicked()
        {
            reuse::pick(v);
        }
        if ui
            .button("背景")
            .on_hover_text("设置纯色或图片背景，也可恢复版式背景")
            .clicked()
        {
            background::open(v, d);
        }
    }
    sep(ui);
    if width < 897. {
        inspector::insert_shape(ui, d, v);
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
    if ui
        .button("替换字体")
        .on_hover_text("替换整份演示文稿中的字体")
        .clicked()
    {
        fonts::open(v);
    }
}

// Navigation stays next to the presentation controls; revealing additional
// format actions or selecting an object must not hide the current page.
pub(super) fn presentation_tools(ui: &mut Pane, tools: &mut Rect, d: &Deck, v: &mut View) {
    let width = ui.ctx().content_rect().width();
    let narrow = width < 1040.;
    let full = width >= 1280.;
    let mut fixed = *tools;
    let switch_width = if narrow {
        32.
    } else if full {
        72.
    } else {
        52.
    };
    fixed.min.x = fixed.max.x - (15. + 32. + switch_width + show::button_width(narrow));
    tools.max.x = fixed.min.x;
    let mut nav = *tools;
    let count = d.slides.len();
    let width = (if full { 87. } else { 18. }) + 16. * count.to_string().len() as f32;
    nav.min.x = (nav.max.x - width).max(nav.min.x);
    tools.max.x = nav.min.x;
    let mut pages = strip(ui, nav, "slide-page-nav");
    pages.spacing_mut().item_spacing.x = 2.;
    pages.set_height(40.);
    if full {
        edit::page_nav(&mut pages, v, count);
    } else {
        pages
            .label(Caption::new(format!("{} / {count}", v.index + 1)).size(13.))
            .on_hover_text("上一页 Page Up   下一页 Page Down");
    }
    let mut bar = strip(ui, fixed, "presentation-tools");
    bar.spacing_mut().item_spacing.x = 2.;
    bar.set_height(40.);
    sep(&mut bar);
    let sorting = v.objects.sorter.active();
    let switch = if narrow {
        button(
            &mut bar,
            Icon::Grid,
            if sorting {
                "返回编辑 · Esc"
            } else {
                "幻灯片浏览 · 排序和分节"
            },
            sorting,
            true,
        )
    } else if sorting {
        action(&mut bar, full.then_some(Icon::Left), "编辑", false)
    } else {
        action(&mut bar, full.then_some(Icon::Grid), "浏览", false)
    };
    if switch {
        sorter::toggle(v);
    }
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
fn remove(ui: &Pane, d: &mut Deck, v: &mut View) {
    v.media.leave_page();
    if v.selection.is_some() {
        objects::apply(ui.ctx(), d, v, objects::Action::Delete)
    } else {
        pages::delete(d, v)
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
    sorter::tiles(&mut rail, d, v, true);
    line(ui.painter(), bottom.left_top(), bottom.right_top(), LINE);
    let mut row = strip(ui, bottom.shrink2(vec2((w - 100.) / 2., 0.)), "order");
    if button(
        &mut row,
        Icon::Up,
        "上移一页",
        false,
        pages::can_step(d, v, false),
    ) {
        pages::step(d, v, false);
    }
    if button(
        &mut row,
        Icon::Down,
        "下移一页",
        false,
        pages::can_step(d, v, true),
    ) {
        pages::step(d, v, true);
    }
    if button(
        &mut row,
        Icon::Trash,
        if pages::count(v) > 1 {
            "删除所选页"
        } else {
            "删除此页"
        },
        false,
        d.slides.len() > pages::count(v),
    ) {
        pages::delete(d, v)
    }
}
pub fn show(ui: &mut Pane, d: &mut Deck, v: &mut View) -> String {
    if v.objects.sorter.active() {
        if v.inspector.visible() || v.selection.is_some() || v.graphic.target.is_some() {
            sorter::toggle(v);
        } else {
            return sorter::show(ui, d, v);
        }
    }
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
    v.gesture(ui, area);
    let s = v.zoom;
    let size = vec2(d.width, d.height) * s;
    let mut action = None;
    let mut object_action = None;
    let can_delete = d.slides.len() > 1;
    let heading = sorter::heading(d, v.index).is_some();
    let slide = &mut d.slides[v.index];
    Scroller::both()
        .id_salt("slide-pan")
        .zoom_anchor(s, ((area.size() - size) * 0.5).max(Delta::splat(22.)))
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
            if bg.secondary_clicked() {
                objects::select(v, None);
            }
            action = slide_menu(&bg, can_delete, slide.scene.hidden, 1, heading);
            if bg.clicked() {
                objects::select(v, None);
                v.editing = false
            }
            draw(ui, page, d.width, slide, v, true);
            let stop = ui.is_enabled() && ui.input(|i| i.key_pressed(Key::Escape));
            let selecting = objects::marquee(ui, &bg, slide, page, v, stop);
            if stop && !selecting && !v.objects.cancel_drag() {
                if v.objects.brush.take().is_some() {
                    ui.ctx().request_repaint();
                } else if v.editing {
                    v.editing = false
                } else {
                    objects::select(v, None)
                }
            }
            object_action = objects::interact(ui, v, slide, page, vec2(d.width, d.height));
            if let Some(j) = v.selection
                && v.editing
                && let Some(obj) = slide.shapes.get_mut(j).filter(|o| o.editable_member_text())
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
                let flow = obj.text_box_style();
                let leading = f32::from(flow.line_percent) * 0.012;
                let mut lay = |ui: &Pane, buf: &str, w: f32| {
                    edit::layout(
                        ui,
                        buf,
                        st,
                        if flow.wrap { w } else { f32::INFINITY },
                        s,
                        leading,
                    )
                };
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
    // Panning a zoomed page to the edge must not switch slides on the tail
    // of the gesture. The rail, inspector and media strip own their regions.
    if !v.editing
        && !ui.input(|i| i.pointer.primary_down())
        && !ui.ctx().wants_keyboard_input()
        && size.x + 44. <= area.width()
        && size.y + 44. <= area.height()
    {
        let turn = ui.page_turn("ppt", area, true);
        let next = v.index.saturating_add_signed(turn as isize);
        if next != v.index && next < d.slides.len() {
            v.goto(next);
            ui.ctx().request_repaint();
        }
    }
    if let Some(cmd) = object_action {
        objects::apply(ui.ctx(), d, v, cmd);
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
    if let Some(count) = v.objects.copy_count() {
        return format!("复制 {count} 个对象   ·   松开完成   ·   Shift 锁定方向   ·   Esc 取消");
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
        let table = v.graphic.target == Some(graphic::Target::Slide(v.index, j))
            && matches!(
                obj.graphic(),
                Some(qingban::office::slides::Graphic::Table(_))
            );
        let copy = if table
            || v.objects.brush.is_some()
            || !obj.can_edit_link()
            || obj.design.placeholder.is_some()
        {
            ""
        } else if cfg!(target_os = "macos") {
            "⌘ 拖动复制  ·  "
        } else {
            "Ctrl 拖动复制  ·  "
        };
        let hint = if v.objects.brush.is_some() {
            "单击目标文本框或形状应用格式  ·  Esc 取消"
        } else if table {
            if cfg!(target_os = "macos") {
                "拖动框选单元格  ·  按住 ⌘ 拖动整表"
            } else {
                "拖动框选单元格  ·  按住 Ctrl 拖动整表"
            }
        } else if obj.can_crop_picture() && !v.objects.multiple() {
            "双击调整取景  ·  右键替换图片"
        } else if obj.is_group() && !v.objects.multiple() {
            "双击组内文字编辑  ·  右键取消组合"
        } else if v.objects.multiple() {
            "Shift 锁定方向  ·  排列可组合、对齐或分布"
        } else {
            "方向键微调  ·  Shift 锁定方向  ·  Alt 取消吸附"
        };
        return format!("第 {} 页    {desc}    {copy}{hint}", v.index + 1);
    }
    if pages::count(v) > 1 {
        return format!(
            "已选 {} 页    拖动排序  ·  右键复制、隐藏或删除",
            pages::count(v)
        );
    }
    let hint = if selected_media.is_some() {
        "放映时按 C 显示控制条，K 暂停或继续，M 静音"
    } else {
        "拖动空白处框选，双击编辑文字或播放媒体"
    };
    format!("幻灯片 {} / {}      {hint}", v.index + 1, d.slides.len())
}
