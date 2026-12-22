use super::*;
use animation::State;
use qingban::office::slides::{Outline, Paint};
use std::hash::{DefaultHasher, Hash, Hasher};

/// A normalized object box. Reflection happens in the shape's axes before
/// rotation. A reflected ancestor reverses the child's angle.
#[derive(Clone, Copy)]
pub(super) struct Box2 {
    pub rect: Rect,
    pub angle: f32,
    pub flip_x: bool,
    pub flip_y: bool,
}
impl Box2 {
    pub fn new(rect: Rect) -> Self {
        Self {
            rect,
            angle: 0.,
            flip_x: false,
            flip_y: false,
        }
    }
    pub fn point(self, [x, y]: [f32; 2]) -> Location {
        let d = vec2(
            if self.flip_x { 0.5 - x } else { x - 0.5 },
            if self.flip_y { 0.5 - y } else { y - 0.5 },
        ) * self.rect.size();
        let (sin, cos) = self.angle.to_radians().sin_cos();
        self.rect.center() + vec2(d.x * cos - d.y * sin, d.y * cos + d.x * sin)
    }
    pub fn local(self, p: Location) -> [f32; 2] {
        let v = p - self.rect.center();
        let (sin, cos) = self.angle.to_radians().sin_cos();
        let x = (v.x * cos + v.y * sin) / self.rect.width().max(0.01);
        let y = (v.y * cos - v.x * sin) / self.rect.height().max(0.01);
        [
            if self.flip_x { 0.5 - x } else { 0.5 + x },
            if self.flip_y { 0.5 - y } else { 0.5 + y },
        ]
    }
    pub fn child(self, obj: &Object, space: [f32; 4], fx: State, page: Rect) -> Self {
        let [x, y, w, h] = space;
        let center = self.point([(obj.x + obj.w / 2. - x) / w, (obj.y + obj.h / 2. - y) / h]);
        let size = vec2(obj.w / w, obj.h / h) * self.rect.size();
        let r = Rect::from_center_size(center, size);
        let sign = if self.flip_x ^ self.flip_y { -1. } else { 1. };
        Self {
            rect: fx.bounds(r, page),
            angle: self.angle + sign * (obj.design.rotation + fx.rotation),
            flip_x: self.flip_x ^ obj.design.flip_x,
            flip_y: self.flip_y ^ obj.design.flip_y,
        }
    }
}
fn gradient(ui: &Pane, v: &mut View, r: Rect, paint: &Paint) {
    let mut hash = DefaultHasher::new();
    let angle = paint.direction(r.width(), r.height());
    let aspect = r.width() / r.height();
    (
        angle.to_bits(),
        aspect.to_bits(),
        paint.radial,
        paint.focus.map(f32::to_bits),
    )
        .hash(&mut hash);
    for s in &paint.stops {
        (s.at.to_bits(), s.color, s.alpha.to_bits()).hash(&mut hash);
    }
    let id = hash.finish() | (1 << 63);
    if let Some(pic) = v.cache.cached_picture((id, 0), ui.ctx().frame_id(), || {
        let (dimensions, rgba) = paint.rgba(r.width(), r.height());
        Some(PictureHandle::from_rgba(dimensions, rgba))
    }) {
        ui.painter().image(&pic, r)
    }
}
fn pattern(ui: &Pane, v: &mut View, obj: &Object, g: Box2, scale: f32, paint: &Paint) {
    let bounds = g.envelope();
    if !ui.is_rect_visible(bounds) {
        return;
    }
    let size = [g.rect.width() / scale, g.rect.height() / scale];
    let mut hash = DefaultHasher::new();
    (
        paint.pattern,
        size.map(f32::to_bits),
        g.angle.to_bits(),
        g.flip_x,
        g.flip_y,
        obj.geom as u8,
        &obj.design.preset,
    )
        .hash(&mut hash);
    for c in &paint.stops {
        (c.color, c.alpha.to_bits()).hash(&mut hash);
    }
    for c in obj.design.contours.iter().filter(|c| c.fill) {
        c.vertices.len().hash(&mut hash);
        for p in &c.vertices {
            p.map(f32::to_bits).hash(&mut hash);
        }
    }
    let key = (hash.finish() | (1 << 63), 3);
    if let Some(pic) = v.cache.cached_picture(key, ui.ctx().frame_id(), || {
        let (dims, rgba) = obj.pattern_rgba(size, g.angle, [g.flip_x, g.flip_y])?;
        Some(PictureHandle::from_rgba(dims, rgba))
    }) {
        ui.painter().image(&pic, bounds);
    }
}
fn line_with_arrows(p: &Brush, g: Box2, preset: &str, o: Option<Outline>, stroke: Stroke) {
    let mut points = connector(preset).to_vec();
    for pair in points.windows(2) {
        let a = g.point(pair[0]);
        let b = g.point(pair[1]);
        if o.is_some_and(|v| v.dashed) {
            let len = (b.x - a.x).hypot(b.y - a.y);
            let n = (len / (stroke.width * 6.).max(4.)).ceil().clamp(1., 128.) as usize;
            for i in 0..n {
                let l = i as f32 / n as f32;
                p.line_segment(
                    [a + (b - a) * l, a + (b - a) * (l + 0.6 / n as f32)],
                    stroke,
                )
            }
        } else {
            p.line_segment([a, b], stroke)
        }
    }
    let Some(o) = o else { return };
    for enabled in [o.start_arrow, o.end_arrow] {
        if enabled {
            let at = g.point(points[0]);
            let d = at - g.point(points[1]);
            let length = d.x.hypot(d.y).max(0.01);
            let stem = d * ((stroke.width * 4.).clamp(3., 32.) / length);
            let wing = vec2(-stem.y, stem.x) * 0.4;
            p.add(Primitive::convex_polygon(
                vec![at, at - stem + wing, at - stem - wing],
                stroke.color,
                Stroke::NONE,
            ));
        }
        points.reverse();
    }
}
pub(super) fn draw(ui: &Pane, v: &mut View, obj: &Object, mut g: Box2, scale: f32, fx: State) {
    let d = &obj.design;
    if obj.fill.is_none() && d.outline.is_none() {
        return;
    }
    let r = g.rect;
    let paint = d.paint.as_ref();
    let mut fill = obj.fill.map_or(CLEAR, |c| {
        rgb(fx.tint(c, false)).fade(paint.map_or(1., |p| p.sample(0.5).alpha))
    });
    let stroke = d.outline.map_or(Stroke::NONE, |o| {
        Stroke::new(
            (o.width * scale).clamp(0.33, 512.),
            rgb(o.color).fade(o.alpha),
        )
    });
    let p = ui.painter();
    let k = d.preset.as_str();
    if obj.geom == Geometry::Line {
        let st = if stroke.width > 0. {
            stroke
        } else {
            Stroke::new(scale.max(0.5), fill)
        };
        line_with_arrows(p, g, k, d.outline, st);
        return;
    }
    if let Some(paint) = paint
        && paint.pattern.is_some()
        && obj.fill.is_some()
    {
        pattern(ui, v, obj, g, scale, paint);
        fill = CLEAR;
    }
    if !d.contours.is_empty() {
        for path in &d.contours {
            let points = path.vertices.iter().map(|v| g.point(*v)).collect();
            p.add(Primitive::Path {
                points,
                closed: path.closed,
                fill: if path.fill { fill } else { CLEAR },
                stroke: if path.stroke { stroke } else { Stroke::NONE },
            });
        }
    } else if obj.geom == Geometry::Ellipse {
        let mut shape = Primitive::ellipse(r.center(), r.size() * 0.5, fill);
        if let Primitive::Path {
            stroke: st, points, ..
        } = &mut shape
        {
            *st = stroke;
            if g.angle.abs() > 0.01 {
                for pt in points {
                    let d = (*pt - r.min) / r.size();
                    *pt = g.point([d.x, d.y]);
                }
            }
        }
        p.add(shape)
    } else if matches!(
        k,
        "" | "rect" | "roundRect" | "round1Rect" | "round2SameRect" | "actionButtonBlank"
    ) && g.angle.abs() < 0.01
    {
        if let Some(paint) = paint
            && paint.pattern.is_none()
            && paint.stops.len() > 1
        {
            gradient(ui, v, r, paint);
            fill = CLEAR;
        }
        let radius = if k.starts_with("round") {
            0.16 * r.width().min(r.height())
        } else {
            0.
        };
        p.rect(r, radius, fill, stroke, StrokeKind::Inside);
    } else {
        if k == "leftArrow" {
            g.flip_x = !g.flip_x
        }
        if k == "downArrow" {
            g.flip_y = !g.flip_y
        }
        let points = qingban::office::slides::preset_vertices(k)
            .iter()
            .map(|pt| g.point(*pt))
            .collect();
        p.add(Primitive::convex_polygon(points, fill, stroke))
    }
}

impl Box2 {
    pub fn envelope(self) -> Rect {
        let (sn, cs) = self.angle.to_radians().sin_cos();
        let size = self.rect.size();
        Rect::from_center_size(
            self.rect.center(),
            size * cs.abs() + vec2(size.y, size.x) * sn.abs(),
        )
    }
    /// Invert the same reflection/rotation as point() before testing a
    /// silhouette. Thin connectors retain a four-pixel pointing tolerance.
    pub fn contains(
        self,
        geom: Geometry,
        d: &qingban::office::slides::Design,
        p: Location,
    ) -> bool {
        let q = p - self.rect.center();
        let (sn, cs) = self.angle.to_radians().sin_cos();
        let x = (q.x * cs + q.y * sn) * if self.flip_x { -1. } else { 1. };
        let y = (-q.x * sn + q.y * cs) * if self.flip_y { -1. } else { 1. };
        let [w, h] = [self.rect.width().max(0.001), self.rect.height().max(0.001)];
        let (u, v) = (x / w + 0.5, y / h + 0.5);
        let key = d.preset.as_str();
        if geom == Geometry::Line {
            let nearest = |[a, b]: [f32; 2], [c, e]: [f32; 2]| {
                let (dx, dy) = ((c - a) * w, (e - b) * h);
                let (x, y) = ((u - a) * w, (v - b) * h);
                let t = ((x * dx + y * dy) / (dx * dx + dy * dy).max(0.00001)).clamp(0., 1.);
                (x - t * dx).hypot(y - t * dy) <= 4.
            };
            return connector(key)
                .windows(2)
                .any(|pair| nearest(pair[0], pair[1]));
        }
        if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
            return false;
        }
        d.group.is_some()
            || (!d.contours.is_empty() && !d.contours.iter().any(|c| c.fill && c.closed))
            || d.fill_contains(geom, [u, v], [w, h])
    }
}

fn connector(preset: &str) -> &'static [[f32; 2]] {
    match preset {
        "bentConnector2" => &[[0., 0.], [1., 0.], [1., 1.]],
        "bentConnector3" | "bentConnector4" | "bentConnector5" => {
            &[[0., 0.], [0.5, 0.], [0.5, 1.], [1., 1.]]
        }
        "lineInv" => &[[0., 1.], [1., 0.]],
        _ => &[[0., 0.], [1., 1.]],
    }
}
