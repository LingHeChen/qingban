use super::*;
use native::Pdf;
use qingban::pdf_edit::{
    Content, Id as ItemId, Item, TextAlign, TextStyle, Typeface as PdfFace, text_size_with_style,
};

mod bookmarks;
mod canvas;
pub(super) mod catalog;
mod content;
mod continuous;
mod crop;
mod decoration;
mod extract;
mod forms;
pub(super) use extract::save as extract;
mod image_fit;
mod images;
mod inspector;
mod links;
mod merge;
#[cfg(test)]
pub(super) use merge::start as merge_sources;
mod navigation;
mod output;
mod pages;
mod preview;
mod replacement;
#[cfg(test)]
pub(super) use replacement::start as replacement_source;
mod review;
mod search_marks;
mod selection;
mod signature;
mod split;
mod thumbnails;
mod trim;
pub(super) use content::commit_pending;
use content::{Editor, Tool};
use image_fit::ImageFit;
pub(super) use images::{Dialog as ImageDialog, show as image_options};
pub(super) use output::{PageOutputJob, images as export_images, split as split_pdf};
pub(super) use qingban::pdf_edit::ImageExport;

pub(super) fn read_only_hint(d: &Pdf) -> &'static str {
    if d.edit_size_exceeded() {
        "大文件只读（超过 256 MiB），可原样另存"
    } else {
        "此 PDF 受保护或含数字签名，仅可阅读"
    }
}

// Painting only consults edit_available(). A command that can modify the
// document must check the source before it starts a draft or changes a page.
pub(super) fn check_editable(d: &Pdf) -> Result<()> {
    ensure!(d.editable(), "{}", read_only_hint(d));
    Ok(())
}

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
    navigation: navigation::Navigation,
    pages: pages::Selection,
    thumbnail_errors: Vec<usize>,
    bookmark: Option<bookmarks::Dialog>,
    selection: selection::Selection,
    pub(super) width_mode: bool,
    flow: continuous::Flow,
    form: Option<forms::Session>,
    crop: Option<Box<crop::Dialog>>,
    trim: Option<Box<trim::Dialog>>,
    replacement: Option<Box<replacement::Dialog>>,
    decoration: Option<Box<decoration::Dialog>>,
    signature: Option<signature::Pad>,
    extract: Option<extract::Dialog>,
    merge: Option<Box<merge::Dialog>>,
    split: Option<split::Dialog>,
    images: Option<Box<images::Dialog>>,
    reading: links::Reading,
    review: review::Panel,
    adding: bool,
    notes: bool,
    input: String,
    focus: bool,
    inline: bool,
    size: f32,
    editor: Editor,
    cached_page: Option<usize>,
    comparison: Vec<[f32; 4]>,
    pub(super) replacement_issue: Option<qingban::pdf_edit::LayoutIssue>,
    reveal_comparison: bool,
}
impl Tools {
    pub(super) fn invalidate_bookmarks(&mut self) {
        self.replacement_issue = None;
        self.navigation.invalidate();
        self.thumbnail_errors.clear();
        self.review.invalidate();
        self.flow.invalidate();
        let offset = self.reading.offset;
        self.reading = Default::default();
        self.reading.offset = offset;
        self.selection = Default::default();
    }
    pub(super) fn check_placement(&mut self) -> Result<()> {
        ensure!(self.merge.is_none(), "请先完成或取消合并 PDF");
        ensure!(self.bookmark.is_none(), "请先完成书签编辑");
        ensure!(self.form.is_none(), "请先完成表单填写");
        ensure!(self.crop.is_none(), "请先完成图片裁切");
        ensure!(self.trim.is_none(), "请先应用或取消页面裁边");
        ensure!(self.replacement.is_none(), "请先完成图片替换");
        ensure!(self.decoration.is_none(), "请先完成水印或页眉页脚设置");
        ensure!(self.signature.is_none(), "请先放置手写签名或取消签写");
        if self.has_note_input() {
            self.editor.disable();
            self.notes = true;
            self.review.compose = true;
            self.focus = true;
            anyhow::bail!("批注尚未放置，请点击「放到页面上」选择位置，或清空输入后再保存")
        }
        Ok(())
    }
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
        self.selection = Default::default();
        if let Some(draft) = &mut self.editor.draft {
            draft.preview = preview::Preview::default();
        }
        if let Some(i) = self.cached_page.take()
            && let Some(page) = pdf.pages.get_mut(i)
        {
            page.release_edit_cache();
        }
    }

    fn start_note(&mut self, inline: bool) {
        self.editor.disable();
        self.selection = Default::default();
        self.notes = true;
        self.adding = false;
        self.review.start();
        self.inline = inline;
        self.focus = true;
        if self.size == 0. {
            self.size = 16.;
        }
    }
    pub fn reset(&mut self) {
        self.replacement_issue = None;
        self.mark_comparison(Vec::new());
        self.selection = Default::default();
        self.reading.reset_jump();
        self.extract = None;
        self.merge = None;
        self.split = None;
        self.images = None;
        self.adding = false;
        self.review.reset_selection();
        self.navigation.reset_jump();
        self.pages.reset();
        self.focus = false;
        self.editor.clear();
    }
}
#[derive(Clone, Copy)]
enum PageAction {
    Fit { width: bool },
    Fill,
    Watermark,
    Trim,
    PageNumber,
    Selection(selection::Action),
    Copy,
    Rotate,
    RotateBack,
    MoveTo(usize),
    Duplicate,
    Earlier,
    Later,
    Text,
    Note,
    Reviews,
    Sign,
    Edit,
    Insert,
    Delete,
    Extract,
    Split,
    ExportImages,
    Merge,
    Images,
}

fn fit_menu(ui: &mut Pane, v: &View) -> Option<PageAction> {
    let mut choice = None;
    for (name, width) in [("适应宽度", true), ("适应整页", false)] {
        let current = v.fit && v.pdf.width_mode == width;
        if menus::item(ui, name, if current { "当前" } else { "" }, true) {
            choice = Some(PageAction::Fit { width });
        }
    }
    choice
}

fn organize(ui: &mut Pane, d: &Pdf, i: usize) -> Option<PageAction> {
    use PageAction::*;
    let mut next = None;
    let writable = d.edit_available();
    for (label, action, enabled) in [
        ("填写表单…", Fill, d.pages[i].copyable()),
        ("水印…", Watermark, d.pages[i].copyable()),
        ("页眉页脚与页码…", PageNumber, d.pages[i].copyable()),
        ("页面裁边…", Trim, d.pages[i].copyable()),
        ("顺时针旋转 90°", Rotate, true),
        ("逆时针旋转 90°", RotateBack, true),
        ("向前移动一页", Earlier, i > 0),
        ("向后移动一页", Later, i + 1 < d.pages.len()),
        (
            "复制此页",
            Duplicate,
            d.pages[i].copyable() && d.pages.len() < 50_000,
        ),
        ("在后面插入空白页", Insert, d.pages.len() < 50_000),
        ("从图片添加页面…", Images, true),
        ("合并 PDF…", Merge, true),
        ("提取页面…", Extract, d.pages[i].copyable()),
        (
            "拆分 PDF…",
            Split,
            d.pages.len() > 1 && d.pages[i].copyable() && !d.has_form_hint(),
        ),
        ("删除本页", Delete, d.pages.len() > 1),
    ] {
        if matches!(action, Earlier | Duplicate | Delete) {
            ui.separator();
        }
        if menus::item(ui, label, "", writable && enabled) {
            next = Some(action);
        }
    }
    next
}

fn page_menu(resp: &Hit, d: &Pdf, i: usize, body: Option<&View>) -> Option<PageAction> {
    let mut choice = None;
    menus::show(resp, |u| {
        let unlocked = d.edit_available();
        use PageAction::*;
        let reading = body.filter(|v| !v.pdf.adding && d.pages[i].copyable());
        if let Some(v) = reading {
            let sel = &v.pdf.selection;
            choice = selection::menu(u, sel, unlocked);
            if sel.active() {
                return;
            }
        }
        if let Some(v) = body {
            choice = fit_menu(u, v).or(choice);
            u.separator();
        }
        if menus::item(u, "复制本页文字", "", d.pages[i].copyable()) {
            choice = Some(Copy);
        }
        if menus::item(u, "PDF 转图片…", "", d.printable() && d.pages[i].copyable()) {
            choice = Some(ExportImages);
        }
        if menus::item(u, "编辑 PDF", "", unlocked) {
            choice = Some(Edit);
        }
        if menus::item(u, "批注列表", "", true) {
            choice = Some(Reviews);
        }
        if reading.is_none() && unlocked {
            u.separator();
            choice = organize(u, d, i).or(choice);
            return;
        }
        if menus::item(u, "顺时针旋转 90°", "", unlocked) {
            choice = Some(Rotate);
        }
        if menus::item(u, "页面裁边…", "", unlocked && d.pages[i].copyable()) {
            choice = Some(Trim);
        }
        u.separator();
        if menus::item(u, "添加文字批注", "", unlocked) {
            choice = Some(Text);
        }
        if menus::item(u, "手写签名", "", unlocked) {
            choice = Some(Sign);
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
            choice = Some(if unlocked { Note } else { Reviews });
        }
        u.separator();
        if menus::item(u, "提取页面…", "", unlocked && d.pages[i].copyable()) {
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
    _cmd: &mut Command,
    which: PageAction,
) {
    if !matches!(which, PageAction::Fit { .. }) && !content::flush(d, v) {
        return;
    }
    if !matches!(
        which,
        PageAction::Fit { .. }
            | PageAction::Copy
            | PageAction::Reviews
            | PageAction::ExportImages
            | PageAction::Selection(_)
    ) && let Err(e) = check_editable(d)
    {
        v.message(e.to_string());
        return;
    }
    if matches!(
        which,
        PageAction::Insert | PageAction::Merge | PageAction::Images
    ) {
        if d.has_form_hint() {
            v.message("合并或插页可能使交互字段失效，已保留表单");
            return;
        }
        if d.pages.len() >= 50_000 {
            v.message("此 PDF 页数已达上限");
            return;
        }
        if let Err(e) = v.pdf.check_placement() {
            v.message(e.to_string());
            return;
        }
    }
    match which {
        PageAction::Fit { width } => {
            v.fit = true;
            v.pdf.width_mode = width;
            ctx.request_repaint();
        }
        PageAction::ExportImages => {
            if let Err(e) = images::start(ctx, d, v) {
                v.message(format!("{e:#}"));
            }
        }
        PageAction::Split => {
            if let Err(e) = v.pdf.check_placement() {
                v.message(e.to_string());
                return;
            }
            v.pdf.split = Some(Default::default());
            ctx.memory_mut(|m| m.stop_text_input());
            ctx.request_repaint();
        }
        PageAction::Fill => {
            if let Err(e) = forms::start(ctx, d, v) {
                v.message(format!("{e:#}"));
            }
        }
        PageAction::Watermark | PageAction::PageNumber => {
            if let Err(e) = decoration::start(ctx, d, v, matches!(which, PageAction::Watermark)) {
                v.message(format!("{e:#}"));
            }
        }
        PageAction::Trim => {
            if let Err(e) = trim::start(ctx, d, v) {
                v.message(format!("{e:#}"));
            }
        }
        PageAction::Selection(act) => selection::run(ctx, d, v, act),
        PageAction::Copy => {
            let text = d.pages[v.index].text();
            if text.is_empty() {
                v.message("本页没有可提取的文字");
            } else {
                ctx.copy_text(text.to_string());
                v.message("已复制本页文字");
            }
        }
        PageAction::Rotate
        | PageAction::RotateBack
        | PageAction::Earlier
        | PageAction::Later
        | PageAction::Duplicate
        | PageAction::Delete
        | PageAction::Extract
        | PageAction::MoveTo(_) => {
            if let Err(e) = pages::apply(d, v, which) {
                v.message(e.to_string());
            }
            ctx.request_repaint();
        }
        PageAction::Edit => v.pdf.enter(Tool::Select),
        PageAction::Sign => {
            if let Err(e) = v.pdf.check_placement() {
                v.message(e.to_string());
            } else {
                v.pdf.editor.disable();
                v.pdf.selection = Default::default();
                v.pdf.adding = false;
                v.pdf.notes = false;
                v.pdf.signature = Some(signature::Pad::default());
                ctx.memory_mut(|m| m.stop_text_input());
                ctx.request_repaint();
            }
        }
        PageAction::Text => v.pdf.start_note(true),
        PageAction::Note => v.pdf.start_note(false),
        PageAction::Reviews => {
            v.pdf.editor.disable();
            v.pdf.selection = Default::default();
            v.pdf.notes = true;
            v.pdf.adding = false;
            v.pdf.review.compose = v.pdf.has_note_input();
            v.pdf.review.reset_selection();
            ctx.memory_mut(|m| m.stop_text_input());
        }
        PageAction::Insert => match Pdf::read(Kind::Pdf.template()) {
            Ok(mut blank) => {
                d.pages.insert(v.index + 1, blank.pages.remove(0));
                v.goto(v.index + 1);
                v.edit();
            }
            Err(e) => v.message(e.to_string()),
        },
        PageAction::Merge => v.pick("pdf", |data, v, paths| {
            if let Body::Pdf(doc) = data
                && let Err(e) = merge::start(doc, v, paths)
            {
                v.message(format!("{e:#}"));
            }
        }),
        PageAction::Images => v.pick(panel::IMAGES, |data, v, paths| {
            let Body::Pdf(d) = data else { return };
            if let Err(e) = check_editable(d) {
                v.message(e.to_string());
                return;
            }
            if d.pages.len() + paths.len() > 50_000 {
                v.message("插入后超过 50000 页，已取消插入");
                return;
            }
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
    if v.pdf.form.is_some() {
        forms::toolbar(ui, v);
        return;
    }
    if v.pdf.signature.is_some() {
        signature::toolbar(ui, v);
        return;
    }
    let history = v.pdf.reading.has_history();
    links::history(ui, d, v);
    if button(ui, Icon::Panel, "缩略图与书签", v.sidebar, true) {
        v.pdf.pages.reset();
        v.sidebar = !v.sidebar
    }
    if button(ui, Icon::Left, "上一页", false, v.index > 0) && content::flush(d, v) {
        v.goto(v.index - 1);
    }
    navigation::number(ui, d, v);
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
    let unlocked = d.edit_available();
    sep(ui);
    let active = v.pdf.editor.active;
    if !active && v.pdf.pages.multiple() {
        pages::toolbar(ui, d, v, cmd);
        return;
    }
    if !active && v.pdf.selection.active() {
        selection::toolbar(ui, d, v);
        return;
    }
    if !active && unlocked && d.has_form_hint() && action(ui, None, "填写表单", false) {
        page_action(ui.ctx(), d, v, cmd, PageAction::Fill);
    }
    ui.add_enabled_ui(active || unlocked, |ui| {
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
                page_action(ui.ctx(), d, v, cmd, PageAction::Edit);
            }
        }
    });
    ui.add_enabled_ui(unlocked, |u| {
        if action(u, None, "手写签名", false) {
            page_action(u.ctx(), d, v, cmd, PageAction::Sign);
        }
    });
    sep(ui);
    // Keep page deletion distinct from deleting the selected object.
    let compact =
        active || d.has_form_hint() || ui.clip_rect().width() < if history { 955. } else { 870. };
    edit::dropdown_width(ui, "页面", 190., |ui| {
        let mut next = fit_menu(ui, v);
        if menus::item(
            ui,
            "PDF 转图片…",
            "",
            d.printable() && d.pages[v.index].copyable(),
        ) {
            next = Some(PageAction::ExportImages);
        }
        if unlocked {
            ui.separator();
            next = organize(ui, d, v.index).or(next);
        }
        if let Some(next) = next {
            page_action(ui.ctx(), d, v, cmd, next);
        }
    });
    if !compact && button(ui, Icon::Rotate, "顺时针旋转 90°", false, unlocked) {
        page_action(ui.ctx(), d, v, cmd, PageAction::Rotate);
    }
    // The editing bar already has the text tool. Free-text annotations
    // remain available through the note panel and the page context menu.
    if !active
        && button(
            ui,
            Icon::Text,
            "添加文字批注",
            v.pdf.notes && v.pdf.review.compose && v.pdf.inline,
            unlocked,
        )
    {
        if v.pdf.notes && v.pdf.review.compose && v.pdf.inline {
            review::close(v);
        } else {
            page_action(ui.ctx(), d, v, cmd, PageAction::Text)
        }
    }
    if button(ui, Icon::Note, "批注列表与便签", v.pdf.notes, true) {
        if v.pdf.notes {
            review::close(v);
        } else {
            page_action(ui.ctx(), d, v, cmd, PageAction::Reviews)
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
            if action(u, Some(Icon::Extract), "提取页面", false) {
                page_action(u.ctx(), d, v, cmd, PageAction::Extract);
            }
        });
        if ui.available_width() >= 92.
            && d.printable()
            && d.pages[v.index].copyable()
            && action(ui, Some(Icon::Image), "转图片", false)
        {
            page_action(ui.ctx(), d, v, cmd, PageAction::ExportImages);
        }
    }
}
fn raster_width(ui: &Pane, rect: Rect) -> usize {
    ((rect.width() * ui.ctx().pixels_per_point()).round() as usize).clamp(240, 3300)
}
fn render(ui: &Pane, d: &Pdf, v: &mut View, i: usize, rect: Rect) {
    let mut width = raster_width(ui, rect);
    if v.pdf.flow.quick() {
        // Magnification changes the destination, never the PDF geometry.
        // Keep the best available atlas image until the gesture settles.
        if let Some(image) = thumbnails::best(v, i) {
            ui.painter().image(image, rect);
            return;
        }
        // A fast flick can expose many new pages in one frame. Spend the
        // render budget on the active page first, then fill adjacent pages.
        if !v.pdf.flow.take_preview() {
            ui.painter().rect_filled(rect, 0, PAPER);
            return;
        }
        width = width.min(continuous::PREVIEW_WIDTH);
    }
    let key = (i, width);
    if !v.rendered.contains_key(&key) {
        if !v.pdf.flow.visible() {
            v.rendered.retain(|&(_, w), _| w == thumbnails::SLOT);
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
fn note_icons(ui: &mut Pane, d: &Pdf, v: &mut View, rect: Rect, index: usize) {
    let size = rect.size();
    for (i, n) in d.pages[index].notes.iter().enumerate() {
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
            rgb(0x20292c),
        );
        if hit(ui, rr, ("note", i)).on_hover_text(&n.text).clicked() {
            v.pdf.notes = true
        }
    }
}

/// A stationary pointer near the viewport edge should keep moving the
/// paper. The scroller schedules the next frame only while its offset changes.
fn reveal_drag(ui: &Pane, pos: Location, correction: Delta) {
    let clip = ui.clip_rect();
    if !clip.is_positive() {
        return;
    }
    let point = pos2(
        pos.x.clamp(clip.left(), clip.right()),
        pos.y.clamp(clip.top(), clip.bottom()),
    );
    let reveal = Rect::from_center_size(point, Delta::splat(26.));
    let step = (reveal.min - clip.min).min(Delta::ZERO) + (reveal.max - clip.max).max(Delta::ZERO);
    if step != Delta::ZERO {
        // There is one pending reveal per scroller. Preserve the offset
        // adjustment from measuring a newly visible mixed-size page.
        ui.scroll_to_rect(clip.translate(correction + step), Some(Align::Min));
    }
}

fn page_keys_allowed(ui: &Pane) -> bool {
    ui.input(|i| !i.pointer.primary_down() && !i.pointer.any_released())
}

fn paint_page(
    ui: &mut Pane,
    rect: Rect,
    d: &mut Pdf,
    v: &mut View,
) -> (Option<PageAction>, Option<links::Destination>) {
    if !v.pdf.editor.active || !preview::paint(ui, d, v, rect) {
        render(ui, d, v, v.index, rect);
        search_marks::paint(ui, rect, d, v);
    }
    ui.painter()
        .rect_stroke(rect, 1, Stroke::new(1.0_f32, LINE), StrokeKind::Outside);
    if v.pdf.form.is_some() {
        forms::paint(ui, rect, v);
        return (None, None);
    }
    if v.pdf.signature.is_some() {
        signature::place(ui, rect, d, v);
        return (None, None);
    }
    if v.pdf.editor.active {
        canvas::show(ui, rect, d, v);
        return (None, None);
    }
    let reading = !v.pdf.adding && d.pages[v.index].copyable();
    if v.pdf.pages.multiple()
        && ui.input(|i| {
            i.events
                .iter()
                .any(|ev| matches!(ev, Event::PointerButton { pressed: true, .. }))
        })
        && ui
            .interact(rect, ui.id().with("pdf-body"), Interaction::hover())
            .hovered()
    {
        v.pdf.pages.reset();
    }
    let had_selection = v.pdf.selection.active();
    let resp = if reading {
        selection::show(ui, rect, &d.pages[v.index], v)
    } else {
        hit(ui, rect, "pdf-page")
    };
    let action = page_menu(&resp, d, v.index, Some(v));
    let mut target = None;
    let picked = v.pdf.notes && review::interact(ui, &resp, rect, d, v);
    if !had_selection && !picked {
        target = links::hover(ui, &resp, rect, d, v, v.index);
    }
    if v.pdf.adding {
        let resp = resp.on_hover_cursor(Cursor::Crosshair);
        if resp.clicked()
            && let Some(pt) = resp.interact_pointer_pos()
        {
            review::place(ui, pt, rect, d, v);
        }
    }
    note_icons(ui, d, v, rect, v.index);
    (action, target)
}

pub fn show(ui: &mut Pane, d: &mut Pdf, v: &mut View, cmd: &mut Command) -> String {
    let mut area = ui.max_rect();
    if v.pdf.form.is_some() {
        forms::panel(ui, d, v, &mut area);
    } else if v.pdf.crop.is_some() {
        crop::show(ui.ctx(), d, v);
    } else if v.pdf.trim.is_some() {
        trim::show(ui.ctx(), d, v);
    } else if v.pdf.replacement.is_some() {
        replacement::show(ui.ctx(), d, v);
    } else if v.pdf.decoration.is_some() {
        decoration::show(ui.ctx(), d, v);
    } else if v.pdf.pages.deleting {
        pages::confirm(ui.ctx(), d, v);
    } else if v.pdf.bookmark.is_some() {
        bookmarks::show(ui.ctx(), d, v);
    } else if v.pdf.signature.is_some() {
        signature::dialog(ui.ctx(), v);
    } else if v.pdf.merge.is_some() {
        merge::show(ui.ctx(), d, v);
    } else if v.pdf.extract.is_some() {
        extract::dialog(ui.ctx(), d, v, cmd);
    } else if v.pdf.split.is_some() {
        split::dialog(ui.ctx(), d, v, cmd);
    } else if v.pdf.images.is_some() {
        images::dialog(ui.ctx(), v, cmd);
    } else if v.pdf.reading.dialog(ui.ctx()) {
        // The external-link confirmation owns input until it is dismissed.
    } else if v.pdf.editor.active {
        content::keys(ui, d, v);
    } else {
        // Retargeting the page mid-drag would reuse the original press
        // on a different page. Escape must still cancel a live selection.
        let navigate = page_keys_allowed(ui);
        if navigate {
            links::endpoints(ui, d, v);
        }
        if v.pdf.pages.multiple() {
            pages::keys(ui, d, v, cmd);
        } else {
            selection::keys(ui, d, v);
        }
        if navigate {
            edit::page_keys(ui, v, d.pages.len(), true);
        }
    }
    if v.pdf.editor.active {
        inspector::bar(ui, d, v, &mut area);
    }
    // Handle sidebar input before the page, but resolve its images after the
    // viewport has produced this frame's textures and scroll state.
    let rail = v.sidebar && v.pdf.form.is_none();
    let thumbnails = if rail {
        let default = if area.width() > 960. { 174. } else { 144. };
        let width = super::sidebar::width(ui, area, v, Kind::Pdf, default);
        pages::rail(ui, d, v, &mut area, width, cmd)
    } else {
        None
    };
    let visible = v.pdf.editor.active.then_some(v.index);
    if v.pdf.cached_page != visible {
        v.pdf.release_cache(d);
        v.pdf.cached_page = visible;
    }
    if v.pdf.notes {
        review::show(ui, d, v, &mut area)
    } else if v.pdf.editor.active {
        inspector::show(ui, d, v, &mut area);
    }
    if continuous::active(v) {
        continuous::show(ui, area, d, v, cmd);
    } else {
        tool_canvas(ui, area, d, v, cmd);
    }
    if let Some(batch) = thumbnails {
        batch.paint(ui, d, v);
    }
    if rail {
        super::sidebar::edge(ui, v, Kind::Pdf);
    }
    let p = &d.pages[v.index];
    if let Some(form) = v.pdf.form.as_ref() {
        return format!(
            "第 {} / {} 页      {}",
            v.index + 1,
            d.pages.len(),
            form.status()
        );
    }
    if v.pdf.signature.is_some() {
        return format!(
            "第 {} / {} 页       手写签名 · 仅在文档中插入签名图片",
            v.index + 1,
            d.pages.len()
        );
    }
    if v.pdf.editor.active {
        return format!(
            "第 {} / {} 页       {}",
            v.index + 1,
            d.pages.len(),
            v.pdf.editor.hint()
        );
    }
    if v.pdf.pages.multiple() {
        return format!(
            "已选择 {} 页    拖动缩略图调整页序 · 右键批量操作 · Esc 取消",
            v.pdf.pages.count()
        );
    }
    if v.pdf.selection.active() {
        return format!(
            "第 {} / {} 页       {}",
            v.index + 1,
            d.pages.len(),
            v.pdf.selection.hint()
        );
    }
    if v.pdf.flow.quick() {
        return format!("第 {} / {} 页", v.index + 1, d.pages.len());
    }
    let n = v
        .pdf
        .review
        .count(v.index)
        .unwrap_or_else(|| p.notes.len() + p.existing_notes().len());
    format!(
        "第 {} / {} 页       {} 条批注      {}",
        v.index + 1,
        d.pages.len(),
        n,
        if !d.edit_available() {
            read_only_hint(d)
        } else if p.copyable() && !v.pdf.adding {
            "拖选文字可复制或标记 · 方向键翻页"
        } else {
            "方向键翻页"
        }
    )
}

#[derive(Clone, Copy, PartialEq)]
struct AutoFit {
    width: f32,
    height: Option<f32>,
}

impl AutoFit {
    fn new(area: Rect, width_only: bool) -> Self {
        Self {
            width: area.width() - 48.,
            height: (!width_only).then_some(area.height() - 40.),
        }
    }

    fn scale(self, page: Delta) -> f32 {
        let width = self.width / page.x;
        self.height
            .map_or(width, |h| width.min(h / page.y))
            .max(0.001)
    }
}

// Object handles, form fields, signatures and annotation drafts operate on
// one page. Closing the tool always restores the continuous reading surface.
fn tool_canvas(ui: &mut Pane, area: Rect, d: &mut Pdf, v: &mut View, cmd: &mut Command) {
    let [w, h] = d.pages[v.index].size();
    let prev = v.zoom;
    let fit = AutoFit::new(area, v.pdf.width_mode).scale(vec2(w, h));
    if v.fit {
        v.zoom = fit;
    }
    let before = v.zoom;
    v.gesture(ui, area);
    if v.fit {
        // A smart zoom may restore automatic fitting in a different window.
        v.zoom = fit;
    }
    if super::sidebar::dragging(v) && v.fit {
        v.pdf.flow.motion(ui, true, false);
    } else {
        v.pdf.flow.settle();
    }
    let size = vec2(w, h) * v.zoom;
    let mut box_ui = sub(ui, area, "paper");
    let mut scroll = Scroller::both()
        .id_salt("pdf-scroll")
        .zoom_anchor(v.zoom, ((area.size() - size) * 0.5).max(Delta::splat(18.)))
        .auto_shrink([false, false]);
    let limit = (size + Delta::splat(36.) - area.size()).max(Delta::ZERO);
    if v.jump {
        let offset = v.pdf.reading.start(limit, v.zoom);
        scroll = scroll.scroll_offset(offset);
        v.jump = false
    } else if v.fit && prev != v.zoom && before == v.zoom {
        // A menu choice or resize is not a pinch. Keep the same line at
        // the top instead of zooming around a pointer hovering over menus.
        let y = v.pdf.reading.offset.y * v.zoom;
        scroll = scroll.scroll_offset(vec2(0., y.min((size.y + 36. - area.height()).max(0.))));
    }
    let mut action = None;
    let mut target = None;
    let scrolled = scroll.show(&mut box_ui, |ui| {
        let extent = (size + Delta::splat(36.)).max(area.size());
        ui.set_min_size(extent);
        let rect = Rect::from_center_size(ui.min_rect().min + extent * 0.5, size);
        (action, target) = paint_page(ui, rect, d, v);
    });
    // Continuous reading can start above this page or continue beyond its
    // bottom. Keep that position unless the user scrolls the tool canvas.
    let clamped = (v.pdf.reading.offset * v.zoom).max(Delta::ZERO).min(limit);
    if scrolled.state.offset != clamped {
        v.pdf.reading.offset = scrolled.state.offset / v.zoom;
    }
    if let Some(choice) = action {
        page_action(ui.ctx(), d, v, cmd, choice);
    } else if let Some(dest) = target {
        links::visit(d, v, dest);
        ui.ctx().request_repaint();
    } else if v.pdf.signature.is_none()
        && v.pdf.merge.is_none()
        && v.pdf.form.is_none()
        && !v.pdf.adding
        && !v.pdf.has_pending()
        && v.pdf.editor.gesture.is_none()
    {
        // Continue at a vertical boundary to turn a page. Horizontal
        // gestures navigate only while the page fits the viewport width.
        let turn = ui.page_turn("pdf", area, size.x + 36. <= area.width());
        if turn != 0
            && let Some(index) = v.index.checked_add_signed(turn as isize)
            && index < d.pages.len()
            && content::flush(d, v)
        {
            v.goto(index);
            v.pdf.reading.landing = Some(links::Landing::Boundary {
                horizontal: scrolled.state.offset.x,
                bottom: turn < 0,
            });
            ui.ctx().request_repaint();
        }
    }
}
