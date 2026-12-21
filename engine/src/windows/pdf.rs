use super::{
    font,
    pdfium::{self, Api, Handle, Ptr},
};
use anyhow::{Result, ensure};
use std::{cell::OnceCell, ptr, rc::Rc};

#[derive(Clone)]
pub struct Note {
    pub x: f32,
    pub y: f32,
    pub text: String,
    pub inline: bool,
    pub size: f32,
}
struct Source {
    // FPDF_LoadMemDocument64 borrows the input until CloseDocument.
    doc: Ptr,
    data: Vec<u8>,
    count: usize,
    editable: bool,
    copyable: bool,
    printable: bool,
}
impl Drop for Source {
    fn drop(&mut self) {
        if let Ok(api) = pdfium::lock() {
            unsafe { (api.FPDF_CloseDocument)(self.doc) }
        }
    }
}
#[derive(Clone)]
pub struct Page {
    src: Rc<Source>,
    index: i32,
    turns: i32,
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
    pub fn read(bytes: &[u8]) -> Result<Self> {
        Self::from_vec(bytes.to_vec())
    }
    pub(crate) fn from_vec(data: Vec<u8>) -> Result<Self> {
        let api = pdfium::lock()?;
        let doc = api.open(&data)?;
        let count = unsafe { (api.FPDF_GetPageCount)(doc) };
        if !(1..=50_000).contains(&count) {
            unsafe { (api.FPDF_CloseDocument)(doc) };
            anyhow::bail!("无法打开空 PDF 或页数超过 5 万的 PDF");
        }
        let perms = unsafe { (api.FPDF_GetDocPermissions)(doc) };
        let encrypted = unsafe { (api.FPDF_GetSecurityHandlerRevision)(doc) } != -1;
        drop(api);
        let src = Rc::new(Source {
            doc,
            data,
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
                    notes: vec![],
                    size: Rc::default(),
                    text: Rc::default(),
                    existing: Rc::default(),
                })
                .collect(),
        })
    }
    pub fn editable(&self) -> bool {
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
        let src = &self.pages[0].src;
        let same = src.count == self.pages.len()
            && self
                .pages
                .iter()
                .enumerate()
                .all(|(i, p)| Rc::ptr_eq(&p.src, src) && p.index == i as i32);
        if same
            && self
                .pages
                .iter()
                .all(|p| p.turns == 0 && p.notes.is_empty())
        {
            return Ok(src.data.clone());
        }
        ensure!(self.editable(), "此 PDF 限制编辑");
        let api = pdfium::lock()?;
        // Preserve outlines and document properties when page order is unchanged.
        let out = if same {
            Handle::new(api.open(&src.data)?, api.FPDF_CloseDocument)?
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
        api.save(out.0)
    }
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().filter(|&c| c != 0).chain([0]).collect()
}
impl Page {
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
        for n in &mut self.notes {
            (n.x, n.y) = (1. - n.y, n.x);
        }
    }
    pub fn text(&self) -> &str {
        if !self.copyable() {
            return "";
        }
        self.text.get_or_init(|| self.extract().unwrap_or_default())
    }
    fn extract(&self) -> Result<String> {
        let api = pdfium::lock()?;
        let page = api.page(self.src.doc, self.index)?;
        unsafe {
            let text = Handle::new((api.FPDFText_LoadPage)(page.0), api.FPDFText_ClosePage)?;
            let count = (api.FPDFText_CountChars)(text.0);
            ensure!((0..=8_000_000).contains(&count), "单页文字过多");
            let mut out = vec![0u16; count as usize * 2 + 2];
            let used = (api.FPDFText_GetText)(text.0, 0, count, out.as_mut_ptr());
            ensure!(used >= 0 && used as usize <= out.len(), "无法提取 PDF 文本");
            Ok(String::from_utf16_lossy(&out[..used as usize])
                .trim_end_matches('\0')
                .replace("\r\n", "\n"))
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
        let [w, h] = self.size();
        let scale = (width as f32 / w).min(4096. / w.max(h));
        let width = (w * scale).round().max(1.) as usize;
        let height = (h * scale).round().max(1.) as usize;
        let mut pixels = vec![255u8; width * height * 4];
        let api = pdfium::lock()?;
        // Draw a private page when previewing new annotations so undo, copies
        // and future saves never see mutations to the source.
        let private;
        let (page, turns) = if self.notes.is_empty() {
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
                0x01 | 0x10,
            );
        }
        Ok(([width, height], pixels))
    }
    pub(super) fn print(&self, dc: Ptr, width: i32, height: i32) -> Result<()> {
        use windows_sys::Win32::Graphics::Gdi::{GetDeviceCaps, LOGPIXELSX, LOGPIXELSY};
        let [mut w, mut h] = self.size();
        let dpi = |id| unsafe { GetDeviceCaps(dc, id).max(1) as f32 };
        let (dx, dy) = (dpi(LOGPIXELSX as i32), dpi(LOGPIXELSY as i32));
        let (pw, ph) = (width as f32 / dx, height as f32 / dy);
        let turn = (pw > ph) != (w > h);
        if turn {
            std::mem::swap(&mut w, &mut h)
        }
        let scale = (pw / w).min(ph / h).min(1. / 72.);
        let (w, h) = (
            (w * scale * dx).round().max(1.) as i32,
            (h * scale * dy).round().max(1.) as i32,
        );
        let api = pdfium::lock()?;
        let page = api.page(self.src.doc, self.index)?;
        let ok = unsafe {
            (api.FPDF_RenderPage)(
                dc,
                page.0,
                (width - w) / 2,
                (height - h) / 2,
                w,
                h,
                i32::from(turn),
                0x01 | 0x800,
            )
        };
        ensure!(ok != 0, "渲染打印页面失败");
        Ok(())
    }
}
