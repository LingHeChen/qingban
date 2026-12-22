//! Compound SmartArt layouts. A group is one top-level data point and
//! its descendants. Layout may add decorations but never duplicates labels.
use super::*;
use SmartLayout::*;

pub(super) fn lighten(rgb: u32, amount: f32) -> u32 {
    [0, 8, 16]
        .into_iter()
        .map(|s| {
            let v = ((rgb >> s) & 255) as f32;
            ((v + (255. - v) * amount).round() as u32) << s
        })
        .sum()
}
pub(super) fn rounded([_, _, w, h]: Rect) -> Geometry {
    let r = w.min(h) * 0.115;
    let (u, v) = (r / w.max(0.01), r / h.max(0.01));
    let mut points = Vec::new();
    for (i, x, y) in [
        (0, 1. - u, 1. - v),
        (1, u, 1. - v),
        (2, u, v),
        (3, 1. - u, v),
    ] {
        for j in 0..=5 {
            let angle = FRAC_PI_2 * (i as f32 + j as f32 / 5.);
            points.push([x + u * angle.cos(), y + v * angle.sin()]);
        }
    }
    Geometry::Path {
        points,
        closed: true,
    }
}

impl Canvas<'_> {
    pub(super) fn panel(
        &mut self,
        bounds: Rect,
        geometry: Geometry,
        fill: Option<u32>,
        stroke: Option<(u32, f32)>,
    ) {
        self.elements.push(Element {
            bounds,
            geometry,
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
    pub(super) fn roots(&self) -> Vec<Range<usize>> {
        let mut groups = vec![];
        let mut from = 0;
        for (i, n) in self.model.nodes.iter().enumerate().skip(1) {
            if n.level == 0 {
                groups.push(from..i);
                from = i;
            }
        }
        groups.push(from..self.model.nodes.len());
        groups
    }
    pub(super) fn label(&mut self, i: usize, bounds: Rect, background: u32, left: bool) {
        self.card(i, bounds, Geometry::Box, 1.);
        let e = self.elements.last_mut().unwrap();
        e.fill = None;
        e.text_color = ink(background);
        e.left_align = left;
    }
    pub(super) fn items(&mut self, sub: Range<usize>, [x, y, w, h]: Rect, bg: u32) {
        if sub.is_empty() {
            return;
        }
        let step = h / sub.len() as f32;
        for (row, j) in sub.enumerate() {
            let dx = (0.055 * w) * (self.model.nodes[j].level.saturating_sub(1).min(8) as f32);
            let y = y + row as f32 * step;
            let r = (step * 0.085).min(w * 0.02).min(2.2);
            let color = self.model.nodes[j].color.unwrap_or_else(|| ink(bg));
            let reversed = self.model.reverse
                && !matches!(
                    self.model.layout,
                    BlockList | PictureStrip | BoxList | PictureBlocks
                );
            let marker = if reversed {
                x + w - dx - r * 2.
            } else {
                x + dx
            };
            self.panel(
                [marker, y + step * 0.5 - r, r * 2., r * 2.],
                Geometry::Ellipse,
                Some(color),
                None,
            );
            let left = if reversed { x } else { x + dx + r * 3. };
            self.label(j, [left, y, w - dx - r * 3., step], bg, true);
        }
    }
    // The Office horizontal table list has one heading, a row of parallel
    // columns, and a decorative base. Keep deeper nodes in their column.
    pub(super) fn table_list(&mut self) {
        let [w, h] = self.size;
        let nodes = &self.model.nodes;
        if nodes.len() == 1 {
            self.card(0, [0., 0., w, h], Geometry::Box, 1.);
            return;
        }
        let mut starts = vec![1];
        starts.extend((2..nodes.len()).filter(|&i| nodes[i].level <= 1));
        starts.push(nodes.len());
        let cw = w / (starts.len() - 1) as f32;
        let gap = (cw.min(h) * 0.015).min(1.35);
        let mut head = self.model.color(0);
        if nodes[0].color.is_none() {
            head = [0, 8, 16]
                .into_iter()
                .map(|n| (((head >> n) & 255) * 9 / 10) << n)
                .sum();
        }
        self.card(0, [0., 0., w, h * 0.30 - gap * 0.5], Geometry::Box, 1.);
        let title = self.elements.last_mut().unwrap();
        title.fill = Some(head);
        title.text_color = ink(head);
        for (col, group) in starts.windows(2).enumerate() {
            let (i, end) = (group[0], group[1]);
            let x = col as f32 * cw + if col > 0 { gap * 0.5 } else { 0. };
            let right = (col + 1) as f32 * cw
                - if col + 2 < starts.len() {
                    gap * 0.5
                } else {
                    0.
                };
            let bounds = [x, h * 0.3 + gap * 0.5, right - x, h * 0.63 - gap];
            if i + 1 == end {
                self.card(i, bounds, Geometry::Box, 1.);
            } else {
                let color = self.model.color(i);
                self.panel(bounds, Geometry::Box, Some(color), None);
                self.label(i, [x, bounds[1], right - x, h * 0.21], color, false);
                self.items(
                    i + 1..end,
                    [x + cw * 0.065, h * 0.51, cw * 0.87, h * 0.39],
                    color,
                );
            }
        }
        self.panel(
            [0., h * 0.93 + gap * 0.5, w, h * 0.07 - gap * 0.5],
            Geometry::Box,
            Some(head),
            None,
        );
    }
    pub(super) fn picture_panel(&mut self, i: usize, [x, y, w, h]: Rect, bg: u32) {
        let mut r = [x, y, w, h];
        if let Some(pic) = self.model.nodes[i].picture() {
            let f = (w / pic.width).min(h / pic.height);
            r[2] = pic.width * f;
            r[3] = pic.height * f;
            r[0] += (w - r[2]) / 2.;
            r[1] += (h - r[3]) / 2.;
            self.panel(r, Geometry::Box, None, None);
            self.elements.last_mut().unwrap().picture = Some(i);
        } else {
            self.panel(r, rounded(r), Some(bg), None);
        }
    }
    pub(super) fn grouped(&mut self) {
        let roots = self.roots();
        let [w, h] = self.size;
        let n = roots.len();
        let kind = self.model.layout;
        let cols = match kind {
            PictureStrip | BlockList => 1,
            Blocks | Cards => ((n as f32 * w / h * 0.68).sqrt().round() as usize).clamp(1, n),
            _ => n,
        };
        let rows = n.div_ceil(cols);
        let mut cw = w / cols as f32;
        let mut rh = h / rows as f32;
        if kind == Blocks {
            cw = cw.min(rh / 0.6);
            rh = rh.min(cw * 0.6);
        }
        let gap = (cw.min(rh)
            * if kind == Cards {
                0.17
            } else if kind == Blocks {
                0.12
            } else {
                0.085
            })
        .min(20.);
        for (index, group) in roots.into_iter().enumerate() {
            let i = group.start;
            let sub = i + 1..group.end;
            let count = (n - index / cols * cols).min(cols);
            let x = (index % cols) as f32 * cw + (w - cw * count as f32) * 0.5 + gap * 0.5;
            let y = (index / cols) as f32 * rh + (h - rh * rows as f32) * 0.5 + gap * 0.5;
            let (a, b) = (cw - gap, rh - gap);
            let color = self.model.color(i);
            let pale = lighten(color, 0.78);
            let r = [x, y, a, b];
            match kind {
                Blocks => {
                    self.panel(r, Geometry::Box, Some(color), None);
                    if sub.is_empty() {
                        self.label(i, r, color, false);
                    } else {
                        let t = b * 0.86 / (sub.len() + 1) as f32;
                        self.label(i, [x, y + b * 0.07, a, t], color, true);
                        self.items(
                            sub,
                            [x + a * 0.08, y + b * 0.07 + t, a * 0.88, b * 0.86 - t],
                            color,
                        );
                    }
                }
                BlockList => {
                    let left = a * 0.36;
                    let head = [x, y, left, b];
                    if !sub.is_empty() {
                        let body = [x + left * 0.72, y + 0.08 * b, a - left * 0.72, b * 0.84];
                        self.panel(body, rounded(body), Some(pale), None);
                        self.items(
                            sub,
                            [
                                x + left + a * 0.035,
                                y + b * 0.12,
                                a - left - a * 0.06,
                                b * 0.76,
                            ],
                            pale,
                        );
                    }
                    self.card(i, head, rounded(head), 1.);
                }
                Columns | Cards => {
                    let footer = kind == Cards;
                    let t = b * if footer {
                        0.27
                    } else if sub.is_empty() {
                        1.
                    } else {
                        0.38
                    };
                    if !sub.is_empty() || footer {
                        let bg = if footer { 0xffffff } else { pale };
                        self.panel(
                            r,
                            if footer { rounded(r) } else { Geometry::Box },
                            Some(bg),
                            footer.then_some((color, 0.75)),
                        );
                        self.items(
                            sub,
                            [
                                x + a * 0.065,
                                y + b * 0.05 + if footer { 0. } else { t },
                                a * 0.88,
                                b * 0.9 - t,
                            ],
                            bg,
                        );
                    }
                    let top = if footer { y + b - t } else { y };
                    if footer {
                        let d = (t * 1.15).min(a * 0.24);
                        self.panel([x, top, a, t], Geometry::Box, Some(color), None);
                        self.label(i, [x, top, a - d * 0.85, t], color, false);
                        self.panel(
                            [x + a - d * 0.96, top + (t - d) / 2., d, d],
                            Geometry::Ellipse,
                            Some(pale),
                            None,
                        );
                    } else {
                        self.card(i, [x, top, a, t], Geometry::Box, 1.);
                    }
                }
                PictureStrip => {
                    let left = a * 0.28;
                    let body = [x + left * 0.46, y + b * 0.09, a - left * 0.46, b * 0.84];
                    self.panel(body, Geometry::Box, Some(0xffffff), Some((color, 1.)));
                    self.picture_panel(i, [x, y, left, b], pale);
                    let lead = if sub.is_empty() { b * 0.82 } else { b * 0.32 };
                    self.label(i, [x + left, y + b * 0.1, a - left, lead], 0xffffff, true);
                    self.items(
                        sub,
                        [
                            x + left + a * 0.04,
                            y + b * 0.1 + lead,
                            a - left - a * 0.06,
                            b * 0.78 - lead,
                        ],
                        0xffffff,
                    );
                }
                Increasing => {
                    let high = h / (n + 3) as f32;
                    let top = y + high * index as f32;
                    let tip = (cw * 0.22).min(high * 0.45);
                    self.panel(
                        [x, top, a, b - high * index as f32],
                        Geometry::Box,
                        Some(0xffffff),
                        Some((color, 1.)),
                    );
                    self.connector(
                        vec![
                            [x, top],
                            [w - tip, top],
                            [w, top + high * 0.66],
                            [w - tip, top + high * 1.32],
                            [x, top + high * 1.32],
                        ],
                        Some(color),
                        Some((0xffffff, 0.7)),
                    );
                    self.label(i, [x, top, a - tip, high], color, true);
                    self.items(
                        sub,
                        [
                            x + a * 0.08,
                            top + high * 1.42,
                            a * 0.88,
                            (b - high * (index as f32 + 1.6)).max(0.01),
                        ],
                        0xffffff,
                    );
                }
                _ => unreachable!(),
            }
        }
    }
    pub(super) fn continuous(&mut self) {
        let [w, h] = self.size;
        let n = self.model.nodes.len();
        let step = w / n as f32;
        let height = h.min(step * 2.75);
        let tip = (height * 0.38).min(w * 0.28);
        let color = lighten(self.model.color(0), 0.7);
        let y = h / 2.;
        self.connector(
            vec![
                [0., y - height * 0.26],
                [w - tip, y - height * 0.26],
                [w - tip, y - height * 0.5],
                [w, y],
                [w - tip, y + height * 0.5],
                [w - tip, y + height * 0.26],
                [0., y + height * 0.26],
            ],
            Some(color),
            None,
        );
        for i in 0..n {
            let r = [
                step * (i as f32 + 0.06),
                y - height * 0.19,
                step * 0.88,
                height * 0.38,
            ];
            self.card(i, r, rounded(r), 1.);
        }
    }
    pub(super) fn quadrants(&mut self) {
        let roots = self.roots();
        if roots.len() != 4 {
            self.circle(false, false);
            return;
        }
        let [w, h] = self.size;
        let (cx, cy) = (w / 2., h / 2.);
        let r = (w * 0.30).min(h * 0.43);
        for (k, group) in roots.iter().enumerate() {
            let right = matches!(k, 1 | 2);
            let bottom = k > 1;
            let color = self.model.color(group.start);
            let bx = if right { w * 0.62 } else { 0. };
            let by = if bottom { h * 0.67 } else { 0. };
            let b = [bx, by, w * 0.38, h * 0.33];
            self.panel(b, rounded(b), Some(0xffffff), Some((color, 1.1)));
            let width = (cx - r - 0.025 * w).min(w * 0.31);
            self.items(
                group.start + 1..group.end,
                [
                    if right {
                        w - width - w * 0.015
                    } else {
                        w * 0.03
                    },
                    by + h * 0.025,
                    width - w * 0.015,
                    h * 0.28,
                ],
                0xffffff,
            );
        }
        for (k, group) in roots.into_iter().enumerate() {
            let start = (k as f32 - 2.) * FRAC_PI_2;
            let color = self.model.color(group.start);
            let mut wedge = vec![[cx, cy]];
            for j in 0..=28 {
                let t = start + FRAC_PI_2 * (j as f32 / 28.);
                wedge.push([cx + r * t.cos(), cy + r * t.sin()]);
            }
            self.connector(wedge, Some(color), Some((0xffffff, 1.2)));
            let x = if matches!(k, 1 | 2) {
                cx + 0.07 * r
            } else {
                cx - 0.77 * r
            };
            let y = if k > 1 { cy + 0.14 * r } else { cy - 0.64 * r };
            self.label(group.start, [x, y, r * 0.70, r * 0.5], color, false);
            let mut curve = Vec::new();
            for j in 0..=10 {
                let t = start + FRAC_PI_2 * j as f32 / 10.;
                curve.push([cx + r * 0.18 * t.cos(), cy + r * 0.18 * t.sin()]);
            }
            self.connector(curve, None, Some((0xffffff, (r * 0.035).min(3.))));
            let t = start + FRAC_PI_2;
            let end = [cx + r * 0.18 * t.cos(), cy + r * 0.18 * t.sin()];
            self.connector(
                vec![
                    [end[0] + r * 0.08 * t.sin(), end[1] - r * 0.08 * t.cos()],
                    [end[0] - r * 0.04 * t.cos(), end[1] - r * 0.04 * t.sin()],
                    [end[0] + r * 0.04 * t.cos(), end[1] + r * 0.04 * t.sin()],
                ],
                Some(0xffffff),
                None,
            );
        }
    }
    pub(super) fn wheel(&mut self) {
        let [w, h] = self.size;
        let n = self.model.nodes.len();
        let step = TAU / n as f32;
        if self.model.layout == Inward {
            let r = w.min(h) * 0.5;
            let depth = if n < 2 { r * 1.62 } else { r * 0.54 };
            let half = if n < 2 {
                r * 0.68
            } else {
                (r * (step * 0.5).sin() * 0.97).min(depth * 0.84)
            };
            let edge = (r * r - (half * 0.59).powi(2)).sqrt();
            for i in 0..n {
                let angle = i as f32 * step - FRAC_PI_2;
                let (dy, dx) = angle.sin_cos();
                let at = |u: f32, v: f32| [w * 0.5 + dx * u - dy * v, h * 0.5 + dy * u + dx * v];
                let pt = |[u, v]: Point| at(edge - u * depth, half * v);
                let color = self.model.color(i);
                self.connector(
                    [
                        [0., -0.59],
                        [0.49, -0.59],
                        [0.49, -1.],
                        [1., 0.],
                        [0.49, 1.],
                        [0.49, 0.59],
                        [0., 0.59],
                    ]
                    .map(pt)
                    .to_vec(),
                    Some(color),
                    Some((0xffffff, 0.75)),
                );
                let [x, y] = pt([0.32, 0.]);
                let a = half.min(depth * 0.45);
                self.label(
                    i,
                    [x - a * 0.56, y - a * 0.43, a * 1.12, a * 0.86],
                    color,
                    false,
                );
            }
            return;
        }
        let d = if n < 2 {
            w.min(h) * 0.72
        } else {
            (w.min(h) * 0.43).min(w.min(h) * (step / 2.).sin() * 0.58)
        };
        let mut centers = Vec::new();
        for i in 0..n {
            let t = i as f32 * step - FRAC_PI_2;
            let x = w / 2. + if n > 1 { (w - d) * 0.5 * t.cos() } else { 0. };
            let y = h / 2. + if n > 1 { (h - d) * 0.5 * t.sin() } else { 0. };
            let r = [x - d * 0.5, y - d * 0.33, d, d * 0.66];
            self.card(i, r, rounded(r), 1.);
            centers.push([x, y]);
        }
        if n > 1 {
            for i in 0..if n == 2 { 1 } else { n } {
                let [x, y] = centers[i];
                let [a, b] = centers[(i + 1) % n];
                let (dx, dy) = (a - x, b - y);
                let t = (d * 0.53 / dx.abs()).min(d * 0.36 / dy.abs()).min(0.48);
                let mid = [(a + x) * 0.5, (b + y) * 0.5];
                self.arrow(mid, [x + t * dx, y + t * dy], d * 0.085, 0x97aabc);
                self.arrow(mid, [a - t * dx, b - t * dy], d * 0.085, 0x97aabc);
            }
        }
    }
}
