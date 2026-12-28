//! The edit strip and inspector have a stable height/width. Selecting a
//! different object must not move the page under the pointer in Fit mode.
use super::*;

const TOOLS: [Tool; 9] = [
    Tool::Select,
    Tool::Text,
    Tool::Image,
    Tool::Highlight,
    Tool::Underline,
    Tool::Strike,
    Tool::Rectangle,
    Tool::Arrow,
    Tool::Ink,
];

fn glyph(p: &Brush, tool: Tool, center: Location, color: Ink) {
    let at = |x: f32, y: f32| center + vec2(x - 9., y - 9.);
    let path = |pts: &[(i32, i32)]| {
        p.add(Primitive::line(
            pts.iter().map(|&(x, y)| at(x as f32, y as f32)).collect(),
            Stroke::new(1.5, color),
        ))
    };
    match tool {
        Tool::Select => path(&[
            (3, 2),
            (3, 15),
            (7, 12),
            (10, 17),
            (13, 15),
            (10, 10),
            (16, 10),
            (3, 2),
        ]),
        Tool::Text => on_center(p, Icon::Text, center, 18., color),
        Tool::Image => on_center(p, Icon::Image, center, 18., color),
        Tool::Highlight => {
            path(&[(4, 10), (12, 2), (16, 6), (8, 14), (4, 10)]);
            path(&[(5, 11), (2, 14), (5, 14), (7, 13)]);
            p.line_segment([at(1., 16.), at(17., 16.)], Stroke::new(2., rgb(0xf3c853)));
        }
        Tool::Underline => on_center(p, Icon::Under, center, 17., color),
        Tool::Strike => {
            label(p, center, Align2::CENTER_CENTER, "S", heavy(14.), color);
            path(&[(1, 9), (17, 9)])
        }
        Tool::Rectangle => p.rect_stroke(
            Rect::from_center_size(center, vec2(15., 11.)),
            1.5,
            Stroke::new(1.5, color),
            StrokeKind::Middle,
        ),
        Tool::Arrow => on_center(p, Icon::Link, center, 18., color),
        Tool::Ink => {
            path(&[(3, 11), (12, 2), (16, 6), (7, 15), (2, 16), (3, 11)]);
            path(&[(10, 4), (14, 8)])
        }
    }
}
pub(super) fn bar(ui: &mut Pane, d: &mut Pdf, v: &mut View, area: &mut Rect) {
    let r = Rect::from_min_size(area.min, vec2(area.width(), 43.));
    area.min.y = r.bottom();
    let p = ui.painter();
    p.rect_filled(r, 0, WHITE);
    line(p, r.left_bottom(), r.right_bottom(), LINE);
    let mut u = strip(ui, r.shrink2(vec2(12., 2.)), "pdf-content-tools");
    let compact = r.width() < 768.;
    let enabled = v.pdf.editor.page_error.is_none();
    for tool in TOOLS {
        if matches!(tool, Tool::Text | Tool::Highlight | Tool::Rectangle) {
            sep(&mut u);
        }
        let w = if compact {
            34.
        } else if matches!(tool, Tool::Underline | Tool::Strike) {
            84.
        } else {
            68.
        };
        let (rect, hit) = u.allocate_exact_size(
            vec2(w, 30.),
            if enabled {
                Interaction::click()
            } else {
                Interaction::hover()
            },
        );
        let current = enabled && tool == v.pdf.editor.tool;
        let p = u.painter();
        let ink = if !enabled {
            LIGHT
        } else if current {
            GREEN
        } else {
            TEXT
        };
        if current || enabled && hit.hovered() {
            p.rect_filled(rect, 5, if current { MINT } else { HOVER });
        }
        glyph(
            p,
            tool,
            if compact {
                rect.center()
            } else {
                rect.left_center() + vec2(17., 0.)
            },
            ink,
        );
        if !compact {
            label(
                p,
                rect.left_center() + vec2(31., 0.),
                Align2::LEFT_CENTER,
                tool.label(),
                font(13.),
                ink,
            );
        }
        if enabled
            && hit
                .on_hover_cursor(Cursor::PointingHand)
                .on_hover_text(tool.hint())
                .clicked()
        {
            content::choose(d, v, tool);
            ui.memory_mut(|m| m.stop_text_input());
        }
    }
}

pub(super) fn swatches(ui: &mut Pane, color: &mut u32) {
    let colors = [
        0x20292c, 0x087a68, 0x3269cb, 0x8354c4, 0xd14141, 0xea732c, 0xffd546, 0xffffff,
    ];
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.;
        for c in colors {
            let (r, hit) = ui.allocate_exact_size(vec2(21., 25.), Interaction::click());
            let p = ui.painter();
            p.circle_filled(r.center(), 7.4, rgb(c));
            if c == 0xffffff {
                p.circle_stroke(r.center(), 7.4, Stroke::new(1., LINE))
            }
            if c == *color || hit.hovered() {
                p.circle_stroke(
                    r.center(),
                    9.7,
                    Stroke::new(1.4, if c == *color { GREEN } else { LIGHT }),
                );
            }
            if hit
                .on_hover_cursor(Cursor::PointingHand)
                .on_hover_text(format!("#{c:06X}"))
                .clicked()
            {
                *color = c;
            }
        }
    });
}

fn stroke_controls(ui: &mut Pane, tool: Tool, size: &mut f32, color: &mut u32) {
    if tool != Tool::Highlight {
        ui.horizontal(|ui| {
            ui.label(Caption::new("线宽").size(13.).color(SUB));
            edit::dropdown_width(ui, &format!("{size} pt"), 100., |ui| {
                for pt in [0.5, 1., 1.5, 2., 3., 4., 6., 8., 12.] {
                    ui.selectable_value(size, pt, format!("{pt} pt"));
                }
            });
        });
    }
    swatches(ui, color);
}

fn font_row(ui: &mut Pane, face: &mut PdfFace, size: &mut f32) {
    const FONTS: [(PdfFace, &str); 4] = [
        (PdfFace::Auto, "自动字体"),
        (PdfFace::Sans, "无衬线体"),
        (PdfFace::Serif, "衬线体"),
        (PdfFace::Mono, "等宽字体"),
    ];
    let width = ui.available_width();
    ui.horizontal(|u| {
        u.spacing_mut().item_spacing.x = 4.;
        let selected = FONTS
            .iter()
            .find(|(f, _)| f == face)
            .map_or("自动字体", |f| f.1);
        Choice::from_id_salt("pdf-font")
            .width(width - 103.)
            .selected_text(Caption::new(selected).size(13.))
            .show_ui(u, |u| {
                for (value, name) in FONTS {
                    u.selectable_value(face, value, name);
                }
            });
        // Accept precise typed sizes without changing the point size when the
        // user drags across the inspector or merely inspects a rounded value.
        u.add_sized(
            [68., 26.],
            DragValue::new(size)
                .range(1.0..=2048.)
                .speed(0.)
                .suffix(" pt"),
        )
        .on_hover_cursor(Cursor::Text)
        .on_hover_text("点击输入字号（磅）");
        Choice::from_id_salt("pdf-font-size")
            .width(26.)
            .height(235.)
            .show_ui(u, |u| {
                u.label(Caption::new("字号（磅）").size(12.).color(SUB));
                Scroller::vertical().max_height(192.).show(u, |u| {
                    for pt in [
                        6., 7.5, 8., 9., 10., 10.5, 11., 12., 14., 16., 18., 20., 22., 24., 26.,
                        28., 32., 36., 42., 48., 54., 60., 72., 96., 144.,
                    ] {
                        u.selectable_value(size, pt, format!("{pt} pt"));
                    }
                });
            });
    });
}

fn text_controls(ui: &mut Pane, style: &mut TextStyle, size: &mut f32, color: &mut u32) {
    font_row(ui, &mut style.face, size);
    let width = ui.available_width();
    ui.horizontal(|u| {
        u.spacing_mut().item_spacing.x = 1.;
        let w = ((width - 81.) / 5.).min(29.);
        let mut toggle = |icon, hint, selected| {
            let (r, resp) = u.allocate_exact_size(vec2(w, 27.), Interaction::click());
            if selected || resp.hovered() {
                u.painter()
                    .rect_filled(r, 5, if selected { MINT } else { HOVER });
            }
            on_center(
                u.painter(),
                icon,
                r.center(),
                17.,
                if selected { GREEN } else { TEXT },
            );
            resp.on_hover_cursor(Cursor::PointingHand)
                .on_hover_text(shortcut(hint))
                .clicked()
        };
        if toggle(Icon::Bold, "加粗  ⌘B", style.bold) {
            style.bold = !style.bold;
        }
        if toggle(Icon::Italic, "斜体  ⌘I", style.italic) {
            style.italic = !style.italic;
        }
        for (icon, hint, align) in [
            (Icon::AlignL, "左对齐", TextAlign::Left),
            (Icon::AlignC, "居中对齐", TextAlign::Center),
            (Icon::AlignR, "右对齐", TextAlign::Right),
        ] {
            if toggle(icon, hint, style.align == align) {
                style.align = align;
            }
        }
        let label = |v: u16| Caption::new(format!("{} 倍", f32::from(v) / 100.)).size(12.5);
        Choice::from_id_salt("pdf-leading")
            .width(width - 5. * (w + 1.))
            .selected_text(label(style.leading))
            .show_ui(u, |u| {
                u.label(Caption::new("行距").size(12.).color(SUB));
                for leading in [100, 115, 125, 130, 150, 175, 200, 250] {
                    u.selectable_value(&mut style.leading, leading, label(leading));
                }
            });
    });
    swatches(ui, color);
}

fn name(item: &Item) -> &'static str {
    match item.id {
        ItemId::Original(_) => "原文",
        ItemId::Paragraph { .. } => "整段原文",
        ItemId::OriginalImage(_) => "原图",
        _ => Tool::from_content(&item.content).label(),
    }
}

fn field(ui: &mut Pane, text: &mut String, focus: &mut bool) {
    let compact = ui.max_rect().height() < 398.;
    Scroller::vertical()
        .max_height((ui.max_rect().height() - 310.).clamp(52., 118.))
        .id_salt("pdf-draft-scroll")
        .show(ui, |ui| {
            let id = ui.id().with("draft");
            if std::mem::take(focus) {
                edit::focus(ui, id, 0, text.chars().count());
                ui.ctx().request_repaint();
            }
            let output = TextField::multiline(text)
                .id(id)
                .desired_rows(if compact { 2 } else { 3 })
                .margin(7)
                .hint_text("输入文字，回车换行")
                .show(ui);
            menus::text(&output, text);
        });
}

enum Command {
    Remove,
    Copy,
    Paragraph,
    Apply,
    Style(Item),
    ReplaceImage,
    CropImage,
    Deselect,
    Cancel,
}

fn typography(ui: &mut Pane, d: &Pdf, page: usize, draft: &content::Draft) {
    let source = d.source_font(page, draft.item.id);
    let metrics = draft.metrics();
    if let Some(error) = draft.preview.error().or(match metrics {
        Some(Err(e)) => Some(e.as_str()),
        _ => None,
    }) {
        let hint = if draft.preview.issue.is_some_and(|p| p.conflict.is_some()) {
            format!("{error}。红框标出冲突位置")
        } else {
            error.to_owned()
        };
        ui.add(Label::new(Caption::new(truncate(&hint, 52)).size(12.).color(RED)).wrap())
            .on_hover_text(hint);
        return;
    }
    let metrics = metrics.and_then(Result::ok);
    let (mode, face) = match metrics {
        Some(m) if m.original => (
            if draft.dirty() {
                "保留原字体"
            } else {
                "原字体"
            },
            source.unwrap_or_default().to_owned(),
        ),
        Some(m) => (
            if source.is_some() {
                "重新排版"
            } else {
                "嵌入字体"
            },
            m.fonts.join("、"),
        ),
        None => (
            if matches!(draft.item.id, ItemId::Paragraph { .. }) {
                "首行字体"
            } else {
                "原字体"
            },
            source.unwrap_or_default().to_owned(),
        ),
    };
    if !face.is_empty() {
        let full = if let Some(original) = source
            && metrics.is_some_and(|m| !m.original)
        {
            format!("原字体  {original}\n嵌入字体  {face}")
        } else {
            format!("{mode}  {face}")
        };
        ui.label(
            Caption::new(format!("{mode}  {}", truncate(&face, 21)))
                .color(SUB)
                .size(12.),
        )
        .on_hover_text(full);
    }
    if let Some(m) = metrics {
        let [_, y, w, _] = draft.displayed_rect();
        let overflow = m.width > w + 0.05 || y + m.height > d.pages[page].size()[1] + 0.05;
        let hint = if overflow {
            "文字超出可用范围，请缩小字号或加宽文本框".to_owned()
        } else {
            format!(
                "{} 行  ·  宽 {:.1}  ×  高 {:.1} pt",
                m.lines, m.width, m.height
            )
        };
        let tooltip = if m.original {
            format!("原文字符占用宽度 {:.1} pt", m.width)
        } else {
            format!(
                "文本框宽 {w:.1} pt，最长行 {:.1} pt，字宽 {:.1}%",
                m.width,
                f32::from(m.width_per_mille) / 10.
            )
        };
        ui.label(
            Caption::new(hint)
                .size(12.)
                .color(if overflow { RED } else { SUB }),
        )
        .on_hover_text(tooltip);
    }
}

pub(super) fn fit_controls(ui: &mut Pane, fit: &mut ImageFit) {
    form::segments(
        ui,
        fit,
        &[
            (ImageFit::Contain, "等比适应"),
            (ImageFit::Fill, "居中裁切"),
            (ImageFit::Stretch, "拉伸"),
        ],
    );
    let hint = match fit {
        ImageFit::Contain => "等比缩放，完整保留新图片",
        ImageFit::Fill => "等比填满原图框，裁去多余部分",
        ImageFit::Stretch => "拉伸至原图框大小，比例可能改变",
    };
    ui.label(Caption::new(hint).size(12.).color(SUB));
}

fn properties(ui: &mut Pane, editor: &mut Editor, d: &Pdf, page: usize) -> Option<Command> {
    let Some(draft) = &mut editor.draft else {
        let tool = editor.tool;
        if tool == Tool::Select {
            return None;
        }
        ui.label(Caption::new(tool.label()).font(heavy(15.)));
        ui.label(Caption::new(tool.hint()).size(12.5).color(SUB));
        match tool {
            Tool::Text => text_controls(
                ui,
                &mut editor.text_style,
                &mut editor.text_size,
                &mut editor.text_color,
            ),
            _ => stroke_controls(ui, tool, &mut editor.line_size, &mut editor.line_color),
        }
        ui.add_space(4.);
        ui.separator();
        return None;
    };
    let mut command = None;
    let tool = Tool::from_content(&draft.item.content);
    ui.horizontal(|ui| {
        ui.label(Caption::new(name(&draft.item)).font(heavy(15.)));
        if draft.paragraph(d, page).is_some()
            && ui
                .add(Button::new(Caption::new("整段编辑").size(13.).color(GREEN)).frame(false))
                .on_hover_text("将连续多行作为一段编辑，应用后自动换行")
                .clicked()
        {
            command = Some(Command::Paragraph);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if super::tool(ui, Icon::Close, "取消选择") {
                command = Some(Command::Deselect);
            }
            if draft.item.id != ItemId::New && super::tool(ui, Icon::Trash, "删除对象") {
                command = Some(Command::Remove);
            }
            if matches!(draft.item.id, ItemId::Added(_))
                && super::tool(ui, Icon::Duplicate, "复制一份")
            {
                command = Some(Command::Copy);
            }
        });
    });
    if let Content::Text(_) = &draft.item.content {
        let before = draft.item.clone();
        if let Content::Text(ref mut text) = draft.item.content {
            field(ui, text, &mut draft.focus);
        }
        ui.push_id(draft.item.id, |ui| {
            text_controls(
                ui,
                &mut draft.item.style,
                &mut draft.item.size,
                &mut draft.item.color,
            );
        });
        if draft.item != before {
            draft.changed(before, d.pages[page].size()[1]);
        }
        ui.add_space(3.);
        ui.horizontal(|ui| {
            if action(ui, Some(Icon::Check), "应用", true) {
                command = Some(Command::Apply)
            }
            if action(ui, None, "取消", false) {
                command = Some(Command::Cancel)
            }
            if draft.item.id != ItemId::New && draft.dirty() {
                let (label, ink) = if draft.preview.ready() {
                    ("已预览", GREEN)
                } else if draft.preview.error().is_some() {
                    ("原稿", SUB)
                } else {
                    ("预览中…", SUB)
                };
                ui.label(Caption::new(label).size(12.).color(ink));
            }
        });
        typography(ui, d, page, draft);
    } else if tool == Tool::Image {
        let [_, _, w, h] = draft.item.rect;
        if let Content::EmbeddedImage { width, height } = draft.item.content {
            ui.label(
                Caption::new(format!("原图尺寸    {width} × {height} px"))
                    .size(12.5)
                    .color(SUB),
            );
        }
        ui.label(
            Caption::new(format!("显示尺寸    {w:.1} × {h:.1} pt"))
                .size(12.5)
                .color(SUB),
        );
        ui.add_space(3.);
        fit_controls(ui, &mut draft.fit);
        ui.horizontal(|u| {
            if action(u, None, "替换图片…", true) {
                command = Some(Command::ReplaceImage);
            }
            if action(u, None, "裁切图片…", false) {
                command = Some(Command::CropImage);
            }
        });
    } else {
        let (mut size, mut color) = (draft.item.size, draft.item.color);
        stroke_controls(ui, tool, &mut size, &mut color);
        if (size, color) != (draft.item.size, draft.item.color) {
            command = Some(Command::Style(Item {
                size,
                color,
                ..draft.item.clone()
            }))
        }
        let [_, _, w, h] = draft.item.rect;
        ui.label(
            Caption::new(format!("{w:.1} × {h:.1} pt"))
                .size(12.)
                .color(SUB),
        );
    }
    ui.add_space(4.);
    ui.separator();
    command
}

fn list(ui: &mut Pane, v: &mut View, d: &mut Pdf) {
    let Ok(items) = d.items(v.index) else { return };
    let count = items.len();
    ui.horizontal(|ui| {
        ui.label(Caption::new("本页内容").font(heavy(14.5)));
        ui.label(Caption::new(count.to_string()).size(12.).color(SUB));
    });
    if count == 0 {
        ui.label(
            Caption::new("没有可编辑的文字或对象，可用上方工具添加。")
                .size(12.5)
                .color(SUB),
        );
        return;
    }
    let mut select = None;
    let mut replace_image = false;
    let selected = v.pdf.editor.id();
    Scroller::vertical()
        .id_salt(("pdf-items", v.index))
        .show_rows(ui, 32., count, |ui, rows| {
            for i in rows {
                let item = &items[i];
                let (r, hit) = ui.allocate_exact_size(
                    vec2(ui.available_width() - 4., 32.),
                    Interaction::click(),
                );
                let p = ui.painter();
                let selected = v.pdf.editor.includes(item.id);
                if selected || hit.hovered() {
                    p.rect_filled(r, 5, if selected { MINT } else { HOVER });
                }
                let ink = if selected { GREEN } else { TEXT };
                let tool = Tool::from_content(&item.content);
                glyph(
                    p,
                    tool,
                    r.left_center() + vec2(16., 0.),
                    if tool == Tool::Image || tool == Tool::Text {
                        ink
                    } else {
                        rgb(item.color)
                    },
                );
                let title = match &item.content {
                    Content::Text(text) => {
                        let title = text.trim().lines().next().unwrap_or_default();
                        truncate(title, ((r.width() - 36.) / 13.) as usize)
                    }
                    Content::EmbeddedImage { width, height } => {
                        format!("原图  ·  {width} × {height}")
                    }
                    _ => format!("{} {}", name(item), i + 1),
                };
                let tx = r.left_center() + vec2(32., 0.);
                let p = p.with_clip_rect(r.shrink(3.));
                label(&p, tx, Align2::LEFT_CENTER, title, font(13.), ink);
                if hit.on_hover_cursor(Cursor::PointingHand).clicked() {
                    select = Some(item.id);
                    replace_image = tool == Tool::Image && hit.double_clicked();
                }
            }
        });
    if let Some(id) = select {
        // Like a click on the page, a click inside an edited paragraph
        // refocuses the draft. Its original line IDs disappear on Apply.
        let editing_selection = v.pdf.has_pending() && v.pdf.editor.includes(id);
        if selected != Some(id) && !editing_selection {
            if !content::flush(d, v) {
                return;
            }
            focus_item(d, v, id);
        }
        if let Some(draft) = &mut v.pdf.editor.draft {
            draft.focus = true;
        }
        if replace_image {
            content::replace_image(v);
        }
        v.pdf.editor.reveal = true;
        ui.ctx().request_repaint();
    }
}

pub(super) fn show(ui: &mut Pane, d: &mut Pdf, v: &mut View, area: &mut Rect) {
    let width = if area.width() < 800. { 226. } else { 254. };
    let box_rect = Rect::from_min_max(area.right_top() - vec2(width, 0.), area.max);
    area.max.x = box_rect.left();
    ui.painter().rect_filled(box_rect, 0, WHITE);
    line(
        ui.painter(),
        box_rect.left_top(),
        box_rect.left_bottom(),
        LINE,
    );
    let mut u = sub(ui, box_rect.shrink2(vec2(13., 10.)), "pdf-inspector");
    u.spacing_mut().item_spacing.y = 5.;
    if v.pdf.editor.page_error.is_none()
        && let Err(e) = d.items(v.index)
    {
        v.pdf.editor.page_error = Some(format!("{e:#}"));
    }
    if let Some(error) = &v.pdf.editor.page_error {
        u.label(Caption::new("无法编辑本页").font(heavy(15.)));
        u.label(Caption::new(error).color(SUB).size(13.));
        return;
    }
    if let Some(cmd) = properties(&mut u, &mut v.pdf.editor, d, v.index) {
        match cmd {
            Command::Cancel => v.pdf.editor.clear(),
            Command::Remove => content::delete(d, v),
            Command::Copy => content::duplicate(d, v),
            Command::Paragraph => content::select_paragraph(d, v),
            Command::ReplaceImage => content::replace_image(v),
            Command::CropImage => crop::start(ui.ctx(), d, v),
            Command::Style(item) => content::update(d, v, item),
            Command::Deselect => {
                if content::flush(d, v) {
                    v.pdf.editor.clear()
                }
            }
            Command::Apply => {
                if content::flush(d, v) && v.pdf.editor.id() == Some(ItemId::New) {
                    v.pdf.editor.clear();
                }
            }
        }
        ui.memory_mut(|m| m.stop_text_input());
        ui.ctx().request_repaint();
    }
    list(&mut u, v, d);
}

#[test]
fn pdf_inspector_keeps_actions_visible_in_small_windows() {
    let ctx = CanvasContext::default();
    let mut doc = Pdf::read(Kind::Pdf.template()).unwrap();
    let mut v = View::new(Kind::Pdf);
    v.pdf.start_editing();
    v.pdf.editor.select(
        Some(Item {
            id: ItemId::New,
            rect: [40., 50., 165., 38.],
            content: Content::Text("一行正文\n第二行".into()),
            color: 0x20292c,
            size: 11.25,
            style: TextStyle::default(),
        }),
        false,
    );
    // 830 × 555 after allowing for both the toolbar and open Find bar.
    let box_rect = Rect::from_min_size(Location::ZERO, vec2(830., 376.));
    for (zoom, key) in [(0.35, Key::B), (1., Key::I), (3., Key::Enter)] {
        v.fit = false;
        v.zoom = zoom;
        let frame = ctx.run(
            FrameInput {
                screen_rect: Some(box_rect),
                modifiers: Modifiers::COMMAND,
                events: vec![Event::Key {
                    key,
                    pressed: true,
                    modifiers: Modifiers::COMMAND,
                }],
                ..Default::default()
            },
            |ctx| {
                super::show(
                    &mut Pane::root(ctx),
                    &mut doc,
                    &mut v,
                    &mut super::Command::None,
                );
            },
        );
        for title in ["自动字体", "11.25 pt", "1.25 倍", "应用", "取消", "画笔"] {
            assert!(
                frame.shapes.iter().any(|s| matches!(&s.shape,
                    Primitive::Text(t) if t.paragraph.text() == title
                    && s.clip_rect.contains_rect(t.visual_bounding_rect())
                )),
                "{title} not visible at {zoom}"
            );
        }
    }
    let saved = Pdf::read(&doc.bytes().unwrap()).unwrap();
    let item = &saved.items(0).unwrap()[0];
    assert!(item.style.bold && item.style.italic);
    assert_eq!(item.size, 11.25);
}
