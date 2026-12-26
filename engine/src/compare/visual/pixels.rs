use super::*;

const TILE: usize = 14;
const CONTRAST: u8 = 14;

fn close(a: &[u8], b: &[u8]) -> bool {
    a[0].abs_diff(b[0]) <= CONTRAST
        && a[1].abs_diff(b[1]) <= CONTRAST
        && a[2].abs_diff(b[2]) <= CONTRAST
}

impl Raster {
    fn at(&self, x: usize, y: usize) -> &[u8] {
        if x >= self.size[0] || y >= self.size[1] {
            return &[255; 4];
        }
        let i = (y * self.size[0] + x) * 4;
        &self.rgba[i..i + 4]
    }
    fn near(&self, x: usize, y: usize, col: &[u8]) -> bool {
        for v in y.saturating_sub(1)..=y + 1 {
            for u in x.saturating_sub(1)..=x + 1 {
                if (u != x || v != y) && close(self.at(u, v), col) {
                    return true;
                }
            }
        }
        false
    }
}

#[derive(Clone, Copy, Default)]
struct Box2 {
    l: usize,
    t: usize,
    r: usize,
    b: usize,
    n: usize,
    ink: [bool; 2],
}
impl Box2 {
    fn extend(&mut self, p: Self) {
        if self.n == 0 {
            *self = p;
            return;
        }
        self.l = self.l.min(p.l);
        self.t = self.t.min(p.t);
        self.r = self.r.max(p.r);
        self.b = self.b.max(p.b);
        self.n += p.n;
        self.ink[0] |= p.ink[0];
        self.ink[1] |= p.ink[1];
    }
    fn point(&mut self, x: usize, y: usize, ink: [bool; 2]) {
        self.extend(Self {
            l: x,
            t: y,
            r: x + 1,
            b: y + 1,
            n: 1,
            ink,
        });
    }
}

pub(super) fn compare(
    images: &[Option<Raster>; 2],
    s: &mut Summary,
    stop: &AtomicBool,
) -> Result<(Vec<u8>, usize)> {
    for (i, img) in images.iter().enumerate() {
        check(stop)?;
        if let Some(img) = img {
            s.layouts[i] = Some(super::layout::measure(img));
        }
    }
    let [Some(a), Some(b)] = images else {
        return Ok((vec![], 1));
    };
    if a.size == b.size && a.rgba == b.rgba {
        return Ok((vec![], 1));
    }
    let w = a.size[0].max(b.size[0]);
    let h = a.size[1].max(b.size[1]);
    let mut mask = vec![0; w * h];
    let (nx, ny) = (w.div_ceil(TILE), h.div_ceil(TILE));
    let mut bins = vec![Box2::default(); nx * ny];
    for y in 0..h {
        if y % 64 == 0 {
            check(stop)?;
        }
        for x in 0..w {
            let first = a.at(x, y);
            let second = b.at(x, y);
            // Ignore small sampling/antialiasing noise in both directions.
            // A disappearing thin line still has no match on the other page.
            if close(first, second) || b.near(x, y, first) && a.near(x, y, second) {
                continue;
            }
            mask[y * w + x] = 1;
            let ink = [first, second].map(|color| color[..3].iter().any(|v| *v < 244));
            bins[(y / TILE) * nx + x / TILE].point(x, y, ink);
        }
    }
    let (sx, sy) = (s.canvas[0] / w as f32, s.canvas[1] / h as f32);
    let mut queue = Vec::new();
    for i in 0..bins.len() {
        if bins[i].n == 0 {
            continue;
        }
        let mut area = std::mem::take(&mut bins[i]);
        queue.push(i);
        while let Some(k) = queue.pop() {
            let (x, y) = (k % nx, k / nx);
            for row in y.saturating_sub(1)..=(y + 1).min(ny - 1) {
                for col in x.saturating_sub(1)..=(x + 1).min(nx - 1) {
                    let j = row * nx + col;
                    if bins[j].n != 0 {
                        queue.push(j);
                        area.extend(std::mem::take(&mut bins[j]));
                    }
                }
            }
        }
        if area.n < 3 {
            continue;
        }
        let rect = [
            area.l as f32 * sx,
            area.t as f32 * sy,
            (area.r - area.l) as f32 * sx,
            (area.b - area.t) as f32 * sy,
        ];
        s.regions.push(Region {
            rect,
            pixels: area.n,
            visible: area.ink,
        });
    }
    // Suppress excessive boxes on noisy scans without hiding any changed ink.
    if s.regions.len() > 120 {
        let mut rows = [Box2::default(); 24];
        for r in &s.regions {
            let [x, y, dx, dy] = r.rect;
            let bin = ((y / s.canvas[1] * 24.) as usize).min(23);
            rows[bin].extend(Box2 {
                l: x as usize,
                t: y as usize,
                r: (x + dx).ceil() as usize,
                b: (y + dy).ceil() as usize,
                n: r.pixels,
                ink: r.visible,
            });
        }
        s.regions = rows
            .iter()
            .filter(|p| p.n > 0)
            .map(|p| Region {
                rect: [
                    p.l as f32,
                    p.t as f32,
                    (p.r - p.l) as f32,
                    (p.b - p.t) as f32,
                ],
                pixels: p.n,
                visible: p.ink,
            })
            .collect();
    }
    s.regions.sort_by(|a, b| {
        a.rect[1]
            .total_cmp(&b.rect[1])
            .then_with(|| a.rect[0].total_cmp(&b.rect[0]))
    });
    Ok((mask, w))
}
