//! Native PDF paths keep table borders, plot markers, wedges and diagram
//! connectors in vector form on Windows as well as in print preview.
use super::*;
use crate::office::slides::{Anchor, RichText, preset_vertices};
pub(super) fn picture(out: &mut Writer, _: &Shape, bytes: &[u8], r: [f32; 4]) {
    out.picture(bytes, r);
}
pub(super) fn geometry(out: &mut Writer, o: &Shape, r: [f32; 4], scale: f32) {
    let d = &o.design;
    if o.fill.is_none() && d.outline.is_none() {
        return;
    }
    let fill = if o.fill.is_some() && !pattern_fill(out, o, r, scale) {
        o.fill
            .map(|color| (color, d.paint.as_ref().map_or(1., |p| p.sample(0.5).alpha)))
    } else {
        None
    };
    let line = d
        .outline
        .map(|l| (l.color, l.width * scale, l.alpha, l.dashed));
    if !d.contours.is_empty() {
        for p in &d.contours {
            out.vector(
                r,
                &p.vertices,
                p.closed,
                fill.filter(|_| p.fill),
                line.filter(|_| p.stroke),
            );
        }
    } else if o.geom == Geometry::Line {
        let v: &[[f32; 2]] = match d.preset.as_str() {
            "lineInv" => &[[0., 1.], [1., 0.]],
            "bentConnector2" => &[[0., 0.], [1., 0.], [1., 1.]],
            "bentConnector3" | "bentConnector4" | "bentConnector5" => {
                &[[0., 0.], [0.5, 0.], [0.5, 1.], [1., 1.]]
            }
            _ => &[[0., 0.], [1., 1.]],
        };
        out.vector(
            r,
            v,
            false,
            None,
            line.or_else(|| fill.map(|(rgb, a)| (rgb, scale, a, false))),
        );
    } else if o.geom == Geometry::Ellipse {
        let circle: [_; 64] = std::array::from_fn(|i| {
            let (s, c) = (i as f32 * std::f32::consts::TAU / 64.).sin_cos();
            [0.5 + c * 0.5, 0.5 + s * 0.5]
        });
        out.vector(r, &circle, true, fill, line);
    } else {
        let k = if o.geom == Geometry::Triangle {
            "triangle"
        } else {
            &d.preset
        };
        out.vector(r, preset_vertices(k), true, fill, line);
    }
}
pub(super) fn rich(out: &mut Writer, o: &Shape, body: &RichText, r: [f32; 4], s: f32) {
    let mut blocks = vec![];
    let mut y = 0.;
    for (i, p) in body.paragraphs.iter().enumerate() {
        let mut st = p.runs.first().map_or(o.style, |run| run.style);
        st.size = (s * st.size).max(1.);
        st.align = p.align;
        let pad = (p.left + p.indent) * s;
        let width = (r[2] - pad - p.right * s).max(1.);
        let mut label = p.bullet.as_ref().map_or(String::new(), |b| format!("{b} "));
        for span in &p.runs {
            label.push_str(&span.display(o.text.get(span.range.clone()).unwrap_or_default()));
        }
        if i != 0 {
            y += p.before * s;
        }
        let h = out
            .text(&label, [0., 0., width, r[3]], st, false)
            .max(st.size);
        blocks.push((label, st, [r[0] + pad, r[1] + y, width, h]));
        y += h + p.after * s;
    }
    let shift = match body.anchor {
        Anchor::Top => 0.,
        Anchor::Center => (r[3] - y) * 0.5,
        Anchor::Bottom => r[3] - y,
    };
    for (label, style, mut pos) in blocks {
        pos[1] += shift;
        out.text(&label, pos, style, true);
    }
}
