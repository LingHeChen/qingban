//! Crop handles live in the oriented image, in normalized coordinates.
//! Previewing or undoing a drag never writes an object into the document.
use super::*;
use image::{RgbaImage, imageops};
use qingban::pdf_edit::{CropImage, CropRevision};
use std::{sync::Arc, thread::JoinHandle};

enum Done {
    Loaded(Arc<CropImage>, RgbaImage),
    Applied(CropRevision),
}

pub(super) struct Dialog {
    page: usize,
    job: Option<JoinHandle<Result<Done>>>,
    ready: Option<Ready>,
    error: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
struct State {
    turns: u8,
    ratio: usize,
    rect: Rect,
}

impl Default for State {
    fn default() -> Self {
        Self {
            turns: 0,
            ratio: 0,
            rect: Rect::from_min_size(Location::ZERO, vec2(1., 1.)),
        }
    }
}

struct Ready {
    data: Arc<CropImage>,
    thumbnail: RgbaImage,
    texture: PictureHandle,
    state: State,
    drag: Option<(State, Location)>,
    undo: Vec<State>,
    redo: Vec<State>,
}

const RATIOS: [(&str, f32); 5] = [
    ("自由", 0.),
    ("原比例", 0.),
    ("1:1", 1.),
    ("4:3", 4. / 3.),
    ("16:9", 16. / 9.),
];

pub(super) fn shifted(r: Rect, by: Delta) -> Rect {
    r.translate(vec2(
        by.x.clamp(-r.left(), (1. - r.right()).max(-r.left())),
        by.y.clamp(-r.top(), (1. - r.bottom()).max(-r.top())),
    ))
}

pub(super) fn corners(r: Rect) -> [Location; 4] {
    [
        r.left_top(),
        r.right_top(),
        r.right_bottom(),
        r.left_bottom(),
    ]
}

pub(super) fn corner(r: Rect, p: Location) -> Option<usize> {
    corners(r)
        .iter()
        .position(|&c| Rect::from_center_size(c, Delta::splat(21.)).contains(p))
}

impl Ready {
    fn texture(img: &RgbaImage) -> PictureHandle {
        PictureHandle::from_rgba(
            [img.width() as usize, img.height() as usize],
            img.as_raw().clone(),
        )
    }
    fn new(data: Arc<CropImage>, thumbnail: RgbaImage) -> Self {
        let texture = Self::texture(&thumbnail);
        Self {
            data,
            thumbnail,
            texture,
            state: State::default(),
            drag: None,
            undo: vec![],
            redo: vec![],
        }
    }
    fn restore(&mut self, state: State) {
        if self.state.turns != state.turns {
            self.texture = match state.turns {
                1 => Self::texture(&imageops::rotate90(&self.thumbnail)),
                2 => Self::texture(&imageops::rotate180(&self.thumbnail)),
                3 => Self::texture(&imageops::rotate270(&self.thumbnail)),
                _ => Self::texture(&self.thumbnail),
            };
        }
        self.state = state;
        self.drag = None;
    }
    fn remember(&mut self, old: State) {
        if old != self.state {
            if self.undo.len() >= 96 {
                self.undo.remove(0);
            }
            self.undo.push(old);
            self.redo.clear();
        }
    }
    fn undo(&mut self, redo: bool) {
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        if let Some(s) = from.pop() {
            to.push(self.state);
            self.restore(s);
        }
    }
    fn ratio(&self) -> Option<f32> {
        let [_, _, w, h] = self.data.frame(self.state.turns);
        match self.state.ratio {
            0 => None,
            1 => Some(1.),
            i => Some(RATIOS[i].1 * h / w),
        }
    }
    fn bounds(&self) -> [u32; 4] {
        let [w, h] = self.data.dimensions(self.state.turns);
        let r = self.state.rect;
        let at = |n: u32, f: f32| (f * n as f32).round() as u32;
        let (l, t) = (at(w, r.left()).min(w - 1), at(h, r.top()).min(h - 1));
        [
            l,
            t,
            at(w, r.right()).clamp(l + 1, w),
            at(h, r.bottom()).clamp(t + 1, h),
        ]
    }
    fn move_by(&mut self, delta: Delta) {
        let [w, h] = self.data.dimensions(self.state.turns);
        self.state.rect = shifted(
            self.state.rect,
            vec2(delta.x / w as f32, delta.y / h as f32),
        );
    }
    fn commands(&mut self, u: &mut Pane) {
        let old = self.state;
        u.horizontal(|u| {
            for (i, (caption, _)) in RATIOS.iter().enumerate() {
                if u.selectable_label(self.state.ratio == i, *caption)
                    .clicked()
                {
                    self.state.ratio = i;
                    if let Some(r) = self.ratio() {
                        self.state.rect = Rect::from_center_size(
                            pos2(0.5, 0.5),
                            vec2(r.min(1.), (1. / r).min(1.)),
                        );
                    }
                }
            }
            sep(u);
            if action(u, Some(Icon::Rotate), "右转", false) {
                let r = self.state.rect;
                self.restore(State {
                    turns: (self.state.turns + 1) % 4,
                    ratio: 0,
                    rect: Rect::from_min_max(
                        pos2(1. - r.bottom(), r.left()),
                        pos2(1. - r.top(), r.right()),
                    ),
                });
            }
            if action(u, None, "重置", false) {
                self.restore(State::default());
            }
        });
        for (key, delta) in [
            (Key::ArrowLeft, vec2(-1., 0.)),
            (Key::ArrowRight, vec2(1., 0.)),
            (Key::ArrowUp, vec2(0., -1.)),
            (Key::ArrowDown, vec2(0., 1.)),
        ] {
            if u.input_mut(|i| i.consume_key(Modifiers::SHIFT, key)) {
                self.move_by(delta * 10.);
            } else if u.input_mut(|i| i.consume_key(Modifiers::NONE, key)) {
                self.move_by(delta);
            }
        }
        self.remember(old);
    }
    fn screen_rect(image: Rect, r: Rect) -> Rect {
        let point = |p: Location| image.min + vec2(p.x * image.width(), p.y * image.height());
        Rect::from_min_max(point(r.min), point(r.max))
    }
    fn reshape(&mut self, image: Rect, old: State, from: Location, to: Location) {
        let prior = Self::screen_rect(image, old.rect);
        let norm = |p: Location| {
            pos2(
                ((p.x - image.left()) / image.width()).clamp(0., 1.),
                ((p.y - image.top()) / image.height()).clamp(0., 1.),
            )
        };
        let fixed = if let Some(i) = corner(prior, from) {
            corners(old.rect)[(i + 2) % 4]
        } else if prior.contains(from) {
            let by = to - from;
            self.state.rect = shifted(old.rect, vec2(by.x / image.width(), by.y / image.height()));
            return;
        } else {
            norm(from)
        };
        let mut delta = norm(to) - fixed;
        if let Some(aspect) = self.ratio() {
            let width = delta.x.abs().min(delta.y.abs() * aspect);
            delta = vec2(width.copysign(delta.x), (width / aspect).copysign(delta.y));
        }
        let end = fixed + delta;
        let r = Rect::from_min_max(
            pos2(fixed.x.min(end.x), fixed.y.min(end.y)),
            pos2(fixed.x.max(end.x), fixed.y.max(end.y)),
        );
        if r.width() * image.width() >= 7. && r.height() * image.height() >= 7. {
            self.state.rect = r;
        }
    }
    fn draw(&mut self, u: &mut Pane, size: Delta) {
        let [_, _, w, h] = self.data.frame(self.state.turns);
        let (canvas, hit) = u.allocate_exact_size(size, Interaction::click_and_drag());
        let available = canvas.shrink(16.);
        let scale = (available.width() / w).min(available.height() / h);
        let image = Rect::from_center_size(canvas.center(), vec2(w, h) * scale);
        if let (Some(range), Some(last)) = (hit.drag_rect(), hit.interact_pointer_pos()) {
            if self.drag.is_none() || hit.drag_started_by(PointerButton::Primary) {
                let first = range.min + (range.max - last);
                if image.expand(11.).contains(first) {
                    self.drag = Some((self.state, first));
                }
            }
            if let Some((old, first)) = self.drag {
                self.reshape(image, old, first, last);
                if hit.drag_stopped() {
                    self.drag = None;
                    self.remember(old);
                }
            }
        }
        let selected = Self::screen_rect(image, self.state.rect);
        if let Some(pos) = hit.hover_pos() {
            hit.on_hover_cursor(match corner(selected, pos) {
                Some(0 | 2) => Cursor::ResizeNwSe,
                Some(_) => Cursor::ResizeNeSw,
                None if selected.contains(pos) => Cursor::Grab,
                _ => Cursor::Crosshair,
            });
        }
        let p = u.painter();
        p.rect_filled(canvas, 6, pair(0xe7ecee, 0x151b1f));
        p.rect_filled(image, 0, PAPER);
        p.image(&self.texture, image);
        for r in [
            Rect::from_min_max(image.min, pos2(image.right(), selected.top())),
            Rect::from_min_max(pos2(image.left(), selected.bottom()), image.max),
            Rect::from_min_max(pos2(image.left(), selected.top()), selected.left_bottom()),
            Rect::from_min_max(selected.right_top(), pos2(image.right(), selected.bottom())),
        ] {
            if r.is_positive() {
                p.rect_filled(r, 0, rgb(0x10252a).fade(0.57));
            }
        }
        if self.drag.is_some() {
            for i in [1., 2.] {
                let x = selected.width() * i / 3.;
                let y = selected.height() * i / 3.;
                line(
                    p,
                    selected.min + vec2(x, 0.),
                    selected.left_bottom() + vec2(x, 0.),
                    PAPER.fade(0.62),
                );
                line(
                    p,
                    selected.min + vec2(0., y),
                    selected.right_top() + vec2(0., y),
                    PAPER.fade(0.62),
                );
            }
        }
        p.rect_stroke(selected, 0, Stroke::new(2., GREEN), StrokeKind::Inside);
        for c in corners(selected) {
            frame(
                p,
                Rect::from_center_size(c, Delta::splat(10.)),
                2,
                PAPER,
                GREEN,
            );
        }
    }
}

impl Dialog {
    pub(super) fn can_undo(&self, redo: bool) -> bool {
        self.job.is_none()
            && self.ready.as_ref().is_some_and(|r| {
                if redo {
                    !r.redo.is_empty()
                } else {
                    !r.undo.is_empty()
                }
            })
    }
    pub(super) fn undo(&mut self, redo: bool) {
        if self.job.is_none()
            && let Some(r) = &mut self.ready
        {
            r.undo(redo);
            self.error = None;
        }
    }
    fn submit(&mut self) -> Result<()> {
        let r = self.ready.as_ref().context("图片未就绪")?;
        let data = r.data.clone();
        let turns = r.state.turns;
        let bounds = r.bounds();
        self.job = Some(
            std::thread::Builder::new()
                .name("pdf-crop-apply".into())
                .spawn(move || data.prepare(turns, bounds).map(Done::Applied))?,
        );
        self.error = None;
        Ok(())
    }
}

pub(super) fn start(ctx: &CanvasContext, d: &Pdf, v: &mut View) {
    let load = || -> Result<Dialog> {
        let id = v.pdf.editor.id().context("请选择图片")?;
        let input = d.crop_input(v.index, id)?;
        let job = std::thread::Builder::new()
            .name("pdf-crop-open".into())
            .spawn(move || {
                let data = Arc::new(input.load()?);
                let reduced = data.thumbnail();
                Ok(Done::Loaded(data, reduced))
            })?;
        Ok(Dialog {
            page: v.index,
            job: Some(job),
            ready: None,
            error: None,
        })
    };
    match load() {
        Ok(dialog) => v.pdf.crop = Some(Box::new(dialog)),
        Err(e) => v.message(format!("{e:#}")),
    }
    ctx.memory_mut(|m| m.stop_text_input());
    ctx.request_repaint();
}

pub(super) fn show(ctx: &CanvasContext, d: &mut Pdf, v: &mut View) {
    let Some(mut form) = v.pdf.crop.take() else {
        return;
    };
    if form.job.as_ref().is_some_and(JoinHandle::is_finished) {
        let result = form
            .job
            .take()
            .unwrap()
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("图片处理任务中断，已保留原稿")));
        match result {
            Ok(Done::Loaded(data, image)) => form.ready = Some(Ready::new(data, image)),
            Ok(Done::Applied(revision)) => match revision.apply(d) {
                Ok(id) => {
                    if v.index != form.page {
                        v.goto(form.page);
                    }
                    v.edit();
                    v.rendered.clear();
                    focus_item(d, v, id);
                    v.message("图片已裁切，可撤销或保存");
                    ctx.request_repaint();
                    return;
                }
                Err(e) => form.error = Some(format!("{e:#}")),
            },
            Err(e) => form.error = Some(format!("{e:#}")),
        }
    }
    let mut close = false;
    let mut submit = false;
    let dialog = Modal::new(Id::new("pdf-image-crop"))
        .frame(Frame::new().inner_margin(19).fill(WHITE).corner_radius(10))
        .show(ctx, |u| {
            let width = (ctx.content_rect().width() - 76.).clamp(510., 624.);
            let height = (ctx.content_rect().height() - 250.).clamp(178., 358.);
            u.set_width(width);
            u.label(Caption::new("裁切图片").font(heavy(16.)));
            if form.job.is_some() {
                ctx.request_repaint_after(Duration::from_millis(40));
                let text = if form.ready.is_some() {
                    "正在裁切并验证 PDF…"
                } else {
                    "正在读取原图…"
                };
                u.label(Caption::new(text).size(13.).color(SUB));
                close = action(u, None, "取消", false);
                return;
            }
            let Some(ready) = &mut form.ready else {
                u.label(
                    Caption::new(form.error.as_deref().unwrap_or("无法读取图片"))
                        .size(13.)
                        .color(RED),
                );
                close = action(u, None, "关闭", false);
                return;
            };
            let old = ready.state;
            ready.commands(u);
            ready.draw(u, vec2(width, height));
            if old != ready.state {
                form.error = None;
            }
            let [l, t, r, b] = ready.bounds();
            let [w, h] = ready.data.dimensions(ready.state.turns);
            let changed = ready.state.turns != 0 || [l, t, r, b] != [0, 0, w, h];
            if let Some(error) = &form.error {
                u.label(Caption::new(truncate(error, 41)).size(13.).color(RED))
                    .on_hover_text(error);
            } else {
                u.label(
                    Caption::new(format!(
                        "保留 {} × {} 像素    拖动四角裁切，拖动框内移动，方向键微调",
                        r - l,
                        b - t
                    ))
                    .color(SUB)
                    .size(13.),
                );
            }
            u.horizontal(|u| {
                u.add_enabled_ui(changed, |u| {
                    submit = action(u, None, "应用裁切", true)
                        || u.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
                });
                close = action(u, None, "取消", false);
                sep(u);
                u.add_enabled_ui(!ready.undo.is_empty(), |u| {
                    if action(u, None, "撤销", false) {
                        ready.undo(false);
                    }
                });
                u.add_enabled_ui(!ready.redo.is_empty(), |u| {
                    if action(u, None, "重做", false) {
                        ready.undo(true);
                    }
                });
            });
        });
    if close || dialog.should_close() {
        ctx.request_repaint();
        return;
    }
    if submit {
        if let Err(e) = form.submit() {
            form.error = Some(e.to_string());
        }
        ctx.request_repaint();
    }
    v.pdf.crop = Some(form);
}
