//! Final placement of a PDF page on physical paper. All lengths are points.
//! AppKit measures y from the bottom, GDI from the top. The fit is symmetric.

// The C layout is shared with the AppKit print view in native/macos.m.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Sheet {
    pub paper_w: f64,
    pub paper_h: f64,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[repr(C)]
#[derive(Default)]
pub(crate) struct Placement {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// If this much of every edge is white, this page fits at actual size.
    pub check_border: f64,
    pub rotate: i32,
}

// A printer may have unequal non-printable edges. Use the larger inset on
// both sides, so shrinking the sheet never moves its centre. If a device
// cannot address the centre at all, fall back to its actual printable area.
fn axis(paper: f64, start: f64, length: f64) -> (f64, f64) {
    if !paper.is_finite() || paper <= 0. {
        return (0., 0.);
    }
    if !start.is_finite() || !length.is_finite() {
        return (paper / 2., paper);
    }
    let end = (start + length).min(paper);
    let start = start.max(0.);
    if end <= start {
        return (paper / 2., paper);
    }
    let middle = paper / 2.;
    let radius = (middle - start).min(end - middle);
    if radius > 0. {
        (middle, 2. * radius)
    } else {
        ((start + end) / 2., end - start)
    }
}

/// Returns a physical page rectangle, never an offset from the printable edge.
#[cfg_attr(target_os = "macos", unsafe(no_mangle))]
pub(crate) extern "C" fn qb_print_placement(sheet: Sheet, mut w: f64, mut h: f64) -> Placement {
    if !w.is_finite() || !h.is_finite() || w <= 0. || h <= 0. {
        return Placement::default();
    }
    let (cx, available_w) = axis(sheet.paper_w, sheet.x, sheet.w);
    let (cy, available_h) = axis(sheet.paper_h, sheet.y, sheet.h);
    let rotate = (sheet.paper_w > sheet.paper_h) != (w > h);
    if rotate {
        std::mem::swap(&mut w, &mut h);
    }
    let scale = (available_w / w).min(available_h / h).min(1.);
    // Match nominal stock despite rounding (e.g. 595 vs 595.28 pt).
    // Allow a point of clearance around the printer's non-imageable region.
    // Different paper sizes and uncertain probes always use the safe fit.
    let check_border = if scale < 1.
        && (w - sheet.paper_w).abs() < 1.5
        && (h - sheet.paper_h).abs() < 1.5
        && cx == sheet.paper_w / 2.
        && cy == sheet.paper_h / 2.
    {
        (w - available_w).max(h - available_h) * 0.5 + 1.
    } else {
        0.
    };
    let (w, h) = (w * scale, h * scale);
    Placement {
        x: cx - w * 0.5,
        y: cy - h * 0.5,
        w,
        h,
        check_border,
        rotate: rotate.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actual_a4_print_jobs_keep_the_paper_centre_after_shrinking() {
        for sheet in [
            Sheet {
                paper_w: 842.,
                paper_h: 595.,
                x: 11.62,
                y: 11.35,
                w: 818.65,
                h: 572.03,
            },
            Sheet {
                paper_w: 595.,
                paper_h: 842.,
                x: 11.62,
                y: 11.62,
                w: 572.03,
                h: 818.65,
            },
            Sheet {
                paper_w: 595.,
                paper_h: 842.,
                x: 8.,
                y: 12.,
                w: 562.,
                h: 810.,
            },
        ] {
            let p = qb_print_placement(sheet, sheet.paper_w, sheet.paper_h);
            assert_eq!(p.rotate, 0);
            assert!(p.check_border > 0.);
            assert!(p.w > sheet.paper_w * 0.9 && p.h > sheet.paper_h * 0.9);
            assert!((2. * p.x + p.w - sheet.paper_w).abs() < 1e-6);
            assert!((2. * p.y + p.h - sheet.paper_h).abs() < 1e-6);
            assert!(p.x >= sheet.x - 1e-6 && p.y >= sheet.y - 1e-6);
            assert!(p.x + p.w <= sheet.x + sheet.w + 1e-6);
            assert!(p.y + p.h <= sheet.y + sheet.h + 1e-6);
        }
    }
}
