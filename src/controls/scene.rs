//! Document display list. GPUI owns the glyph cache, image atlas and all
//! compositing. Pictures are shared with the page caches until eviction.
use super::*;
use std::sync::Arc;

#[derive(Clone)]
pub struct PictureHandle(pub Arc<gpui::RenderImage>);
impl PictureHandle {
    pub fn from_rgba([w, h]: [usize; 2], mut bytes: Vec<u8>) -> Self {
        // GPUI's atlas expects straight-alpha BGRA.
        for p in bytes.chunks_exact_mut(4) {
            p.swap(0, 2)
        }
        let image = image::RgbaImage::from_raw(w as u32, h as u32, bytes)
            .unwrap_or_else(|| image::RgbaImage::new(1, 1));
        Self(Arc::new(gpui::RenderImage::new(vec![image::Frame::new(
            image,
        )])))
    }
    pub fn byte_size(&self) -> usize {
        self.0.as_bytes(0).map_or(0, |v| v.len())
    }
    pub fn size_vec2(&self) -> Delta {
        let s = self.0.size(0);
        vec2(s.width.0 as f32, s.height.0 as f32)
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Order {
    #[default]
    Document,
    Foreground,
    Dialog,
    Menu(usize),
    Tooltip,
}
pub struct GlyphBlock {
    pub origin: Location,
    pub paragraph: Arc<ParagraphLayout>,
}
impl GlyphBlock {
    pub fn visual_bounding_rect(&self) -> Rect {
        Rect::from_min_size(self.origin, self.paragraph.size())
    }
}
pub enum Primitive {
    Quad {
        rect: Rect,
        radius: f32,
        fill: Ink,
        border: Stroke,
    },
    Rule([Location; 2], Stroke),
    Path {
        points: Vec<Location>,
        closed: bool,
        fill: Ink,
        stroke: Stroke,
    },
    Text(GlyphBlock),
    Picture(Rect, Arc<gpui::RenderImage>),
}
impl Primitive {
    pub fn line(points: Vec<Location>, stroke: Stroke) -> Self {
        Self::Path {
            points,
            closed: false,
            fill: Ink::TRANSPARENT,
            stroke,
        }
    }
    pub fn convex_polygon(points: Vec<Location>, fill: Ink, stroke: Stroke) -> Self {
        Self::Path {
            points,
            closed: true,
            fill,
            stroke,
        }
    }
    pub fn ellipse(center: Location, radius: Delta, fill: Ink) -> Self {
        let n = (radius.x.max(radius.y).sqrt() * 6.).clamp(24., 144.) as usize;
        let points = (0..n)
            .map(|i| {
                let t = i as f32 * std::f32::consts::TAU / n as f32;
                center + vec2(t.cos() * radius.x, t.sin() * radius.y)
            })
            .collect();
        Self::convex_polygon(points, fill, Stroke::NONE)
    }
}
pub struct Draw {
    pub clip_rect: Rect,
    pub shape: Primitive,
    pub order: Order,
    pub opacity: f32,
    pub mask: Option<Rc<[Rect]>>,
}
impl CanvasContext {
    /// Apply the same effect to images, text, paths and controls, without
    /// re-running the layout or creating a new decoded image for every tick.
    pub fn composite(&self, alpha: f32, mask: Option<Vec<Rect>>, paint: impl FnOnce()) {
        if alpha <= 0. || mask.as_ref().is_some_and(Vec::is_empty) {
            return;
        }
        if alpha >= 1. && mask.is_none() {
            return paint();
        }
        let start = self.0.out.borrow().shapes.len();
        paint();
        let mask = mask.map(Rc::<[Rect]>::from);
        for draw in &mut self.0.out.borrow_mut().shapes[start..] {
            draw.opacity *= alpha.clamp(0., 1.);
            if let Some(mask) = &mask {
                draw.mask = Some(if let Some(inner) = &draw.mask {
                    mask.iter()
                        .flat_map(|a| inner.iter().map(move |b| a.intersect(*b)))
                        .filter(|r| r.is_positive())
                        .collect()
                } else {
                    mask.clone()
                });
            }
        }
    }
}
#[derive(Default)]
pub struct DocumentFrame {
    pub shapes: Vec<Draw>,
    pub commands: Vec<HostCommand>,
    pub caption_drag: Option<Rect>,
    pub cursor: Cursor,
    pub ime: Option<Rect>,
}
impl DocumentFrame {
    pub fn append(&mut self, mut next: Self) {
        self.shapes = next.shapes;
        self.caption_drag = next.caption_drag;
        self.commands.append(&mut next.commands);
        self.cursor = next.cursor;
        self.ime = next.ime;
    }
}
#[derive(Clone)]
pub struct Brush {
    pub(super) ctx: CanvasContext,
    pub(super) clip: Rect,
    pub(super) order: Order,
}
impl Brush {
    pub fn with_clip_rect(&self, r: Rect) -> Self {
        Self {
            clip: self.clip.intersect(r),
            ..self.clone()
        }
    }
    pub fn add(&self, shape: Primitive) {
        if self.clip.is_positive() {
            self.ctx.0.out.borrow_mut().shapes.push(Draw {
                clip_rect: self.clip,
                opacity: 1.,
                mask: None,
                shape,
                order: self.order,
            })
        }
    }
    pub fn rect(
        &self,
        r: Rect,
        radius: impl Into<f64>,
        fill: Ink,
        border: Stroke,
        kind: StrokeKind,
    ) {
        let rect = r.expand(match kind {
            StrokeKind::Inside => 0.,
            StrokeKind::Middle => border.width * 0.5,
            StrokeKind::Outside => border.width,
        });
        if !rect.is_positive()
            || !rect.intersects(self.clip)
            || (!fill.visible() && border.width <= 0.)
        {
            return;
        }
        self.add(Primitive::Quad {
            rect,
            radius: radius.into() as f32,
            fill,
            border,
        })
    }
    pub fn rect_filled(&self, r: Rect, radius: impl Into<f64>, fill: Ink) {
        self.rect(r, radius, fill, Stroke::NONE, StrokeKind::Inside)
    }
    pub fn rect_stroke(&self, r: Rect, radius: impl Into<f64>, stroke: Stroke, kind: StrokeKind) {
        self.rect(r, radius, Ink::TRANSPARENT, stroke, kind)
    }
    pub fn circle_filled(&self, center: Location, r: f32, fill: Ink) {
        self.rect_filled(
            Rect::from_center_size(center, Delta::splat(r * 2.)),
            r,
            fill,
        )
    }
    pub fn circle_stroke(&self, center: Location, r: f32, border: Stroke) {
        self.rect_stroke(
            Rect::from_center_size(center, Delta::splat(r * 2.)),
            r + border.width * 0.5,
            border,
            StrokeKind::Middle,
        )
    }
    pub fn line_segment(&self, p: [Location; 2], s: Stroke) {
        self.add(Primitive::Rule(p, s))
    }
    pub fn layout(
        &self,
        s: String,
        font: Typeface,
        color: Ink,
        width: f32,
    ) -> Arc<ParagraphLayout> {
        self.ctx.0.typesetter.plain(s, font, color, width)
    }
    pub fn layout_no_wrap(&self, s: String, font: Typeface, color: Ink) -> Arc<ParagraphLayout> {
        self.layout(s, font, color, f32::INFINITY)
    }
    pub fn text(&self, pt: Location, align: Align2, s: impl ToString, font: Typeface, color: Ink) {
        let paragraph = self.layout_no_wrap(s.to_string(), font, color);
        self.paragraph(align.origin(pt, paragraph.size()), paragraph)
    }
    pub fn paragraph(&self, origin: Location, paragraph: Arc<ParagraphLayout>) {
        let block = GlyphBlock { origin, paragraph };
        if block.visual_bounding_rect().intersects(self.clip) {
            self.add(Primitive::Text(block))
        }
    }
    pub fn image(&self, texture: &PictureHandle, r: Rect) {
        if r.is_positive() && r.intersects(self.clip) {
            self.add(Primitive::Picture(r, texture.0.clone()))
        }
    }
}
