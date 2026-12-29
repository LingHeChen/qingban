mod comparison;
mod input;
use super::{
    font,
    pdfium::{self, Api, Handle, Ptr},
};
use anyhow::{Result, ensure};
use input::Input;
use std::{
    cell::{Cell, OnceCell},
    fs::File,
    path::Path,
    ptr,
    rc::Rc,
};

#[derive(Clone)]
pub struct Note {
    pub x: f32,
    pub y: f32,
    pub text: String,
    pub inline: bool,
    pub size: f32,
}
pub(crate) struct Source {
    // All PDFium handles borrow the same stable input until CloseDocument.
    doc: Ptr,
    // Lazily opened over the same bytes if text and display orientations differ.
    // Never change the page dictionaries used for display, import or save.
    text_doc: Cell<Option<Ptr>>,
    data: Rc<Input>,
    pub(crate) checks: crate::pdf_source::SourceChecks,
    pub(crate) count: usize,
    pub(crate) len: usize,
    editable: bool,
    copyable: bool,
    printable: bool,
    pub(crate) form_hint: bool,
}
impl Drop for Source {
    fn drop(&mut self) {
        if let Ok(api) = pdfium::lock() {
            unsafe {
                if let Some(doc) = self.text_doc.take() {
                    (api.FPDF_CloseDocument)(doc);
                }
                (api.FPDF_CloseDocument)(self.doc);
            }
        }
    }
}
#[derive(Clone)]
pub struct Page {
    pub(crate) src: Rc<Source>,
    pub(crate) index: i32,
    pub(crate) turns: i32,
    pub(crate) items: crate::pdf_edit::Cache,
    pub(crate) preserve_content: bool,
    pub(crate) merged: bool,
    pub notes: Vec<Note>,
    size: Rc<OnceCell<[f32; 2]>>,
    text: Rc<OnceCell<String>>,
    existing: Rc<OnceCell<Vec<String>>>,
}
#[derive(Clone)]
pub struct Pdf {
    pub pages: Vec<Page>,
}
impl Pdf {
    pub(crate) fn open(path: &Path) -> Result<Self> {
        Self::from_input(Input::file(path)?)
    }
    pub fn read(bytes: &[u8]) -> Result<Self> {
        Self::from_vec(bytes.to_vec())
    }
    pub(crate) fn from_vec(data: Vec<u8>) -> Result<Self> {
        Self::from_input(Input::memory(data))
    }
    fn from_input(data: Rc<Input>) -> Result<Self> {
        let api = pdfium::lock()?;
        let doc = data.open(&api)?;
        let count = unsafe { (api.FPDF_GetPageCount)(doc) };
        if !(1..=50_000).contains(&count) {
            unsafe { (api.FPDF_CloseDocument)(doc) };
            anyhow::bail!("无法打开空 PDF 或页数超过 5 万的 PDF");
        }
        let perms = unsafe { (api.FPDF_GetDocPermissions)(doc) };
        let form_hint = unsafe { (api.FPDF_GetFormType)(doc) } > 0;
        let encrypted = unsafe { (api.FPDF_GetSecurityHandlerRevision)(doc) } != -1;
        drop(api);
        let src = Rc::new(Source {
            doc,
            text_doc: Cell::new(None),
            form_hint,
            len: data.len,
            data,
            checks: Default::default(),
            count: count as usize,
            editable: !encrypted,
            copyable: perms & 16 != 0,
            printable: perms & 4 != 0,
        });
        Ok(Self {
            pages: (0..count)
                .map(|index| Page {
                    src: src.clone(),
                    index,
                    turns: 0,
                    items: Default::default(),
                    preserve_content: false,
                    merged: false,
                    notes: vec![],
                    size: Rc::default(),
                    text: Rc::default(),
                    existing: Rc::default(),
                })
                .collect(),
        })
    }
    pub(crate) fn native_editable(&self) -> bool {
        self.pages.iter().all(|p| p.src.editable)
    }
    pub fn printable(&self) -> bool {
        self.pages.iter().all(|p| p.src.printable)
    }
    pub fn bytes(&self) -> Result<Vec<u8>> {
        ensure!(
            (1..=50000).contains(&self.pages.len()),
            "PDF 需要 1 至 50000 页"
        );
        if let Some(page) = self.unaltered_source() {
            return page.src.data.to_vec();
        }
        ensure!(self.editable(), "此 PDF 限制编辑");
        let same = self.source_in_order();
        if (!same
            || (self.has_form_hint() || self.pages[0].merged)
                && self.pages.iter().all(|p| p.notes.is_empty()))
            && self.complete_source()
        {
            return self.reordered_bytes();
        }
        ensure!(
            same || self.pages.iter().all(|p| !p.src.form_hint),
            "无法拆分交互表单，已保留原件"
        );
        let api = pdfium::lock()?;
        // Preserve outlines and document properties when page order is unchanged.
        let out = if same {
            Handle::new(self.pages[0].src.data.open(&api)?, api.FPDF_CloseDocument)?
        } else {
            api.blank()?
        };
        for (n, p) in self.pages.iter().enumerate() {
            if !same {
                api.append(out.0, p.src.doc, p.index, n as i32)?;
            }
            if p.turns != 0 || !p.notes.is_empty() {
                let page = api.page(out.0, n as i32)?;
                p.apply(&api, page.0)?;
                if !p.notes.is_empty() {
                    // Creating an annotation leaves a direct dictionary in /Annots.
                    // PDFium's annotation-list pass converts those dictionaries
                    // to indirect objects, which independent readers enumerate.
                    api.finalize_annotations(page.0)?;
                }
            }
        }
        let bytes = api.save(out.0)?;
        drop(out);
        drop(api);
        self.restore_content(bytes)
    }
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().filter(|&c| c != 0).chain([0]).collect()
}
impl Page {
    pub(crate) fn source_bytes(&self) -> Result<&[u8]> {
        self.src.data.bytes()
    }
    pub(crate) fn copy_source_to(&self, file: &mut File, target: &Path) -> Result<()> {
        self.src.data.copy_to(file, target)
    }
    pub fn copyable(&self) -> bool {
        self.src.copyable
    }
    pub fn size(&self) -> [f32; 2] {
        let mut wh = *self.size.get_or_init(|| {
            let mut size = [0.; 2];
            if let Ok(api) = pdfium::lock()
                && unsafe {
                    (api.FPDF_GetPageSizeByIndexF)(self.src.doc, self.index, size.as_mut_ptr())
                } != 0
                && size.iter().all(|v| (1.0..=50000.).contains(v))
            {
                size
            } else {
                [595., 842.]
            }
        });
        if self.turns % 2 != 0 {
            wh.swap(0, 1);
        }
        wh
    }
    pub fn rotate(&mut self) {
        self.turns = (self.turns + 1) % 4;
        self.items = Default::default();
        for n in &mut self.notes {
            (n.x, n.y) = (1. - n.y, n.x);
        }
    }
    pub fn text(&self) -> &str {
        if !self.copyable() {
            return "";
        }
        self.text.get_or_init(|| {
            self.with_text(|_, _, _, raw, _| raw.replace("\r\n", "\n"))
                .unwrap_or_default()
        })
    }
    fn with_text<T>(&self, read: impl FnOnce(&Api, Ptr, Ptr, &str, i32) -> T) -> Result<T> {
        let api = pdfium::lock()?;
        let mut page = api.page(self.src.doc, self.index)?;
        unsafe {
            // Order text by the direction of the glyphs, then project the
            // results back to the saved orientation plus any pending turns.
            let rotation = (api.FPDFPage_GetRotation)(page.0);
            ensure!((0..4).contains(&rotation), "无法定位本页文字");
            let (mut text, mut count) = api.text_page(page.0)?;
            let reading = api.reading_rotation(text.0, count);
            if rotation != reading {
                drop(text);
                let doc = match self.src.text_doc.get() {
                    Some(doc) => doc,
                    None => {
                        let doc = self.src.data.open(&api)?;
                        self.src.text_doc.set(Some(doc));
                        doc
                    }
                };
                page = api.page(doc, self.index)?;
                (api.FPDFPage_SetRotation)(page.0, reading);
                ensure!(
                    (api.FPDFPage_GetRotation)(page.0) == reading,
                    "无法校正文字方向"
                );
                (text, count) = api.text_page(page.0)?;
            }
            let mut out = vec![0u16; count as usize * 2 + 2];
            let used = (api.FPDFText_GetText)(text.0, 0, count, out.as_mut_ptr());
            ensure!(used >= 0 && used as usize <= out.len(), "无法提取 PDF 文本");
            let raw = String::from_utf16_lossy(&out[..used as usize]);
            let raw = raw.trim_end_matches('\0');
            Ok(read(
                &api,
                page.0,
                text.0,
                raw,
                (rotation + self.turns - reading).rem_euclid(4),
            ))
        }
    }
    pub fn existing_notes(&self) -> &[String] {
        self.existing
            .get_or_init(|| self.read_notes().unwrap_or_default())
    }
    fn read_notes(&self) -> Result<Vec<String>> {
        let api = pdfium::lock()?;
        let page = api.page(self.src.doc, self.index)?;
        let mut notes = vec![];
        let mut budget = 16 * 1024 * 1024;
        unsafe {
            for i in 0..(api.FPDFPage_GetAnnotCount)(page.0).min(50_000) {
                let Ok(a) =
                    Handle::new((api.FPDFPage_GetAnnot)(page.0, i), api.FPDFPage_CloseAnnot)
                else {
                    continue;
                };
                if (api.FPDFAnnot_GetSubtype)(a.0) == 16 {
                    continue;
                }
                let key = c"Contents".as_ptr();
                let bytes = (api.FPDFAnnot_GetStringValue)(a.0, key, ptr::null_mut(), 0);
                if !(3..=budget).contains(&bytes) || !bytes.is_multiple_of(2) {
                    continue;
                }
                budget -= bytes;
                let mut v = vec![0u16; bytes as usize / 2];
                if (api.FPDFAnnot_GetStringValue)(a.0, key, v.as_mut_ptr(), bytes) == bytes {
                    notes.push(String::from_utf16_lossy(&v[..v.len() - 1]).replace("\r\n", "\n"));
                }
            }
        }
        Ok(notes)
    }
    fn apply(&self, api: &Api, page: Ptr) -> Result<()> {
        let rotation = (unsafe { (api.FPDFPage_GetRotation)(page) } + self.turns).rem_euclid(4);
        if self.turns != 0 {
            unsafe { (api.FPDFPage_SetRotation)(page, rotation) }
        }
        if self.notes.is_empty() {
            return Ok(());
        }
        let (w, h) = unsafe {
            (
                (api.FPDF_GetPageWidthF)(page),
                (api.FPDF_GetPageHeightF)(page),
            )
        };
        ensure!(
            [w, h].iter().all(|v| (1.0..=50000.).contains(v)),
            "PDF 页面尺寸异常"
        );
        let point = |x: f32, y: f32| -> Result<(f32, f32)> {
            let (mut a, mut b) = (0., 0.);
            let ok = unsafe {
                (api.FPDF_DeviceToPage)(
                    page,
                    0,
                    0,
                    1_000_000,
                    1_000_000,
                    0,
                    (x / w * 1_000_000.).round() as i32,
                    (y / h * 1_000_000.).round() as i32,
                    &mut a,
                    &mut b,
                )
            };
            ensure!(ok != 0, "无法转换 PDF 页面坐标");
            Ok((a as f32, b as f32))
        };
        for n in &self.notes {
            let size = n.size.clamp(8., 96.);
            let mut x = n.x.clamp(0., 1.) * w;
            let mut y = n.y.clamp(0., 1.) * h;
            let (width, height, ap) = if n.inline {
                font::annotation(&n.text, size, (w - x).max(size * 6.).min(w), h, rotation)?
            } else {
                x -= 10.;
                y -= 10.;
                (20f32.min(w), 20f32.min(h), String::new())
            };
            x = x.clamp(0., (w - width).max(0.));
            y = y.clamp(0., (h - height).max(0.));
            let (x1, y1) = point(x, y)?;
            let (x2, y2) = point(x + width, y + height)?;
            let rect = [x1.min(x2), y1.max(y2), x1.max(x2), y1.min(y2)];
            unsafe {
                let annot = Handle::new(
                    (api.FPDFPage_CreateAnnot)(page, if n.inline { 3 } else { 1 }),
                    api.FPDFPage_CloseAnnot,
                )?;
                let a = annot.0;
                ensure!(
                    (api.FPDFAnnot_SetRect)(a, rect.as_ptr()) != 0
                        && (api.FPDFAnnot_SetStringValue)(
                            a,
                            c"Contents".as_ptr(),
                            wide(&n.text).as_ptr()
                        ) != 0
                        && (api.FPDFAnnot_SetStringValue)(a, c"T".as_ptr(), wide("轻办").as_ptr())
                            != 0
                        && (api.FPDFAnnot_SetFlags)(a, 4) != 0,
                    "无法写入 PDF 批注"
                );
                if n.inline {
                    // PDFium's appearance BBox uses page coordinates.
                    let content = format!("q 1 0 0 1 {:.4} {:.4} cm\n{ap}\nQ", rect[0], rect[3]);
                    let da = wide(&format!("/Helv {size:.2} Tf 0.075 0.224 0.192 rg"));
                    ensure!(
                        (api.FPDFAnnot_SetStringValue)(a, c"DA".as_ptr(), da.as_ptr()) != 0
                            && (api.FPDFAnnot_SetAP)(a, 0, wide(&content).as_ptr()) != 0,
                        "无法绘制文字批注"
                    );
                } else {
                    (api.FPDFAnnot_SetColor)(a, 0, 249, 196, 93, 255);
                }
            }
        }
        Ok(())
    }
    pub fn render(&self, width: usize) -> Result<([usize; 2], Vec<u8>)> {
        self.bitmap(width, 0x01 | 0x10)
    }
    // FPDF_ANNOT renders comments but skips interactive widgets. Draw their
    // saved appearances only on an isolated rendering copy. Do not initialize
    // a form-fill environment or execute PDF actions. Neither the original
    // handle nor any bytes written to disk ever go through Flatten.
    fn form_display(&self, api: &Api, doc: Ptr, print: bool) -> Result<Handle> {
        let page = api.page(doc, self.index)?;
        let widgets = unsafe {
            (0..(api.FPDFPage_GetAnnotCount)(page.0).min(50_000)).any(|i| {
                Handle::new((api.FPDFPage_GetAnnot)(page.0, i), api.FPDFPage_CloseAnnot)
                    .is_ok_and(|a| (api.FPDFAnnot_GetSubtype)(a.0) == 20)
            })
        };
        if !widgets {
            return Ok(page);
        }
        api.finalize_annotations(page.0)?;
        match unsafe { (api.FPDFPage_Flatten)(page.0, i32::from(print)) } {
            1 => {
                drop(page);
                api.page(doc, self.index)
            }
            2 => Ok(page),
            _ => anyhow::bail!("无法完整渲染此页的表单外观"),
        }
    }
    fn bitmap(&self, width: usize, flags: i32) -> Result<([usize; 2], Vec<u8>)> {
        let [width, height] = self.render_size(width);
        let mut pixels = vec![255u8; width * height * 4];
        let api = pdfium::lock()?;
        // Draw a private page when previewing new annotations so undo, copies
        // and future saves never see mutations to the source.
        let private;
        let (page, turns) = if self.src.form_hint {
            private = Handle::new(self.src.data.open(&api)?, api.FPDF_CloseDocument)?;
            let page = self.form_display(&api, private.0, flags & 0x800 != 0)?;
            self.apply(&api, page.0)?;
            (page, 0)
        } else if self.notes.is_empty() {
            (api.page(self.src.doc, self.index)?, self.turns)
        } else {
            private = api.blank()?;
            api.append(private.0, self.src.doc, self.index, 0)?;
            let page = api.page(private.0, 0)?;
            self.apply(&api, page.0)?;
            (page, 0)
        };
        unsafe {
            let bitmap = Handle::new(
                (api.FPDFBitmap_CreateEx)(
                    width as i32,
                    height as i32,
                    4,
                    pixels.as_mut_ptr().cast(),
                    (width * 4) as i32,
                ),
                api.FPDFBitmap_Destroy,
            )?;
            (api.FPDF_RenderPageBitmap)(
                bitmap.0,
                page.0,
                0,
                0,
                width as i32,
                height as i32,
                turns,
                flags,
            );
        }
        Ok(([width, height], pixels))
    }
    fn clear_print_edges(&self, border: f64) -> bool {
        let [w, h] = self.size();
        if border <= 0. || w.max(h) > 2048. {
            return false;
        }
        // Check the same annotations and print layers as the final GDI draw.
        // Release the bitmap and PDFium lock before printing the vector page.
        let Ok(([width, height], pixels)) = self.bitmap(w.ceil() as usize, 0x01 | 0x10 | 0x800)
        else {
            return false;
        };
        let edge = (border * width as f64 / f64::from(w)).ceil() as usize;
        if width.min(height) <= 2 * edge {
            return false;
        }
        pixels.chunks_exact(width * 4).enumerate().all(|(y, row)| {
            let white = |bytes: &[u8]| bytes.iter().all(|&b| b == 255);
            if y < edge || y >= height - edge {
                white(row)
            } else {
                white(&row[..edge * 4]) && white(&row[(width - edge) * 4..])
            }
        })
    }
    pub(super) fn print(&self, dc: Ptr, width: i32, height: i32) -> Result<()> {
        use crate::printing::placement::{Sheet, qb_print_placement};
        use windows_sys::Win32::Graphics::Gdi::{
            GetDeviceCaps, LOGPIXELSX, LOGPIXELSY, PHYSICALHEIGHT, PHYSICALOFFSETX,
            PHYSICALOFFSETY, PHYSICALWIDTH,
        };
        let caps = |id| unsafe { GetDeviceCaps(dc, id as i32) };
        // Printer DC coordinates start at the printable corner. A memory DC
        // (and some virtual printers) may not report physical dimensions.
        let axis = |extent, offset, dpi, pixels| {
            let (paper, start) = (caps(extent), caps(offset));
            let (paper, start) = if start >= 0 && paper >= pixels && start <= paper - pixels {
                (paper, start)
            } else {
                (pixels, 0)
            };
            let unit = 72. / f64::from(caps(dpi).max(1));
            (f64::from(paper) * unit, f64::from(start) * unit, unit)
        };
        let (paper_w, x, dx) = axis(PHYSICALWIDTH, PHYSICALOFFSETX, LOGPIXELSX, width);
        let (paper_h, y, dy) = axis(PHYSICALHEIGHT, PHYSICALOFFSETY, LOGPIXELSY, height);
        let sheet = Sheet {
            paper_w,
            paper_h,
            x,
            y,
            w: f64::from(width) * dx,
            h: f64::from(height) * dy,
        };
        let [pw, ph] = self.size();
        let dest = qb_print_placement(sheet, pw.into(), ph.into());
        ensure!(dest.w > 0. && dest.h > 0., "无法确定打印页面大小");
        let (left, top, w, h) = if self.clear_print_edges(dest.check_border) {
            // GDI's origin is inside the paper. Only blank margins extend
            // outside the DC when placing a same-stock page at actual size.
            let (w, h) = if dest.rotate == 0 { (pw, ph) } else { (ph, pw) };
            let (w, h) = (f64::from(w), f64::from(h));
            (
                ((paper_w - w) * 0.5 - x) / dx,
                ((paper_h - h) * 0.5 - y) / dy,
                w / dx,
                h / dy,
            )
        } else {
            (
                (dest.x - x) / dx,
                (dest.y - y) / dy,
                dest.w / dx,
                dest.h / dy,
            )
        };
        let api = pdfium::lock()?;
        let private;
        let page = if self.src.form_hint {
            private = Handle::new(self.src.data.open(&api)?, api.FPDF_CloseDocument)?;
            let page = self.form_display(&api, private.0, true)?;
            self.apply(&api, page.0)?;
            page
        } else {
            api.page(self.src.doc, self.index)?
        };
        let ok = unsafe {
            (api.FPDF_RenderPage)(
                dc,
                page.0,
                left.round() as i32,
                top.round() as i32,
                w.round().max(1.) as i32,
                h.round().max(1.) as i32,
                dest.rotate,
                0x01 | 0x800,
            )
        };
        ensure!(ok != 0, "渲染打印页面失败");
        Ok(())
    }
}
