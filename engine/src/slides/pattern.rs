//! DrawingML foreground/background masks. Resolve colors through the theme
//! before tiling, then use slide points rather than nested group coordinates.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Pattern([u16; 16]);

impl Pattern {
    pub(super) fn new(preset: &str) -> Self {
        // A Bayer threshold gives evenly spaced dots, including the inverse
        // tones. Do not interpret an unrecognized name as a solid foreground.
        let percent = preset
            .strip_prefix("pct")
            .and_then(|v| v.parse::<u8>().ok())
            .unwrap_or(50)
            .min(100);
        let ink = |x: usize, y: usize| {
            let up = x + y;
            let down = 16 + x - y;
            let (a, b) = (x % 8, y % 8);
            let hash = (73 * x + 191 * y + 67 * x * y) % 256;
            match preset {
                "horz" => b == 0,
                "vert" => a == 0,
                "ltHorz" => y == 0,
                "ltVert" => x == 0,
                "dkHorz" => b < 3,
                "dkVert" => a < 3,
                "narHorz" => b.is_multiple_of(4),
                "narVert" => a.is_multiple_of(4),
                "dashHorz" => b.is_multiple_of(4) && (x + 4 * (y / 4)) % 8 < 5,
                "dashVert" => a.is_multiple_of(4) && (y + 4 * (x / 4)) % 8 < 5,
                "cross" | "lgGrid" => a == 0 || b == 0,
                "smGrid" => a.is_multiple_of(4) || b.is_multiple_of(4),
                "dotGrid" => a == 0 && b.is_multiple_of(2) || b == 0 && a.is_multiple_of(2),
                "ltUpDiag" => up.is_multiple_of(8),
                "ltDnDiag" => down.is_multiple_of(8),
                "upDiag" => up.is_multiple_of(4),
                "dnDiag" => down.is_multiple_of(4),
                "dkUpDiag" => up % 4 < 2,
                "dkDnDiag" => down % 4 < 2,
                "wdUpDiag" => up % 8 < 4,
                "wdDnDiag" => down % 8 < 4,
                "dashUpDiag" => up.is_multiple_of(8) && down % 16 < 10,
                "dashDnDiag" => down.is_multiple_of(8) && up % 16 < 10,
                "diagCross" | "openDmnd" => up.is_multiple_of(8) || down.is_multiple_of(8),
                "dotDmnd" => {
                    (up.is_multiple_of(8) || down.is_multiple_of(8)) && a.is_multiple_of(2)
                }
                "solidDmnd" => a.abs_diff(4) + b.abs_diff(4) < 4,
                "smCheck" => (x / 2 + y / 2).is_multiple_of(2),
                "lgCheck" => (x / 4 + y / 4).is_multiple_of(2),
                "smConfetti" => hash < 40,
                "lgConfetti" => (x / 2 * 71 + y / 2 * 163 + x / 2 * (y / 2) * 51) % 256 < 69,
                "horzBrick" => b.is_multiple_of(4) || (x + 4 * (y / 4)).is_multiple_of(8),
                "diagBrick" => up.is_multiple_of(8) || (down + 8 * (up / 8)).is_multiple_of(16),
                "plaid" => a < 3 || b < 3 || up.is_multiple_of(4),
                "sphere" => {
                    matches!(a.abs_diff(4).pow(2) + b.abs_diff(4).pow(2), 8..=15)
                        || a > 4 && b > 4 && a + b < 13
                }
                "weave" => down % 8 < 3 && up % 16 < 8 || up % 8 < 3 && down % 16 >= 8,
                "divot" => a.abs_diff(4) <= 1 && b == 5 - a.abs_diff(4),
                "shingle" => b == a.abs_diff(4) / 2 || b == 4 + (4 - a.abs_diff(4)) / 2,
                "wave" => b == [1, 0, 0, 1, 2, 3, 3, 2][a],
                "trellis" => up % 8 < 3 || down % 8 < 3,
                "zigZag" => b == a.abs_diff(4),
                _ => {
                    let rank = (0..4).fold(0, |n, bit| {
                        let u = (x >> bit) & 1;
                        let v = (y >> bit) & 1;
                        4 * n + 2 * (u ^ v) + v
                    });
                    rank * 100 + 50 < percent as usize * 256
                }
            }
        };
        Self(std::array::from_fn(|y| {
            (0..16).fold(0, |bits, x| bits | (u16::from(ink(x, y)) << x))
        }))
    }

    pub(super) fn coverage(self) -> f32 {
        self.0.iter().map(|r| r.count_ones()).sum::<u32>() as f32 / 256.
    }

    pub(super) fn raster(
        self,
        paint: &Paint,
        size: [f32; 2],
        shape: Option<&Shape>,
        angle: f32,
        flip: [bool; 2],
    ) -> ([usize; 2], Vec<u8>) {
        let [w, h] = size.map(|n| n.clamp(0.001, 1_000_000.));
        let (sn, cs) = angle.to_radians().sin_cos();
        let width = cs.abs() * w + sn.abs() * h;
        let height = cs.abs() * h + sn.abs() * w;
        // Cap both memory and point-in-contour work, including for files with
        // huge off-canvas objects. The tile itself is independent of zoom.
        let edges = shape.map_or(0, |o| {
            o.design
                .contours
                .iter()
                .map(|c| c.vertices.len())
                .sum::<usize>()
        });
        let budget = 1_600_000. / (edges.div_ceil(8).max(1) as f32);
        let scale = (8.0_f32 / 3.)
            .min(2048. / width.max(height))
            .min((budget / (width * height)).sqrt());
        let dims = [width, height].map(|v| (v * scale).round().clamp(1., 2048.) as usize);
        let [nx, ny] = dims;
        let colors = [paint.stops[0], *paint.stops.last().unwrap()].map(|c| {
            let [_, r, g, b] = c.color.to_be_bytes();
            [r, g, b, (c.alpha * 255.).round() as u8]
        });
        let mut pixels = vec![0; nx * ny * 4];
        let [sx, sy] = flip.map(|b| if b { -1. } else { 1. });
        for (y, row) in pixels.chunks_exact_mut(nx * 4).enumerate() {
            let dy = ((y as f32 + 0.5) / ny as f32 - 0.5) * height;
            for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
                let dx = ((x as f32 + 0.5) / nx as f32 - 0.5) * width;
                let u = sx * (dx * cs + dy * sn) + w * 0.5;
                let v = sy * (dy * cs - dx * sn) + h * 0.5;
                if u < 0.
                    || v < 0.
                    || u >= w
                    || v >= h
                    || shape
                        .is_some_and(|o| !o.design.fill_contains(o.geom, [u / w, v / h], [w, h]))
                {
                    continue;
                }
                let ix = (u / 0.75) as usize % 16;
                let iy = (v / 0.75) as usize % 16;
                pixel.copy_from_slice(&colors[((self.0[iy] >> ix) & 1) as usize]);
            }
        }
        (dims, pixels)
    }
}

impl Shape {
    pub fn pattern_rgba(
        &self,
        size: [f32; 2],
        angle: f32,
        flip: [bool; 2],
    ) -> Option<([usize; 2], Vec<u8>)> {
        let paint = self.design.paint.as_ref()?;
        let pattern = paint.pattern?;
        Some(pattern.raster(paint, size, Some(self), angle, flip))
    }
}
impl Design {
    pub fn fill_contains(
        &self,
        geom: Geometry,
        [mut u, mut v]: [f32; 2],
        [w, h]: [f32; 2],
    ) -> bool {
        if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
            return false;
        }
        if !self.contours.is_empty() {
            return self
                .contours
                .iter()
                .any(|c| c.fill && inside_polygon(&c.vertices, [u, v]));
        }
        if geom == Geometry::Ellipse {
            return (u - 0.5).hypot(v - 0.5) <= 0.5;
        }
        let preset = self.preset.as_str();
        if preset.starts_with("round") {
            let radius = 0.16 * w.min(h);
            let x = (radius - u.min(1. - u) * w).max(0.);
            let y = (radius - v.min(1. - v) * h).max(0.);
            return x * x + y * y <= radius * radius;
        }
        match preset {
            "" | "rect" => return true,
            "leftArrow" => u = 1. - u,
            "downArrow" => v = 1. - v,
            _ => {}
        }
        inside_polygon(preset_vertices(preset), [u, v])
    }
}
