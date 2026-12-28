//! Selection and uncommitted text are local to this tab. An Apply, a completed
//! drag, or a delete produces exactly one document edit. Nothing is written as
//! a side effect of entering editing mode or selecting text.
use super::*;
use std::collections::VecDeque;

#[derive(Copy, Clone, PartialEq, Eq, Default)]
pub(super) enum Tool {
    #[default]
    Select,
    Text,
    Image,
    Highlight,
    Underline,
    Strike,
    Rectangle,
    Arrow,
    Ink,
}

impl Tool {
    pub(super) fn from_content(content: &Content) -> Self {
        match content {
            Content::Text(_) => Self::Text,
            Content::Image(_) | Content::EmbeddedImage { .. } => Self::Image,
            Content::Highlight => Self::Highlight,
            Content::Underline => Self::Underline,
            Content::Strike => Self::Strike,
            Content::Rectangle => Self::Rectangle,
            Content::Arrow(_) => Self::Arrow,
            Content::Ink(_) => Self::Ink,
        }
    }
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Select => "选择",
            Self::Text => "文字",
            Self::Image => "图片",
            Self::Highlight => "高亮",
            Self::Underline => "下划线",
            Self::Strike => "删除线",
            Self::Rectangle => "矩形",
            Self::Arrow => "箭头",
            Self::Ink => "画笔",
        }
    }
    pub(super) fn hint(self) -> &'static str {
        match self {
            Self::Select => "点击文字修改，选中图片可替换，拖动调整位置",
            Self::Text => "点击页面添加文字，或拖出一个文本框",
            Self::Image => "插入图片后可移动和缩放",
            Self::Highlight => "拖过要高亮的区域",
            Self::Underline => "沿文字下方拖动",
            Self::Strike => "沿文字中间拖动",
            Self::Rectangle => "在页面上拖出矩形",
            Self::Arrow => "从起点拖至箭头指向的位置",
            Self::Ink => "按住绘制，按 Esc 结束",
        }
    }
}
pub(super) struct Draft {
    original: Item,
    pub item: Item,
    pub preview: preview::Preview,
    metrics: std::cell::OnceCell<Result<qingban::pdf_edit::TextMetrics, String>>,
    pub focus: bool,
    pub fit: ImageFit,
    past: VecDeque<Item>,
    future: Vec<Item>,
}
impl Draft {
    pub fn new(item: Item, focus: bool) -> Self {
        Self {
            original: item.clone(),
            item,
            preview: preview::Preview::default(),
            metrics: Default::default(),
            focus,
            fit: ImageFit::Contain,
            past: VecDeque::new(),
            future: vec![],
        }
    }
    pub fn dirty(&self) -> bool {
        match &self.item.content {
            Content::Text(text) if self.item.id == ItemId::New => !text.trim().is_empty(),
            Content::Text(_) => self.item != self.original,
            _ => false,
        }
    }
    pub fn metrics(&self) -> Option<Result<&qingban::pdf_edit::TextMetrics, &String>> {
        if self.dirty() && self.item.id != ItemId::New {
            return self.preview.metrics().map(Ok);
        }
        if matches!(self.item.id, ItemId::Paragraph { .. }) {
            return None;
        }
        Some(
            self.metrics
                .get_or_init(|| self.item.text_metrics().map_err(|e| format!("{e:#}")))
                .as_ref(),
        )
    }
    pub fn paragraph<'a>(&self, d: &'a Pdf, page: usize) -> Option<&'a Item> {
        if !matches!(self.item.id, ItemId::Original(_)) || self.dirty() {
            return None;
        }
        d.paragraph(page, self.item.id)
    }
    pub fn changed(&mut self, before: Item, page_height: f32) {
        self.metrics.take();
        self.preview
            .invalidate(self.item.rect == before.rect && self.dirty());
        // Size the new box on input changes, never during idle repaint.
        if self.item.id == ItemId::New
            && let Content::Text(text) = &self.item.content
            && (before.content != self.item.content
                || before.size != self.item.size
                || before.style != self.item.style
                || before.rect[2..] != self.item.rect[2..])
            && let Ok([_, height]) =
                text_size_with_style(text, self.item.size, self.item.rect[2], self.item.style)
        {
            self.item.rect[3] = self.item.rect[3].max(height).min(page_height);
            self.item.rect[1] = self.item.rect[1].min(page_height - self.item.rect[3]);
        }
        self.past.push_back(before);
        if self.past.len() > 24 {
            // Always keep the starting state accessible, even after long edits.
            self.past.remove(1);
        }
        self.future.clear();
    }
    fn can_undo(&self, redo: bool) -> bool {
        if redo {
            !self.future.is_empty()
        } else {
            !self.past.is_empty()
        }
    }
    fn undo(&mut self, redo: bool) -> bool {
        if self.can_undo(redo) {
            self.preview.invalidate(false);
            self.metrics.take();
        }
        if redo {
            if let Some(item) = self.future.pop() {
                self.past.push_back(std::mem::replace(&mut self.item, item));
                return true;
            }
        } else if let Some(item) = self.past.pop_back() {
            self.future.push(std::mem::replace(&mut self.item, item));
            return true;
        }
        // Redoing a previously undone document action would discard the input.
        self.dirty()
    }
    // Use the engine's fitted rectangle for the selection and gestures only.
    // Applying still sends the exact requested item, never the fitted copy.
    pub fn displayed_rect(&self) -> [f32; 4] {
        self.preview.rect().unwrap_or(self.item.rect)
    }
    pub fn displayed_item(&self) -> Item {
        Item {
            rect: self.displayed_rect(),
            ..self.item.clone()
        }
    }
}

pub(super) struct Editor {
    pub active: bool,
    pub tool: Tool,
    pub draft: Option<Draft>,
    pub gesture: Option<canvas::Gesture>,
    pub cancelled: bool,
    pub reveal: bool,
    pub text_size: f32,
    pub text_color: u32,
    pub text_style: TextStyle,
    pub line_size: f32,
    pub line_color: u32,
    pub highlight: u32,
    pub page_error: Option<String>,
}
impl Default for Editor {
    fn default() -> Self {
        Self {
            active: false,
            tool: Tool::Select,
            draft: None,
            gesture: None,
            cancelled: false,
            reveal: false,
            text_size: 16.,
            text_color: 0x20292c,
            text_style: TextStyle::default(),
            line_size: 2.,
            line_color: 0xd14141,
            highlight: 0xffd546,
            page_error: None,
        }
    }
}
impl Editor {
    pub(super) fn clear(&mut self) {
        self.tool = Tool::Select;
        self.draft = None;
        self.gesture = None;
        self.cancelled = false;
        self.reveal = false;
        self.page_error = None;
    }
    pub(super) fn disable(&mut self) {
        self.clear();
        self.active = false;
    }
    pub(super) fn id(&self) -> Option<ItemId> {
        self.draft.as_ref().map(|d| d.item.id)
    }
    pub(super) fn includes(&self, id: ItemId) -> bool {
        match (self.id(), id) {
            (Some(ItemId::Paragraph { first, last }), ItemId::Original(n)) => {
                (first..=last).contains(&n)
            }
            (selected, id) => selected == Some(id),
        }
    }
    pub(super) fn hint(&self) -> std::borrow::Cow<'static, str> {
        if self.page_error.is_some() {
            return "本页无法编辑，可继续阅读和整理页面".into();
        }
        match &self.draft {
            Some(draft) if draft.preview.error().is_some() => {
                "预览不可用，已保留原稿和输入内容".into()
            }
            Some(draft) if matches!(draft.item.content, Content::Text(_)) => {
                shortcut("在右侧编辑文字，⌘Enter 应用，Esc 取消")
            }
            Some(draft) if Tool::from_content(&draft.item.content) == Tool::Image => {
                "双击替换图片，拖动移动，拖边角等比缩放，按住 Shift 自由缩放".into()
            }
            Some(_) => "拖动移动，拖住边角调整大小，Delete 删除".into(),
            None => self.tool.hint().into(),
        }
    }
    pub(super) fn select(&mut self, item: Option<Item>, focus: bool) {
        self.tool = Tool::Select;
        self.draft = item.map(|it| Draft::new(it, focus));
        self.gesture = None;
        self.reveal = false;
    }
}

impl Tools {
    pub fn start_editing(&mut self) {
        self.enter(Tool::Text);
    }
    pub(super) fn enter(&mut self, tool: Tool) {
        self.selection = Default::default();
        self.notes = false;
        self.adding = false;
        self.editor.clear();
        self.editor.active = true;
        self.editor.tool = tool;
    }
    pub fn has_pending(&self) -> bool {
        self.review.dirty()
            || self.bookmark.is_some()
            || self.decoration.is_some()
            || self.replacement.is_some()
            || self.crop.is_some()
            || self.trim.is_some()
            || self.form.as_ref().is_some_and(forms::Session::pending)
            || self.signature.as_ref().is_some_and(signature::Pad::pending)
            || self.editor.draft.as_ref().is_some_and(Draft::dirty)
    }
    pub fn can_undo_pending(&self, redo: bool) -> bool {
        if let Some(can) = self.review.can_undo(redo) {
            return can;
        }
        if let Some(crop) = &self.crop {
            return crop.can_undo(redo);
        }
        if let Some(form) = &self.form {
            return form.can_undo(redo);
        }
        if let Some(pad) = &self.signature {
            return pad.can_undo(redo);
        }
        self.editor.draft.as_ref().is_some_and(|d| d.can_undo(redo))
    }
    pub fn undo_pending(&mut self, redo: bool) -> bool {
        if self.review.undo(redo) {
            return true;
        }
        if let Some(crop) = &mut self.crop {
            crop.undo(redo);
            return true;
        }
        if let Some(form) = &mut self.form {
            form.undo(redo);
            return true;
        }
        if self.bookmark.is_some()
            || self.decoration.is_some()
            || self.replacement.is_some()
            || self.trim.is_some()
        {
            return true;
        }
        if let Some(pad) = &mut self.signature {
            pad.undo(redo);
            return true;
        }
        self.editor.draft.as_mut().is_some_and(|d| d.undo(redo))
    }
}

pub(super) fn item(d: &Pdf, page: usize, id: ItemId) -> Option<&Item> {
    if matches!(id, ItemId::Paragraph { .. }) {
        return d.paragraph(page, id);
    }
    d.items(page).ok()?.iter().find(|it| it.id == id)
}

// Recheck after processing the text field: input in this frame must not
// be discarded by switching from a single line to the paragraph.
pub(super) fn select_paragraph(d: &Pdf, v: &mut View) {
    if let Some(draft) = &v.pdf.editor.draft
        && let Some(block) = draft.paragraph(d, v.index)
    {
        v.pdf.editor.select(Some(block.clone()), true);
        v.pdf.editor.reveal = true;
    }
}

// Errors leave the input and selection intact. Callers navigating to a
// different page must only proceed if this succeeds.
pub(in crate::editor) fn commit_pending(d: &mut Pdf, v: &mut View) -> Result<()> {
    ensure!(v.pdf.merge.is_none(), "请先完成或取消合并 PDF");
    if v.pdf.form.is_some() {
        forms::commit(d, v)?;
    }
    ensure!(v.pdf.bookmark.is_none(), "请先完成书签编辑");
    ensure!(v.pdf.crop.is_none(), "请先应用或取消图片裁切");
    ensure!(v.pdf.trim.is_none(), "请先应用或取消页面裁边");
    ensure!(v.pdf.replacement.is_none(), "请先应用或取消图片替换");
    ensure!(
        v.pdf.decoration.is_none(),
        "请先应用或取消水印、页眉页脚设置"
    );
    ensure!(v.pdf.signature.is_none(), "请先放置手写签名或取消签写");
    review::commit(d, v)?;
    if let Some(draft) = &v.pdf.editor.draft
        && draft.dirty()
    {
        apply(d, v, draft.item.clone())?;
    }
    Ok(())
}
pub(super) fn flush(d: &mut Pdf, v: &mut View) -> bool {
    match commit_pending(d, v) {
        Ok(()) => true,
        Err(e) => {
            v.message(format!("{e:#}"));
            false
        }
    }
}

fn change(d: &mut Pdf, v: &mut View, id: Option<ItemId>, next: Option<Item>) -> Result<()> {
    ensure!(d.editable(), "当前 PDF 限制编辑");
    let selected = d.apply_item(v.index, id, next)?;
    v.edit();
    v.rendered.clear();
    let editor = &mut v.pdf.editor;
    editor.select(selected.and_then(|id| item(d, v.index, id).cloned()), false);
    Ok(())
}

pub(super) fn apply(d: &mut Pdf, v: &mut View, mut next: Item) -> Result<()> {
    let id = (next.id != ItemId::New).then_some(next.id);
    if let Content::Text(text) = &next.content {
        ensure!(!text.trim().is_empty(), "如需移除整段文字，请选择删除");
        // Existing text is fitted by the engine using its original baseline
        // and neighbouring lines. Only a brand-new box is free to move up.
        if next.id == ItemId::New {
            let [_, height] = text_size_with_style(text, next.size, next.rect[2], next.style)?;
            next.rect[3] = next.rect[3].max(height);
            let [_, h] = d.pages[v.index].size();
            ensure!(
                next.rect[3] <= h,
                "文字高度超出页面，请加宽文本框或减小字号"
            );
            next.rect[1] = next.rect[1].min(h - next.rect[3]);
        }
    }
    change(d, v, id, Some(next))
}

pub(super) fn update(d: &mut Pdf, v: &mut View, it: Item) {
    if let Err(e) = apply(d, v, it) {
        v.message(format!("{e:#}"))
    }
}

pub(super) fn delete(d: &mut Pdf, v: &mut View) {
    match v.pdf.editor.id() {
        None => (),
        Some(ItemId::New) => v.pdf.editor.clear(),
        Some(id) => {
            if let Err(e) = change(d, v, Some(id), None) {
                v.message(format!("{e:#}"))
            }
        }
    }
}
pub(super) fn duplicate(d: &mut Pdf, v: &mut View) {
    if !flush(d, v) {
        return;
    }
    if let Some(sel) = &v.pdf.editor.draft
        && matches!(sel.item.id, ItemId::Added(_))
    {
        let mut copy = sel.item.clone();
        copy.id = ItemId::New;
        offset(&mut copy, vec2(12., 12.), d.pages[v.index].size());
        update(d, v, copy);
    }
}

pub(super) fn offset(it: &mut Item, by: Delta, [w, h]: [f32; 2]) {
    let [x, y, rw, rh] = it.rect;
    it.rect[0] = (x + by.x).clamp(0., (w - rw).max(0.));
    it.rect[1] = (y + by.y).clamp(0., (h - rh).max(0.));
}

fn picture(v: &mut View, paths: &[PathBuf], fill: Option<[f32; 2]>) -> Option<Picture> {
    let path = paths.first()?;
    if paths.len() > 1 {
        v.message("每次只使用第一张图片");
    }
    match Picture::from_path(path).and_then(|p| image_fit::prepare(p, fill)) {
        Ok(pic) => Some(pic),
        Err(e) => {
            v.message(format!("无法读取图片，{e:#}"));
            None
        }
    }
}

pub(super) fn replace_image(v: &mut View) {
    v.pick(panel::IMAGES, |data, v, paths| {
        let Body::Pdf(d) = data else { return };
        if paths.len() > 1 {
            v.message("每次只使用第一张图片");
        }
        if let Some(path) = paths.into_iter().next()
            && let Err(e) = replacement::start(d, v, path)
        {
            v.message(format!("无法替换图片，{e:#}"));
        }
    });
}

// Preserve this occurrence's ID. Fill already cropped the picture to match
// the frame. Contain adjusts only the placement, leaving all pixels intact.
pub(super) fn replacement(item: &Item, fit: ImageFit, pic: Picture, sideways: bool) -> Item {
    let mut next = item.clone();
    if fit == ImageFit::Contain {
        let [x, y, w, h] = next.rect;
        let (pw, ph) = if sideways {
            (pic.height, pic.width)
        } else {
            (pic.width, pic.height)
        };
        let scale = (w / pw).min(h / ph);
        let (iw, ih) = (pw * scale, ph * scale);
        next.rect = [x + (w - iw) * 0.5, y + (h - ih) * 0.5, iw, ih];
    }
    next.content = Content::Image(pic.bytes);
    next
}

pub(super) fn choose(d: &mut Pdf, v: &mut View, tool: Tool) {
    if !flush(d, v) {
        return;
    }
    v.pdf.editor.clear();
    if tool == Tool::Image {
        v.pick(panel::IMAGES, |data, v, paths| {
            let Body::Pdf(d) = data else { return };
            let Some(pic) = picture(v, &paths, None) else {
                return;
            };
            let [w, h] = d.pages[v.index].size();
            let k = (w * 0.6 / pic.width).min(h * 0.6 / pic.height).min(1.);
            let (iw, ih) = (pic.width * k, pic.height * k);
            update(
                d,
                v,
                Item {
                    id: ItemId::New,
                    rect: [(w - iw) * 0.5, (h - ih) * 0.5, iw, ih],
                    content: Content::Image(pic.bytes),
                    color: 0,
                    size: 1.,
                    style: TextStyle::default(),
                },
            );
        });
    } else {
        v.pdf.editor.tool = tool;
    }
}

pub(super) fn keys(ui: &Pane, d: &mut Pdf, v: &mut View) {
    if !ui.is_enabled() || Popup::is_any_open(ui.ctx()) || v.find.focused(ui.ctx()) {
        return;
    }
    let key = |m, k| ui.input_mut(|i| i.consume_key(m, k));
    let none = |k| key(Modifiers::NONE, k);
    if none(Key::Escape) {
        let ed = &mut v.pdf.editor;
        if ed.gesture.take().is_some() {
            ed.cancelled = true;
        } else if ed.draft.is_some() || ed.tool != Tool::Select {
            ed.clear();
        } else {
            ed.disable();
        }
        ui.memory_mut(|m| m.stop_text_input());
        return;
    }
    if key(Modifiers::COMMAND, Key::Enter) && v.pdf.editor.draft.is_some() {
        if flush(d, v) {
            ui.memory_mut(|m| m.stop_text_input());
        }
        return;
    }
    if let Some(draft) = v.pdf.editor.draft.as_mut()
        && matches!(draft.item.content, Content::Text(_))
    {
        let bold = key(Modifiers::COMMAND, Key::B);
        let italic = key(Modifiers::COMMAND, Key::I);
        if bold || italic {
            let before = draft.item.clone();
            draft.item.style.bold ^= bold;
            draft.item.style.italic ^= italic;
            draft.changed(before, d.pages[v.index].size()[1]);
            return;
        }
    }
    if ui.ctx().wants_keyboard_input() || v.pdf.editor.gesture.is_some() || !page_keys_allowed(ui) {
        return;
    }
    if let Some(sel) = &v.pdf.editor.draft {
        if none(Key::Delete) || none(Key::Backspace) {
            delete(d, v);
            return;
        }
        if matches!(sel.item.content, Content::Text(_)) && (none(Key::Enter) || none(Key::F2)) {
            if let Some(sel) = &mut v.pdf.editor.draft {
                sel.focus = true;
            }
            return;
        }
        if let Content::Text(text) = &sel.item.content
            && ui.input(|i| i.events.iter().any(|e| matches!(e, Event::Copy)))
            && d.pages[v.index].copyable()
        {
            ui.ctx().copy_text(text.clone());
        }
        if matches!(sel.item.id, ItemId::Added(_)) && key(Modifiers::COMMAND, Key::D) {
            duplicate(d, v);
            return;
        }
        for (k, by) in [
            (Key::ArrowUp, vec2(0., -1.)),
            (Key::ArrowDown, vec2(0., 1.)),
            (Key::ArrowLeft, vec2(-1., 0.)),
            (Key::ArrowRight, vec2(1., 0.)),
        ] {
            let step = if none(k) {
                1.
            } else if key(Modifiers::SHIFT, k) {
                10.
            } else {
                continue;
            };
            let mut next = sel.displayed_item();
            let origin = next.rect;
            offset(&mut next, by * step, d.pages[v.index].size());
            if next.rect != origin {
                reposition(d, v, next);
            }
            return;
        }
    }
    let unselected = v.pdf.editor.draft.is_none();
    let prev = none(Key::PageUp) || unselected && (none(Key::ArrowLeft) || none(Key::ArrowUp));
    let next = none(Key::PageDown) || unselected && (none(Key::ArrowRight) || none(Key::ArrowDown));
    if prev && v.index > 0 && flush(d, v) {
        v.goto(v.index - 1);
    } else if next && v.index + 1 < d.pages.len() && flush(d, v) {
        v.goto(v.index + 1);
    }
}

pub(super) fn reposition(d: &mut Pdf, v: &mut View, next: Item) {
    if let Some(draft) = &mut v.pdf.editor.draft
        && draft.item.id == next.id
        && (draft.dirty() || next.id == ItemId::New)
    {
        let old = std::mem::replace(&mut draft.item, next);
        draft.changed(old, d.pages[v.index].size()[1]);
    } else {
        update(d, v, next);
    }
}

#[test]
fn pdf_image_replacement_preserves_placement_and_identity() -> Result<()> {
    let picture = |w, h| -> Result<Picture> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(w, h).write_to(&mut out, image::ImageFormat::Png)?;
        Picture::from_bytes(out.into_inner())
    };
    let bytes = export::images(&[picture(60, 30)?])?;
    let mut d = Pdf::read(&bytes)?;
    let mut v = View::new(Kind::Pdf);
    let id = d
        .items(0)?
        .iter()
        .find(|it| matches!(it.id, ItemId::OriginalImage(_)))
        .context("图片转 PDF 后未能选中原图")?
        .id;
    focus_item(&d, &mut v, id);
    let draft = v.pdf.editor.draft.as_mut().unwrap();
    let [x, y, w, h] = draft.item.rect;
    draft.fit = ImageFit::Stretch;
    assert_eq!(
        replacement(&draft.item, draft.fit, picture(32, 40)?, false).rect,
        [x, y, w, h]
    );
    draft.fit = ImageFit::Fill;
    let cropped = image_fit::prepare(picture(32, 40)?, Some([w, h]))?;
    assert_eq!((cropped.width, cropped.height), (24., 12.));
    assert_eq!(
        replacement(&draft.item, draft.fit, cropped, false).rect,
        [x, y, w, h]
    );
    draft.fit = ImageFit::Contain;
    let next = replacement(&draft.item, draft.fit, picture(32, 40)?, false);
    assert_eq!(next.id, id);
    apply(&mut d, &mut v, next)?;
    let saved = Pdf::read(&d.bytes()?)?;
    let placed = item(&saved, 0, id).context("重新打开后未找到替换后的图片")?;
    assert_eq!(
        placed.content,
        Content::EmbeddedImage {
            width: 32,
            height: 40
        }
    );
    let [nx, ny, nw, nh] = placed.rect;
    assert!((nx + nw * 0.5 - x - w * 0.5).abs() < 0.02);
    assert!((ny - y).abs() < 0.02 && (nh - h).abs() < 0.02);
    assert!((nw / nh - 0.8).abs() < 0.001);
    Ok(())
}
