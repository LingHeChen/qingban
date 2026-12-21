//! GPUI places glyphs on a horizontal baseline. For tilted paragraphs use
//! the same shaped fragments, offsets and colors to produce a small transparent
//! tile. Translation deliberately does not invalidate the raster cache.
use super::*;
use geometry::Box2;
use qingban::office::slides::{TextPiece, raster_text_scaled};
use std::hash::{DefaultHasher, Hash, Hasher};

pub(super) fn paint(
    ui: &Pane,
    cache: &mut edit::ImageCache,
    object: Box2,
    spin: f32,
    stretch: Delta,
    labels: &[(Location, &ParagraphLayout)],
) -> bool {
    let angle = (object.angle + spin).rem_euclid(360.);
    let straight = !(0.01..359.99).contains(&angle);
    if straight && object.angle.abs() < 0.01 && stretch == Delta::splat(1.) {
        return false;
    }
    let Some(area) = labels
        .iter()
        .map(|(pt, l)| Rect::from_min_size(*pt, l.size() * stretch))
        .reduce(Rect::union)
    else {
        return false;
    };
    if !area.is_positive() {
        return false;
    }
    let (sn, cs) = object.angle.to_radians().sin_cos();
    let d = area.center() - object.rect.center();
    let center = object.rect.center() + vec2(d.x * cs - d.y * sn, d.x * sn + d.y * cs);
    let pad = labels
        .iter()
        .flat_map(|(_, l)| &l.rows)
        .map(|r| r.height * 0.22)
        .fold(2., f32::max);
    let natural = area.size() / stretch + Delta::splat(2. * pad);
    let tile = Box2 {
        angle,
        ..Box2::new(Rect::from_center_size(center, natural * stretch))
    }
    .envelope();
    if !ui.is_rect_visible(tile) {
        return true;
    }
    // For non-rotating zooms keep one cached texture and let GPUI scale it.
    // Combined transforms must be applied in local axes before rotation.
    let (size, axes) = if straight {
        (natural, [1., 1.])
    } else {
        (tile.size(), [stretch.x, stretch.y])
    };
    let scale = ui.ctx().pixels_per_point().min(1800. / size.x.max(size.y));
    let [w, h] = [size.x, size.y].map(|x| (x * scale).ceil().clamp(1., 1800.) as usize);
    let mut hash = DefaultHasher::new();
    (angle.to_bits(), axes.map(f32::to_bits), w, h).hash(&mut hash);
    let mut pieces = vec![];
    for &(pos, label) in labels {
        for row in &label.rows {
            for frag in &row.parts {
                let f = frag.format;
                let top = ((pos - area.center()) / stretch + vec2(frag.x, row.y)) * scale;
                let width = f32::from(frag.line.width) * scale;
                let piece = TextPiece {
                    text: frag.line.text.as_ref(),
                    family: f.font_id.family_name(),
                    rect: [top.x, top.y, width, row.height * scale],
                    size: f.font_id.size * scale,
                    bold: f.font_id.bold,
                    italic: f.italics,
                    underline: f.underline.width > 0.,
                    strike: f.strikethrough.width > 0.,
                    rgba: f.color.0,
                    background: f.background.0,
                };
                (
                    piece.text,
                    piece.family,
                    piece.rect.map(|v| (v * 64.).round() as i32),
                    piece.size.to_bits(),
                    piece.bold,
                    piece.italic,
                    piece.underline,
                    piece.strike,
                    piece.rgba,
                    piece.background,
                )
                    .hash(&mut hash);
                pieces.push(piece);
            }
        }
    }
    if pieces.is_empty() {
        return false;
    }
    let key = (hash.finish() | (1 << 63), 2);
    let Some(bitmap) = cache.cached_picture(key, ui.ctx().frame_id(), || {
        Some(PictureHandle::from_rgba(
            [w, h],
            raster_text_scaled([w, h], angle, axes, &pieces)?,
        ))
    }) else {
        return false;
    };
    ui.painter().image(&bitmap, tile);
    true
}
