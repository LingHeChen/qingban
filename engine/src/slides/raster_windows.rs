//! Draw GDI text to a private grayscale mask. Composite each run with its
//! own opacity, without ClearType fringes or an opaque rectangular background.
use super::*;
use std::ptr::null_mut;
use windows_sys::Win32::{Foundation::SIZE, Graphics::Gdi::*};

struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}
fn blend(dst: &mut [u8], color: u32, coverage: u8) {
    let [r, g, b, a] = color.to_be_bytes();
    let alpha = (a as u32 * coverage as u32 + 127) / 255;
    if alpha == 0 {
        return;
    }
    let other = dst[3] as u32 * (255 - alpha) / 255;
    for (i, c) in [r, g, b].into_iter().enumerate() {
        dst[i] = ((c as u32 * alpha + dst[i] as u32 * other) / (alpha + other)) as u8;
    }
    dst[3] = (alpha + other) as u8;
}
pub(super) fn raster(
    [w, h]: [usize; 2],
    angle: f32,
    [zx, zy]: [f32; 2],
    pieces: &[TextPiece<'_>],
) -> Option<Vec<u8>> {
    let mut result = vec![0; 4 * w * h];
    let (s, c) = angle.to_radians().sin_cos();
    let xy = |x: f32, y: f32| {
        (
            w as f32 / 2. + x * zx * c - y * zy * s,
            h as f32 / 2. + x * zx * s + y * zy * c,
        )
    };
    // The DIB is top-down and 32-bit, i.e. tightly packed rows of w*4.
    // GdiFlush completes the drawing before the pointer is read by Rust.
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return None;
        }
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = w as i32;
        info.bmiHeader.biHeight = -(h as i32);
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bitmap.is_null() {
            DeleteDC(dc);
            return None;
        }
        let _guard = Surface {
            dc,
            bitmap,
            old: SelectObject(dc, bitmap),
        };
        if bits.is_null() || _guard.old.is_null() || SetGraphicsMode(dc, GM_ADVANCED) == 0 {
            return None;
        }
        bits.write_bytes(0, 4 * w * h);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, 0xffffff);
        let mut budget = 64_000_000usize;
        for p in pieces {
            let [x, y, rw, rh] = p.rect;
            if rw <= 0. || rh <= 0. {
                continue;
            }
            let family = if p.family.is_empty() {
                "Microsoft YaHei"
            } else {
                p.family
            };
            let face = family.encode_utf16().chain([0]).collect::<Vec<_>>();
            let text = p.text.encode_utf16().collect::<Vec<_>>();
            let len = i32::try_from(text.len()).ok()?;
            let (mx, my) = xy(x + rw / 2., y + rh / 2.);
            let extra = p.size.clamp(1., 2048.) * 0.8 * zx.max(zy) + 3.;
            let dx = (rw * zx * c.abs() + rh * zy * s.abs()) * 0.5 + extra;
            let dy = (rh * zy * c.abs() + rw * zx * s.abs()) * 0.5 + extra;
            let (x0, x1) = (
                ((mx - dx) as usize).min(w),
                ((mx + dx).ceil() as usize).min(w),
            );
            let (y0, y1) = (
                ((my - dy) as usize).min(h),
                ((my + dy).ceil() as usize).min(h),
            );
            budget = budget.checked_sub((x1 - x0) * (y1 - y0))?;
            let font = CreateFontW(
                -(p.size.round().clamp(1., 2048.) as i32),
                0,
                0,
                0,
                if p.bold { 700 } else { 400 },
                p.italic as u32,
                p.underline as u32,
                p.strike as u32,
                DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                ANTIALIASED_QUALITY as u32,
                DEFAULT_PITCH as u32,
                face.as_ptr(),
            );
            if font.is_null() {
                continue;
            }
            let old = SelectObject(dc, font);
            let mut size = SIZE::default();
            SetWorldTransform(
                dc,
                &XFORM {
                    eM11: 1.,
                    eM22: 1.,
                    ..Default::default()
                },
            );
            GetTextExtentPoint32W(dc, text.as_ptr(), len, &mut size);
            let sx = (rw / size.cx.max(1) as f32).clamp(0.5, 2.);
            let (tx, ty) = xy(x, y + (rh - size.cy as f32) * 0.5);
            let xf = XFORM {
                eM11: sx * zx * c,
                eM12: sx * zx * s,
                eM21: -zy * s,
                eM22: zy * c,
                eDx: tx,
                eDy: ty,
            };
            if SetWorldTransform(dc, &xf) != 0 {
                TextOutW(dc, 0, 0, text.as_ptr(), len);
            }
            GdiFlush();
            SelectObject(dc, old);
            DeleteObject(font);
            let mask = std::slice::from_raw_parts_mut(bits.cast::<u8>(), 4 * w * h);
            for yy in y0..y1 {
                for xx in x0..x1 {
                    let index = (yy * w + xx) * 4;
                    let dst = &mut result[index..index + 4];
                    if p.background & 255 != 0 {
                        let (u, v) = (xx as f32 + 0.5 - mx, yy as f32 + 0.5 - my);
                        if (u * c + v * s).abs() <= rw * zx / 2.
                            && (v * c - u * s).abs() <= rh * zy / 2.
                        {
                            blend(dst, p.background, 255);
                        }
                    }
                    blend(dst, p.rgba, mask[index]);
                    mask[index..index + 4].fill(0);
                }
            }
        }
    }
    Some(result)
}
