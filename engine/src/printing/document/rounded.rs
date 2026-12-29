//! Shared by the Markdown table frame and Mermaid rectangles. Use explicit
//! radii in layout units so the PDF backends agree on pills and small corners.
use super::{Writer, slides};
use crate::office::slides::{Contour, Outline, Shape};
use std::{f32::consts::FRAC_PI_2, sync::Arc};

pub(super) fn outline(out: &mut Writer, rect: [f32; 4], radius: f32, color: u32, width: f32) {
    let mut frame = Shape::textbox(0., 0., 1., 1., "");
    frame.fill = None;
    Arc::make_mut(&mut frame.design).outline = Some(Outline {
        color,
        width,
        alpha: 1.,
        dashed: false,
        start_arrow: false,
        end_arrow: false,
    });
    corners(&mut frame, [rect[2], rect[3]], radius, radius);
    slides::vector(out, &frame, rect, 1.);
}

pub(super) fn corners(shape: &mut Shape, [w, h]: [f32; 2], top: f32, bottom: f32) {
    if w <= 0. || h <= 0. || top.max(bottom) <= 0. {
        return;
    }
    let limit = w.min(h) * 0.5;
    let (t, b) = (top.min(limit), bottom.min(limit));
    let mut vertices = Vec::with_capacity(36);
    for (i, (x, y, radius)) in [(t, t, t), (w - t, t, t), (w - b, h - b, b), (b, h - b, b)]
        .into_iter()
        .enumerate()
    {
        if radius == 0. {
            vertices.push([x / w, y / h]);
            continue;
        }
        for step in 0..=8 {
            let (sin, cos) = ((2. + i as f32 + step as f32 / 8.) * FRAC_PI_2).sin_cos();
            vertices.push([(x + cos * radius) / w, (y + sin * radius) / h]);
        }
    }
    Arc::make_mut(&mut shape.design).contours.push(Contour {
        vertices,
        closed: true,
        fill: true,
        stroke: true,
    });
}
