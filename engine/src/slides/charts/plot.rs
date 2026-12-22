//! Chart renderer in slide points. All data coordinates are f64 until they
//! are mapped into a bounded plot rectangle. Text stays searchable in PDF.
use super::*;
use std::f32::consts::{FRAC_PI_2, TAU};
mod cartesian;
mod extended;
mod pie;
mod solids;
mod surface;
use cartesian::Scale;
use solids::Depth;

struct Plot<'a> {
    data: &'a Chart,
    objects: Vec<Shape>,
    size: f32,
    ink: u32,
    grid: u32,
}
type Point = [f32; 2];
#[derive(Clone, Copy)]
struct Box2 {
    l: f32,
    t: f32,
    r: f32,
    b: f32,
}
impl Box2 {
    fn width(self) -> f32 {
        self.r - self.l
    }
    fn height(self) -> f32 {
        self.b - self.t
    }
    fn mid(self) -> Point {
        [(self.l + self.r) * 0.5, (self.t + self.b) * 0.5]
    }
    fn radius(self) -> f32 {
        0.5 * self.width().min(self.height())
    }
    fn shrink(self, x: f32, y: f32) -> Self {
        Self {
            l: self.l + x,
            t: self.t + y,
            r: self.r - x,
            b: self.b - y,
        }
    }
}
fn polar(m: Point, r: f32, angle: f32) -> Point {
    [m[0] + r * angle.cos(), m[1] + r * angle.sin()]
}
fn fmt(x: f64, code: &str, pct: bool) -> String {
    let pct = pct || code.contains('%');
    let v = if pct { x * 100. } else { x };
    let places = code.split_once('.').map(|(_, a)| {
        a.chars()
            .take_while(|c| matches!(c, '0' | '#'))
            .count()
            .min(8)
    });
    let places = places.or_else(|| (code.contains('0') && !code.contains(['E', 'e'])).then_some(0));
    let mut out = if v.abs() < 1e-13 {
        "0".to_string()
    } else if !(0.0001..1e9).contains(&v.abs()) {
        format!("{v:.2e}")
    } else if let Some(places) = places {
        format!("{v:.places$}")
    } else {
        format!("{v:.5}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .into()
    };
    if code.contains("#,##") && !out.contains('e') {
        let end = out.find('.').unwrap_or(out.len());
        let mut i = end;
        while i > 3 + usize::from(out.starts_with('-')) {
            i -= 3;
            out.insert(i, ',');
        }
    }
    if pct {
        out.push('%');
    }
    if let Some(symbol) = code
        .chars()
        .find(|v| matches!(v, '¥' | '￥' | '$' | '€' | '£'))
    {
        out.insert(0, symbol);
    }
    out
}
fn measure(s: &str, size: f32) -> f32 {
    s.chars()
        .map(|c| if c.is_ascii() { 0.56 } else { 1. })
        .sum::<f32>()
        * size
}
fn ink(shape: &mut Shape, color: u32, alpha: f32) {
    shape.fill = Some(color);
    if alpha < 0.999 {
        Arc::make_mut(&mut shape.design).paint = Some(Paint::flat(Stop {
            color,
            alpha,
            at: 0.,
        }));
    }
}
impl Plot<'_> {
    fn label(&mut self, r: [f32; 4], s: &str, align: Align, size: f32, color: u32) {
        if s.is_empty() || r[2] <= 0. || r[3] <= 0. || r.iter().any(|p| !p.is_finite()) {
            return;
        }
        let mut o = block(r, None);
        caption(&mut o, s, size, color, align, &self.data.font);
        self.objects.push(o);
    }
    fn centered(&mut self, [x, y]: Point, text: &str, width: f32, size: f32, color: u32) {
        self.label(
            [x - width / 2., y - size * 0.83, width, size * 1.66],
            text,
            Align::Center,
            size,
            color,
        );
    }
    fn stroke(&mut self, a: Point, b: Point, color: u32, width: f32) {
        if let Some(s) = path(vec![a, b], None, Some(rule(color, width)), false) {
            self.objects.push(s);
        }
    }
    fn dot(&mut self, [x, y]: Point, diam: f32, color: u32, alpha: f32) {
        let mut dot = block([x - diam * 0.5, y - diam * 0.5, diam, diam], Some(color));
        dot.geom = Geometry::Ellipse;
        ink(&mut dot, color, alpha);
        if diam > 7. {
            Arc::make_mut(&mut dot.design).outline = Some(rule(0xffffff, 0.6));
        }
        self.objects.push(dot);
    }
    fn color(&self, s: &ChartSeries, i: usize) -> u32 {
        s.point_colors.get(&i).copied().unwrap_or_else(|| {
            if s.vary {
                self.data.palette_color(i)
            } else {
                s.color
            }
        })
    }
    fn point_label(&self, s: &ChartSeries, i: usize, v: f64, pct: Option<f64>) -> String {
        if let Some(t) = s.point_labels.get(&i) {
            return t.clone();
        }
        self.value_label(s, &self.data.label(i), v, pct)
    }
    fn value_label(&self, s: &ChartSeries, category: &str, v: f64, pct: Option<f64>) -> String {
        let flags = s.labels.unwrap_or(self.data.labels);
        let mut parts = Vec::new();
        if flags.name && !s.name.is_empty() {
            parts.push(s.name.clone());
        }
        if flags.category && !category.is_empty() {
            parts.push(category.to_owned());
        }
        if flags.value {
            parts.push(fmt(v, &s.format, false));
        }
        if flags.percent
            && let Some(f) = pct
        {
            parts.push(fmt(f, "0%", true));
        }
        parts.join(" · ")
    }
    fn legend(&mut self, area: &mut Box2) {
        let pos = self.data.legend;
        if pos == Legend::None {
            return;
        }
        let fs = self.size;
        let list = if self.data.kind == ChartKind::Surface {
            self.surface_legend()
        } else if self.data.kind == ChartKind::Waterfall {
            ["增加", "减少", "汇总"]
                .into_iter()
                .enumerate()
                .map(|(i, s)| (s.to_owned(), self.data.palette_color(i), false))
                .collect()
        } else if self.data.kind.hierarchy() {
            let c = self.data;
            let mut list = Vec::new();
            for s in c.levels.last().unwrap_or(&c.categories) {
                if !s.is_empty() && list.last().is_none_or(|(last, _, _)| last != s) {
                    list.push((s.clone(), c.palette_color(list.len()), false));
                }
            }
            list
        } else if self.data.kind.pie() {
            let s = &self.data.series[0];
            (0..s.values.len())
                .map(|i| (self.data.label(i), self.color(s, i), false))
                .collect::<Vec<_>>()
        } else {
            self.data
                .series
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    (
                        if s.name.is_empty() {
                            format!("系列 {}", i + 1)
                        } else {
                            s.name.clone()
                        },
                        s.color,
                        s.kind == ChartKind::Line,
                    )
                })
                .collect()
        };
        let vertical = matches!(pos, Legend::Left | Legend::Right);
        let mut x;
        let mut y;
        let width = list
            .iter()
            .map(|(n, _, _)| measure(n, fs) + fs * 2.8)
            .fold(0f32, f32::max)
            .min(area.width() * 0.34);
        let mut limit = list.len();
        let mut cols = 1;
        let item_width;
        if vertical {
            limit = limit.min((area.height() / (fs * 1.72)).floor() as usize);
            let w = width.max(fs * 2.5).min(area.width() * 0.36);
            x = if pos == Legend::Left {
                area.l += w;
                area.l - w
            } else {
                area.r -= w;
                area.r
            };
            y = area.mid()[1] - (limit as f32 - 1.) * fs * 0.86;
            item_width = w;
        } else {
            cols = ((area.width() / width.max(1.)).floor() as usize)
                .max(1)
                .min(list.len());
            if cols == 0 {
                return;
            }
            limit = limit.min(2 * cols);
            let height = (limit.div_ceil(cols) as f32 * 1.82 + 0.5) * fs;
            y = if pos == Legend::Top {
                area.t += height;
                area.t - height + fs
            } else {
                area.b -= height;
                area.b + 1.5 * fs
            };
            item_width = width.min(area.width() / cols as f32);
            x = area.mid()[0] - item_width * cols as f32 / 2.;
        }
        let origin = x;
        for (j, (name, col, line)) in list.into_iter().take(limit).enumerate() {
            if j > 0 && j % cols == 0 {
                x = origin;
                y += fs * 1.75;
            }
            let cx = x + fs * 0.88;
            if line {
                self.stroke([cx - fs * 0.6, y], [cx + fs * 0.6, y], col, 1.7);
                self.dot([cx, y], fs * 0.48, col, 1.);
            } else {
                self.objects.push(block(
                    [cx - fs * 0.4, y - fs * 0.4, fs * 0.8, fs * 0.8],
                    Some(col),
                ));
            }
            self.label(
                [x + fs * 1.65, y - fs * 0.8, item_width - fs * 1.9, fs * 1.6],
                &name,
                Align::Left,
                fs,
                self.ink,
            );
            x += item_width;
        }
    }
    fn plot_background(&mut self, area: Box2) {
        let c = self.data;
        if c.plot_fill.is_some() || c.plot_image.is_some() {
            let mut bg = block([area.l, area.t, area.width(), area.height()], c.plot_fill);
            if let Some(img) = &c.plot_image {
                img.apply(&mut bg);
            }
            self.objects.push(bg);
        }
    }
    fn pie(&mut self, area: Box2) {
        self.plot_background(area);
        let c = self.data;
        if let Some(detail) = &c.pie_detail
            && self.split_pie(area, detail)
        {
            return;
        }
        let mid = area.mid();
        let rings = if c.kind == ChartKind::Pie {
            1
        } else {
            c.series.len()
        };
        let outside = c
            .series
            .iter()
            .any(|s| matches!(s.label_pos.as_str(), "outEnd" | "bestFit"));
        let radius = area.radius() * (if outside { 0.78 } else { 0.95 })
            / (1.
                + c.series
                    .iter()
                    .map(|s| s.explosion * 0.01)
                    .fold(0., f32::max));
        let hole = if c.kind == ChartKind::Doughnut {
            radius * c.hole.clamp(10., 90.) / 100.
        } else {
            0.
        };
        let thickness = (radius - hole) / rings as f32;
        let mut text = Vec::new();
        let projection = pie::PieProjection::new(c.view_3d, radius, c.start_angle);
        let mut faces = Vec::new();
        for (j, s) in c.series.iter().take(rings).enumerate() {
            let total = s.values.iter().flatten().map(|v| v.abs()).sum::<f64>();
            if total <= 0. {
                continue;
            }
            let inner = hole + thickness * j as f32;
            let outer = inner + thickness;
            let mut start = projection.start;
            for (i, value) in s.values.iter().enumerate() {
                let Some(v) = *value else {
                    continue;
                };
                let fraction = v.abs() / total;
                if fraction <= 0. {
                    continue;
                }
                let delta = fraction as f32 * TAU;
                let center = start + delta * 0.5;
                let local = polar(mid, radius * s.explosion * 0.01, center);
                let steps = (delta * 25.).ceil().max(2.) as usize;
                let arc =
                    |i: usize, r| projection.at(local, r, start + delta * i as f32 / steps as f32);
                let mut points = (0..=steps).map(|k| arc(k, outer)).collect::<Vec<_>>();
                let col = self.color(s, i);
                projection.wall(&points, col, &mut self.objects);
                if inner > 0. {
                    points.extend((0..=steps).rev().map(|k| arc(k, inner)));
                } else {
                    points.push(projection.at(local, 0., 0.));
                }
                if let Some(sector) = path(
                    points,
                    Some(col),
                    Some(rule(c.background.unwrap_or(0xffffff), 0.85)),
                    true,
                ) {
                    faces.push(sector);
                }
                let label = self.point_label(s, i, v, Some(fraction));
                if !label.is_empty() {
                    let external = outside && j + 1 == rings || delta * outer < self.size * 2.;
                    let r = if external {
                        outer + self.size * 1.15
                    } else if inner > 0. {
                        (inner + outer) * 0.5
                    } else {
                        outer * 0.63
                    };
                    let p = projection.at(local, r, center);
                    let width = (measure(&label, self.size) + self.size).min(area.width() * 0.4);
                    let x = p[0].clamp(area.l + width / 2., area.r - width / 2.);
                    text.push((
                        [x, p[1]],
                        label,
                        width,
                        if external {
                            self.ink
                        } else {
                            tables::contrast(col)
                        },
                    ));
                }
                start += delta;
            }
        }
        self.objects.extend(faces);
        for (p, label, w, col) in text {
            self.centered(p, &label, w, self.size, col);
        }
    }
    fn radar(&mut self, area: Box2) {
        let n = self.data.points();
        let mid = area.mid();
        let fs = self.size;
        let radius = (area.radius() - fs * 2.15).max(1.);
        let angle = |i| i as f32 * TAU / n as f32 - FRAC_PI_2;
        let mut bounds = [0., 0.];
        for v in self
            .data
            .series
            .iter()
            .flat_map(|s| s.values.iter().flatten())
        {
            bounds[0] = f64::min(bounds[0], *v);
            bounds[1] = f64::max(bounds[1], *v);
        }
        let range = Scale::new(bounds, &self.data.y_axis, false);
        let edges = |r: f32| (0..n).map(|i| polar(mid, r, angle(i))).collect();
        for v in range.ticks() {
            let radius = radius * range.at(v);
            if let Some(s) = path(edges(radius), None, Some(rule(self.grid, 0.6)), true) {
                self.objects.push(s);
            }
            if radius > 1. {
                self.label(
                    [
                        mid[0] - fs * 3.4,
                        mid[1] - radius - fs * 0.64,
                        fs * 3.,
                        fs * 1.4,
                    ],
                    &fmt(v, &self.data.y_axis.format, false),
                    Align::Right,
                    fs * 0.8,
                    self.ink,
                );
            }
        }
        for i in 0..n {
            self.stroke(mid, polar(mid, radius, angle(i)), self.grid, 0.6);
            let pt = polar(mid, radius + fs * 1.4, angle(i));
            let label = self.data.label(i);
            let width = (measure(&label, fs) + fs * 0.3).min(area.width() / 3.);
            self.centered(
                [
                    pt[0].clamp(area.l + width * 0.5, area.r - width * 0.5),
                    pt[1],
                ],
                &label,
                width,
                fs,
                self.ink,
            );
        }
        for s in &self.data.series {
            let mut pts = vec![];
            for (i, v) in s.values.iter().enumerate() {
                if let Some(v) = v {
                    pts.push(polar(mid, radius * range.at(*v), angle(i)));
                }
            }
            if let Some(mut line) = path(
                pts.clone(),
                s.filled.then_some(s.color),
                Some(rule(s.color, s.stroke)),
                true,
            ) {
                if s.filled {
                    ink(&mut line, s.color, 0.43);
                }
                self.objects.push(line);
            }
            if s.marker {
                for p in pts {
                    self.dot(p, s.marker_size, s.color, 1.);
                }
            }
        }
    }
}

pub(super) fn draw(chart: &Chart, [w, h]: [f32; 2]) -> Result<Group> {
    ensure!(
        w.is_finite() && h.is_finite() && w > 0. && h > 0.,
        "图表尺寸无效"
    );
    // Very small frames (including local units inside groups) use a logical
    // point space so that tiny extents never produce negative layout ranges.
    let k = (160. / w).max(100. / h).max(1.);
    let (w, h) = ((w * k).min(50000.), (h * k).min(50000.));
    let fs = chart
        .font_size
        .unwrap_or_else(|| (h / 30.).clamp(6., 12.))
        .clamp(4., (w.min(h) / 10.).clamp(5., 48.));
    let mut out = Plot {
        data: chart,
        objects: Vec::new(),
        size: fs,
        ink: chart.ink,
        grid: blend(chart.ink, chart.background.unwrap_or(0xffffff), 0.83),
    };
    if chart.background.is_some() || chart.edge.is_some() || chart.background_image.is_some() {
        let mut bg = block([0., 0., w, h], chart.background);
        if let Some(img) = &chart.background_image {
            img.apply(&mut bg);
        }
        Arc::make_mut(&mut bg.design).outline = chart.edge.map(|(c, w)| rule(c, w));
        out.objects.push(bg);
    }
    let mut area = Box2 {
        l: 0.,
        t: 0.,
        r: w,
        b: h,
    }
    .shrink(fs * 1.05, fs * 0.85);
    if !chart.title.is_empty() {
        let sz = chart.title_size.unwrap_or(fs * 1.42).clamp(4., h * 0.16);
        out.centered(
            [w * 0.5, area.t + sz * 0.82],
            &chart.title,
            area.width(),
            sz,
            out.ink,
        );
        area.t += sz * 1.97;
    }
    if !chart
        .series
        .iter()
        .any(|s| s.values.iter().any(Option::is_some))
    {
        if out.objects.is_empty() {
            out.objects.push(block([0., 0., w, h], None));
        }
        return Ok(Group {
            space: [0., 0., w, h],
            objects: out.objects,
        });
    }
    out.legend(&mut area);
    if area.width() <= fs * 4. || area.height() <= fs * 2. {
        area = Box2 {
            l: fs,
            t: fs * 2.,
            r: w - fs,
            b: h - fs,
        };
    }
    if chart.kind.extended() {
        out.extended(area);
    } else if chart.kind.pie() {
        out.pie(area);
    } else if chart.kind == ChartKind::Radar {
        out.radar(area);
    } else if chart.kind == ChartKind::Surface {
        out.surface(area);
    } else {
        out.cartesian(area);
    }
    Ok(Group {
        space: [0., 0., w, h],
        objects: out.objects,
    })
}
