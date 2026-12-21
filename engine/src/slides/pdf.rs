//! RAII wrappers around AppKit's current flipped PDF graphics context.
//! All pointers are borrowed for a single synchronous call on the writer thread.
use super::*;
use crate::office::slides::{Anchor, RichText, Stop, preset_vertices};
use std::ffi::{CString, c_char};

#[repr(C)]
struct PathStyle {
    bounds: [f32; 4],
    focus: [f32; 2],
    angle: f32,
    width: f32,
    alpha: f32,
    stroke: u32,
    flags: i32,
}
#[repr(C)]
struct Text {
    text: *const c_char,
    face: *const c_char,
    marker: *const c_char,
    size: f32,
    alpha: f32,
    leading: f32,
    indent: f32,
    left: f32,
    right: f32,
    marker_size: f32,
    before: f32,
    after: f32,
    flags: i32,
    align: i32,
    color: u32,
    background: u32,
    marker_color: u32,
    tab_interval: f32,
    scale: f32,
    stops: *const f32,
    stop_count: usize,
}
unsafe extern "C" {
    fn qb_slide_push(r: *const f32, angle: f32, options: i32, alpha: f32);
    fn qb_slide_pop();
    fn qb_slide_path(
        p: *const PathStyle,
        points: *const [f32; 2],
        len: usize,
        stops: *const Stop,
        n: usize,
    );
    fn qb_slide_text(r: *const f32, anchor: i32, mode: i32, runs: *const Text, n: usize);
}
pub(super) struct Guard;
impl Drop for Guard {
    fn drop(&mut self) {
        unsafe {
            qb_slide_pop();
        }
    }
}
pub(super) fn clip(r: [f32; 4]) -> Guard {
    unsafe { qb_slide_push(r.as_ptr(), 0., 1, 1.) };
    Guard
}
pub(super) fn transform(o: &Shape, r: [f32; 4]) -> Guard {
    let d = &o.design;
    let flags = i32::from(d.flip_x) * 2 + i32::from(d.flip_y) * 4;
    unsafe { qb_slide_push(r.as_ptr(), d.rotation, flags, 1.) };
    Guard
}
pub(super) fn text_rotation(r: [f32; 4], angle: f32) -> Guard {
    unsafe { qb_slide_push(r.as_ptr(), angle, 0, 1.) };
    Guard
}
pub(super) fn picture(out: &mut Writer, o: &Shape, bytes: &[u8], r: [f32; 4]) {
    let [l, t, bottom_right, b] = o.design.crop;
    let w = r[2] / (1. - l - bottom_right).max(0.001);
    let h = r[3] / (1. - t - b).max(0.001);
    let flags = 1 + if o.geom == Geometry::Ellipse { 16 } else { 0 };
    unsafe { qb_slide_push(r.as_ptr(), 0., flags, o.design.image_alpha.unwrap_or(1.)) };
    let _g = Guard;
    out.picture(bytes, [r[0] - l * w, r[1] - t * h, w, h]);
}
pub(super) fn geometry(out: &mut Writer, o: &Shape, r: [f32; 4], scale: f32) {
    let d = &o.design;
    if o.fill.is_none() && d.outline.is_none() {
        return;
    }
    let flat = [Stop {
        at: 0.,
        color: o.fill.unwrap_or(0),
        alpha: 1.,
    }];
    let stops = d.paint.as_ref().map_or(flat.as_slice(), |p| &p.stops);
    // AppKit's PDF shading ignores per-stop opacity. Only the translucent
    // fill needs a bitmap, leaving outlines and all text as vectors.
    let bitmap = if pattern_fill(out, o, r, scale) {
        true
    } else if o.fill.is_some()
        && d.contours.is_empty()
        && matches!(d.preset.as_str(), "" | "rect")
        && o.geom == Geometry::Rect
        && stops.len() > 1
        && stops.iter().any(|s| s.alpha < 1.)
        && let Some(paint) = &d.paint
    {
        let ([w, h], data) = paint.rgba(r[2], r[3]);
        let mut file = std::io::Cursor::new(Vec::<u8>::new());
        if image::write_buffer_with_format(
            &mut file,
            &data,
            w as u32,
            h as u32,
            image::ColorType::Rgba8,
            image::ImageFormat::Png,
        )
        .is_ok()
        {
            out.picture(file.get_ref(), r);
            true
        } else {
            false
        }
    } else {
        false
    };
    let path = |points: &[[f32; 2]], closed: bool, fill: bool, stroke: bool| {
        let line = d.outline.filter(|_| stroke);
        let spec = PathStyle {
            bounds: r,
            focus: d.paint.as_ref().map_or([0.5; 2], |p| p.focus),
            angle: d.paint.as_ref().map_or(0., |p| p.direction(r[2], r[3])),
            width: line.map_or(if o.geom == Geometry::Line { scale } else { 0. }, |l| {
                l.width * scale
            }),
            alpha: line.map_or(1., |l| l.alpha),
            stroke: line.map_or(flat[0].color, |l| l.color),
            flags: i32::from(closed)
                + 2 * i32::from(o.geom == Geometry::Ellipse)
                + 4 * i32::from(d.preset.starts_with("round"))
                + 8 * i32::from(d.paint.as_ref().is_some_and(|p| p.radial))
                + 16 * i32::from(line.is_some_and(|l| l.dashed)),
        };
        let n = if fill && o.fill.is_some() && !bitmap {
            stops.len()
        } else {
            0
        };
        unsafe {
            qb_slide_path(&spec, points.as_ptr(), points.len(), stops.as_ptr(), n);
        }
    };
    if !d.contours.is_empty() {
        for c in &d.contours {
            path(&c.vertices, c.closed, c.fill, c.stroke);
        }
    } else if o.geom == Geometry::Line {
        let mut points = match d.preset.as_str() {
            "bentConnector2" => vec![[0., 0.], [1., 0.], [1., 1.]],
            "bentConnector3" | "bentConnector4" | "bentConnector5" => {
                vec![[0., 0.], [0.5, 0.], [0.5, 1.], [1., 1.]]
            }
            "lineInv" => vec![[0., 1.], [1., 0.]],
            _ => vec![[0., 0.], [1., 1.]],
        };
        path(&points, false, false, true);
        if let Some(line) = d.outline {
            for enabled in [line.start_arrow, line.end_arrow] {
                if enabled {
                    let [x, y] = points[0];
                    let dx = (x - points[1][0]) * r[2];
                    let dy = (y - points[1][1]) * r[3];
                    let factor = (line.width * scale * 4.).clamp(2., 32.) / dx.hypot(dy).max(0.01);
                    let (a, b) = (dx * factor, dy * factor);
                    let wing = |k: f32| [x - (a + k * b) / r[2], y - (b - k * a) / r[3]];
                    path(&[[x, y], wing(0.4), wing(-0.4)], true, true, false);
                }
                points.reverse();
            }
        }
    } else if o.geom == Geometry::Ellipse || d.preset.starts_with("round") {
        path(&[], true, true, true);
    } else {
        let k = d.preset.as_str();
        let points = preset_vertices(k);
        if matches!(k, "leftArrow" | "downArrow") {
            let reversed = points
                .iter()
                .map(|&[x, y]| {
                    if k == "leftArrow" {
                        [1. - x, y]
                    } else {
                        [x, 1. - y]
                    }
                })
                .collect::<Vec<_>>();
            path(&reversed, true, true, true);
        } else {
            path(points, true, true, true);
        }
    }
}

pub(super) fn rich(_out: &mut Writer, o: &Shape, body: &RichText, r: [f32; 4], s: f32) {
    let mut strings = Vec::new();
    let mut data = Vec::new();
    for (i, p) in body.paragraphs.iter().enumerate() {
        let count = p.runs.len().max(1);
        for j in 0..count {
            let run = p.runs.get(j);
            let st = run.map_or(o.style, |v| v.style);
            let text = run.and_then(|v| o.text.get(v.range.clone())).unwrap_or("");
            let marker = p
                .bullet
                .as_deref()
                .filter(|_| j == 0 && !text.is_empty())
                .and_then(|b| CString::new(b).ok());
            // A DrawingML line break keeps its paragraph spacing and
            // hanging indent. Only the paragraph terminator starts a new one.
            let mut value = run
                .map(|v| v.display(text).replace('\n', "\u{2028}"))
                .unwrap_or_default();
            if j + 1 == count && i + 1 < body.paragraphs.len() {
                value.push('\n');
            }
            let face = run.map_or("", |v| {
                // The default CJK fallback paints arrows but may omit them
                // from the PDF text map. Use a math font for symbol-only runs.
                if v.symbol
                    && value
                        .chars()
                        .all(|c| c.is_whitespace() || matches!(c, '\u{2190}'..='\u{22ff}'))
                {
                    "STIXGeneral-Regular"
                } else if value.chars().any(|c| c as u32 >= 0x2e80) {
                    v.east_asian.as_str()
                } else {
                    v.latin.as_str()
                }
            });
            let font = CString::new(face).unwrap_or_default();
            let string = CString::new(value).unwrap_or_default();
            let background = run.and_then(|v| v.highlight);
            data.push(Text {
                text: string.as_ptr(),
                face: font.as_ptr(),
                marker: marker.as_ref().map_or(std::ptr::null(), |m| m.as_ptr()),
                size: if run.is_some() { st.size } else { p.font_size } * s,
                alpha: run.map_or(1., |v| v.alpha),
                leading: p.font_size * p.line_height * s,
                indent: (p.left + p.indent) * s,
                left: p.left * s,
                right: p.right * s,
                marker_size: p.font_size * p.bullet_scale * s,
                before: if i == 0 { 0. } else { p.before * s },
                after: p.after * s,
                flags: i32::from(st.bold)
                    + 2 * i32::from(st.italic)
                    + 4 * i32::from(st.underline)
                    + 8 * i32::from(run.is_some_and(|v| v.strike))
                    + 16 * i32::from(background.is_some()),
                align: if p.justify {
                    3
                } else {
                    match p.align {
                        Align::Left => 0,
                        Align::Center => 1,
                        Align::Right => 2,
                    }
                },
                color: st.color,
                background: background.unwrap_or(0),
                marker_color: p.bullet_color.unwrap_or(st.color),
                tab_interval: p.tab_interval * s,
                scale: s,
                stops: p.tab_stops.as_ptr(),
                stop_count: p.tab_stops.len(),
            });
            strings.push((string, font, marker));
        }
    }
    let anchor = match body.anchor {
        Anchor::Top => 0,
        Anchor::Center => 1,
        Anchor::Bottom => 2,
    };
    let mode = i32::from(body.wrap) + 2 * i32::from(body.fit) + 4 * i32::from(body.grow);
    unsafe {
        qb_slide_text(r.as_ptr(), anchor, mode, data.as_ptr(), data.len());
    }
}
