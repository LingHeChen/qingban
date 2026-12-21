//! Whole-slide transitions. Both pages are rendered from their normal source
//! display lists, clipped to the one audience viewport including during moves.
use super::*;
use animation::Sample;
use qingban::office::slides::{Transition, TransitionKind as Kind};
mod airplane;
use airplane::Flight;

pub(super) struct Outgoing {
    pub index: Option<usize>,
    pub sample: Sample,
    pub start: f64,
    pub morph: Option<Box<Morph>>,
}
pub(super) struct Morph {
    pub objects: Pairs,
    pub underlay: Option<Pairs>,
}

// Computed once on navigation. IDs and names are local to the containing
// group. In particular a master object can never steal a slide object.
pub(super) struct Pairs {
    pub sources: Vec<Option<usize>>,
    pub unmatched: Vec<usize>,
    pub groups: HashMap<usize, Pairs>,
}

impl Outgoing {
    /// No previous slide when starting the show, even for a single-page deck.
    pub fn opening(start: f64) -> Self {
        Self {
            index: None,
            sample: Sample::default(),
            start,
            morph: None,
        }
    }
    pub fn new(index: usize, from: &Slide, to: &Slide, sample: Sample, start: f64) -> Self {
        let morph = (to.scene.transition.kind == Kind::Morph).then(|| {
            Box::new(Morph {
                objects: matches(&from.shapes, &to.shapes),
                underlay: (from.scene.master == to.scene.master
                    && from.scene.layout == to.scene.layout)
                    .then(|| matches(&from.scene.underlay, &to.scene.underlay)),
            })
        });
        Self {
            index: Some(index),
            sample,
            start,
            morph,
        }
    }
}

// Explicit "!!" names take priority. Only pair unique candidates in the same
// role; duplicate names or a recycled object number should not teleport a logo.
fn matches(from: &[Object], to: &[Object]) -> Pairs {
    #[derive(Hash, PartialEq, Eq, Copy, Clone)]
    enum Key<'a> {
        Explicit(&'a str),
        Role(&'a str),
        Picture(u64),
        Name(&'a str),
        Id(u32),
    }
    fn keys(o: &Object) -> [Option<Key<'_>>; 5] {
        let d = &o.design;
        if d.name.starts_with("!!") {
            return [Some(Key::Explicit(&d.name)), None, None, None, None];
        }
        [
            None,
            d.placeholder.as_deref().map(Key::Role),
            o.image.as_ref().map(|p| Key::Picture(p.cache_id())),
            (!d.name.is_empty()).then_some(Key::Name(&d.name)),
            (d.id != 0).then_some(Key::Id(d.id)),
        ]
    }
    fn candidates(slide: &[Object]) -> HashMap<Key<'_>, Option<usize>> {
        let mut map = HashMap::new();
        for (j, o) in slide.iter().enumerate().filter(|(_, o)| !o.design.hidden) {
            for k in keys(o).into_iter().flatten() {
                map.entry(k).and_modify(|p| *p = None).or_insert(Some(j));
            }
        }
        map
    }
    let sources = candidates(from);
    let targets = candidates(to);
    let mut used = vec![false; from.len()];
    let mut pairs = vec![None; to.len()];
    // Reserve stronger matches on the entire page before using weaker keys.
    // A recycled ID earlier in z-order must not steal a later named partner.
    for rank in 0..5 {
        for (k, obj) in to.iter().enumerate() {
            if obj.design.hidden || pairs[k].is_some() {
                continue;
            }
            let Some(key) = keys(obj)[rank] else {
                continue;
            };
            let Some(&Some(j)) = sources.get(&key) else {
                continue;
            };
            if used[j] || targets.get(&key) != Some(&Some(k)) {
                continue;
            }
            let a = &from[j];
            if a.image.is_some() != obj.image.is_some()
                || a.design.group.is_some() != obj.design.group.is_some()
                || a.media.is_some() != obj.media.is_some()
            {
                continue;
            }
            if !matches!(key, Key::Explicit(_))
                && (a.geom != obj.geom
                    || a.design.preset != obj.design.preset
                    || a.design.placeholder != obj.design.placeholder
                    || matches!(key, Key::Id(_)) && a.text != obj.text)
            {
                continue;
            }
            used[j] = true;
            pairs[k] = Some(j);
        }
    }
    let groups = pairs
        .iter()
        .enumerate()
        .filter_map(|(k, j)| {
            let a = from[(*j)?].design.group.as_ref()?;
            let b = to[k].design.group.as_ref()?;
            Some((k, matches(&a.objects, &b.objects)))
        })
        .collect();
    Pairs {
        sources: pairs,
        unmatched: used
            .into_iter()
            .enumerate()
            .filter_map(|(j, paired)| (!paired).then_some(j))
            .collect(),
        groups,
    }
}

fn cell(r: Rect, x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(r.min + vec2(x, y) * r.size(), vec2(w, h) * r.size())
}
fn noise(i: u32) -> f32 {
    // Stable order, independent of frame rate and platform RNG.
    let n = (i + 47).wrapping_mul(0x9e3779b9);
    let n = (n ^ (n >> 16)).wrapping_mul(0x85ebca6b);
    (n ^ (n >> 13)) as f32 / u32::MAX as f32
}
fn stripe(page: Rect, vertical: bool, i: usize, count: usize) -> Rect {
    let width = 1. / count as f32;
    if vertical {
        cell(page, i as f32 * width, 0., width, 1.)
    } else {
        cell(page, 0., i as f32 * width, 1., width)
    }
}

pub(super) fn masks(page: Rect, t: &Transition, p: f32) -> Vec<Rect> {
    use Kind::*;
    if p <= 0. {
        return vec![];
    }
    if p >= 1. {
        return vec![page];
    }
    let mut areas = vec![];
    let [dx, dy] = t.direction.vector();
    match t.kind {
        Wipe => return vec![animation::wipe(page, t.direction, p)],
        Split => return animation::split(page, t.vertical, t.inward, p),
        Bars | Blinds => {
            let n = if t.kind == Bars { 48 } else { 8 };
            for i in 0..n {
                let bar = stripe(page, t.vertical, i, n);
                let x = if t.kind == Bars {
                    (p * 4. - noise(i as u32) * 3.).clamp(0., 1.)
                } else {
                    p
                };
                if x > 0. {
                    areas.push(if t.vertical {
                        cell(bar, 0., 0., x, 1.)
                    } else {
                        cell(bar, 0., 0., 1., x)
                    })
                }
            }
        }
        Comb | Strips | Checker => {
            let n = if t.kind == Strips { 20 } else { 8 };
            for i in 0..n {
                let r = stripe(page, t.vertical, i, n);
                if t.kind == Checker {
                    for j in 0..n {
                        let tile = stripe(r, !t.vertical, j, n);
                        let k = (p * 2. - ((i + j) % 2) as f32).clamp(0., 1.);
                        if k > 0. {
                            areas.push(if t.vertical {
                                cell(tile, 0., 0., 1., k)
                            } else {
                                cell(tile, 0., 0., k, 1.)
                            })
                        }
                    }
                } else {
                    let delay = if dy > 0. { i } else { n - 1 - i };
                    let value = if t.kind == Strips {
                        (p * 2. - delay as f32 / (n - 1) as f32).clamp(0., 1.)
                    } else {
                        p
                    };
                    let flip = if t.kind == Strips {
                        dx < 0.
                    } else {
                        i % 2 == 0
                    };
                    let start = if flip { 1. - value } else { 0. };
                    if value > 0. {
                        areas.push(if t.vertical {
                            cell(r, 0., start, 1., value)
                        } else {
                            cell(r, start, 0., value, 1.)
                        })
                    }
                }
            }
        }
        Box | Plus | Circle | Diamond => {
            let n = match t.kind {
                Box => 1,
                Plus => 3,
                _ => 80,
            };
            let x = if t.inward { 1. - p } else { p };
            for i in 0..n {
                let y = match t.kind {
                    Plus => [0., (1. - x) * 0.5, (1. + x) * 0.5, 1.][i],
                    _ => i as f32 / n as f32,
                };
                let end = if t.kind == Plus {
                    [0., (1. - x) * 0.5, (1. + x) * 0.5, 1.][i + 1]
                } else {
                    (i + 1) as f32 / n as f32
                };
                let off = (y + end - 1.).abs();
                let half = match t.kind {
                    Diamond => 2. * x - off,
                    Circle => (x * x * 2. - off * off).max(0.).sqrt(),
                    Plus if i == 1 => 1.,
                    _ => x,
                }
                .clamp(0., 1.)
                    * 0.5;
                let r = if t.kind == Box {
                    cell(page, 0., 0.5 - x / 2., 1., x)
                } else {
                    cell(page, 0., y, 1., end - y)
                };
                if t.inward {
                    if half < 0.5 {
                        areas.extend([
                            cell(r, 0., 0., 0.5 - half, 1.),
                            cell(r, 0.5 + half, 0., 0.5 - half, 1.),
                        ]);
                    }
                    if t.kind == Box {
                        areas.extend([
                            cell(page, 0., 0., 1., (1. - x) / 2.),
                            cell(page, 0., (1. + x) / 2., 1., (1. - x) / 2.),
                        ]);
                    }
                } else if half > 0. {
                    areas.push(cell(r, 0.5 - half, 0., half * 2., 1.));
                }
            }
        }
        Dissolve | Wheel => {
            let (w, h) = if t.kind == Wheel { (160, 72) } else { (24, 16) };
            for row in 0..h {
                let mut begin = None;
                for col in 0..=w {
                    let visible = col < w
                        && if t.kind == Wheel {
                            let x = (col as f32 + 0.5) / w as f32 - 0.5;
                            let y = 0.5 - (row as f32 + 0.5) / h as f32;
                            ((x.atan2(y) / std::f32::consts::TAU + 1.) * t.spokes as f32).fract()
                                < p
                        } else {
                            noise(row * w + col) < p
                        };
                    if visible {
                        begin.get_or_insert(col);
                    } else if let Some(start) = begin.take() {
                        areas.push(cell(
                            page,
                            start as f32 / w as f32,
                            row as f32 / h as f32,
                            (col - start) as f32 / w as f32,
                            1. / h as f32,
                        ));
                    }
                }
            }
        }
        _ => return vec![page],
    }
    areas
}

pub(super) fn draw(
    ui: &mut Pane,
    d: &Deck,
    v: &mut View,
    page: Rect,
    old: &Outgoing,
    incoming: &Sample,
    now: f64,
) {
    use Kind::*;
    let before = old.index.and_then(|i| d.slides.get(i));
    let after = &d.slides[v.index];
    let t = &after.scene.transition;
    if t.duration <= 0. || now >= old.start + t.duration {
        paint::slide(ui, page, d.width, after, v, false, Some(incoming));
        return;
    }
    let amount = ((now - old.start) / t.duration).clamp(0., 1.) as f32;
    let p = amount * amount * (3. - 2. * amount);
    let [x, y] = t.direction.vector();
    let travel = vec2(x, y) * page.size();
    let mut u = sub(ui, page, "transition");
    if t.black && matches!(t.kind, Fade | Cut) {
        u.painter().rect_filled(page, 0, Ink::BLACK);
    }
    let ctx = ui.ctx().clone();
    let mut render = |new: bool, rect: Rect, alpha: f32, mask: Option<Vec<Rect>>| {
        ctx.composite(alpha, mask, || {
            if new {
                paint::slide(&mut u, rect, d.width, after, v, false, Some(incoming))
            } else if let Some(slide) = before {
                paint::slide(&mut u, rect, d.width, slide, v, false, Some(&old.sample))
            } else {
                u.painter().rect_filled(rect, 0, Ink::BLACK)
            }
        });
    };
    match t.kind {
        Fade | Cut if t.black => {
            let alpha = if t.kind == Cut {
                1.
            } else {
                (2. * p - 1.).abs()
            };
            if t.kind != Cut || (p - 0.5).abs() > 0.16 {
                render(p >= 0.5, page, alpha, None);
            }
        }
        Fade | Cut | Morph if t.kind != Morph || before.is_none() => {
            render(false, page, 1., None);
            render(true, page, p, None);
        }
        Airplane => {
            render(true, page, 1., None);
            let plane = Flight::at(page, amount);
            if plane.fold < 1. {
                render(false, plane.paper.rect, 1., plane.mask());
            }
            plane.wings(&u);
        }
        Pull => {
            render(true, page, 1., None);
            render(false, page.translate(travel * p), 1., None);
        }
        Push | Cover => {
            render(
                false,
                if t.kind == Push {
                    page.translate(travel * p)
                } else {
                    page
                },
                1.,
                None,
            );
            render(true, page.translate(travel * (p - 1.)), 1., None);
        }
        Zoom => {
            if t.inward {
                render(true, page, 1., None);
                render(
                    false,
                    Rect::from_center_size(page.center(), page.size() * (1. - p)),
                    1. - p,
                    None,
                );
            } else {
                render(false, page, 1., None);
                render(
                    true,
                    Rect::from_center_size(page.center(), page.size() * p),
                    p,
                    None,
                );
            }
        }
        Newsflash => {
            render(false, page, 1., None);
            let rect = Rect::from_center_size(page.center(), page.size() * p);
            let bounds = geometry::Box2 {
                angle: 720. * (p - 1.),
                ..geometry::Box2::new(rect)
            };
            if rect.width() > 1. {
                paint::transformed(&mut u, bounds, d.width, after, v, false, Some(incoming));
            }
        }
        Morph => paint::morph(&mut u, d, v, page, old, incoming, p),
        _ => {
            render(false, page, 1., None);
            render(true, page, 1., Some(masks(page, t, p)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn morph_prefers_unique_names_and_never_reuses_an_explicit_partner() {
        fn slide(items: &[(&str, u32)]) -> Slide {
            let mut page = Slide::blank();
            for &(name, id) in items {
                let mut obj = Object::textbox(0., 0., 70., 60., "");
                let d = std::sync::Arc::make_mut(&mut obj.design);
                d.id = id;
                d.name = name.into();
                page.shapes.push(obj);
            }
            page
        }
        let from = slide(&[("!!hero", 1), ("square", 2), ("!!double", 3)]);
        let to = slide(&[
            ("square2", 2),
            ("square", 7),
            ("!!double", 3),
            ("!!double", 4),
            ("!!hero", 8),
            ("other", 1),
        ]);
        assert_eq!(
            matches(&from.shapes, &to.shapes).sources,
            vec![None, Some(1), None, None, Some(0), None]
        );
        let from = slide(&[("!!hero", 1), ("!!hero", 2)]);
        assert_eq!(matches(&from.shapes, &to.shapes).sources, vec![None; 6]);
    }
    #[test]
    fn progressive_masks_are_finite_disjoint_and_bounded() {
        let page = Rect::from_min_size(pos2(35., 17.), vec2(848., 477.));
        use Kind::*;
        for kind in [
            Wipe, Split, Bars, Blinds, Comb, Strips, Checker, Box, Plus, Diamond, Circle, Dissolve,
            Wheel,
        ] {
            for inward in [false, true] {
                for vertical in [false, true] {
                    let t = Transition {
                        kind,
                        vertical,
                        inward,
                        spokes: 8,
                        ..Default::default()
                    };
                    let mut before = 0.;
                    for i in 0..=10 {
                        let areas = masks(page, &t, i as f32 * 0.1);
                        let mut total = 0.;
                        for (j, r) in areas.iter().enumerate() {
                            assert!(
                                r.is_positive()
                                    && page.expand(0.01).contains(r.min)
                                    && page.expand(0.01).contains(r.max),
                                "{kind:?} {r:?}"
                            );
                            total += r.width() * r.height();
                            assert!(
                                !areas[..j].iter().any(|b| r.shrink(0.01).intersects(*b)),
                                "{kind:?}: masks overlap"
                            );
                        }
                        assert!(
                            total >= before - 0.1 && total <= page.width() * page.height() + 0.5,
                            "{kind:?}, {i}: {total} after {before}"
                        );
                        before = total;
                    }
                    assert_eq!(before, page.width() * page.height());
                }
            }
        }
    }
}
