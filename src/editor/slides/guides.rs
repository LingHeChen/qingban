//! Freeze stationary bounds once per drag. All distances are in slide points;
//! only the acceptance tolerance and paint stroke are in screen pixels.
use super::*;

pub(super) struct Targets {
    rects: Vec<Rect>,
    edges: [Vec<f32>; 2],
}

#[derive(Clone, Copy)]
pub(super) enum Guide {
    Edge(f32),
    Gaps([[f32; 2]; 2], f32),
}

fn span(r: Rect, y: bool) -> [f32; 2] {
    if y {
        [r.top(), r.bottom()]
    } else {
        [r.left(), r.right()]
    }
}

impl Targets {
    pub(super) fn new(rects: Vec<Rect>, page: Delta) -> Self {
        let edges = [false, true].map(|y| {
            let edge = if y { page.y } else { page.x };
            let mut values = vec![0., edge * 0.5, edge];
            for &r in &rects {
                let [lo, hi] = span(r, y);
                values.extend([lo, (lo + hi) * 0.5, hi]);
            }
            values.sort_unstable_by(f32::total_cmp);
            values.dedup();
            values
        });
        Self { rects, edges }
    }

    pub(super) fn snap(
        &self,
        b: Rect,
        y: bool,
        handle: i8,
        moving: bool,
        margin: f32,
    ) -> (f32, Option<Guide>) {
        let mut best = margin + 0.0001;
        let mut guide = None;
        let mut consider = |delta: f32, candidate: Guide| {
            if delta.abs() < best.abs() {
                best = delta;
                guide = Some(candidate);
            }
        };
        let [lo, hi] = span(b, y);
        let mid = (lo + hi) * 0.5;
        let edges = &self.edges[y as usize];
        for (side, coord) in [(-1, lo), (0, mid), (1, hi)] {
            if !moving && (handle == 0 || side != handle) {
                continue;
            }
            let i = edges.partition_point(|x| *x < coord);
            for &target in &edges[i.saturating_sub(1)..(i + 1).min(edges.len())] {
                consider(target - coord, Guide::Edge(target));
            }
        }
        if moving {
            // Only consider neighbours in the same row or column, not objects
            // hidden behind the dragged selection or on a different baseline.
            let [start, end] = span(b, !y);
            let center = (start + end) * 0.5;
            let nearby = self.rects.iter().filter_map(|&r| {
                let [a, z] = span(r, !y);
                (a < end && start < z).then(|| span(r, y))
            });
            let left = |edge: f32| {
                nearby
                    .clone()
                    .filter(|p| p[1] <= edge)
                    .max_by(|a, b| a[1].total_cmp(&b[1]))
            };
            let right = |edge: f32| {
                nearby
                    .clone()
                    .filter(|p| p[0] >= edge)
                    .min_by(|a, b| a[0].total_cmp(&b[0]))
            };
            let before = left(lo);
            let after = right(hi);
            if let (Some([_, a]), Some([z, _])) = (before, after) {
                let offset = (a + z) * 0.5 - mid;
                consider(
                    offset,
                    Guide::Gaps([[a, lo + offset], [hi + offset, z]], center),
                );
            }
            if let Some([a, z]) = before
                && let Some([_, other]) = left(a)
                && a > other
            {
                let target = z + a - other;
                consider(target - lo, Guide::Gaps([[other, a], [z, target]], center));
            }
            if let Some([a, z]) = after
                && let Some([other, _]) = right(z)
                && other > z
            {
                let target = a - (other - z);
                consider(target - hi, Guide::Gaps([[target, a], [z, other]], center));
            }
        }
        (if guide.is_some() { best } else { 0. }, guide)
    }
}

impl Guide {
    pub(super) fn draw(self, ui: &Pane, page: Rect, scale: f32, y: bool) {
        let color = rgb(0xe74f84);
        let p = ui.painter();
        let at =
            |x: f32, cross: f32| page.min + if y { vec2(cross, x) } else { vec2(x, cross) } * scale;
        match self {
            Self::Edge(v) => {
                let length = if y { page.width() } else { page.height() };
                line(p, at(v, 0.), at(v, length / scale), color);
            }
            Self::Gaps(gaps, cross) => {
                let tick = if y { vec2(3., 0.) } else { vec2(0., 3.) };
                for [a, b] in gaps {
                    let l = at(a, cross);
                    let r = at(b, cross);
                    line(p, l, r, color);
                    line(p, l - tick, l + tick, color);
                    line(p, r - tick, r + tick, color);
                }
            }
        }
    }
}
