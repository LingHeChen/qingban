//! Prepare a replacement photo without modifying the file it came from.
//! Crop pixels rather than relying on a clip path, so the whole resulting
//! image remains selectable after saving and re-opening the PDF.
use super::{Picture, Result};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, metadata::Orientation};
use std::io::Cursor;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum ImageFit {
    Contain,
    Fill,
    Stretch,
}

pub(super) fn prepare(pic: Picture, fill: Option<[f32; 2]>) -> Result<Picture> {
    mapped(pic, fill, (0, false))
}

/// EXIF, visual crop, and the inverse PDF transform are applied in one
/// decode/encode cycle, avoiding multiple lossy recompressions for photos.
pub(super) fn mapped(
    pic: Picture,
    fill: Option<[f32; 2]>,
    (turns, flipped): (u8, bool),
) -> Result<Picture> {
    let reader = ImageReader::new(Cursor::new(pic.bytes.clone())).with_guessed_format()?;
    let jpeg = reader.format() == Some(ImageFormat::Jpeg);
    let mut decoder = reader.into_decoder()?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let (width, height) = decoder.dimensions();
    let rotated = matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    );
    let (w, h) = if rotated {
        (height, width)
    } else {
        (width, height)
    };
    let (cw, ch) = if let Some([fw, fh]) = fill {
        let factor = (w as f64 / fw as f64).min(h as f64 / fh as f64);
        let pixels = |len: f32, max: u32| ((len as f64 * factor).round() as u32).clamp(1, max);
        (pixels(fw, w), pixels(fh, h))
    } else {
        (w, h)
    };
    if orientation == Orientation::NoTransforms && (cw, ch) == (w, h) && turns == 0 && !flipped {
        return Ok(pic);
    }
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    if (cw, ch) != (w, h) {
        image = image.crop_imm((w - cw) / 2, (h - ch) / 2, cw, ch);
    }
    image = match turns {
        1 => image.rotate270(),
        2 => image.rotate180(),
        3 => image.rotate90(),
        _ => image,
    };
    if flipped {
        image = image.flipv();
    }
    let mut bytes = Cursor::new(Vec::new());
    if jpeg {
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 95).encode_image(&image)?;
    } else {
        image.write_to(&mut bytes, ImageFormat::Png)?;
    }
    Picture::from_bytes(bytes.into_inner())
}
