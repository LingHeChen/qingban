//! Small subset of PDFium's public C ABI. The app loads the packaged
//! 64-bit build, never from the document's directory or PATH.
use anyhow::{Context, Result, ensure};
use libloading::os::windows::Library;
use std::{
    ffi::{c_char, c_void},
    sync::{Mutex, MutexGuard, OnceLock},
};
use windows_sys::Win32::System::LibraryLoader::LOAD_LIBRARY_SEARCH_SYSTEM32;

pub(super) type Ptr = *mut c_void;
type Close = unsafe extern "system" fn(Ptr);
// FPDF_FILEACCESS uses unsigned long (32 bits even on Win64). PDFium
// borrows this structure and its callback context until CloseDocument.
#[repr(C)]
pub(super) struct FileAccess {
    pub(super) len: u32,
    pub(super) get_block: unsafe extern "C" fn(Ptr, u32, *mut u8, u32) -> i32,
    pub(super) param: Ptr,
}
#[repr(C)]
struct Sink {
    version: i32,
    write: unsafe extern "C" fn(*mut Sink, *const u8, u32) -> i32,
    bytes: Vec<u8>,
}

macro_rules! api {
    ($(fn $name:ident($($ty:ty),*) $(-> $ret:ty)?;)+) => {
        #[allow(non_snake_case)]
        pub(super) struct Api {
            _dll: Library,
            $(pub(super) $name: unsafe extern "system" fn($($ty),*) $(-> $ret)?,)+
        }
        impl Api {
            fn load() -> Result<Self> {
                let path = std::env::current_exe()?.with_file_name("pdfium.dll");
                // The DLL stays alive in the process-wide Api. Function signatures
                // match the x64 public headers of the pinned PDFium build.
                unsafe {
                    let dll = Library::load_with_flags(&path,LOAD_LIBRARY_SEARCH_SYSTEM32)
                        .context("无法加载 pdfium.dll，请完整解压轻办并保留同目录下的文件")?;
                    let api = Self {
                        $($name:*dll.get(concat!(stringify!($name),"\0").as_bytes())?,)+
                        _dll:dll
                    };
                    (api.FPDF_InitLibrary)();
                    Ok(api)
                }
            }
        }
    }
}

api! {
    fn FPDF_InitLibrary();
    fn FPDF_LoadMemDocument64(*const u8, usize, *const c_char) -> Ptr;
    fn FPDF_LoadCustomDocument(*const FileAccess, *const c_char) -> Ptr;
    fn FPDF_CreateNewDocument() -> Ptr;
    fn FPDF_GetPageCount(Ptr) -> i32;
    fn FPDF_GetSecurityHandlerRevision(Ptr) -> i32;
    fn FPDF_GetDocPermissions(Ptr) -> u32;
    fn FPDF_GetFormType(Ptr) -> i32;
    fn FPDF_CloseDocument(Ptr);
    fn FPDF_LoadPage(Ptr,i32) -> Ptr;
    fn FPDF_ClosePage(Ptr);
    fn FPDF_GetPageSizeByIndexF(Ptr,i32,*mut f32) -> i32;
    fn FPDF_GetPageWidthF(Ptr) -> f32;
    fn FPDF_GetPageHeightF(Ptr) -> f32;
    fn FPDFPage_GetRotation(Ptr) -> i32;
    fn FPDFPage_SetRotation(Ptr,i32);
    fn FPDFPage_Flatten(Ptr,i32) -> i32;
    fn FPDFBitmap_CreateEx(i32,i32,i32,Ptr,i32) -> Ptr;
    fn FPDFBitmap_Destroy(Ptr);
    fn FPDF_RenderPageBitmap(Ptr,Ptr,i32,i32,i32,i32,i32,i32);
    fn FPDF_RenderPage(Ptr,Ptr,i32,i32,i32,i32,i32,i32) -> i32;
    fn FPDFText_LoadPage(Ptr) -> Ptr;
    fn FPDFText_ClosePage(Ptr);
    fn FPDFText_CountChars(Ptr) -> i32;
    fn FPDFText_IsGenerated(Ptr,i32) -> i32;
    fn FPDFText_GetCharAngle(Ptr,i32) -> f32;
    fn FPDFText_GetText(Ptr,i32,i32,*mut u16) -> i32;
    fn FPDFText_GetCharIndexFromTextIndex(Ptr,i32) -> i32;
    fn FPDFText_GetCharOrigin(Ptr,i32,*mut f64,*mut f64) -> i32;
    fn FPDFText_GetCharBox(Ptr,i32,*mut f64,*mut f64,*mut f64,*mut f64) -> i32;
    fn FPDFText_CountRects(Ptr,i32,i32) -> i32;
    fn FPDFText_GetRect(Ptr,i32,*mut f64,*mut f64,*mut f64,*mut f64) -> i32;
    fn FPDF_PageToDevice(Ptr,i32,i32,i32,i32,i32,f64,f64,*mut i32,*mut i32) -> i32;
    fn FPDFPage_GetAnnotCount(Ptr) -> i32;
    fn FPDFPage_GetAnnot(Ptr,i32) -> Ptr;
    fn FPDFAnnot_GetSubtype(Ptr) -> i32;
    fn FPDFAnnot_GetFlags(Ptr) -> i32;
    fn FPDFAnnot_GetLink(Ptr) -> Ptr;
    fn FPDFLink_GetAnnotRect(Ptr,*mut f32) -> i32;
    fn FPDFLink_GetDest(Ptr,Ptr) -> Ptr;
    fn FPDFLink_GetAction(Ptr) -> Ptr;
    fn FPDFAction_GetType(Ptr) -> u32;
    fn FPDFAction_GetDest(Ptr,Ptr) -> Ptr;
    fn FPDFAction_GetURIPath(Ptr,Ptr,Ptr,u32) -> u32;
    fn FPDFDest_GetDestPageIndex(Ptr,Ptr) -> i32;
    fn FPDFDest_GetLocationInPage(Ptr,*mut i32,*mut i32,*mut i32,*mut f32,*mut f32,*mut f32) -> i32;
    fn FPDFPage_CloseAnnot(Ptr);
    fn FPDFPage_CreateAnnot(Ptr,i32) -> Ptr;
    fn FPDFAnnot_GetStringValue(Ptr,*const c_char,*mut u16,u32) -> u32;
    fn FPDFAnnot_SetStringValue(Ptr,*const c_char,*const u16) -> i32;
    fn FPDFAnnot_SetAP(Ptr,i32,*const u16) -> i32;
    fn FPDFAnnot_SetRect(Ptr,*const f32) -> i32;
    fn FPDFAnnot_SetFlags(Ptr,i32) -> i32;
    fn FPDFAnnot_SetColor(Ptr,i32,u32,u32,u32,u32) -> i32;
    fn FPDF_DeviceToPage(Ptr,i32,i32,i32,i32,i32,i32,i32,*mut f64,*mut f64) -> i32;
    fn FPDF_ImportPagesByIndex(Ptr,Ptr,*const i32,u32,i32) -> i32;
    fn FPDF_SaveAsCopy(Ptr,Ptr,u32) -> i32;
}

pub(super) fn lock() -> Result<MutexGuard<'static, Api>> {
    // PDFium is not reentrant. Keep the guard for the entire operation and
    // release temporary pages, annotations and bitmaps before unlocking.
    static API: OnceLock<Result<Mutex<Api>, String>> = OnceLock::new();
    let api = API
        .get_or_init(|| Api::load().map(Mutex::new).map_err(|e| format!("{e:#}")))
        .as_ref()
        .map_err(|msg| anyhow::anyhow!("{msg}"))?;
    Ok(api.lock().unwrap_or_else(|p| p.into_inner()))
}

pub(super) struct Handle(pub(super) Ptr, Close);
impl Handle {
    pub(super) fn new(ptr: Ptr, close: Close) -> Result<Self> {
        ensure!(!ptr.is_null(), "无法读取 PDF 资源");
        Ok(Self(ptr, close))
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { (self.1)(self.0) }
    }
}
impl Api {
    pub(super) fn text_page(&self, page: Ptr) -> Result<(Handle, i32)> {
        let text = Handle::new(
            unsafe { (self.FPDFText_LoadPage)(page) },
            self.FPDFText_ClosePage,
        )?;
        let count = unsafe { (self.FPDFText_CountChars)(text.0) };
        ensure!((0..=8_000_000).contains(&count), "单页文字过多");
        Ok((text, count))
    }

    // PDFium reports the glyph angle independently of the page's /Rotate.
    // Keep sideways runs (including headers and page numbers) together when
    // they are the main writing direction. Ignore synthesized line breaks and
    // diagonal watermarks. Bound the work while holding the shared PDFium lock.
    pub(super) fn reading_rotation(&self, text: Ptr, count: i32) -> i32 {
        let mut votes = [0u32; 4];
        for i in (0..count).step_by((count as usize).div_ceil(2048).max(1)) {
            if unsafe { (self.FPDFText_IsGenerated)(text, i) } != 0 {
                continue;
            }
            let angle = unsafe { (self.FPDFText_GetCharAngle)(text, i) };
            let turns = -angle / std::f32::consts::FRAC_PI_2;
            if (turns - turns.round()).abs() < 0.02 {
                votes[(turns.round() as i32).rem_euclid(4) as usize] += 1;
            }
        }
        let mut best = 0;
        for i in 1..4 {
            if votes[i] > votes[best] {
                best = i;
            }
        }
        best as i32
    }

    pub(super) fn page(&self, doc: Ptr, index: i32) -> Result<Handle> {
        Handle::new(
            unsafe { (self.FPDF_LoadPage)(doc, index) },
            self.FPDF_ClosePage,
        )
    }
    pub(super) fn open(&self, data: &[u8]) -> Result<Ptr> {
        let p =
            unsafe { (self.FPDF_LoadMemDocument64)(data.as_ptr(), data.len(), std::ptr::null()) };
        ensure!(!p.is_null(), "无法读取 PDF，请检查文件是否加密或损坏");
        Ok(p)
    }
    pub(super) fn blank(&self) -> Result<Handle> {
        Handle::new(
            unsafe { (self.FPDF_CreateNewDocument)() },
            self.FPDF_CloseDocument,
        )
    }
    pub(super) fn append(&self, out: Ptr, src: Ptr, i: i32, at: i32) -> Result<()> {
        ensure!(
            unsafe { (self.FPDF_ImportPagesByIndex)(out, src, &i, 1, at) } != 0,
            "无法复制 PDF 第 {} 页",
            i + 1
        );
        Ok(())
    }
    pub(super) fn finalize_annotations(&self, page: Ptr) -> Result<()> {
        let mut pixel = [255u8; 4];
        unsafe {
            let bitmap = Handle::new(
                (self.FPDFBitmap_CreateEx)(1, 1, 4, pixel.as_mut_ptr().cast(), 4),
                self.FPDFBitmap_Destroy,
            )?;
            (self.FPDF_RenderPageBitmap)(bitmap.0, page, 0, 0, 1, 1, 0, 1);
        }
        Ok(())
    }
    pub(super) fn save(&self, doc: Ptr) -> Result<Vec<u8>> {
        unsafe extern "C" fn write(sink: *mut Sink, p: *const u8, len: u32) -> i32 {
            if len == 0 {
                return 1;
            }
            if sink.is_null() || p.is_null() {
                return 0;
            }
            // Called synchronously by FPDF_SaveAsCopy. The first two fields
            // of Sink match FPDF_FILEWRITE, followed by our own buffer.
            unsafe {
                let out = &mut (*sink).bytes;
                if out.try_reserve(len as usize).is_err() {
                    return 0;
                }
                out.extend_from_slice(std::slice::from_raw_parts(p, len as usize));
            }
            1
        }
        let mut sink = Sink {
            version: 1,
            write,
            bytes: vec![],
        };
        ensure!(
            unsafe { (self.FPDF_SaveAsCopy)(doc, (&mut sink as *mut Sink).cast(), 2) } != 0
                && !sink.bytes.is_empty(),
            "PDF 写入失败"
        );
        Ok(sink.bytes)
    }
}
