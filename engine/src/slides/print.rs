use super::*;
use crate::office::slides::{Geometry, Slide};

pub(super) fn draw(
    out: &mut Writer,
    deck: &Deck,
    f: Frame,
    page: usize,
    n: usize,
    stop: &AtomicBool,
) -> Result<()> {
    let portrait = f.h > f.w;
    let (cols, rows) = match n {
        1 => (1, 1),
        2 if portrait => (1, 2),
        2 => (2, 1),
        4 => (2, 2),
        6 if portrait => (2, 3),
        6 => (3, 2),
        9 => (3, 3),
        _ => unreachable!(),
    };
    ensure!(deck.width > 0. && deck.height > 0., "幻灯片尺寸无效");
    let gap = 10.;
    let w = (f.w + gap) / cols as f32 - gap;
    let h = (f.h + gap) / rows as f32 - gap;
    let scale = (w / deck.width).min(h / deck.height);
    let (sw, sh) = (deck.width * scale, deck.height * scale);
    for (i, slide) in deck.slides.iter().skip(page * n).take(n).enumerate() {
        check(stop)?;
        let x = f.x + (i % cols) as f32 * (w + gap) + (w - sw) * 0.5;
        let y = f.y + (i / cols) as f32 * (h + gap) + (h - sh) * 0.5;
        draw_slide(out, slide, [x, y, sw, sh], scale);
        if n > 1 {
            out.geom(4, [x, y, sw, sh], 0xcbd6d3)
        }
    }
    Ok(())
}

use crate::office::slides::Shape;
/// Only rasterize the patterned interior. The outline, text, transforms
/// and all other shapes remain native to the platform's PDF writer.
fn pattern_fill(out: &mut Writer, o: &Shape, r: [f32; 4], scale: f32) -> bool {
    if o.fill.is_none() || o.geom == Geometry::Line {
        return false;
    }
    let Some(([w, h], pixels)) = o.pattern_rgba([r[2] / scale, r[3] / scale], 0., [false; 2])
    else {
        return false;
    };
    let mut png = std::io::Cursor::new(Vec::<u8>::new());
    if image::write_buffer_with_format(
        &mut png,
        &pixels,
        w as u32,
        h as u32,
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .is_err()
    {
        return false;
    }
    out.picture(png.get_ref(), r);
    true
}
#[cfg(target_os = "macos")]
#[path = "pdf.rs"]
mod pdf;
#[cfg(windows)]
#[path = "pdf_windows.rs"]
mod pdf;

/// Shared vector backend for native print primitives, with no slide/page fill.
pub(super) fn vector(out: &mut Writer, shape: &Shape, bounds: [f32; 4], scale: f32) {
    pdf::geometry(out, shape, bounds, scale);
}

pub(crate) fn draw_slide(out: &mut Writer, slide: &Slide, box_rect: [f32; 4], scale: f32) {
    let [x, y, w, h] = box_rect;
    #[cfg(target_os = "macos")]
    let _clip = pdf::clip(box_rect);
    #[cfg(windows)]
    out.begin_clip(box_rect);
    out.geom(0, box_rect, slide.background);
    let page = Area {
        origin: [x, y],
        unit: [scale, scale],
        scale,
        clip: [x, y, x + w, y + h],
    };
    for item in slide.visual_objects() {
        page.draw(out, item);
    }
    #[cfg(windows)]
    out.end_clip();
}

/// Paint in the host's coordinate system. A cell anchor may straddle page
/// boundaries. Clip each slice without reflowing it to fill the slice.
pub(super) fn draw_embedded(
    out: &mut Writer,
    object: &crate::office::DrawingObject,
    [x, y, w, h]: [f32; 4],
    [left, top, width, height]: [f32; 4],
) {
    let (l, t) = (x.max(left), y.max(top));
    let (r, b) = ((x + w).min(left + width), (y + h).min(top + height));
    if l >= r || t >= b {
        return;
    }
    let clip = [l, t, r - l, b - t];
    #[cfg(target_os = "macos")]
    let _clip = pdf::clip(clip);
    #[cfg(windows)]
    out.begin_clip(clip);
    let [ow, oh] = object.size();
    let unit = [w / ow, h / oh];
    let page = Area {
        origin: [x, y],
        unit,
        scale: unit[0].min(unit[1]),
        clip: [l, t, r, b],
    };
    page.draw(out, object.shape());
    #[cfg(windows)]
    out.end_clip();
}
#[derive(Clone, Copy)]
struct Area {
    origin: [f32; 2],
    unit: [f32; 2],
    scale: f32,
    clip: [f32; 4],
}
impl Area {
    fn draw(self, out: &mut Writer, o: &Shape) {
        if o.design.hidden {
            return;
        }
        let x = self.origin[0] + o.x * self.unit[0];
        let y = self.origin[1] + o.y * self.unit[1];
        let w = o.w * self.unit[0];
        let h = o.h * self.unit[1];
        let r = [x, y, w, h];
        if w <= 0. || h <= 0. || r.iter().any(|x| !x.is_finite() || x.abs() > 1_000_000.) {
            return;
        }
        if o.design.rotation == 0.
            && (x + w < self.clip[0]
                || y + h < self.clip[1]
                || x > self.clip[2]
                || y > self.clip[3])
        {
            return;
        }
        #[cfg(target_os = "macos")]
        {
            let _transform = pdf::transform(o, r);
            self.contents(out, o, r);
        }
        #[cfg(windows)]
        out.transformed(
            r,
            o.design.rotation,
            [o.design.flip_x, o.design.flip_y],
            |out| self.contents(out, o, r),
        );
    }
    fn contents(self, out: &mut Writer, o: &Shape, r: [f32; 4]) {
        let [x, y, w, h] = r;
        let scale = self.scale;
        if let Some(g) = &o.design.group {
            let [l, t, cw, ch] = g.space;
            let unit = [w / cw.max(1. / 12700.), h / ch.max(1. / 12700.)];
            let area = Area {
                origin: [x - l * unit[0], y - t * unit[1]],
                unit,
                scale,
                ..self
            };
            for child in &g.objects {
                area.draw(out, child);
            }
            return;
        }
        pdf::geometry(out, o, r, scale);
        if let Some(pic) = &o.image {
            pdf::picture(out, o, &pic.bytes, r);
        }
        if let Some(media) = &o.media {
            if o.image.is_none() {
                out.geom(0, r, 0xe3edea);
            }
            out.text(
                &format!("{}（静态封面）", media.kind.label()),
                [x, y + (h - 18. * scale).max(0.), w, 18. * scale],
                Style {
                    size: (12. * scale).max(1.),
                    ..Default::default()
                },
                true,
            );
        }
        if !o.text.is_empty() {
            let [dx, dy] = o.inset.map(|v| v * scale);
            let rich = o.rich_text();
            if let Some(t) = rich {
                let [left, top, width, height] = t.line_box(r, o.inset, scale);
                let area = [left, top, width.max(1.), height.max(1.)];
                #[cfg(target_os = "macos")]
                let _orientation =
                    (t.angle().abs() > 0.01).then(|| pdf::text_rotation(r, t.angle()));
                #[cfg(target_os = "macos")]
                pdf::rich(out, o, t, area, scale);
                #[cfg(windows)]
                out.transformed(r, t.angle(), [false, false], |out| {
                    pdf::rich(out, o, t, area, scale)
                });
            } else {
                out.text(
                    &o.text,
                    [x + dx, y + dy, (w - dx).max(1.), (h - dy).max(1.)],
                    Style {
                        size: (o.style.size * scale).max(1.),
                        ..o.style
                    },
                    true,
                );
            }
        }
    }
}
