use super::{Border, BorderStyle, Borders};
use std::collections::BTreeMap;

/// Accumulate only explicit rules for one viewport or printed page. Paint
/// after the fills so the next cell cannot cover half of a thick line.
#[derive(Default)]
pub struct BorderLines {
    // Orientation, fixed coordinate, endpoints. Quantize subpixel differences
    // between the right edge of one cell and the left edge of the next.
    edges: BTreeMap<(bool, i32, i32, i32), Border>,
}

impl BorderLines {
    pub fn add(&mut self, [x, y, w, h]: [f32; 4], b: Borders) {
        let q = |v: f32| (v * 64.).round() as i32;
        let mut edge = |vertical, at, start, end, line: Option<Border>| {
            if let Some(line) = line {
                self.edges
                    .entry((vertical, q(at), q(start), q(end)))
                    .and_modify(|old| {
                        if line.style >= old.style {
                            *old = line
                        }
                    })
                    .or_insert(line);
            }
        };
        edge(true, x, y, y + h, b.left);
        edge(true, x + w, y, y + h, b.right);
        edge(false, y, x, x + w, b.top);
        edge(false, y + h, x, x + w, b.bottom);
    }

    /// Emit filled rectangles for both GPUI and PDF. Clip before splitting
    /// dashed strokes, even when a merge spans thousands of offscreen columns.
    pub fn paint(&self, clip: [f32; 4], unit: f32, mut fill: impl FnMut([f32; 4], u32)) {
        use BorderStyle::*;
        let unit = unit.max(0.25);
        for (&(vertical, at, start, end), line) in &self.edges {
            let [x, y, w, h] = clip;
            let (low, high) = if vertical { (y, y + h) } else { (x, x + w) };
            let pos = at as f32 / 64.;
            let origin = start as f32 / 64.;
            let from = origin.max(low);
            let to = (end as f32 / 64.).min(high);
            if from >= to {
                continue;
            }
            let width = match line.style {
                Hair => 0.5,
                Medium | MediumDashed | MediumDashDot | MediumDashDotDot | SlantDashDot => 2.,
                Thick => 3.,
                _ => 1.,
            } * unit;
            let mut draw = |a: f32, b: f32, offset: f32| {
                let p = pos + offset - width * 0.5;
                let rect = if vertical {
                    [p, a, width, b - a]
                } else {
                    [a, p, b - a, width]
                };
                fill(rect, line.color);
            };
            let pattern: &[f32] = match line.style {
                Double => {
                    draw(from, to, -unit);
                    draw(from, to, unit);
                    continue;
                }
                Dotted => &[1., 2.],
                Dashed | MediumDashed => &[5., 3.],
                DashDot | MediumDashDot | SlantDashDot => &[5., 2., 1., 2.],
                DashDotDot | MediumDashDotDot => &[5., 2., 1., 2., 1., 2.],
                _ => {
                    draw(from, to, 0.);
                    continue;
                }
            };
            let period = pattern.iter().sum::<f32>() * unit;
            let mut a = from - (from - origin).rem_euclid(period);
            while a < to {
                for pair in pattern.chunks_exact(2) {
                    let b = a + pair[0] * unit;
                    if b > from && a < to {
                        draw(a.max(from), b.min(to), 0.);
                    }
                    a = b + pair[1] * unit;
                }
            }
        }
    }
}
