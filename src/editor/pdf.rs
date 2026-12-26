use super::*;
use native::{Note, Pdf};
use qingban::pdf_edit::{
    Content, Id as ItemId, Item, TextAlign, TextStyle, Typeface as PdfFace, text_size_with_style,
};

mod canvas;
mod content;
mod image_fit;
mod inspector;
mod preview;
mod search_marks;
pub(super) use content::commit_pending;
use content::{Editor, Tool};
use image_fit::ImageFit;

// Search owns keyboard focus. The inspector and paper only follow the result.
pub(super) fn focus_item(d: &Pdf, v: &mut View, id: ItemId) {
    if let Some(item) = content::item(d, v.index, id) {
        v.pdf.enter(Tool::Select);
        v.pdf.editor.select(Some(item.clone()), false);
        v.pdf.editor.reveal = true;
    }
}

#[derive(Default)]
pub struct Tools {
    adding: bool,
    notes: bool,
    input: String,
    focus: bool,
    inline: bool,
    size: f32,
    editor: Editor,
    cached_page: Option<usize>,
    comparison: Vec<[f32; 4]>,
    reveal_comparison: bool,
}
impl Tools {
    pub(super) fn has_note_input(&self) -> bool {
        !self.input.trim().is_empty()
    }
    pub(super) fn mark_comparison(&mut self, rects: Vec<[f32; 4]>) {
        self.reveal_comparison = !rects.is_empty();
        self.comparison = rects;
    }
    pub(super) fn editing(&self) -> bool {
        self.editor.active
    }

    // Editing can decode large images. Only keep the visible page resident.
    pub(super) fn release_cache(&mut self, pdf: &mut Pdf) {
        if let Some(draft) = &mut self.editor.draft {
            draft.preview = preview::Preview::default();
        }
        if let Some(i) = self.cached_page.take()
            && let Some(page) = pdf.pages.get_mut(i)
        {
            page.release_edit_cache();
        }
    }

    fn start_text(&mut self) {
        self.editor.disable();
        self.notes = true;
        self.inline = true;
        self.focus = true;
        self.size = 16.
    }
    pub fn reset(&mut self) {
        self.mark_comparison(Vec::new());
        self.adding = false;
        self.input.clear();
        self.focus = false;
        self.editor.clear();
    }
}
#[derive(Clone, Copy)]
enum PageAction {
    Copy,
    Rotate,
    Text,
    Note,
    Edit,
    Insert,
    Delete,
    Extract,
    Merge,
    Images,
}

fn page_menu(resp: &Hit, d: &Pdf, i: usize) -> Option<PageAction> {
    let mut choice = None;
    menus::show(resp, |u| {
        let unlocked = d.editable();
        use PageAction::*;
        if menus::item(u, "复制本页文字", "", d.pages[i].copyable()) {
            choice = Some(Copy);
        }
        if menus::item(u, "编辑 PDF", "", unlocked) {
            choice = Some(Edit);
        }
        if menus::item(u, "顺时针旋转 90°", "", unlocked) {
            choice = Some(Rotate);
        }
        u.separator();
        if menus::item(u, "添加文字批注", "", unlocked) {
            choice = Some(Text);
        }
        if menus::item(
            u,
            if unlocked {
                "添加便签"
            } else {
                "查看便签"
            },
            "",
            true,
        ) {
            choice = Some(Note);
        }
        u.separator();
        if menus::item(u, "提取本页…", "", unlocked) {
            choice = Some(Extract);
        }
        if menus::item(u, "在后面插入空白页", "", unlocked) {
            choice = Some(Insert);
        }
        if menus::item(u, "删除本页", "", unlocked && d.pages.len() > 1) {
            choice = Some(Delete);
        }
    });
    choice
}
fn page_action(
    ctx: &CanvasContext,
    d: &mut Pdf,
    v: &mut View,
    cmd: &mut Command,
    which: PageAction,
) {
    if !content::flush(d, v) {
        return;
    }
    match which {
        PageAction::Copy => {
            let text = d.pages[v.index].text();
            if text.is_empty() {
                v.message("本页没有可提取的文字");
            } else {
                ctx.copy_text(text.to_string());
                v.message("已复制本页文字");
            }
        }
        PageAction::Rotate => {
            v.pdf.editor.clear();
            d.pages[v.index].rotate();
            v.edit();
        }
        PageAction::Edit => v.pdf.enter(Tool::Select),
        PageAction::Text => {
            v.pdf.adding = false;
            v.pdf.start_text();
        }
        PageAction::Note => {
            v.pdf.editor.disable();
            v.pdf.notes = true;
            v.pdf.inline = false;
            v.pdf.adding = false;
            v.pdf.focus = true;
        }
        PageAction::Insert => match Pdf::read(Kind::Pdf.template()) {
            Ok(mut blank) => {
                d.pages.insert(v.index + 1, blank.pages.remove(0));
                v.goto(v.index + 1);
                v.edit();
            }
            Err(e) => v.message(e.to_string()),
        },
        PageAction::Delete => {
            d.pages.remove(v.index);
            v.goto(v.index.min(d.pages.len() - 1));
            v.edit();
        }
        PageAction::Extract => *cmd = Command::ExtractPage,
        PageAction::Merge => v.pick("pdf", |data, v, paths| {
            let Body::Pdf(d) = data else { return };
            let mut n = 0;
            for path in paths {
                match Body::open(&path) {
                    Ok(Body::Pdf(doc)) if doc.editable() => {
                        n += doc.pages.len();
                        d.pages.extend(doc.pages);
                        v.edit()
                    }
                    _ => v.message(format!("无法合并 {}", filename(&path))),
                }
            }
            if n > 0 {
                v.goto(d.pages.len() - n);
                v.message(format!("已在末尾加入 {n} 页"))
            }
        }),
        PageAction::Images => v.pick(panel::IMAGES, |data, v, paths| {
            let Body::Pdf(d) = data else { return };
            if !paths.is_empty() {
                let result = paths
                    .iter()
                    .map(|p| Picture::from_path(p))
                    .collect::<Result<Vec<_>>>()
                    .and_then(|pics| export::images(&pics))
                    .and_then(|bytes| Pdf::read(&bytes));
                match result {
                    Ok(doc) => {
                        d.pages.splice(v.index + 1..v.index + 1, doc.pages);
                        v.goto(v.index + 1);
                        v.edit()
                    }
                    Err(e) => v.message(e.to_string()),
                }
            }
        }),
    }
}
pub fn toolbar(ui: &mut Pane, d: &mut Pdf, v: &mut View, cmd: &mut Command) {
    if button(ui, Icon::Panel, "页面缩略图", v.sidebar, true) {
        v.sidebar = !v.sidebar
    }
    if button(ui, Icon::Left, "上一页", false, v.index > 0) && content::flush(d, v) {
        v.goto(v.index - 1);
    }
    ui.label(Caption::new(format!("{} / {}", v.index + 1, d.pages.len())).size(13.));
    if button(
        ui,
        Icon::Right,
        "下一页",
        false,
        v.index + 1 < d.pages.len(),
    ) && content::flush(d, v)
    {
        v.goto(v.index + 1);
    }
    let unlocked = d.editable();
    sep(ui);
    let active = v.pdf.editor.active;
    ui.add_enabled_ui(unlocked, |ui| {
        if action(
            ui,
            active.then_some(Icon::Check),
            if active { "完成编辑" } else { "编辑 PDF" },
            active,
        ) {
            if active {
                if content::flush(d, v) {
                    v.pdf.editor.disable();
                }
            } else {
                v.pdf.enter(Tool::Select);
            }
        }
    });
    sep(ui);
    // Keep page deletion distinct from deleting the selected object.
    let compact = active || ui.clip_rect().width() < 710.;
    if compact {
        ui.add_enabled_ui(unlocked, |ui| {
            edit::dropdown_width(ui, "页面", 190., |ui| {
                use PageAction::*;
                for (title, which) in [
                    ("顺时针旋转 90°", Rotate),
                    ("在后面插入空白页", Insert),
                    ("从图片添加页面…", Images),
                    ("合并 PDF…", Merge),
                    ("提取本页…", Extract),
                    ("删除本页", Delete),
                ] {
                    if menus::item(ui, title, "", !matches!(which, Delete) || d.pages.len() > 1) {
                        page_action(ui.ctx(), d, v, cmd, which);
                    }
                }
            });
        });
    } else {
        if button(ui, Icon::Rotate, "顺时针旋转 90°", false, unlocked) {
            page_action(ui.ctx(), d, v, cmd, PageAction::Rotate)
        }
        if button(
            ui,
            Icon::Trash,
            "删除本页",
            false,
            unlocked && d.pages.len() > 1,
        ) {
            page_action(ui.ctx(), d, v, cmd, PageAction::Delete)
        }
    }
    // The editing bar already has the text tool. Free-text annotations
    // remain available through the note panel and the page context menu.
    if !active
        && button(
            ui,
            Icon::Text,
            "添加文字批注",
            v.pdf.notes && v.pdf.inline,
            unlocked,
        )
    {
        if v.pdf.notes && v.pdf.inline {
            v.pdf.notes = false;
            v.pdf.adding = false
        } else {
            page_action(ui.ctx(), d, v, cmd, PageAction::Text)
        }
    }
    if button(
        ui,
        Icon::Note,
        "查看或添加便签",
        v.pdf.notes && !v.pdf.inline,
        true,
    ) {
        if v.pdf.notes && !v.pdf.inline {
            v.pdf.notes = false;
            v.pdf.adding = false;
        } else {
            page_action(ui.ctx(), d, v, cmd, PageAction::Note)
        }
    }
    if button(
        ui,
        Icon::Copy,
        "复制本页文字",
        false,
        d.pages[v.index].copyable(),
    ) {
        page_action(ui.ctx(), d, v, cmd, PageAction::Copy)
    }
    if !compact {
        sep(ui);
        ui.add_enabled_ui(unlocked, |u| {
            if action(u, Some(Icon::Merge), "合并", false) {
                page_action(u.ctx(), d, v, cmd, PageAction::Merge)
            }
            if action(u, Some(Icon::Extract), "提取本页", false) {
                page_action(u.ctx(), d, v, cmd, PageAction::Extract);
            }
            if tool(u, Icon::Plus, "在此页后添加空白页") {
                page_action(u.ctx(), d, v, cmd, PageAction::Insert);
            }
            if tool(u, Icon::Image, "从图片添加页面") {
                page_action(u.ctx(), d, v, cmd, PageAction::Images);
            }
        });
    }
}
fn raster_width(ui: &Pane, rect: Rect) -> usize {
    ((rect.width() * ui.ctx().pixels_per_point()).round() as usize).clamp(240, 3300)
}
fn render(ui: &Pane, d: &Pdf, v: &mut View, i: usize, rect: Rect, thumb: bool) {
    let width = if thumb { 210 } else { raster_width(ui, rect) };
    let key = (i, width);
    if !v.rendered.contains_key(&key) {
        if thumb && v.rendered.len() > 40 {
            v.rendered
                .retain(|&(j, w), _| w > 210 || i.abs_diff(j) < 12);
        }
        if !thumb {
            v.rendered.retain(|&(_, w), _| w == 210);
        }
        match d.pages[i].render(width) {
            Ok((size, data)) => {
                let tex = PictureHandle::from_rgba(size, data);
                v.rendered.insert(key, tex);
            }
            Err(e) => {
                v.message(e.to_string());
                return;
            }
        }
    }
    let tex = &v.rendered[&key];
    ui.painter().image(tex, rect);
}
fn rail(ui: &mut Pane, d: &mut Pdf, v: &mut View, r: &mut Rect, cmd: &mut Command) {
    let w = if r.width() > 960. { 174. } else { 144. };
    let a = Rect::from_min_size(r.min, vec2(w, r.height()));
    r.min.x += w;
    let mut area = a;
    area.max.y -= 44.;
    ui.painter().rect_filled(a, 0, WHITE);
    line(ui.painter(), a.right_top(), a.right_bottom(), LINE);
    let mut thumbs = sub(ui, area.shrink2(vec2(9., 0.)), "pages");
    let height = w * 1.04;
    let mut scroll = Scroller::vertical().id_salt("thumbs");
    if v.jump {
        scroll = scroll.vertical_scroll_offset(
            ((height + thumbs.spacing().item_spacing.y) * v.index as f32 - area.height() * 0.33)
                .max(0.),
        )
    }
    let mut action = None;
    scroll.show_rows(&mut thumbs, height, d.pages.len(), |ui, range| {
        for i in range {
            let (bounds, resp) =
                ui.allocate_exact_size(vec2(w - 18., height), Interaction::click());
            let [pw, ph] = d.pages[i].size();
            let scale = ((height - 44.) / ph).min((w - 52.) / pw);
            let page = Rect::from_center_size(bounds.center() - vec2(0., 6.), vec2(pw, ph) * scale);
            let sel = i == v.index;
            render(ui, d, v, i, page, true);
            ui.painter().rect_stroke(
                page.expand(2.),
                3,
                Stroke::new(
                    if sel { 1.8_f32 } else { 1.0_f32 },
                    if sel {
                        GREEN
                    } else if resp.hovered() {
                        SUB
                    } else {
                        LINE
                    },
                ),
                StrokeKind::Outside,
            );
            label(
                ui.painter(),
                bounds.center_bottom() - vec2(0., 8.),
                Align2::CENTER_CENTER,
                i + 1,
                font(12.),
                if sel { GREEN } else { SUB },
            );
            if let Some(choice) = page_menu(&resp, d, i) {
                action = Some((i, choice));
            }
            if resp.on_hover_cursor(Cursor::PointingHand).clicked() && content::flush(d, v) {
                v.goto(i)
            }
        }
    });
    if let Some((i, choice)) = action
        && content::flush(d, v)
    {
        if v.index != i {
            v.goto(i);
        }
        page_action(ui.ctx(), d, v, cmd, choice);
    }
    line(ui.painter(), area.left_bottom(), area.right_bottom(), LINE);
    let mut row = strip(
        ui,
        Rect::from_min_max(area.left_bottom() + vec2((w - 96.) / 2., 0.), a.max),
        "reorder",
    );
    let unlocked = d.editable();
    if button(
        &mut row,
        Icon::Up,
        "上移一页",
        false,
        unlocked && v.index > 0,
    ) && content::flush(d, v)
    {
        d.pages.swap(v.index, v.index - 1);
        v.goto(v.index - 1);
        v.edit()
    }
    if button(
        &mut row,
        Icon::Down,
        "下移一页",
        false,
        unlocked && v.index + 1 < d.pages.len(),
    ) && content::flush(d, v)
    {
        d.pages.swap(v.index, v.index + 1);
        v.goto(v.index + 1);
        v.edit()
    }
    if button(&mut row, Icon::Duplicate, "复制本页", false, unlocked) && content::flush(d, v) {
        d.pages.insert(v.index + 1, d.pages[v.index].clone());
        v.goto(v.index + 1);
        v.edit()
    }
}
fn notes(ui: &mut Pane, d: &mut Pdf, v: &mut View, r: &mut Rect) {
    let a = Rect::from_min_max(r.right_top() - vec2(238., 0.), r.max);
    r.max.x -= a.width();
    ui.painter().rect_filled(a, 0, WHITE);
    line(ui.painter(), a.left_top(), a.left_bottom(), LINE);
    let mut u = sub(ui, a.shrink(14.), "notes");
    u.horizontal(|ui| {
        ui.label(Caption::new("本页批注").font(heavy(15.)));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if tool(ui, Icon::Close, "收起") {
                v.pdf.notes = false;
                v.pdf.adding = false
            }
        });
    });
    if d.editable() {
        u.horizontal(|ui| {
            ui.selectable_value(&mut v.pdf.inline, true, "文字");
            ui.selectable_value(&mut v.pdf.inline, false, "便签");
            if v.pdf.inline {
                if v.pdf.size == 0. {
                    v.pdf.size = 16.
                }
                ui.add(
                    DragValue::new(&mut v.pdf.size)
                        .range(8.0..=96.0)
                        .speed(0.25)
                        .suffix(" pt"),
                );
            }
        });
        let field = TextField::multiline(&mut v.pdf.input)
            .desired_rows(3)
            .hint_text(if v.pdf.inline {
                "输入要写在页面上的文字"
            } else {
                "输入便签内容"
            })
            .margin(7)
            .show(&mut u);
        menus::text(&field, &v.pdf.input);
        let resp = field.response;
        if v.pdf.focus {
            resp.request_focus();
            v.pdf.focus = false
        }
        u.add_enabled_ui(!v.pdf.input.trim().is_empty(), |ui| {
            if action(
                ui,
                Some(if v.pdf.inline { Icon::Text } else { Icon::Note }),
                if v.pdf.adding {
                    "取消放置"
                } else {
                    "放到页面上"
                },
                true,
            ) {
                v.pdf.adding = !v.pdf.adding
            }
        });
        if v.pdf.adding {
            u.label(Caption::new("点击页面选择批注位置").color(GREEN).size(13.));
        }
        u.add_space(8.);
        u.separator();
    }
    Scroller::vertical().show(&mut u, |u| {
        let mut remove = None;
        for (i, n) in d.pages[v.index].notes.iter().enumerate() {
            u.horizontal(|ui| {
                ui.label(
                    Caption::new(format!(
                        "{} {}",
                        if n.inline { "文字" } else { "便签" },
                        i + 1
                    ))
                    .color(SUB)
                    .size(12.),
                );
                if tool(ui, Icon::Trash, "删除批注") {
                    remove = Some(i)
                }
            });
            u.label(&n.text);
            u.separator();
        }
        if let Some(i) = remove {
            d.pages[v.index].notes.remove(i);
            v.edit()
        }
        for s in d.pages[v.index].existing_notes() {
            u.label(s);
            u.separator();
        }
    });
}
pub fn show(ui: &mut Pane, d: &mut Pdf, v: &mut View, cmd: &mut Command) -> String {
    if v.pdf.editor.active {
        content::keys(ui, d, v);
    } else {
        edit::page_keys(ui, v, d.pages.len(), true);
    }
    let mut area = ui.max_rect();
    if v.pdf.editor.active {
        inspector::bar(ui, d, v, &mut area);
    }
    if v.sidebar {
        rail(ui, d, v, &mut area, cmd)
    }
    let visible = v.pdf.editor.active.then_some(v.index);
    if v.pdf.cached_page != visible {
        v.pdf.release_cache(d);
        v.pdf.cached_page = visible;
    }
    if v.pdf.notes {
        notes(ui, d, v, &mut area)
    } else if v.pdf.editor.active {
        inspector::show(ui, d, v, &mut area);
    }
    let [w, h] = d.pages[v.index].size();
    if v.fit {
        v.zoom = ((area.width() - 48.) / w)
            .min((area.height() - 40.) / h)
            .max(0.001)
    }
    let size = vec2(w, h) * v.zoom;
    let mut box_ui = sub(ui, area, "paper");
    let mut scroll = Scroller::both()
        .id_salt("pdf-scroll")
        .auto_shrink([false, false]);
    if v.jump {
        scroll = scroll.scroll_offset(Delta::ZERO);
        v.jump = false
    }
    let mut action = None;
    scroll.show(&mut box_ui, |ui| {
        let extent = (size + Delta::splat(36.)).max(area.size());
        ui.set_min_size(extent);
        let rect = Rect::from_center_size(ui.min_rect().min + extent * 0.5, size);
        if !v.pdf.editor.active || !preview::paint(ui, d, v, rect) {
            render(ui, d, v, v.index, rect, false);
            search_marks::paint(ui, rect, d, v);
        }
        ui.painter()
            .rect_stroke(rect, 1, Stroke::new(1.0_f32, LINE), StrokeKind::Outside);
        if v.pdf.editor.active {
            canvas::show(ui, rect, d, v);
            return;
        }
        let resp = hit(ui, rect, "pdf-page");
        action = page_menu(&resp, d, v.index);
        if v.pdf.adding {
            let resp = resp.on_hover_cursor(Cursor::Crosshair);
            if resp.clicked()
                && let Some(pt) = resp.interact_pointer_pos()
            {
                let pos = (pt - rect.min) / size;
                let text = std::mem::take(&mut v.pdf.input);
                d.pages[v.index].notes.push(Note {
                    x: pos.x.clamp(0.02, 0.98),
                    y: pos.y.clamp(0.02, 0.98),
                    text,
                    inline: v.pdf.inline,
                    size: v.pdf.size,
                });
                v.pdf.adding = false;
                v.edit();
            }
        }
        for (i, n) in d.pages[v.index].notes.iter().enumerate() {
            if n.inline {
                continue;
            }
            let pt = rect.min + vec2(n.x, n.y) * size;
            let rr = Rect::from_center_size(pt, Delta::splat(21.));
            ui.painter().circle_filled(pt, 10., rgb(0xffcd65));
            label(
                ui.painter(),
                pt,
                Align2::CENTER_CENTER,
                i + 1,
                heavy(12.),
                INK,
            );
            if hit(ui, rr, ("note", i)).on_hover_text(&n.text).clicked() {
                v.pdf.notes = true
            }
        }
    });
    if let Some(choice) = action {
        page_action(ui.ctx(), d, v, cmd, choice);
    }
    let p = &d.pages[v.index];
    if v.pdf.editor.active {
        return format!(
            "第 {} / {} 页       {}",
            v.index + 1,
            d.pages.len(),
            v.pdf.editor.hint()
        );
    }
    let n = p.notes.len() + p.existing_notes().len();
    format!(
        "第 {} / {} 页       {} 条批注      {}",
        v.index + 1,
        d.pages.len(),
        n,
        if !d.editable() {
            "只读"
        } else {
            "方向键翻页"
        }
    )
}
