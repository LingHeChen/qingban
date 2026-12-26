//! Use the same PDFium text buffer and display transform for comparison and
//! source navigation. All handles are borrowed under Page::with_text's lock.
use super::*;
use crate::compare::reading_order::{self, Ordered};
use std::ops::Range;

fn order(api: &Api, page: Ptr, text: Ptr, raw: &str) -> Option<Ordered> {
    unsafe {
        if (api.FPDFPage_GetRotation)(page) != 0 {
            return None;
        }
        let height = f64::from((api.FPDF_GetPageHeightF)(page));
        reading_order::reorder(raw, |offset| {
            let i = (api.FPDFText_GetCharIndexFromTextIndex)(text, offset);
            let (mut x, mut y) = (0., 0.);
            (i >= 0 && (api.FPDFText_GetCharOrigin)(text, i, &mut x, &mut y) != 0)
                .then_some(y / height)
        })
    }
}

impl Page {
    pub(crate) fn comparison_text(&self) -> Result<String> {
        ensure!(self.copyable(), "此 PDF 不允许提取文字");
        self.with_text(|api, page, text, raw| {
            order(api, page, text, raw).map_or_else(|| raw.to_owned(), |s| s.text)
        })
    }

    pub(crate) fn comparison_rects(&self, range: Range<usize>) -> Vec<[f32; 4]> {
        // size() may take the same PDFium lock as with_text().
        let [w, h] = self.size().map(|v| (v * 16.).round() as i32);
        self.with_text(|api, page, text, raw| unsafe {
            let ranges = match order(api, page, text, raw) {
                Some(s) => s.native_ranges(range),
                None => vec![range],
            };
            let project = |x, y| {
                let (mut a, mut b) = (0, 0);
                ((api.FPDF_PageToDevice)(page, 0, 0, w, h, self.turns, x, y, &mut a, &mut b) != 0)
                    .then_some((a as f32 / 16., b as f32 / 16.))
            };
            let mut output = Vec::new();
            for r in ranges.into_iter().take(64) {
                if r.is_empty() || r.end > i32::MAX as usize {
                    continue;
                }
                let start = (api.FPDFText_GetCharIndexFromTextIndex)(text, r.start as i32);
                let end = (api.FPDFText_GetCharIndexFromTextIndex)(text, r.end as i32 - 1);
                if start < 0 || end < start {
                    continue;
                }
                let n = (api.FPDFText_CountRects)(text, start, end - start + 1);
                for i in 0..n.min(64 - output.len() as i32) {
                    let (mut l, mut t, mut r, mut b) = (0., 0., 0., 0.);
                    if (api.FPDFText_GetRect)(text, i, &mut l, &mut t, &mut r, &mut b) != 0
                        && let (Some((x, y)), Some((a, b))) = (project(l, t), project(r, b))
                    {
                        output.push([x.min(a), y.min(b), (x - a).abs(), (y - b).abs()]);
                    }
                }
            }
            output
        })
        .unwrap_or_default()
    }
}
