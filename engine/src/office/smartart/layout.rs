//! Layout in typographic points. No host-specific frame, font, or UI state.
use super::*;
use std::f32::consts::{FRAC_PI_2, TAU};
type Rect = [f32; 4];
type Point = [f32; 2];

#[derive(Clone, Debug, PartialEq)]
pub enum Geometry {
    Box,
    Ellipse,
    /// Local vertices, scaled to the unit rectangle.
    Path {
        points: Vec<Point>,
        closed: bool,
    },
}
#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    pub bounds: Rect,
    pub geometry: Geometry,
    pub node: Option<usize>,
    pub picture: Option<usize>,
    pub left_align: bool,
    pub fill: Option<u32>,
    pub alpha: f32,
    pub stroke: Option<(u32, f32)>,
    pub text_color: u32,
    pub font_size: f32,
    pub inset: [f32; 2],
}
#[derive(Clone, Debug, PartialEq)]
pub struct Drawing {
    pub size: [f32; 2],
    pub elements: Vec<Element>,
}
mod grouped;
mod templates;
pub(super) fn ink(fill: u32) -> u32 {
    let y = 299 * (fill >> 16) + 587 * ((fill >> 8) & 255) + 114 * (fill & 255);
    if y < 151000 { 0xffffff } else { 0x122437 }
}
struct Canvas<'a> {
    model: &'a SmartArt,
    size: [f32; 2],
    elements: Vec<Element>,
}
impl Canvas<'_> {
    fn card(&mut self, i: usize, [x, y, w, h]: Rect, geometry: Geometry, alpha: f32) {
        let fill = self.model.color(i);
        let mut inset = [(0.045 * w).clamp(0., 7.), (0.035 * h).clamp(0., 4.)];
        match geometry {
            Geometry::Ellipse => inset = [w * 0.125, h * 0.12],
            Geometry::Path { .. } => inset = [w * 0.115, h * 0.04],
            _ => {}
        }
        let font_size = self
            .model
            .font_size
            .min((h - 2. * inset[1]) * 0.66)
            .min(w * 0.36)
            .max(1.);
        self.elements.push(Element {
            bounds: [x, y, w.max(0.01), h.max(0.01)],
            geometry,
            node: Some(i),
            picture: None,
            left_align: false,
            fill: Some(fill),
            alpha,
            stroke: None,
            text_color: if alpha < 0.7 { 0x102438 } else { ink(fill) },
            font_size,
            inset,
        });
    }
    fn connector(&mut self, points: Vec<Point>, fill: Option<u32>, stroke: Option<(u32, f32)>) {
        let mut min = points[0];
        let mut max = min;
        for p in &points {
            for a in 0..2 {
                min[a] = min[a].min(p[a]);
                max[a] = max[a].max(p[a]);
            }
        }
        let [x, y] = min;
        let (w, h) = ((max[0] - x).max(0.01), (max[1] - y).max(0.01));
        let points = points
            .into_iter()
            .map(|[a, b]| [(a - x) / w, (b - y) / h])
            .collect();
        self.elements.push(Element {
            bounds: [x, y, w, h],
            geometry: Geometry::Path {
                points,
                closed: fill.is_some(),
            },
            node: None,
            picture: None,
            left_align: false,
            fill,
            alpha: 1.,
            stroke,
            text_color: 0,
            font_size: 0.,
            inset: [0.; 2],
        });
    }
    fn arrow(&mut self, from: Point, to: Point, r: f32, color: u32) {
        let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
        let len = dx.hypot(dy);
        if len < 0.01 {
            return;
        }
        let (x, y) = (dx / len, dy / len);
        let r = r.min(len * 0.37);
        let point = |along: f32, wide: f32| {
            [
                from[0] + along * x - wide * y,
                from[1] + along * y + wide * x,
            ]
        };
        let k = len - r * 1.45;
        self.connector(
            vec![
                point(0., -r * 0.4),
                point(k, -r * 0.4),
                point(k, -r),
                to,
                point(k, r),
                point(k, r * 0.4),
                point(0., r * 0.4),
            ],
            Some(color),
            None,
        );
    }
    fn flow(&mut self, vertical: bool, chevrons: bool) {
        let [w, h] = self.size;
        let n = self.model.nodes.len();
        let step = if vertical { h } else { w } / n as f32;
        let gap = if n == 1 {
            0.
        } else if chevrons {
            step * 0.035
        } else {
            (step * 0.18).min(36.)
        };
        let wide = step - gap;
        let cross = if vertical {
            w.min(h * 1.15)
        } else {
            h.min((step * 0.95).max(h * 0.31))
        };
        for i in 0..n {
            let x = step * i as f32 + gap * 0.5;
            let b = if vertical {
                [(w - cross) / 2., x, cross, wide]
            } else {
                [x, (h - cross) / 2., wide, cross]
            };
            if chevrons {
                let mut vertices = vec![[0., 0.], [0.85, 0.], [1., 0.5], [0.85, 1.], [0., 1.]];
                if i > 0 {
                    vertices.push([0.15, 0.5]);
                }
                self.card(
                    i,
                    [b[0] * 0.97, b[1], b[2] * 1.045, b[3]],
                    Geometry::Path {
                        points: vertices,
                        closed: true,
                    },
                    1.,
                );
            } else {
                self.card(i, b, Geometry::Box, 1.);
                if i + 1 < n {
                    let p = x + wide;
                    let a = p + gap * 0.12;
                    let b = p + gap * 0.88;
                    let (from, to) = if vertical {
                        ([w / 2., a], [w / 2., b])
                    } else {
                        ([a, h / 2.], [b, h / 2.])
                    };
                    self.arrow(from, to, gap * 0.31, 0x8195a9);
                }
            }
        }
    }
    fn grid(&mut self, list: bool) {
        let [w, h] = self.size;
        let n = self.model.nodes.len();
        let cols = if list {
            1
        } else {
            (n as f32).sqrt().ceil() as usize
        };
        let rows = n.div_ceil(cols);
        let (cw, rh) = (w / cols as f32, h / rows as f32);
        let gap = (cw.min(rh) * 0.09).min(10.);
        let deepest = self.model.nodes.iter().map(|n| n.level).max().unwrap_or(0);
        for (i, n) in self.model.nodes.iter().enumerate() {
            let offset = if list {
                (cw * 0.055).min(cw * 0.52 / deepest.max(1) as f32) * n.level as f32
            } else {
                0.
            };
            let left = cw * (i % cols) as f32 + gap / 2. + offset;
            let top = rh * (i / cols) as f32 + gap / 2.;
            self.card(
                i,
                [left, top, cw - gap - offset, rh - gap],
                Geometry::Box,
                1.,
            );
        }
    }
    fn pyramid(&mut self) {
        let [w, h] = self.size;
        let n = self.model.nodes.len();
        let height = h / n as f32;
        for i in 0..n {
            let step = w * 0.8 / n as f32;
            let wide = w * 0.2 + step * (i + 1) as f32;
            let cut = step / 2. / wide;
            let points = vec![[cut, 0.], [1. - cut, 0.], [1., 1.], [0., 1.]];
            self.card(
                i,
                [(w - wide) / 2., i as f32 * height, wide, height * 0.966],
                Geometry::Path {
                    points,
                    closed: true,
                },
                1.,
            );
        }
    }
    fn circle(&mut self, radial: bool, venn: bool) {
        let [w, h] = self.size;
        let n = self.model.nodes.len();
        if n == 1 {
            self.card(
                0,
                [w * 0.2, h * 0.05, w * 0.6, h * 0.9],
                Geometry::Ellipse,
                1.,
            );
            return;
        }
        let start = usize::from(radial);
        let count = n - start;
        let arc = TAU / count as f32;
        let space = if count <= 2 { 1. } else { (arc * 0.5).sin() };
        let ratio = if venn {
            0.68
        } else {
            (space / (space + 1.6)).min(if radial { 0.30 } else { 0.38 })
        };
        let a = w * ratio;
        let b = (a * 1.05).min(h * ratio);
        let mut rects = vec![];
        let center = [w / 2., h / 2.];
        for i in 0..count {
            let angle = if count == 2 {
                i as f32 * arc
            } else {
                i as f32 * arc - FRAC_PI_2
            };
            let x = center[0] + (w - a) * 0.5 * angle.cos();
            let y = center[1] + (h - b) * 0.5 * angle.sin();
            rects.push([x, y]);
        }
        if !venn {
            for (i, &p) in rects.iter().enumerate() {
                let q = if radial {
                    center
                } else {
                    rects[(i + 1) % count]
                };
                let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
                let dist = (dx / a).hypot(dy / b);
                if dist <= 1.01 {
                    continue;
                }
                let t = (0.54 / dist).min(0.49);
                let from = [p[0] + dx * t, p[1] + dy * t];
                let to = [q[0] - dx * t, q[1] - dy * t];
                if radial {
                    self.connector(vec![from, to], None, Some((0x94aabd, 2.0)));
                } else {
                    self.arrow(from, to, (a.min(b) * 0.095).min(10.), 0x88a1b7);
                }
            }
        }
        if radial {
            self.card(0, [(w - a) / 2., (h - b) / 2., a, b], Geometry::Ellipse, 1.);
        }
        if venn {
            // Paint all translucent shapes before any text so a following
            // circle cannot tint or mask an earlier node's label.
            for (j, &[x, y]) in rects.iter().enumerate() {
                self.panel(
                    [x - a / 2., y - b / 2., a, b],
                    Geometry::Ellipse,
                    Some(self.model.color(j)),
                    None,
                );
                self.elements.last_mut().unwrap().alpha = 0.52;
            }
        }
        for (i, [x, y]) in rects.into_iter().enumerate() {
            if venn {
                let x = center[0] + (x - center[0]) * 1.32;
                let y = center[1] + (y - center[1]) * 1.32;
                self.label(
                    i,
                    [x - a * 0.21, y - b * 0.14, a * 0.42, b * 0.28],
                    0xffffff,
                    false,
                );
                continue;
            }
            self.card(
                i + start,
                [x - a / 2., y - b / 2., a, b],
                Geometry::Ellipse,
                1.,
            );
        }
    }
    fn tree(&mut self, horizontal: bool) {
        let [w, h] = self.size;
        let (across, down) = if horizontal { (h, w) } else { (w, h) };
        let nodes = &self.model.nodes;
        let n = nodes.len();
        let levels = nodes.iter().map(|n| n.level).max().unwrap_or(0) + 1;
        let mut children = vec![vec![]; n + 1];
        let mut parents = vec![n; levels + 1];
        let mut ancestor = vec![n; n];
        for (i, node) in nodes.iter().enumerate() {
            let p = parents[node.level];
            ancestor[i] = p;
            children[p].push(i);
            parents[node.level + 1] = i;
        }
        let mut leaves = vec![1; n];
        for i in (0..n).rev() {
            leaves[i] = children[i].iter().map(|&c| leaves[c]).sum::<usize>().max(1);
        }
        let total = children[n].iter().map(|&i| leaves[i]).sum::<usize>();
        // Assistant nodes occupy their own band between a manager and
        // the regular reports. Align equal depths across multiple roots.
        let mut assistant_band = vec![false; levels];
        for node in nodes {
            if node.assistant && node.level > 0 {
                assistant_band[node.level] = true;
            }
        }
        let mut bands = vec![0; levels];
        for i in 1..levels {
            bands[i] = bands[i - 1] + 1 + usize::from(assistant_band[i]);
        }
        let column = across / total as f32;
        let row = down / (bands[levels - 1] + 1) as f32;
        let mut left = vec![0.; n + 1];
        let mut centers = vec![[0., 0.]; n];
        let mut boxes = Vec::new();
        let orient = |a, b| if horizontal { [b, a] } else { [a, b] };
        for i in 0..n {
            let p = ancestor[i];
            let span = leaves[i] as f32 * column;
            left[i] = left[p];
            left[p] += span;
            let x = left[i] + span * 0.5;
            let level = nodes[i].level;
            let assistant = nodes[i].assistant && level > 0;
            let band = bands[level] - usize::from(assistant);
            let y = (band as f32 + 0.5) * row;
            centers[i] = [x, y];
            let width = (span * 0.90).min((column * 1.4).max(across * 0.28));
            let height = row * 0.66;
            if p != n {
                let [px, py] = centers[p];
                let baseline = if assistant { y } else { y - row * 0.5 };
                self.connector(
                    vec![
                        orient(px, py),
                        orient(px, baseline),
                        orient(x, baseline),
                        orient(x, y),
                    ],
                    None,
                    Some((0x829db3, 1.5)),
                );
            }
            let [x, y] = orient(x - width / 2., y - height / 2.);
            let [bw, bh] = orient(width, height);
            boxes.push([x, y, bw, bh]);
        }
        for (i, b) in boxes.into_iter().enumerate() {
            self.card(i, b, Geometry::Box, 1.);
        }
    }
}
pub(super) fn drawing(model: &SmartArt, size: [f32; 2]) -> Drawing {
    use SmartLayout::*;
    let mut c = Canvas {
        model,
        size,
        elements: Vec::new(),
    };
    if let Some(color) = model.background {
        c.panel([0., 0., size[0], size[1]], Geometry::Box, Some(color), None);
    }
    match model.layout {
        Blocks | BlockList | Columns | Cards | PictureStrip | Increasing => c.grouped(),
        BoxList | PictureBlocks | PictureCaption | AccentProcess => c.illustrated(),
        LevelHierarchy | BlockHierarchy => c.levels(),
        Continuous => c.continuous(),
        TableList => c.table_list(),
        CycleMatrix => c.quadrants(),
        Bidirectional | Inward => c.wheel(),
        List => c.grid(true),
        Matrix => c.grid(false),
        Pyramid => c.pyramid(),
        Process => c.flow(false, false),
        VerticalProcess => c.flow(true, false),
        Chevron => c.flow(false, true),
        Cycle => c.circle(false, false),
        Venn => c.circle(false, true),
        Radial => c.circle(true, false),
        Hierarchy => c.tree(false),
        HorizontalTree => c.tree(true),
    }
    if model.reverse {
        let axis = usize::from(matches!(
            model.layout,
            List | Pyramid
                | VerticalProcess
                | PictureStrip
                | BlockList
                | BoxList
                | PictureBlocks
                | LevelHierarchy
        ));
        // Reverse the groups, retaining left-aligned bullet order within
        // each label. A vertical layout reverses its row order instead.
        for el in &mut c.elements {
            el.bounds[axis] = size[axis] - el.bounds[axis] - el.bounds[axis + 2];
            if let Geometry::Path { points, .. } = &mut el.geometry {
                for p in points {
                    p[axis] = 1. - p[axis];
                }
            }
        }
    }
    Drawing {
        size,
        elements: c.elements,
    }
}
