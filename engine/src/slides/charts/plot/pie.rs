//! A pie-of-pie is a single series. The summary slice and connectors are
//! computed here. Neither is written back as an extra workbook value.
use super::*;
use std::collections::HashSet;

struct Slice {
    value: f64,
    color: u32,
    label: String,
}
fn split(values: &[Option<f64>], mode: &PieSplit, total: f64) -> (Vec<usize>, Vec<usize>) {
    let n = values.len();
    let mut custom = HashSet::new();
    if let PieSplit::Selected(ids) = mode {
        custom.extend(ids.iter().copied());
    }
    let keep = |i: &usize| {
        let v = values[*i].unwrap_or_default().abs();
        match *mode {
            PieSplit::Auto => *i < n.saturating_sub(n.div_ceil(3)),
            PieSplit::Last(k) => *i < n.saturating_sub(k),
            PieSplit::Percent(limit) => v * 100. >= limit * total,
            PieSplit::Below(lim) => v >= lim,
            PieSplit::Selected(_) => !custom.contains(i),
        }
    };
    (0..n)
        .filter(|i| values[*i].is_some_and(|v| v != 0.))
        .partition(keep)
}
impl Plot<'_> {
    pub(super) fn split_pie(&mut self, area: Box2, detail: &PieDetail) -> bool {
        let chart = self.data;
        let series = &chart.series[0];
        let total = series.values.iter().flatten().map(|v| v.abs()).sum::<f64>();
        if total <= 0. {
            return false;
        }
        let (main, rest) = split(&series.values, &detail.split, total);
        if main.is_empty() || rest.is_empty() {
            return false;
        }
        let subtotal = rest
            .iter()
            .filter_map(|&i| series.values[i])
            .map(f64::abs)
            .sum::<f64>();
        let ratio = f64::from(detail.size) / 100.;
        let gap = (chart.gap / 100.).clamp(0., 5.) * 0.38 + 0.09;
        let radius = (area.width() / (2. + 2. * ratio as f32 + gap))
            .min(area.height() * 0.49 / ratio.max(1.) as f32)
            * 0.96;
        let small = radius * ratio as f32;
        let [cx, y] = area.mid();
        let left = [cx - small - radius * gap * 0.5, y];
        let right = [cx + radius + radius * gap * 0.5, y];
        if detail.connectors {
            let dx = right[0] - left[0];
            let cos = ((radius - small) / dx.max(0.01)).clamp(-1., 1.);
            let sin = (1. - cos * cos).sqrt();
            for dir in [-1., 1.] {
                let from = [left[0] + radius * cos, y + dir * radius * sin];
                let to = if detail.bar {
                    [right[0] - small * 0.41, y + dir * small]
                } else {
                    [right[0] + small * cos, y + dir * small * sin]
                };
                self.stroke(from, to, blend(self.grid, self.ink, 0.36), 0.78);
            }
        }
        let slice = |i: usize| {
            let v = series.values[i].unwrap_or_default();
            Slice {
                value: v.abs(),
                color: self.color(series, i),
                label: self.point_label(series, i, v, Some(v.abs() / total)),
            }
        };
        let mut large = main.into_iter().map(slice).collect::<Vec<_>>();
        let sub = rest.into_iter().map(slice).collect::<Vec<_>>();
        let share = subtotal / total;
        large.push(Slice {
            value: subtotal,
            color: series
                .point_colors
                .get(&series.values.len())
                .copied()
                .unwrap_or_else(|| chart.palette_color(series.values.len())),
            label: self.value_label(series, "其他", subtotal, Some(share)),
        });
        self.detail_parts(&large, left, radius, total, share as f32 * TAU * 0.5, false);
        self.detail_parts(&sub, right, small, subtotal, -FRAC_PI_2, detail.bar);
        true
    }
    fn detail_parts(
        &mut self,
        parts: &[Slice],
        mid: Point,
        r: f32,
        total: f64,
        angle: f32,
        bar: bool,
    ) {
        let mut at = 0.;
        let mut labels = Vec::new();
        for s in parts {
            let fraction = (s.value / total) as f32;
            let (vertices, loc) = if bar {
                let a = mid[0] - r * 0.41;
                let b = mid[0] + r * 0.41;
                let y = mid[1] + r - at * r * 2.;
                let y2 = y - r * 2. * fraction;
                (
                    vec![[a, y], [b, y], [b, y2], [a, y2]],
                    [mid[0], (y + y2) / 2.],
                )
            } else {
                let count = (fraction * 160.).ceil().max(2.) as usize;
                let start = angle + at * TAU;
                let mut points = (0..=count)
                    .map(|j| polar(mid, r, start + fraction * TAU * j as f32 / count as f32))
                    .collect::<Vec<_>>();
                points.push(mid);
                let loc = polar(mid, r * 0.63, start + fraction * TAU * 0.5);
                (points, loc)
            };
            if let Some(shape) = path(
                vertices,
                Some(s.color),
                Some(rule(self.data.background.unwrap_or(0xffffff), 0.8)),
                true,
            ) {
                self.objects.push(shape);
            }
            if !s.label.is_empty() {
                labels.push((loc, &s.label, s.color));
            }
            at += fraction;
        }
        for (point, text, fill) in labels {
            self.centered(point, text, r * 0.80, self.size, tables::contrast(fill));
        }
    }
}

/// Project a circular face onto the chart plane. Sidewalls and label
/// anchors share this transform so labels stay on their sectors.
pub(super) struct PieProjection {
    pub start: f32,
    pub vertical: f32,
    depth: f32,
}
impl PieProjection {
    pub fn new(view: Option<ChartView3D>, radius: f32, angle: f32) -> Self {
        let Some(v) = view else {
            return Self {
                start: angle.to_radians() - FRAC_PI_2,
                vertical: 1.,
                depth: 0.,
            };
        };
        let slope = f32::from(v.elevation).to_radians();
        Self {
            start: f32::from(v.rotation).to_radians() - FRAC_PI_2,
            vertical: slope.cos().abs().max(0.22) * 0.92,
            depth: radius
                * 0.25
                * (f32::from(v.depth) / 100.).clamp(0.1, 1.6)
                * slope.sin().abs().max(0.5),
        }
    }
    pub fn at(&self, [x, y]: Point, r: f32, angle: f32) -> Point {
        [
            x + r * angle.cos(),
            y - self.depth * 0.5 + r * self.vertical * angle.sin(),
        ]
    }
    pub fn wall(&self, outer: &[Point], color: u32, objects: &mut Vec<Shape>) {
        if self.depth <= 0. {
            return;
        }
        // Use a single contour for each visible arc. Rendering separate
        // trapezoids produces hairline seams at PDF zoom levels.
        let mut i = 0;
        while i + 1 < outer.len() {
            if outer[i][0] <= outer[i + 1][0] {
                i += 1;
                continue;
            }
            let first = i;
            while i + 1 < outer.len() && outer[i][0] > outer[i + 1][0] {
                i += 1;
            }
            let arc = &outer[first..=i];
            let vertices = arc
                .iter()
                .copied()
                .chain(arc.iter().rev().map(|p| [p[0], p[1] + self.depth]))
                .collect();
            if let Some(w) = path(vertices, Some(blend(color, 0, 0.24)), None, true) {
                objects.push(w);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_ignores_blanks_and_keeps_source_order() {
        let v = [Some(60.), None, Some(19.), Some(16.), Some(5.)];
        for (mode, ix) in [
            (PieSplit::Last(2), vec![3, 4]),
            (PieSplit::Percent(10.), vec![4]),
            (PieSplit::Below(20.), vec![2, 3, 4]),
            (PieSplit::Selected(vec![2, 1, 4, 4]), vec![2, 4]),
        ] {
            let (large, small) = split(&v, &mode, 100.);
            assert_eq!(small, ix);
            assert_eq!(large.len() + small.len(), 4);
        }
    }
}
