//! Project the depth axis into the point coordinate system shared by the
//! screen and PDF backends. The editable source stays in chart units.
use super::*;

#[derive(Clone, Copy, Default)]
pub(super) struct Depth {
    pub delta: Point,
    pub layers: usize,
    pub solid: Point,
}
fn plus(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1]]
}

impl Depth {
    pub fn new(c: &Chart, area: &mut Box2) -> Self {
        let Some(v) = c.view_3d else {
            return Self::default();
        };
        let layered = matches!(c.kind, ChartKind::Area | ChartKind::Line) || v.separate_series;
        let layers = if layered && c.series[0].grouping == ChartGrouping::Clustered {
            c.series.len()
        } else {
            1
        };
        let step = f32::from(v.depth) * 0.01;
        let ratio = if v.right_angles {
            1.
        } else {
            1. + f32::from(v.perspective) / 360.
        };
        let mut side =
            (area.width().min(area.height()) * 0.21 * step * ratio * (layers as f32).sqrt())
                .min(area.radius() * 0.56);
        if matches!(c.kind, ChartKind::Column | ChartKind::Bar) && layers == 1 {
            let span = if c.kind == ChartKind::Column {
                area.width()
            } else {
                area.height()
            };
            let count = if c.series[0].grouping == ChartGrouping::Clustered {
                c.series.len()
            } else {
                1
            };
            side = side.min(
                span / c.points().max(1) as f32 / (count as f32 + c.gap / 100.) * step.min(1.8),
            );
        }
        let rotation = f32::from(v.rotation).to_radians();
        let elevation = f32::from(v.elevation).to_radians();
        let x = side * rotation.sin();
        let y = -side * elevation.sin();
        area.l += (-x).max(0.);
        area.r -= x.max(0.);
        area.t += (-y).max(0.);
        area.b -= y.max(0.);
        let pitch = (1. + f32::from(v.gap_depth) * 0.01) * (layers - 1) as f32 + 1.;
        Self {
            delta: [x, y],
            layers,
            solid: [x / pitch, y / pitch],
        }
    }
    pub fn at(&self, p: Point, j: usize) -> Point {
        if self.layers < 2 {
            return p;
        }
        let v = j as f32 / (self.layers - 1) as f32;
        plus(
            p,
            [
                (self.delta[0] - self.solid[0]) * v,
                (self.delta[1] - self.solid[1]) * v,
            ],
        )
    }
    pub fn back(&self, p: Point) -> Point {
        plus(p, self.delta)
    }
    pub fn side(&self, p: Point) -> Point {
        plus(p, self.solid)
    }
}

fn polygon(plot: &mut Plot<'_>, points: Vec<Point>, color: u32) {
    if let Some(p) = path(points, Some(color), None, true) {
        plot.objects.push(p);
    }
}

impl Plot<'_> {
    pub(super) fn depth_grid(&mut self, rect: Box2, z: Depth) {
        let a = [rect.l, rect.t];
        let b = [rect.l, rect.b];
        let c = [rect.r, rect.b];
        let edge = blend(self.grid, self.data.background.unwrap_or(0xffffff), 0.67);
        for (p, q) in [(a, b), (b, c)] {
            if self.data.plot_image.is_none() {
                polygon(self, vec![p, q, z.back(q), z.back(p)], edge);
            }
            self.stroke(p, z.back(p), self.grid, 0.65);
            self.stroke(z.back(p), z.back(q), self.grid, 0.65);
        }
        self.stroke(c, z.back(c), self.grid, 0.65);
    }
    pub(super) fn depth_band(&mut self, points: &[Point], z: Depth, color: u32) {
        let top = points
            .iter()
            .copied()
            .chain(points.iter().rev().map(|&p| z.side(p)))
            .collect();
        polygon(self, top, blend(color, 0xffffff, 0.27));
        if let Some(&p) = points.last() {
            self.stroke(p, z.side(p), color, 0.7);
        }
    }
    pub(super) fn solid_bar(
        &mut self,
        base: Point,
        end: Point,
        width: f32,
        z: Depth,
        color: u32,
        portion: f32,
    ) {
        let view = self.data.view_3d.unwrap();
        let hor = self.data.kind == ChartKind::Bar;
        let dir = if hor {
            [0., width * 0.5]
        } else {
            [width * 0.5, 0.]
        };
        let cap = match view.shape {
            BarShape::Pyramid | BarShape::Cone => 0.,
            BarShape::PyramidToMax | BarShape::ConeToMax => (1. - portion).clamp(0., 1.),
            _ => 1.,
        };
        let pt = |center: Point, a: f32, b: f32, t: f32| {
            [
                center[0] + dir[0] * a * t + z.solid[0] * (0.5 + b * t),
                center[1] + dir[1] * a * t + z.solid[1] * (0.5 + b * t),
            ]
        };
        let light = blend(color, 0xffffff, 0.28);
        let dark = blend(color, 0, 0.23);
        if matches!(
            view.shape,
            BarShape::Cylinder | BarShape::Cone | BarShape::ConeToMax
        ) {
            // Project the circular cross section onto the chart plane. Use
            // a continuous gradient instead of one path per lighting facet.
            let arc = |p, t, angle: f32| pt(p, -angle.cos(), -0.5 * angle.sin(), t);
            let angle = |i| std::f32::consts::PI * i as f32 / 16.;
            let mut vertices = (0..=16)
                .map(|i| arc(base, 1., angle(i)))
                .collect::<Vec<_>>();
            vertices.extend((0..=16).rev().map(|i| arc(end, cap, angle(i))));
            if let Some(mut shell) = path(vertices, Some(color), None, true) {
                let mut paint = Paint::solid(color);
                paint.angle = if hor { 90. } else { 0. };
                paint.stops = [(0., dark), (0.28, light), (0.62, color), (1., dark)]
                    .map(|(at, color)| Stop {
                        at,
                        color,
                        alpha: 1.,
                    })
                    .to_vec();
                Arc::make_mut(&mut shell.design).paint = Some(paint);
                self.objects.push(shell);
            }
            if cap > 0. {
                let vertices = (0..32)
                    .map(|i| arc(end, cap, TAU * i as f32 / 32.))
                    .collect();
                polygon(self, vertices, light);
            }
            return;
        }
        let row = |center, t| {
            [
                pt(center, -1., -0.5, t),
                pt(center, 1., -0.5, t),
                pt(center, 1., 0.5, t),
                pt(center, -1., 0.5, t),
            ]
        };
        let (bottom, top) = (row(base, 1.), row(end, cap));
        let (u, v) = if z.solid[usize::from(hor)] < 0. {
            (3, 0)
        } else {
            (1, 2)
        };
        polygon(self, vec![bottom[u], bottom[v], top[v], top[u]], dark);
        polygon(self, vec![bottom[0], bottom[1], top[1], top[0]], color);
        if cap > 0. {
            let positive = (end[usize::from(!hor)] - base[usize::from(!hor)])
                * z.solid[usize::from(!hor)]
                >= 0.;
            polygon(self, if positive { top } else { bottom }.to_vec(), light);
        }
    }
}
