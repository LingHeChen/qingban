use super::*;
pub fn show(ui: &mut Pane, t: &mut Tab, resume: bool) -> Command {
    let mut cmd = Command::None;
    let r = ui.max_rect();
    let v = &mut t.view;
    if v.presentation.is_some()
        && let Body::Slides(d) = &mut t.body
    {
        slides::present(ui, d, v);
        return cmd;
    }
    let bar = Rect::from_min_size(r.min, vec2(r.width(), 49.));
    let status = Rect::from_min_size(r.left_bottom() - vec2(0., 32.), vec2(r.width(), 32.));
    let mut canvas = Rect::from_min_max(bar.left_bottom(), status.right_top());
    ui.painter().rect_filled(canvas, 0, WORK);
    // The outer document actions are GPUI buttons, positioned by the Luau shell.
    let mut tools = Rect::from_min_max(
        bar.left_top() + vec2(workspace::TOOLBAR_LEFT, 2.),
        bar.right_bottom() - vec2(workspace::TOOLBAR_RIGHT, 2.),
    );
    if let Body::Slides(d) = &t.body {
        slides::presentation_tools(ui, &mut tools, d, v);
    }
    if matches!(t.body, Body::Pdf(_) | Body::Word(_)) && compare::toolbar(ui, &mut tools, resume) {
        cmd = Command::Compare;
    }
    let mut box_ui = sub(ui, tools, "format-tools");
    Scroller::horizontal()
        .id_salt("tools")
        .show(&mut box_ui, |u| {
            u.spacing_mut().item_spacing.x = 2.;
            u.horizontal_centered(|u| {
                u.set_height(40.);
                match &mut t.body {
                    Body::Word(d) => word::toolbar(u, d, v),
                    Body::Markdown(d) => markdown::toolbar(u, d, v),
                    Body::Slides(d) => slides::toolbar(u, d, v),
                    Body::Sheet(d) => grid::toolbar(u, d, v, &mut cmd),
                    Body::Pdf(d) => pdf::toolbar(u, d, v, &mut cmd),
                }
            });
        });
    if v.find.open {
        let sr = Rect::from_min_size(canvas.min, vec2(canvas.width(), 44.));
        canvas.min.y += 44.;
        ui.painter().rect_filled(sr, 0, PALE);
        search::show(
            &mut strip(ui, sr.shrink2(vec2(16., 2.)), "search"),
            &mut t.body,
            v,
        );
    }
    graphic::show(ui, &mut canvas, &mut t.body, v);
    let mut center = sub(ui, canvas, "canvas");
    let info = match &mut t.body {
        Body::Word(d) => word::show(&mut center, d, v),
        Body::Markdown(d) => markdown::show(&mut center, d, v, t.path.as_deref(), &mut cmd),
        Body::Slides(d) => slides::show(&mut center, d, v),
        Body::Sheet(d) => grid::show(&mut center, d, v, &mut cmd),
        Body::Pdf(d) => pdf::show(&mut center, d, v, &mut cmd),
    };
    let p = ui.painter();
    line(p, bar.left_bottom(), bar.right_bottom(), LINE);
    line(p, status.left_top(), status.right_top(), LINE);
    // Only the short display summary crosses into Luau. The workbook,
    // filter index and editing state stay with the document controller.
    v.status = info;
    cmd
}
pub(super) fn palette(ui: &mut Pane, current: Option<u32>) -> Option<u32> {
    let mut picked = None;
    for row in [
        [0x20292c, 0x576474, 0xa9b3bd, 0xeaf0f1, 0xffffff],
        [0x0b5146, 0x087a68, 0x28a57b, 0x82cdb7, 0xd1eee5],
        [0x1a407c, 0x3869d4, 0x738cec, 0xb5d0ff, 0xe7effe],
        [0xa83c3c, 0xe16a32, 0xf2be5d, 0xf8dbb8, 0xffefdf],
    ] {
        ui.horizontal(|ui| {
            for c in row {
                let (r, resp) = ui.allocate_exact_size(Delta::splat(23.), Interaction::click());
                frame(
                    ui.painter(),
                    r,
                    4,
                    rgb(c),
                    if resp.hovered() || Some(c) == current {
                        GREEN
                    } else {
                        LINE
                    },
                );
                if resp.clicked() {
                    picked = Some(c);
                    ui.close()
                }
            }
        });
    }
    picked
}
pub fn color_picker(ui: &mut Pane, color: &mut u32, title: &str) {
    let resp = ui
        .menu_button(Caption::new(" A ").font(heavy(15.)).color(INK), |ui| {
            ui.label(Caption::new(title).size(12.).color(SUB));
            if let Some(c) = palette(ui, Some(*color)) {
                *color = c;
            }
        })
        .response;
    let r = resp.rect;
    ui.painter().rect_filled(
        Rect::from_min_size(
            r.left_bottom() + vec2(6., -4.),
            vec2((r.width() - 12.).max(8.), 2.),
        ),
        0,
        if *color == 0xffffff {
            LINE
        } else {
            rgb(*color)
        },
    );
    resp.on_hover_text(title);
}
pub fn format_controls(u: &mut Pane, style: &mut RunStyle, enabled: bool, keys: bool) {
    u.add_enabled_ui(enabled, |ui| {
        dropdown(ui, &format!("{} pt", style.size), |ui| {
            Scroller::vertical().max_height(328.).show(ui, |ui| {
                for size in [
                    8., 9., 10., 10.5, 11., 12., 14., 16., 18., 20., 22., 24., 26., 28., 32., 36.,
                    40., 44., 48., 54., 60., 72., 80., 96.,
                ] {
                    if ui
                        .selectable_value(&mut style.size, size, format!("{size} pt"))
                        .clicked()
                    {
                        ui.close()
                    }
                }
            });
        });
        let pressed = |ui: &Pane, k| {
            ui.is_enabled()
                && enabled
                && keys
                && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, k))
        };
        if button(ui, Icon::Bold, "加粗   ⌘B", style.bold, enabled) || pressed(ui, Key::B) {
            style.bold = !style.bold
        }
        if button(ui, Icon::Italic, "斜体   ⌘I", style.italic, enabled) || pressed(ui, Key::I) {
            style.italic = !style.italic
        }
        if button(ui, Icon::Under, "下划线   ⌘U", style.underline, enabled) || pressed(ui, Key::U)
        {
            style.underline = !style.underline
        }
        color_picker(ui, &mut style.color, "文字颜色");
        sep(ui);
        for (id, align, tip) in [
            (Icon::AlignL, Justify::Left, "左对齐"),
            (Icon::AlignC, Justify::Center, "居中"),
            (Icon::AlignR, Justify::Right, "右对齐"),
        ] {
            if button(ui, id, tip, align == style.align, enabled) {
                style.align = align
            }
        }
    });
}
pub fn layout(
    ui: &Pane,
    s: &str,
    st: RunStyle,
    width: f32,
    scale: f32,
    spacing: f32,
) -> std::sync::Arc<ParagraphLayout> {
    let size = (st.size * scale).clamp(1., 512.);
    let mut font_id = if st.bold { heavy(size) } else { font(size) };
    font_id.family = st.font;
    let format = TextFormat {
        font_id,
        color: rgb(st.color),
        italics: st.italic,
        underline: if st.underline {
            Stroke::new((size * 0.055).max(1.), rgb(st.color))
        } else {
            Stroke::NONE
        },
        line_height: Some(size * spacing),
        ..Default::default()
    };
    let mut job = crate::controls::text::AttributedText::default();
    job.width = width.max(1.);
    job.append(s, format);
    ui.text_system(|f| f.layout_job(job))
}
pub fn align(a: Justify) -> Align {
    match a {
        Justify::Left => Align::Min,
        Justify::Center => Align::Center,
        Justify::Right => Align::Max,
    }
}
#[derive(Default)]
pub(super) struct ImageCache {
    textures: HashMap<(u64, u32), (PictureHandle, u64)>,
    bytes: usize,
}
impl ImageCache {
    pub(super) fn cached_picture(
        &mut self,
        key: (u64, u32),
        frame: u64,
        render: impl FnOnce() -> Option<PictureHandle>,
    ) -> Option<PictureHandle> {
        if !self.textures.contains_key(&key) {
            self.insert(key, render()?, frame);
        }
        let (image, used) = self.textures.get_mut(&key)?;
        *used = frame;
        Some(image.clone())
    }
    pub fn clear(&mut self) {
        self.textures.clear();
        self.bytes = 0;
    }
    fn insert(&mut self, key: (u64, u32), texture: PictureHandle, frame: u64) {
        self.bytes += texture.byte_size();
        self.textures.insert(key, (texture, frame));
        // Never evict visible images mid-frame. The limit concerns previews,
        // not the original compressed images which are retained for saving.
        while self.bytes > 48 * 1024 * 1024 || self.textures.len() > 96 {
            let Some(key) = self
                .textures
                .iter()
                .filter(|(_, (_, used))| *used < frame)
                .min_by_key(|(_, (_, used))| *used)
                .map(|(key, _)| *key)
            else {
                break;
            };
            if let Some((old, _)) = self.textures.remove(&key) {
                self.bytes -= old.byte_size()
            }
        }
    }
}
pub fn image(ui: &Pane, v: &mut View, pic: &Picture, r: Rect) {
    if !ui.is_rect_visible(r) || !r.is_positive() {
        return;
    }
    let desired = (r.width().max(r.height()) * ui.ctx().pixels_per_point()).ceil() as u32;
    let limit = match desired {
        0..=384 => 384,
        385..=1024 => 1024,
        1025..=1600 => 1600,
        _ => 2560,
    };
    let key = (pic.cache_id(), limit);
    let frame = ui.ctx().frame_id();
    if !v.cache.textures.contains_key(&key)
        && let Ok(img) = image::load_from_memory(&pic.bytes)
    {
        let img = if img.width().max(img.height()) > limit {
            img.thumbnail(limit, limit)
        } else {
            img
        };
        let img = img.into_rgba8();
        let texture = PictureHandle::from_rgba(
            [img.width() as usize, img.height() as usize],
            img.into_raw(),
        );
        v.cache.insert(key, texture, frame);
    }
    if let Some((handle, used)) = v.cache.textures.get_mut(&key) {
        *used = frame;
        ui.painter().image(handle, r);
    }
}
pub fn focus(ui: &mut Pane, id: Id, start: usize, end: usize) {
    set_selection(ui.ctx(), id, start, end);
    ui.memory_mut(|m| m.request_focus(id));
}
pub fn page_nav(ui: &mut Pane, v: &mut View, count: usize) {
    if button(ui, Icon::Left, "上一页", false, v.index > 0) {
        v.goto(v.index - 1)
    }
    ui.label(Caption::new(format!("{} / {count}", v.index + 1)).size(13.));
    if button(ui, Icon::Right, "下一页", false, v.index + 1 < count) {
        v.goto(v.index + 1)
    }
}
pub fn page_keys(ui: &Pane, v: &mut View, len: usize, horizontal: bool) {
    if !ui.is_enabled() || ui.ctx().wants_keyboard_input() {
        return;
    }
    let (back, next) = ui.input(|i| {
        (
            i.key_pressed(Key::PageUp)
                || i.key_pressed(Key::ArrowUp)
                || horizontal && i.key_pressed(Key::ArrowLeft),
            i.key_pressed(Key::PageDown)
                || i.key_pressed(Key::ArrowDown)
                || horizontal && i.key_pressed(Key::ArrowRight),
        )
    });
    if next && v.index + 1 < len {
        v.goto(v.index + 1)
    }
    if back && v.index > 0 {
        v.goto(v.index - 1)
    }
}

pub fn dropdown(ui: &mut Pane, caption: &str, items: impl FnOnce(&mut Pane)) {
    dropdown_width(ui, caption, 280., items)
}
pub fn dropdown_width(ui: &mut Pane, caption: &str, width: f32, items: impl FnOnce(&mut Pane)) {
    let r = ui
        .menu_with_width(
            Caption::new(format!("{caption}    ")).size(13.),
            width,
            items,
        )
        .response
        .rect;
    on_center(
        ui.painter(),
        Icon::Down,
        r.right_center() - vec2(11., 0.),
        12.,
        SUB,
    );
}
