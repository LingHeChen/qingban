//! Translate the validated scene to the existing GPUI display list. Flatten
//! curves in view space so pinch zoom stays sharp without rasterizing charts.
use super::*;

fn ink(c: mc::Color) -> Ink {
    Ink::fixed(u32::from_be_bytes([c.r, c.g, c.b, c.a]))
}
fn style(paint: &mc::Paint, z: f32) -> (Ink, Stroke) {
    let fill = paint.fill.map_or(CLEAR, |c| ink(c).fade(paint.opacity));
    let stroke = paint.stroke.as_ref().map_or(Stroke::NONE, |s| {
        Stroke::new(s.width * z, ink(s.color).fade(paint.opacity))
    });
    (fill, stroke)
}

pub(super) fn paint(ui: &Pane, origin: Location, chart: &Figure, find: &search::Find) {
    let z = chart.scale;
    let p = ui
        .painter()
        .with_clip_rect(Rect::from_min_size(origin, chart.size).expand(2.));
    let bounds = chart.scene.bounds;
    let offset = origin - vec2(bounds.x, bounds.y) * z;
    let point = |a: mc::Point| offset + vec2(a.x, a.y) * z;
    let rect =
        |a: mc::Rect| Rect::from_min_size(offset + vec2(a.x, a.y) * z, vec2(a.width, a.height) * z);
    for e in &chart.scene.elements {
        if !ui.clip_rect().intersects(rect(e.bounds).expand(1.)) {
            continue;
        }
        match &e.primitive {
            mc::Primitive::Rect(a) => {
                let (fill, border) = style(&a.paint, z);
                p.rect(
                    rect(a.rect),
                    a.corner_radius * z,
                    fill,
                    border,
                    StrokeKind::Middle,
                );
            }
            mc::Primitive::Ellipse(a) => {
                let r = rect(a.rect);
                let (fill, border) = style(&a.paint, z);
                let mut shape = Primitive::ellipse(r.center(), r.size() * 0.5, fill);
                if let Primitive::Path { stroke, .. } = &mut shape {
                    *stroke = border
                }
                p.add(shape);
            }
            mc::Primitive::Path(path) => {
                let (fill, stroke) = style(&path.paint, z);
                let dash = path
                    .paint
                    .stroke
                    .as_ref()
                    .map(|s| s.dash_array.as_slice())
                    .unwrap_or_default();
                charts::contours(path, z, |vertices, closed| {
                    let mut points: Vec<_> = vertices.iter().copied().map(point).collect();
                    if !dash.is_empty() && stroke.width > 0. {
                        if fill.visible() {
                            p.add(Primitive::convex_polygon(
                                points.clone(),
                                fill,
                                Stroke::NONE,
                            ));
                        }
                        if closed {
                            points.push(points[0]);
                        }
                        dashed(&p, &points, stroke, dash, z, ui.clip_rect());
                    } else {
                        p.add(Primitive::Path {
                            points,
                            closed,
                            fill,
                            stroke,
                        });
                    }
                });
            }
            mc::Primitive::Text(a) => {
                for line in &a.lines {
                    let style = line.style(&a.style);
                    let matched = find.matches(&line.text);
                    let g = run(
                        ui,
                        &line.text,
                        &style,
                        z,
                        if matched { INK } else { ink(a.color) },
                    );
                    let c = point(line.baseline)
                        + vec2(
                            line.metrics.advance_width,
                            line.metrics.descent - line.metrics.ascent,
                        ) * (z * 0.5);
                    let rect = Rect::from_center_size(c, g.size());
                    if matched {
                        p.rect_filled(rect, 2, MATCH);
                    }
                    p.paragraph(rect.min, g);
                }
            }
        }
    }
}

// Preserve the dash phase across bends and tessellated curves, especially
// lifelines, return messages and optional transitions.
fn dashed(p: &Brush, points: &[Location], stroke: Stroke, dash: &[f32], z: f32, clip: Rect) {
    let segment = |i: usize| (dash[i % dash.len()] * z).max(1.);
    let mut index = 0usize;
    let mut left = segment(0);
    for pair in points.windows(2) {
        let d = pair[1] - pair[0];
        let length = d.x.hypot(d.y);
        if length < 0.01 || !length.is_finite() {
            continue;
        }
        let mut at = 0.;
        while at < length {
            let next = (at + left).min(length);
            if next <= at {
                break;
            }
            if index.is_multiple_of(2) {
                let a = pair[0] + d * (at / length);
                let b = pair[0] + d * (next / length);
                if Rect::from_min_max(
                    pos2(a.x.min(b.x), a.y.min(b.y)),
                    pos2(a.x.max(b.x), a.y.max(b.y)),
                )
                .expand(stroke.width)
                .intersects(clip)
                {
                    p.line_segment([a, b], stroke);
                }
            }
            left -= next - at;
            if left < 0.01 {
                index += 1;
                left = segment(index);
            }
            at = next;
        }
    }
}
