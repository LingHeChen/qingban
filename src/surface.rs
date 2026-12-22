//! Native GPUI canvas for pages and worksheet cells. Document coordinates
//! stay in logical pixels through clipping and are scaled once by the window.
use crate::controls::*;
use gpui::{
    App, BorderStyle, Bounds, ContentMask, PathBuilder, Pixels, RenderImage, Window, fill, px, quad,
};
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

#[derive(Default)]
pub struct Surface {
    images: HashMap<gpui::ImageId, Arc<RenderImage>>,
    shapes: Vec<Draw>,
}
impl Surface {
    pub fn update(&mut self, shapes: Vec<Draw>, w: &mut Window) {
        self.shapes = shapes;
        // Retain textures when scrolling offscreen while they still belong to
        // a page cache. Drop evicted images and superseded video frames.
        self.images.retain(|_, texture| {
            if Arc::strong_count(texture) == 1 {
                let _ = w.drop_image(texture.clone());
                false
            } else {
                true
            }
        });
        for item in &self.shapes {
            if let Primitive::Picture(_, tex) = &item.shape {
                self.images.entry(tex.id).or_insert_with(|| tex.clone());
            }
        }
    }
    /// One native canvas for normal documents. Only consecutive spans whose
    /// opacity differs during a fade need their own GPUI opacity scope.
    pub fn layers(scene: &Rc<RefCell<Self>>) -> Vec<gpui::AnyElement> {
        use gpui::{canvas, div, prelude::*};
        let mut start = 0;
        let mut layers = Vec::new();
        let surface = scene.borrow();
        for span in surface.shapes.chunk_by(|a, b| a.opacity == b.opacity) {
            let end = start + span.len();
            let alpha = span[0].opacity;
            let scene = scene.clone();
            let layer = canvas(
                |_, _, _| (),
                move |bounds, _, w, cx| {
                    let s = scene.borrow();
                    if let Some(draws) = s.shapes.get(start..end) {
                        Self::paint(draws, bounds, w, cx);
                    }
                },
            )
            .size_full();
            layers.push(if alpha < 1. {
                div()
                    .absolute()
                    .inset_0()
                    .size_full()
                    .opacity(alpha)
                    .child(layer)
                    .into_any_element()
            } else {
                layer.absolute().inset_0().into_any_element()
            });
            start = end;
        }
        layers
    }
    fn paint(shapes: &[Draw], view: Bounds<Pixels>, w: &mut Window, cx: &mut App) {
        let bounds = Rect::from_min_size(
            Location::ZERO,
            vec2(view.size.width.into(), view.size.height.into()),
        );
        let clips = shapes.chunk_by(|a, b| {
            a.clip_rect == b.clip_rect
                && match (&a.mask, &b.mask) {
                    (None, None) => true,
                    (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                    _ => false,
                }
        });
        for items in clips {
            let clip = items[0].clip_rect.intersect(bounds);
            // A wheel or dissolve can have hundreds of disjoint strips. Cull
            // before tessellating paths or submitting textured quads. Do not
            // add allocation/measurement for ordinary unmasked document runs.
            let extents = items[0].mask.as_ref().filter(|m| m.len() > 1).map(|_| {
                items
                    .iter()
                    .map(|d| mask_bounds(&d.shape))
                    .collect::<Vec<_>>()
            });
            for area in items[0]
                .mask
                .as_deref()
                .unwrap_or(std::slice::from_ref(&clip))
            {
                let clip = clip.intersect(*area);
                if !clip.is_positive() {
                    continue;
                }
                w.with_content_mask(
                    Some(ContentMask {
                        bounds: clip.bounds(),
                    }),
                    |w| {
                        for (index, item) in items.iter().enumerate() {
                            if extents.as_ref().is_some_and(|e| !e[index].intersects(clip)) {
                                continue;
                            }
                            match &item.shape {
                                Primitive::Quad {
                                    rect,
                                    radius,
                                    fill,
                                    border,
                                } => {
                                    let r = radius.min(rect.width().min(rect.height()) * 0.5);
                                    w.paint_quad(quad(
                                        rect.bounds(),
                                        px(r),
                                        fill.native(),
                                        px(border.width),
                                        border.color.native(),
                                        BorderStyle::Solid,
                                    ));
                                }
                                Primitive::Picture(rect, image) => {
                                    let _ = w.paint_image(
                                        rect.bounds(),
                                        Default::default(),
                                        image.clone(),
                                        0,
                                        false,
                                    );
                                }
                                Primitive::Rule([a, b], s) if a.x == b.x || a.y == b.y => {
                                    let mut r = Rect::from_min_max(
                                        pos2(a.x.min(b.x), a.y.min(b.y)),
                                        pos2(a.x.max(b.x), a.y.max(b.y)),
                                    );
                                    if a.x == b.x {
                                        r = r.expand2(vec2(s.width * 0.5, 0.))
                                    } else {
                                        r = r.expand2(vec2(0., s.width * 0.5))
                                    }
                                    if r.is_positive() {
                                        w.paint_quad(fill(r.bounds(), s.color.native()))
                                    }
                                }
                                Primitive::Rule(points, s) => {
                                    path(w, points, false, Ink::TRANSPARENT, *s)
                                }
                                Primitive::Path {
                                    points,
                                    closed,
                                    fill,
                                    stroke,
                                } => path(w, points, *closed, *fill, *stroke),
                                Primitive::Text(block) => {
                                    for row in block.paragraph.visible_rows(
                                        clip.top() - block.origin.y,
                                        clip.bottom() - block.origin.y,
                                    ) {
                                        for part in &row.parts {
                                            let start =
                                                block.origin + vec2(part.x, row.y + part.dy);
                                            if start.x > clip.right()
                                                || start.x + f32::from(part.line.width)
                                                    < clip.left()
                                            {
                                                continue;
                                            }
                                            if part.format.background.visible() {
                                                let _ = part.line.paint_background(
                                                    start.point(),
                                                    px(row.height),
                                                    w,
                                                    cx,
                                                );
                                            }
                                            let _ = part.line.paint(
                                                start.point(),
                                                px(row.height),
                                                w,
                                                cx,
                                            );
                                            if part.synthetic_bold {
                                                let offset = (part.format.font_id.size * 0.025)
                                                    .clamp(0.25, 1.);
                                                let _ = part.line.paint(
                                                    (start + vec2(offset, 0.)).point(),
                                                    px(row.height),
                                                    w,
                                                    cx,
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    },
                );
            }
        }
    }
}
fn mask_bounds(shape: &Primitive) -> Rect {
    let bbox = |points: &[Location], width: f32| {
        let Some(&p) = points.first() else {
            return Rect::from_min_size(Location::ZERO, Delta::ZERO);
        };
        let mut r = Rect::from_min_max(p, p);
        for q in points {
            r.min.x = r.min.x.min(q.x);
            r.min.y = r.min.y.min(q.y);
            r.max.x = r.max.x.max(q.x);
            r.max.y = r.max.y.max(q.y);
        }
        r.expand(1. + width * 2.)
    };
    match shape {
        Primitive::Quad { rect, border, .. } => rect.expand(border.width + 1.),
        Primitive::Picture(r, _) => r.expand(1.),
        Primitive::Rule(points, s) => bbox(points, s.width),
        Primitive::Path { points, stroke, .. } => bbox(points, stroke.width),
        // Italic overhang and negative paragraph indents are legal. Horizontal
        // visibility is tested per shaped run in the painting loop.
        Primitive::Text(t) => Rect::from_min_max(
            pos2(-f32::INFINITY, t.origin.y - 2.),
            pos2(f32::INFINITY, t.origin.y + t.paragraph.size().y + 2.),
        ),
    }
}
fn path(w: &mut Window, points: &[Location], closed: bool, fill: Ink, stroke: Stroke) {
    if points.len() < 2 || points.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
        return;
    }
    let mut draw = |mut builder: PathBuilder, ink: Ink| {
        builder.move_to(points[0].point());
        for p in &points[1..] {
            builder.line_to(p.point())
        }
        if closed {
            builder.close()
        }
        if let Ok(path) = builder.build() {
            w.paint_path(path, ink.native())
        }
    };
    if fill.visible() && points.len() > 2 {
        draw(PathBuilder::fill(), fill)
    }
    if stroke.width > 0. && stroke.color.visible() {
        draw(PathBuilder::stroke(px(stroke.width)), stroke.color)
    }
}
