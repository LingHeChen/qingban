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

struct Project<'a> {
    api: &'a Api,
    page: Ptr,
    size: [i32; 2],
    turns: i32,
}

impl Project<'_> {
    fn point(&self, x: f64, y: f64) -> Option<(f32, f32)> {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        let (mut a, mut b) = (0, 0);
        let [w, h] = self.size;
        let ok = unsafe {
            (self.api.FPDF_PageToDevice)(self.page, 0, 0, w, h, self.turns, x, y, &mut a, &mut b)
        };
        (ok != 0).then_some((a as f32 / 16., b as f32 / 16.))
    }
    fn rect(&self, l: f64, t: f64, r: f64, b: f64) -> Option<[f32; 4]> {
        let (x, y) = self.point(l, t)?;
        let (a, b) = self.point(r, b)?;
        Some([x.min(a), y.min(b), (x - a).abs(), (y - b).abs()])
    }
}

impl Page {
    pub(crate) fn comparison_text(&self) -> Result<String> {
        ensure!(self.copyable(), "此 PDF 不允许提取文字");
        self.with_text(|api, page, text, raw| {
            order(api, page, text, raw).map_or_else(|| raw.to_owned(), |s| s.text)
        })
    }

    pub(crate) fn character_rects(&self) -> Result<(String, Vec<[f32; 4]>, i32)> {
        ensure!(self.copyable(), "此 PDF 不允许提取文字");
        // size() may take the same PDFium lock as with_text().
        let size = self.size().map(|v| (v * 16.).round() as i32);
        self.with_text(|api, page, text, raw| unsafe {
            let n = raw.encode_utf16().count();
            ensure!(
                n <= crate::pdf_edit::MAX_SELECTION_UNITS,
                "单页文字过多，请使用复制本页文字"
            );
            let project = Project {
                api,
                page,
                size,
                turns: self.turns,
            };
            let rotation = (api.FPDFPage_GetRotation)(page);
            ensure!((0..4).contains(&rotation), "无法定位本页文字");
            let mut rects = vec![[0.; 4]; n];
            for (offset, rect) in rects.iter_mut().enumerate() {
                let i = (api.FPDFText_GetCharIndexFromTextIndex)(text, offset as i32);
                let (mut l, mut t, mut r, mut b) = (0., 0., 0., 0.);
                if i >= 0
                    && (api.FPDFText_GetCharBox)(text, i, &mut l, &mut r, &mut b, &mut t) != 0
                    && let Some(value) = project.rect(l, t, r, b)
                {
                    *rect = value;
                }
            }
            Ok((raw.to_owned(), rects, (rotation + self.turns) % 4))
        })?
    }
    pub(crate) fn comparison_rects(&self, range: Range<usize>) -> Vec<[f32; 4]> {
        let size = self.size().map(|v| (v * 16.).round() as i32);
        self.with_text(|api, page, text, raw| unsafe {
            let ranges = match order(api, page, text, raw) {
                Some(s) => s.native_ranges(range),
                None => vec![range],
            };
            let project = Project {
                api,
                page,
                size,
                turns: self.turns,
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
                        && let Some(rect) = project.rect(l, t, r, b)
                    {
                        output.push(rect);
                    }
                }
            }
            output
        })
        .unwrap_or_default()
    }
}

impl Page {
    pub fn destination_point(&self, point: [f32; 2]) -> Option<[f32; 2]> {
        let size = self.size().map(|v| (v * 16.).round() as i32);
        let api = pdfium::lock().ok()?;
        let page = api.page(self.src.doc, self.index).ok()?;
        let project = Project {
            api: &api,
            page: page.0,
            size,
            turns: self.turns,
        };
        let (x, y) = project.point(point[0].into(), point[1].into())?;
        Some([x, y])
    }

    pub(crate) fn native_links(&self) -> Vec<crate::pdf_edit::navigation::NativeLink> {
        use crate::pdf_edit::navigation::NativeLink;
        let size = self.size().map(|v| (v * 16.).round() as i32);
        let Ok(api) = pdfium::lock() else {
            return vec![];
        };
        let doc = self.src.doc;
        let Ok(page) = api.page(doc, self.index) else {
            return vec![];
        };
        let project = Project {
            api: &api,
            page: page.0,
            size,
            turns: self.turns,
        };
        let mut results = vec![];
        let mut budget = 1024 * 1024usize;
        // PDFium borrows its FPDF_LINK and FPDF_ACTION from the annotation.
        // Keep the page and the annotation alive for the entire iteration.
        unsafe {
            for i in 0..(api.FPDFPage_GetAnnotCount)(page.0).min(50_000) {
                if results.len() >= 4096 {
                    break;
                }
                let Ok(a) =
                    Handle::new((api.FPDFPage_GetAnnot)(page.0, i), api.FPDFPage_CloseAnnot)
                else {
                    continue;
                };
                if (api.FPDFAnnot_GetSubtype)(a.0) != 2 || (api.FPDFAnnot_GetFlags)(a.0) & 0x23 != 0
                {
                    continue;
                }
                let link = (api.FPDFAnnot_GetLink)(a.0);
                let mut rect = [0f32; 4];
                if link.is_null() || (api.FPDFLink_GetAnnotRect)(link, rect.as_mut_ptr()) == 0 {
                    continue;
                }
                let [l, t, r, b] = rect.map(f64::from);
                let Some(rect) = project.rect(l, t, r, b) else {
                    continue;
                };
                let action = (api.FPDFLink_GetAction)(link);
                let dest = if action.is_null() {
                    (api.FPDFLink_GetDest)(doc, link)
                } else {
                    match (api.FPDFAction_GetType)(action) {
                        1 => (api.FPDFAction_GetDest)(doc, action),
                        3 if self.copyable() => {
                            let read = api.FPDFAction_GetURIPath;
                            let n = read(doc, action, ptr::null_mut(), 0);
                            if !(2..=4097).contains(&n) || n as usize > budget {
                                continue;
                            }
                            let mut bytes = vec![0u8; n as usize];
                            if read(doc, action, bytes.as_mut_ptr().cast(), n) != n
                                || bytes.pop() != Some(0)
                            {
                                continue;
                            }
                            let Ok(url) = String::from_utf8(bytes) else {
                                continue;
                            };
                            budget -= n as usize;
                            results.push(NativeLink {
                                rect,
                                page: None,
                                point: None,
                                url: Some(url),
                            });
                            continue;
                        }
                        _ => continue,
                    }
                };
                if dest.is_null() {
                    continue;
                }
                let index = (api.FPDFDest_GetDestPageIndex)(doc, dest);
                if index < 0 || index as usize >= self.src.count {
                    continue;
                }
                let (mut has_x, mut has_y, mut has_zoom) = (0, 0, 0);
                let (mut x, mut y, mut zoom) = (0., 0., 0.);
                let ok = (api.FPDFDest_GetLocationInPage)(
                    dest,
                    &mut has_x,
                    &mut has_y,
                    &mut has_zoom,
                    &mut x,
                    &mut y,
                    &mut zoom,
                );
                let point = (ok != 0 && has_y != 0 && y.is_finite())
                    .then_some([if has_x != 0 && x.is_finite() { x } else { 0. }, y]);
                results.push(NativeLink {
                    rect,
                    page: Some(index as usize),
                    point,
                    url: None,
                });
            }
        }
        results
    }
}
