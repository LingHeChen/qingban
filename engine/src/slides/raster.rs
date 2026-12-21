//! Bitmap fallback for rotated GPUI text. Layout and line breaking stay in
//! the editor. Coordinates are pixel offsets from the center of the tile,
//! before the rotation. The result uses straight-alpha RGBA.
pub struct TextPiece<'a> {
    pub text: &'a str,
    pub family: &'a str,
    pub rect: [f32; 4],
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub rgba: u32,
    pub background: u32,
}
pub fn raster_text(size: [usize; 2], angle: f32, pieces: &[TextPiece<'_>]) -> Option<Vec<u8>> {
    raster_text_scaled(size, angle, [1., 1.], pieces)
}
/// Apply scale in the text's local axes before rotating the complete label.
pub fn raster_text_scaled(
    size: [usize; 2],
    angle: f32,
    stretch: [f32; 2],
    pieces: &[TextPiece<'_>],
) -> Option<Vec<u8>> {
    if size.iter().any(|n| !(1..=2048).contains(n))
        || !angle.is_finite()
        || !stretch.iter().all(|x| (0.0001..=64.).contains(x))
        || pieces.is_empty()
        || pieces.len() > 32768
        || pieces
            .iter()
            .any(|v| !v.size.is_finite() || v.rect.iter().any(|c| !c.is_finite() || c.abs() > 1e6))
    {
        return None;
    }
    platform::raster(size, angle, stretch, pieces)
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use std::ffi::{CString, c_char};
    #[repr(C)]
    struct Text {
        text: *const c_char,
        family: *const c_char,
        rect: [f32; 4],
        size: f32,
        flags: u32,
        rgba: u32,
        background: u32,
    }
    unsafe extern "C" {
        fn qb_slide_bitmap(
            out: *mut u8,
            width: usize,
            height: usize,
            angle: f32,
            sx: f32,
            sy: f32,
            lines: *const Text,
            n: usize,
        ) -> i32;
    }
    pub(super) fn raster(
        [w, h]: [usize; 2],
        angle: f32,
        [sx, sy]: [f32; 2],
        pieces: &[TextPiece<'_>],
    ) -> Option<Vec<u8>> {
        let mut rgba = vec![0; 4 * w * h];
        let mut strings = Vec::with_capacity(pieces.len());
        let mut lines = Vec::with_capacity(pieces.len());
        for p in pieces {
            let text = CString::new(p.text).ok()?;
            let family = CString::new(p.family).ok()?;
            lines.push(Text {
                text: text.as_ptr(),
                family: family.as_ptr(),
                rect: p.rect,
                size: p.size.clamp(0.5, 2048.),
                flags: u32::from(p.bold)
                    + 2 * u32::from(p.italic)
                    + 4 * u32::from(p.underline)
                    + 8 * u32::from(p.strike),
                rgba: p.rgba,
                background: p.background,
            });
            strings.push((text, family));
        }
        // The Objective-C function draws synchronously and releases the bitmap
        // context before returning. All byte buffers and C strings outlive it.
        if unsafe {
            qb_slide_bitmap(
                rgba.as_mut_ptr(),
                w,
                h,
                angle,
                sx,
                sy,
                lines.as_ptr(),
                lines.len(),
            )
        } == 0
        {
            return None;
        }
        for p in rgba.chunks_exact_mut(4) {
            let a = u32::from(p[3]);
            if a != 0 && a != 255 {
                for c in &mut p[..3] {
                    *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        Some(rgba)
    }
}
#[cfg(windows)]
#[path = "raster_windows.rs"]
mod platform;
