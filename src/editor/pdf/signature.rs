//! Handwriting is a transient drawing, committed only as an ordinary PDF
//! image. No signature gallery, key material, or temporary files are used.
use super::*;
use image::{Rgba, RgbaImage};
use std::io::Cursor as Buffer;

const W: f32 = 420.;
const H: f32 = 154.;
const MAX_POINTS: usize = 16_384;

#[derive(Default)]
pub(super) struct Pad {
    strokes: Vec<Vec<Delta>>,
    redo: Vec<Vec<Delta>>,
    points: usize,
    drawing: bool,
    blue: bool,
    stamp: Option<Stamp>,
    message: Option<String>,
}

struct Stamp {
    picture: Picture,
    preview: PictureHandle,
    width: f32,
}

impl Pad {
    pub(super) fn pending(&self) -> bool {
        self.stamp.is_some() || !self.strokes.is_empty()
    }

    pub(super) fn can_undo(&self, redo: bool) -> bool {
        if redo {
            self.stamp.is_none() && !self.redo.is_empty()
        } else {
            self.pending()
        }
    }

    pub(super) fn undo(&mut self, redo: bool) {
        self.drawing = false;
        if self.stamp.is_some() {
            if !redo {
                self.stamp = None;
            }
        } else if redo {
            if let Some(s) = self.redo.pop() {
                self.points += s.len();
                self.strokes.push(s);
            }
        } else if let Some(s) = self.strokes.pop() {
            self.points -= s.len();
            self.redo.push(s);
        }
    }

    fn color(&self) -> u32 {
        if self.blue { 0x1642a1 } else { 0x151b21 }
    }

    fn point(&mut self, pos: Delta, new: bool) {
        if self.points >= MAX_POINTS {
            self.message = Some("笔迹过长，请撤销一笔或清空后重签".into());
            return;
        }
        let pos = vec2(pos.x.clamp(1., W - 1.), pos.y.clamp(1., H - 1.));
        if new {
            self.strokes.push(vec![]);
            self.redo.clear();
            self.message = None;
        }
        if let Some(stroke) = self.strokes.last_mut() {
            if let Some(prev) = stroke.last()
                && (pos.x - prev.x).hypot(pos.y - prev.y) < 0.55
            {
                return;
            }
            stroke.push(pos);
            self.points += 1;
        }
    }

    fn draw(&mut self, u: &mut Pane) {
        let (rect, resp) = u.allocate_exact_size(vec2(W, H), Interaction::click_and_drag());
        let resp = resp.on_hover_cursor(Cursor::Crosshair);
        if let (Some(range), Some(last)) = (resp.drag_rect(), resp.interact_pointer_pos()) {
            if !self.drawing || resp.drag_started_by(PointerButton::Primary) {
                let first = range.min + (range.max - last);
                self.point(first - rect.min, true);
                self.drawing = true;
            }
            u.input(|i| {
                for e in &i.events {
                    if let Event::PointerMoved(p) = e {
                        self.point(*p - rect.min, false);
                    }
                }
            });
            self.point(last - rect.min, false);
            self.drawing = !resp.drag_stopped();
        } else if resp.clicked()
            && let Some(p) = resp.interact_pointer_pos()
        {
            self.point(p - rect.min, true);
            self.drawing = false;
        }
        let brush = u.painter();
        frame(brush, rect, 6, PAPER, LINE);
        let baseline = rect.left_bottom() + vec2(14., -28.);
        line(brush, baseline, baseline + vec2(W - 28., 0.), LINE);
        if self.strokes.is_empty() {
            label(
                brush,
                rect.center(),
                Align2::CENTER_CENTER,
                "在这里按住鼠标或触控板签写",
                font(14.),
                rgb(0x606b70),
            );
        }
        let ink = rgb(self.color());
        for stroke in &self.strokes {
            if let [pt] = stroke.as_slice() {
                brush.circle_filled(rect.min + *pt, 1.35, ink);
            } else {
                brush.add(Primitive::line(
                    stroke.iter().map(|p| rect.min + *p).collect(),
                    Stroke::new(2.5, ink),
                ));
            }
        }
    }

    fn render(&self) -> Result<Stamp> {
        ensure!(self.points > 0, "请先签写");
        let mut min = vec2(W, H);
        let mut max = vec2(0., 0.);
        for p in self.strokes.iter().flatten() {
            min.x = min.x.min(p.x);
            min.y = min.y.min(p.y);
            max = max.max(*p);
        }
        // Crop the pad border and baseline out entirely. Oversample only
        // the ink to retain fine strokes on high-DPI displays and in print.
        const K: f32 = 3.;
        min -= Delta::splat(3.);
        let size = (max - min + Delta::splat(3.)) * K;
        let mut image = RgbaImage::new(size.x.ceil() as u32, size.y.ceil() as u32);
        let [_, r, g, b] = self.color().to_be_bytes();
        let mut remaining = 200_000;
        for stroke in &self.strokes {
            let mut prev = (stroke[0] - min) * K;
            for p in stroke {
                let pt = (*p - min) * K;
                let delta = pt - prev;
                let steps = (delta.x.hypot(delta.y).ceil() as i32).max(1);
                remaining -= steps;
                ensure!(remaining >= 0, "笔迹过长，请分次签写");
                for i in 1..=steps {
                    let p = prev + delta * (i as f32 / steps as f32);
                    for y in p.y as u32 - 4..=p.y as u32 + 4 {
                        for x in p.x as u32 - 4..=p.x as u32 + 4 {
                            let src = image.get_pixel_mut(x, y);
                            let dist = (p.x - x as f32 - 0.5).hypot(p.y - y as f32 - 0.5);
                            let a = ((4.25 - dist).clamp(0., 1.) * 255.) as u8;
                            if a > src[3] {
                                *src = Rgba([r, g, b, a]);
                            }
                        }
                    }
                }
                prev = pt;
            }
        }
        Stamp::new(image)
    }
}

impl Stamp {
    fn new(image: RgbaImage) -> Result<Self> {
        let (w, h) = image.dimensions();
        ensure!(image.pixels().any(|p| p[3] > 0), "图片完全透明，请重新选择");
        let mut out = Buffer::new(Vec::new());
        image.write_to(&mut out, image::ImageFormat::Png)?;
        Ok(Self {
            picture: Picture::from_bytes(out.into_inner())?,
            preview: PictureHandle::from_rgba([w as usize, h as usize], image.into_raw()),
            width: 140_f32.min(76. * w as f32 / h as f32).max(16.),
        })
    }

    fn import(path: &Path) -> Result<Self> {
        let pic = image_fit::prepare(Picture::from_path(path)?, None)?;
        // Re-encode pixels only so that metadata such as EXIF locations
        // is never forwarded from an imported signature photograph.
        let image = image::load_from_memory(&pic.bytes)?;
        let image = if image.width() > 1600 || image.height() > 900 {
            image.thumbnail(1600, 900)
        } else {
            image
        };
        Self::new(image.into_rgba8())
    }

    fn bounds(&self, point: Delta, [w, h]: [f32; 2]) -> [f32; 4] {
        let ratio = self.picture.height / self.picture.width;
        let width = self.width.min(w).min(h / ratio);
        let height = (width * ratio).min(h);
        [
            (point.x - width * 0.5).clamp(0., (w - width).max(0.)),
            (point.y - height * 0.5).clamp(0., (h - height).max(0.)),
            width,
            height,
        ]
    }
}

pub(super) fn toolbar(ui: &mut Pane, v: &mut View) {
    let Some(pad) = v.pdf.signature.as_mut() else {
        return;
    };
    if let Some(stamp) = pad.stamp.as_mut() {
        ui.label(Caption::new("点击页面放置签名").color(GREEN).size(13.));
        ui.add(
            DragValue::new(&mut stamp.width)
                .range(16.0..=420.0)
                .speed(1.)
                .suffix(" pt"),
        );
        if action(ui, None, "重新签写", false) {
            pad.stamp = None;
        }
        if action(ui, None, "取消", false) {
            v.pdf.signature = None;
        }
    } else {
        ui.label(Caption::new("手写签名").color(GREEN).size(14.));
    }
}

pub(super) fn dialog(ctx: &CanvasContext, v: &mut View) {
    let Some(pad) = v.pdf.signature.as_mut() else {
        return;
    };
    if pad.stamp.is_some() {
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            pad.stamp = None;
            ctx.request_repaint();
        }
        return;
    }
    let mut cancel = false;
    let mut import = false;
    let mut place = false;
    let modal = Modal::new(Id::new("pdf-signature"))
        .frame(Frame::new().inner_margin(20).corner_radius(10).fill(WHITE));
    let result = modal.show(ctx, |u| {
        u.set_width(W);
        u.label(Caption::new("手写签名").font(heavy(16.)));
        u.label(
            Caption::new("插入普通签名图片，不含数字证书。笔迹不会单独保存。")
                .size(13.)
                .color(SUB),
        );
        u.add_space(6.);
        pad.draw(u);
        u.horizontal(|u| {
            u.selectable_value(&mut pad.blue, false, "黑色");
            u.selectable_value(&mut pad.blue, true, "蓝色");
            u.add_enabled_ui(pad.can_undo(false), |u| {
                if action(u, None, "撤销一笔", false) {
                    pad.undo(false);
                }
            });
            u.add_enabled_ui(pad.can_undo(true), |u| {
                if action(u, None, "重做", false) {
                    pad.undo(true);
                }
            });
            if action(u, None, "清空", false) {
                *pad = Pad {
                    blue: pad.blue,
                    ..Pad::default()
                };
            }
        });
        if let Some(msg) = &pad.message {
            u.label(Caption::new(msg).size(13.).color(RED));
        }
        u.add_space(9.);
        u.horizontal(|u| {
            u.add_enabled_ui(!pad.strokes.is_empty(), |u| {
                place = action(u, None, "放置签名", true)
            });
            import = action(u, None, "导入图片…", false);
            cancel = action(u, None, "取消", false);
        });
    });
    if cancel || (result.should_close() && !pad.pending()) {
        v.pdf.signature = None;
        ctx.request_repaint();
    } else if import {
        v.pick(panel::IMAGES, |data, v, paths| {
            if let Body::Pdf(d) = data
                && d.editable()
                && let Some(path) = paths.first()
                && let Some(pad) = v.pdf.signature.as_mut()
            {
                match Stamp::import(path) {
                    Ok(stamp) => {
                        pad.stamp = Some(stamp);
                        pad.message = None;
                    }
                    Err(e) => pad.message = Some(format!("无法读取签名图片，{e:#}")),
                }
            }
        });
    } else if place {
        match pad.render() {
            Ok(stamp) => {
                pad.stamp = Some(stamp);
                pad.message = None;
            }
            Err(e) => pad.message = Some(e.to_string()),
        }
        ctx.request_repaint();
    }
}

pub(super) fn place(ui: &mut Pane, paper: Rect, d: &mut Pdf, v: &mut View) {
    let Some(stamp) = v.pdf.signature.as_ref().and_then(|pad| pad.stamp.as_ref()) else {
        return;
    };
    let resp = ui
        .interact(paper, ui.id().with("place-signature"), Interaction::click())
        .on_hover_cursor(Cursor::Crosshair);
    let Some(pt) = resp.hover_pos() else { return };
    let rect = stamp.bounds((pt - paper.min) / v.zoom, d.pages[v.index].size());
    let [x, y, w, h] = rect;
    let screen = Rect::from_min_size(paper.min + vec2(x, y) * v.zoom, vec2(w, h) * v.zoom);
    ui.painter().image(&stamp.preview, screen);
    ui.painter()
        .rect_stroke(screen, 1, Stroke::new(1., GREEN), StrokeKind::Outside);
    if resp.clicked() {
        let item = Item {
            id: ItemId::New,
            rect,
            content: Content::Image(stamp.picture.bytes.clone()),
            size: 1.,
            color: 0,
            style: TextStyle::default(),
        };
        match content::apply(d, v, item) {
            Ok(()) => {
                v.pdf.signature = None;
                v.pdf.editor.active = true;
                v.pdf.editor.tool = Tool::Select;
                v.pdf.editor.reveal = true;
                v.message("已放置签名图片，可拖动或缩放");
                ui.ctx().request_repaint();
            }
            Err(e) => v.message(format!("无法放置签名，{e:#}")),
        }
    }
}
