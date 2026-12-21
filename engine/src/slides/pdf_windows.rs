//! The existing Windows PDF writer supports basic geometry, images and
//! selectable text. Reuse it for every layer, with per-paragraph placement.
use super::*;
use crate::office::slides::{Anchor, RichText};
pub(super) struct Guard;
pub(super) fn clip(_: [f32; 4]) -> Guard {
    Guard
}
pub(super) fn transform(_: &Shape, _: [f32; 4]) -> Guard {
    Guard
}
pub(super) fn picture(out: &mut Writer, _: &Shape, bytes: &[u8], r: [f32; 4]) {
    out.picture(bytes, r);
}
pub(super) fn geometry(out: &mut Writer, o: &Shape, r: [f32; 4], scale: f32) {
    let k = match o.geom {
        Geometry::Rect => 0,
        Geometry::Ellipse => 1,
        Geometry::Triangle => 2,
        Geometry::Line => 3,
    };
    if let Some(color) = o.fill
        && !pattern_fill(out, o, r, scale)
    {
        out.geom(k, r, color)
    }
    if let Some(line) = o.design.outline {
        out.geom(if k == 3 { 3 } else { 4 }, r, line.color);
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
