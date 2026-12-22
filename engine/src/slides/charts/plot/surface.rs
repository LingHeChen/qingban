//! A surface colours height bands, not series. Cut each triangular facet at
//! the same levels used by the axis and legend. Keep the original data in
//! OOXML even when a dense grid has to be sampled for display.
use super::*;

type Vertex = [f32; 3];
fn clip(vertices: &[Vertex], at: f32, above: bool) -> Vec<Vertex> {
    let mut out = Vec::with_capacity(5);
    let Some(mut prev) = vertices.last().copied() else {
        return out;
    };
    for &p in vertices {
        let inside = |z: f32| if above { z >= at } else { z <= at };
        if inside(prev[2]) != inside(p[2]) {
            let t = (at - prev[2]) / (p[2] - prev[2]);
            out.push([
                prev[0] + (p[0] - prev[0]) * t,
                prev[1] + (p[1] - prev[1]) * t,
                at,
            ]);
        }
        if inside(p[2]) {
            out.push(p);
        }
        prev = p;
    }
    out
}

struct Heights {
    scale: Scale,
    levels: Vec<f64>,
}
impl Heights {
    fn new(c: &Chart) -> Self {
        let bounds = c
            .series
            .iter()
            .flat_map(|s| s.values.iter().flatten())
            .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], v| {
                [lo.min(*v), hi.max(*v)]
            });
        let scale = Scale::new(bounds, &c.y_axis, false);
        let [lo, hi] = scale.ends();
        let ticks = scale
            .ticks()
            .filter(|v| *v > lo && *v < hi)
            .collect::<Vec<_>>();
        let step = (ticks.len() + 1).div_ceil(c.palette.len());
        let mut levels = vec![lo];
        levels.extend(ticks.into_iter().skip(step - 1).step_by(step));
        levels.push(hi);
        Self { scale, levels }
    }
}
fn samples(len: usize, capacity: usize) -> Vec<usize> {
    let intervals = (len - 1).min(capacity);
    (0..=intervals).map(|i| i * (len - 1) / intervals).collect()
}
impl Plot<'_> {
    pub(super) fn surface_legend(&self) -> Vec<(String, u32, bool)> {
        let c = self.data;
        let levels = Heights::new(c).levels;
        let label = |v| fmt(v, &c.y_axis.format, false);
        levels
            .windows(2)
            .enumerate()
            .map(|(i, h)| {
                (
                    format!("{} – {}", label(h[0]), label(h[1])),
                    c.palette_color(i),
                    c.wireframe,
                )
            })
            .collect()
    }

    pub(super) fn surface(&mut self, area: Box2) {
        let c = self.data;
        let (nx, ny) = (c.points(), c.series.len());
        if nx < 2 || ny < 2 {
            return;
        }
        let Heights { scale, levels } = Heights::new(c);
        let fs = self.size;
        let mut plot = area;
        self.axis_title(area, &c.x_axis.title, false);
        self.axis_title(area, &c.y_axis.title, true);
        if !c.x_axis.title.is_empty() {
            plot.b -= fs * 2.;
        }
        if !c.y_axis.title.is_empty() {
            plot.l += fs * 1.95;
        }
        let measure_max = |text: &str| measure(text, fs) + fs * 0.65;
        let labels = levels
            .iter()
            .map(|&v| fmt(v, &c.y_axis.format, false))
            .collect::<Vec<_>>();
        let gutter = if c.contour || c.y_axis.hidden {
            fs * 0.6
        } else {
            labels
                .iter()
                .map(|s| measure_max(s))
                .fold(0., f32::max)
                .min(area.width() * 0.22)
        };
        let names = c
            .series
            .iter()
            .map(|s| measure_max(&s.name))
            .fold(0., f32::max)
            .min(area.width() * 0.24);
        plot.l += gutter;
        plot.r -= names.max(fs);
        plot.t += fs;
        if !c.x_axis.hidden {
            plot.b -= 2.1 * fs;
        }
        if plot.width() < 2. || plot.height() < 2. {
            return;
        }
        let depth = if c.contour {
            [0., plot.height()]
        } else {
            [plot.width() * 0.22, plot.height() * 0.29]
        };
        let at = |[x, y, z]: Vertex| -> [f32; 2] {
            [
                plot.l + x * (plot.width() - depth[0]) + y * depth[0],
                plot.b - z * (plot.height() - depth[1]) - y * depth[1],
            ]
        };
        let u = |i| {
            let frac = i as f32 / (nx - 1) as f32;
            if c.x_axis.reversed { 1. - frac } else { frac }
        };
        let v = |j| j as f32 / (ny - 1) as f32;
        if !c.contour {
            for (&num, label) in levels.iter().zip(labels) {
                let h = scale.at(num);
                let p = at([0., 0., h]);
                if c.y_axis.grid {
                    let corner = at([0., 1., h]);
                    self.stroke(p, corner, self.grid, 0.75);
                    self.stroke(corner, at([1., 1., h]), self.grid, 0.75);
                }
                if !c.y_axis.hidden {
                    self.label(
                        [p[0] - gutter, p[1] - fs * 0.8, gutter - fs * 0.48, fs * 1.6],
                        &label,
                        Align::Right,
                        fs,
                        self.ink,
                    );
                }
            }
        }
        if !c.x_axis.hidden {
            let w = (0..nx)
                .map(|i| measure_max(&c.label(i)))
                .fold(0., f32::max)
                .min(area.width() * 0.28);
            let step = (w * (nx - 1) as f32 / (plot.width() - depth[0]))
                .ceil()
                .max(1.) as usize;
            for i in (0..nx).step_by(step) {
                let x = at([u(i), 0., 0.])[0].clamp(area.l + 0.5 * w, area.r - 0.5 * w);
                self.centered([x, plot.b + fs * 1.2], &c.label(i), w, fs, self.ink);
            }
        }
        let skip = (fs * 1.48 * (ny - 1) as f32 / depth[1]).ceil().max(1.) as usize;
        for j in (0..ny).step_by(skip) {
            let [x, y] = at([1., v(j), 0.]);
            self.label(
                [x + fs * 0.5, y - fs * 0.8, names, fs * 1.6],
                &c.series[j].name,
                Align::Left,
                fs,
                self.ink,
            );
        }
        let floor = [[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]];
        if let Some(s) = path(
            floor.map(at).to_vec(),
            c.plot_fill,
            Some(rule(self.grid, 0.65)),
            true,
        ) {
            self.objects.push(s);
        }
        let bands = levels
            .windows(2)
            .enumerate()
            .map(|(i, h)| {
                let (a, b) = (scale.at(h[0]), scale.at(h[1]));
                (a.min(b), a.max(b), c.palette_color(i))
            })
            .collect::<Vec<_>>();
        let point = |i: usize, j: usize| -> Option<Vertex> {
            let value = c.series[j]
                .values
                .get(i)
                .copied()
                .flatten()
                .or_else(|| (c.blanks == "zero").then_some(0.))?;
            Some([u(i), v(j), scale.at(value)])
        };
        let ys = samples(ny, 44);
        let xs = samples(nx, (1600 / (ys.len() - 1)).min(256));
        let edge = blend(self.ink, c.background.unwrap_or(0xffffff), 0.26);
        // Back to front, then right to left relative to the viewer.
        for row in ys.windows(2).rev() {
            for col in xs.windows(2).rev() {
                let (i, k) = if c.x_axis.reversed {
                    (nx - 1 - col[0], nx - 1 - col[1])
                } else {
                    (col[0], col[1])
                };
                let (j, l) = (row[0], row[1]);
                let vertices = [point(i, j), point(k, j), point(k, l), point(i, l)];
                for ids in [[0, 2, 3], [0, 1, 2]] {
                    let [Some(a), Some(b), Some(d)] = ids.map(|i| vertices[i]) else {
                        continue;
                    };
                    let high = a[2].max(b[2]).max(d[2]);
                    let low = a[2].min(b[2]).min(d[2]);
                    for &(left, right, color) in &bands {
                        if high < left || low >= right && right < 1. || right <= left {
                            continue;
                        }
                        let facet = clip(&clip(&[a, b, d], left, true), right, false);
                        if facet.len() < 3 {
                            continue;
                        }
                        if c.wireframe {
                            if c.contour {
                                let mut crosses =
                                    facet.iter().filter(|p| p[2] == left).copied().map(at);
                                if let (Some(a), Some(b)) = (crosses.next(), crosses.next()) {
                                    self.stroke(a, b, color, 1.2);
                                }
                            }
                        } else if let Some(s) = path(
                            facet.into_iter().map(at).collect(),
                            Some(color),
                            Some(rule(color, 0.35)),
                            true,
                        ) {
                            self.objects.push(s);
                        }
                    }
                }
                if !c.contour
                    && let [Some(a), Some(b), Some(d), Some(e)] = vertices
                    && let Some(s) = path(
                        [a, b, d, e].map(at).to_vec(),
                        None,
                        Some(rule(edge, if c.wireframe { 1.1 } else { 0.5 })),
                        true,
                    )
                {
                    self.objects.push(s);
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn band_boundary_interpolates_and_handles_flat_triangles() {
        let t = [[0., 0., 0.], [1., 0., 1.], [1., 1., 1.]];
        let top = clip(&t, 0.5, true);
        assert_eq!(top.len(), 4);
        assert!(top.contains(&[0.5, 0., 0.5]) && top.contains(&[0.5, 0.5, 0.5]));
        assert!(clip(&[[0., 0., 0.]; 3], 0.5, true).is_empty());
        assert!(clip(&[], 1., false).is_empty());
        assert_eq!(samples(10000, 2), [0, 4999, 9999]);
    }
}
