//! Morph match trees are built on navigation. Resolve coordinates in the
//! interpolated parent, respecting both child spaces and both timelines.
use super::*;
use transition::Pairs;

struct Children<'a> {
    objects: &'a [Object],
    space: [f32; 4],
    layer: Layer<'a>,
}
impl Children<'_> {
    fn state(&self, object: &Object) -> animation::State {
        self.layer
            .sample
            .map(|s| s.object(object.shape_id()))
            .unwrap_or_default()
    }
    fn animated_text(&self, item: &Object) -> bool {
        self.layer
            .sample
            .is_some_and(|s| s.has_paragraph_build(item.shape_id()))
    }
}
pub(in crate::editor::slides) fn morph(
    ui: &mut Pane,
    d: &Deck,
    v: &mut View,
    page: Rect,
    old: &transition::Outgoing,
    incoming: &Sample,
    p: f32,
) {
    let (Some(from), Some(morph)) = (old.index.and_then(|i| d.slides.get(i)), &old.morph) else {
        slide(
            ui,
            page,
            d.width,
            &d.slides[v.index],
            v,
            false,
            Some(incoming),
        );
        return;
    };
    let to = &d.slides[v.index];
    let space = [0., 0., d.width, d.height];
    let bounds = Box2::new(page);
    let base = Layer {
        page,
        scale: page.width() / d.width,
        stretch: Delta::splat(1.),
        active: false,
        sample: None,
    };
    let ctx = ui.ctx().clone();
    let bg = qingban::office::slides::blend(from.background, to.background, p);
    ui.painter().rect_filled(page, 0, rgb(bg));
    // A common picture/gradient backdrop should not pulse with each page.
    let backdrop = |s: &Slide| {
        s.backdrop().is_some_and(|o| {
            o.image.is_some()
                || o.design.paint.as_ref().is_some_and(|g| g.stops.len() > 1)
                || o.fill != Some(s.background)
        })
    };
    for (slide, alpha) in [(from, if backdrop(to) { 1. } else { 1. - p }), (to, p)] {
        if backdrop(slide)
            && let Some(obj) = slide.backdrop()
        {
            ctx.composite(alpha, None, || base.object(ui, v, obj, None, bounds, space));
        }
    }
    if let Some(pairs) = &morph.underlay {
        objects(
            ui,
            v,
            bounds,
            Children {
                objects: &from.scene.underlay,
                layer: base,
                space,
            },
            Children {
                objects: &to.scene.underlay,
                layer: base,
                space,
            },
            pairs,
            p,
        );
    } else {
        for (slide, alpha) in [(from, 1. - p), (to, p)] {
            ctx.composite(alpha, None, || {
                for obj in &slide.scene.underlay {
                    base.object(ui, v, obj, None, bounds, space);
                }
            });
        }
    }
    for (slide, alpha) in [(from, 1. - p), (to, p)] {
        ctx.composite(alpha, None, || {
            for obj in &slide.scene.posters {
                base.object(ui, v, obj, None, bounds, space);
            }
        });
    }
    objects(
        ui,
        v,
        bounds,
        Children {
            objects: &from.shapes,
            space,
            layer: Layer {
                sample: Some(&old.sample),
                ..base
            },
        },
        Children {
            objects: &to.shapes,
            space,
            layer: Layer {
                sample: Some(incoming),
                ..base
            },
        },
        &morph.objects,
        p,
    );
}

fn objects(
    ui: &mut Pane,
    v: &mut View,
    bounds: Box2,
    from: Children,
    to: Children,
    pairs: &Pairs,
    p: f32,
) {
    let ctx = ui.ctx().clone();
    let prev = from.layer;
    let next = to.layer;
    let page = prev.page;
    // Objects without a visible partner leave before new ones enter. In
    // particular, never animate towards the location of an unrevealed answer.
    let leave = (1. - p * 2.).max(0.);
    let arrive = (p * 2. - 1.).max(0.);
    ctx.composite(leave, None, || {
        for &j in &pairs.unmatched {
            if let Some(obj) = from.objects.get(j) {
                prev.object(ui, v, obj, None, bounds, from.space);
            }
        }
    });
    for (j, obj) in to.objects.iter().enumerate() {
        let after = to.state(obj);
        let Some(a) = pairs
            .sources
            .get(j)
            .and_then(|&id| from.objects.get(id?))
            .filter(|a| from.state(a).alpha > 0.)
        else {
            ctx.composite(arrive, None, || {
                next.object(ui, v, obj, None, bounds, to.space)
            });
            continue;
        };
        if after.alpha <= 0. {
            ctx.composite(leave, None, || {
                prev.object(ui, v, a, None, bounds, from.space)
            });
            continue;
        }
        let before = from.state(a);
        let start = bounds.child(a, from.space, before, page);
        let end = bounds.child(obj, to.space, after, page);
        let origin = start.rect.min + (end.rect.min - start.rect.min) * p;
        let size = start.rect.size() * (1. - p) + end.rect.size() * p;
        let angle = start.angle + ((end.angle - start.angle + 180.).rem_euclid(360.) - 180.) * p;
        let geometry = Box2 {
            rect: Rect::from_min_size(origin, size),
            angle,
            ..if p < 0.5 { start } else { end }
        };
        if let (Some(l), Some(r), Some(subs)) =
            (&a.design.group, &obj.design.group, pairs.groups.get(&j))
        {
            let alpha = before.alpha * (1. - p) + after.alpha * p;
            let mask = if p < 0.5 { before } else { after }.mask(geometry.rect);
            ctx.composite(alpha, mask, || {
                objects(
                    ui,
                    v,
                    geometry,
                    Children {
                        layer: prev.animated(before),
                        objects: &l.objects,
                        space: l.space,
                    },
                    Children {
                        layer: next.animated(after),
                        objects: &r.objects,
                        space: r.space,
                    },
                    subs,
                    p,
                )
            });
            continue;
        }
        let compatible = a.image.as_ref().map(Picture::cache_id)
            == obj.image.as_ref().map(Picture::cache_id)
            && obj.design.group.is_none()
            && a.geom == obj.geom
            && a.design.preset == obj.design.preset
            && a.fill.is_some() == obj.fill.is_some();
        let same_label = a.text == obj.text
            && (a.text.is_empty() || !from.animated_text(a) && !to.animated_text(obj));
        if !compatible {
            // Different silhouettes retain their own paragraph states.
            for (layer, item, mut effect, weight, label) in [
                (&prev, a, before, 1. - p, leave),
                (&next, obj, after, p, arrive),
            ] {
                effect.alpha *= weight;
                layer.placed(
                    ui,
                    v,
                    item,
                    None,
                    Placement {
                        bounds: geometry,
                        effect,
                        text_opacity: if same_label { 1. } else { label },
                    },
                );
            }
            continue;
        }
        // Keep a common body opaque when its label changes. Sequential fades
        // avoid the double exposure of two different titles in the same box.
        let (layer, source, mut effect, label) = if p < 0.5 {
            (&prev, a, before, leave)
        } else {
            (&next, obj, after, arrive)
        };
        effect.alpha = before.alpha * (1. - p) + after.alpha * p;
        effect.scale = before.scale * (1. - p) + after.scale * p;
        let copy = interpolated(source, a, obj, same_label, p);
        layer.placed(
            ui,
            v,
            &copy,
            None,
            Placement {
                bounds: geometry,
                effect,
                text_opacity: if same_label { 1. } else { label },
            },
        );
    }
}

fn interpolated<'a>(
    source: &'a Object,
    a: &Object,
    b: &Object,
    same_label: bool,
    p: f32,
) -> std::borrow::Cow<'a, Object> {
    use qingban::office::slides::{Outline, blend};
    use std::{borrow::Cow, sync::Arc};

    let mut copy = Cow::Borrowed(source);
    let tween = |x: f32, y: f32| x + (y - x) * p;
    if let (Some(l), Some(r)) = (a.fill, b.fill)
        && l != r
    {
        copy.to_mut().fill = Some(blend(l, r, p));
    }
    if same_label
        && !a.text.is_empty()
        && (a.style.size != b.style.size || a.style.color != b.style.color)
    {
        let item = copy.to_mut();
        item.style.size = tween(a.style.size, b.style.size);
        item.style.color = blend(a.style.color, b.style.color, p);
        item.sync_text();
    }
    if a.design.crop != b.design.crop {
        Arc::make_mut(&mut copy.to_mut().design).crop =
            std::array::from_fn(|i| tween(a.design.crop[i], b.design.crop[i]));
    }
    if let (Some(l), Some(r)) = (a.design.outline, b.design.outline)
        && (l.width != r.width || l.color != r.color || l.alpha != r.alpha)
    {
        Arc::make_mut(&mut copy.to_mut().design).outline = Some(Outline {
            width: tween(l.width, r.width),
            alpha: tween(l.alpha, r.alpha),
            color: blend(l.color, r.color, p),
            ..r
        });
    }
    copy
}
