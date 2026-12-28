//! A shared display list for editing, filmstrip thumbnails, presentation
//! frames and speaker previews. Master objects never become hit targets.
use super::*;
use animation::Sample;
use geometry::Box2;
use std::hash::{DefaultHasher, Hash, Hasher};

pub(super) fn cropped(rect: Rect, [l, t, r, b]: [f32; 4]) -> Rect {
    let sx = (1. - l - r).max(0.001);
    let sy = (1. - t - b).max(0.001);
    let size = vec2(rect.width() / sx, rect.height() / sy);
    Rect::from_min_size(rect.min - vec2(l, t) * size, size)
}
fn picture(ui: &mut Pane, v: &mut View, item: &Object, pic: &Picture, g: Box2) {
    let rect = g.rect;
    let mut clip = sub(ui, rect, ("clip", item.shape_id()));
    let visible = cropped(rect, item.design.crop);
    ui.ctx()
        .composite(item.design.image_alpha.unwrap_or(1.), None, || {
            if !g.flip_x && !g.flip_y && g.angle.abs() < 0.01 && item.geom != Geometry::Ellipse {
                edit::image(&clip, v, pic, visible);
                return;
            }
            // The atlas accepts unrotated BGRA rectangles. Transform a cropped
            // static bitmap only on a cache miss, retaining the original bytes.
            let (sin, cos) = g.angle.to_radians().sin_cos();
            let bounds = Rect::from_center_size(
                rect.center(),
                vec2(
                    cos.abs() * rect.width() + sin.abs() * rect.height(),
                    sin.abs() * rect.width() + cos.abs() * rect.height(),
                ),
            );
            if !ui.is_rect_visible(bounds) {
                return;
            }
            let side = bounds.width().max(bounds.height());
            let target = (side * ui.ctx().pixels_per_point()).ceil().clamp(1., 1600.);
            let dims = bounds.size() * (target / side.max(0.01));
            let [w, h] = [dims.x, dims.y].map(|x| x.round().clamp(1., 1600.) as usize);
            let mut hash = DefaultHasher::new();
            (
                pic.cache_id(),
                g.angle.to_bits(),
                g.flip_x,
                g.flip_y,
                item.geom == Geometry::Ellipse,
                item.design.crop.map(f32::to_bits),
                w,
                h,
            )
                .hash(&mut hash);
            let key = (hash.finish() | (1 << 63), 1);
            if let Some(bitmap) = v.cache.cached_picture(key, ui.ctx().frame_id(), || {
                let source = image::load_from_memory(&pic.bytes).ok()?.into_rgba8();
                let mut rgba = vec![0u8; w * h * 4];
                let center = rect.center();
                for y in 0..h {
                    for x in 0..w {
                        let d = bounds.min
                            + vec2((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32)
                                * bounds.size()
                            - center;
                        let a = vec2(
                            (d.x * cos + d.y * sin) * if g.flip_x { -1. } else { 1. },
                            (d.y * cos - d.x * sin) * if g.flip_y { -1. } else { 1. },
                        );
                        if !rect.contains(center + a) {
                            continue;
                        }
                        if item.geom == Geometry::Ellipse
                            && (a.x / rect.width()).hypot(a.y / rect.height()) > 0.5
                        {
                            continue;
                        }
                        let uv = (center + a - visible.min) / visible.size();
                        if let Some(s) = image::imageops::sample_bilinear(&source, uv.x, uv.y) {
                            let offset = (y * w + x) * 4;
                            rgba[offset..offset + 4].copy_from_slice(&s.0);
                        }
                    }
                }
                Some(PictureHandle::from_rgba([w, h], rgba))
            }) {
                clip.set_clip_rect(ui.clip_rect());
                clip.painter().image(&bitmap, bounds)
            }
        });
}

#[derive(Clone, Copy)]
struct Layer<'a> {
    page: Rect,
    scale: f32,
    stretch: Delta,
    active: bool,
    sample: Option<&'a Sample>,
}
struct Placement {
    bounds: Box2,
    effect: animation::State,
    text_opacity: f32,
}
impl Layer<'_> {
    fn animated(self, fx: animation::State) -> Self {
        let zoom = self.stretch * fx.scale;
        Self {
            stretch: vec2(zoom.x.clamp(0.001, 64.), zoom.y.clamp(0.001, 64.)),
            ..self
        }
    }
    fn object(
        &self,
        ui: &mut Pane,
        v: &mut View,
        obj: &Object,
        j: Option<usize>,
        bounds: Box2,
        space: [f32; 4],
    ) {
        if obj.design.hidden {
            return;
        }
        let fx = self
            .sample
            .map(|a| a.object(obj.shape_id()))
            .unwrap_or_default();
        if fx.alpha <= 0. {
            return;
        }
        let mut position = bounds.child(obj, space, fx, self.page);
        if self.active
            && self.sample.is_none()
            && let Some(j) = j
            && let Some(preview) = v.objects.preview(j, self.page, self.scale)
        {
            position.rect = preview;
        }
        self.placed(
            ui,
            v,
            obj,
            j,
            Placement {
                bounds: position,
                effect: fx,
                text_opacity: 1.,
            },
        );
    }
    // Moving a group must keep its children's timeline. Its sampled transform
    // is already in the box, so only apply the remaining visual properties.
    fn placed(
        &self,
        ui: &mut Pane,
        v: &mut View,
        obj: &Object,
        j: Option<usize>,
        place: Placement,
    ) {
        let Placement {
            bounds: g,
            effect: fx,
            text_opacity,
        } = place;
        let r = g.rect;
        if !r.is_positive()
            || !r.width().is_finite()
            || !r.height().is_finite()
            || r.width() > 1_000_000.
            || r.height() > 1_000_000.
        {
            return;
        }
        let ctx = ui.ctx().clone();
        ctx.composite(fx.alpha, fx.mask(r), || {
            let layer = self.animated(fx);
            let scale = (self.scale * layer.stretch.y).clamp(0.001, 25.);
            if let Some(group) = &obj.design.group {
                for sub in &group.objects {
                    layer.object(ui, v, sub, None, g, group.space);
                }
                return;
            }
            if self.active
                && obj.media.is_some()
                && j.is_some_and(|j| v.media.paint(ui, r, (v.index, j)))
            {
                return;
            }
            geometry::draw(ui, v, obj, g, scale, fx);
            if let Some(pic) = &obj.image {
                picture(ui, v, obj, pic, g)
            }
            if let Some(media) = &obj.media {
                let running = self.active && j.is_some_and(|j| v.media.has_session(j));
                media::poster(ui, r, media, obj.image.is_some(), running);
            }
            // Prompts are editor chrome. Never include them in a thumbnail,
            // slide show, print scene, source text or search results.
            if self.active
                && self.sample.is_none()
                && j.is_some()
                && obj.editable
                && obj.text.is_empty()
                && obj.image.is_none()
                && !(v.editing && v.selection == j)
                && let Some(kind) = obj.design.placeholder.as_deref()
            {
                layout::prompt(ui, r, kind);
            }
            if !obj.text.is_empty()
                && !(self.active && v.editing && j.is_some() && j == v.selection)
            {
                ctx.composite(text_opacity, None, || {
                    rich::draw(
                        ui,
                        &mut v.cache,
                        obj,
                        g,
                        self.page,
                        (self.scale, layer.stretch),
                        self.sample,
                    );
                });
            }
        });
    }
}
pub(super) fn slide(
    ui: &mut Pane,
    page: Rect,
    width: f32,
    slide: &Slide,
    v: &mut View,
    active: bool,
    sample: Option<&Sample>,
) {
    transformed(ui, Box2::new(page), width, slide, v, active, sample);
}

/// Paint only the moving selection, without cloning any model objects or
/// starting a second media session. Large selections use their outlines.
pub(super) fn copy_preview(
    ui: &mut Pane,
    v: &mut View,
    slide: &Slide,
    page: Rect,
    boxes: &[(usize, Rect)],
    shift: Delta,
) {
    if boxes.len() > 32 {
        return;
    }
    let scale = v.zoom;
    let space = [0., 0., page.width() / scale, page.height() / scale];
    let layer = Layer {
        page,
        scale,
        stretch: Delta::splat(1.),
        active: false,
        sample: None,
    };
    let bounds = Box2::new(page.translate(shift));
    let mut canvas = sub(ui, page, "copy-preview");
    ui.ctx().composite(0.60, None, || {
        for &(j, _) in boxes {
            layer.object(&mut canvas, v, &slide.shapes[j], None, bounds, space);
        }
    });
}
pub(super) fn transformed(
    ui: &mut Pane,
    bounds: Box2,
    width: f32,
    slide: &Slide,
    v: &mut View,
    active: bool,
    sample: Option<&Sample>,
) {
    let page = bounds.rect;
    if !ui.is_rect_visible(bounds.envelope()) || !page.is_positive() {
        return;
    }
    let mut canvas = sub(ui, bounds.envelope(), "slide-paint");
    let scale = page.width() / width;
    let space = [0., 0., width, page.height() / scale];
    let layer = Layer {
        page,
        scale,
        stretch: Delta::splat(1.),
        active: false,
        sample: None,
    };
    if bounds.angle.abs() < 0.01 {
        canvas.painter().rect_filled(page, 0, rgb(slide.background));
    } else {
        let corners = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]].map(|c| bounds.point(c));
        canvas.painter().add(Primitive::convex_polygon(
            corners.to_vec(),
            rgb(slide.background),
            Stroke::NONE,
        ));
    }
    for item in slide
        .backdrop()
        .into_iter()
        .chain(&slide.scene.underlay)
        .chain(&slide.scene.posters)
    {
        layer.object(&mut canvas, v, item, None, bounds, space);
    }
    let layer = Layer {
        active,
        sample,
        ..layer
    };
    for (j, obj) in slide.shapes.iter().enumerate() {
        layer.object(&mut canvas, v, obj, Some(j), bounds, space);
    }
}

mod morph;
pub(super) use morph::morph;

/// A document has its own background. Two-cell anchors may also impose
/// different horizontal/vertical scales after a column width change.
pub(in crate::editor) fn embedded(
    ui: &mut Pane,
    rect: Rect,
    obj: &qingban::office::DrawingObject,
    v: &mut View,
) {
    let [width, height] = obj.size();
    let scale = (rect.width() / width).min(rect.height() / height);
    if !scale.is_finite() || scale <= 0. {
        return;
    }
    let layer = Layer {
        page: rect,
        scale,
        stretch: rect.size() / vec2(width, height) / scale,
        active: false,
        sample: None,
    };
    let mut clip = sub(ui, rect, "embedded-drawing");
    layer.object(
        &mut clip,
        v,
        obj.shape(),
        None,
        Box2::new(rect),
        [0., 0., width, height],
    );
}
