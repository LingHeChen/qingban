//! Qingban 0.5.0 native PDFKit and panel bindings, without window callbacks.
//! Windows, panels and PDFKit views stay on the UI thread. Each offscreen
//! writer owns its graphics context and never moves between threads.
use crate::{Align, Style};
use anyhow::{Result, ensure};
use std::{
    cell::OnceCell,
    ffi::{CStr, CString, c_char, c_void},
    fs::File,
    io::{self, Seek, Write},
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    ptr::null,
    rc::Rc,
};
type Ptr = *mut c_void;
unsafe extern "C" {
    fn qb_free(p: Ptr);
    fn qb_release(p: Ptr);
    fn qb_dialog(name: *const c_char, ext: *const c_char) -> *mut c_char;
    fn qb_print_panel(source: Ptr, data: *const u8, len: usize, title: *const c_char) -> i32;
    fn qb_pdf_open(p: *const u8, len: usize, count: *mut usize, flags: *mut i32) -> Ptr;
    fn qb_pdf_open_file(fd: i32, len: usize, count: *mut usize, flags: *mut i32) -> Ptr;
    fn qb_pdf_size(p: Ptr, i: usize, size: *mut f32);
    fn qb_pdf_notes(p: Ptr, i: usize) -> *mut c_char;
    fn qb_pdf_links(p: Ptr, i: usize, turns: i32) -> *mut c_char;
    fn qb_pdf_link_crop(p: Ptr, i: usize, turns: i32, out: *mut f32) -> i32;
    fn qb_pdf_text(p: Ptr, i: usize) -> *mut c_char;
    fn qb_pdf_compare_text(p: Ptr, i: usize) -> *mut c_char;
    fn qb_pdf_character_rects(p: Ptr, i: usize, turns: i32, rects: *mut f32, length: usize) -> i32;
    fn qb_pdf_compare_rects(
        p: Ptr,
        i: usize,
        turns: i32,
        start: usize,
        len: usize,
        rects: *mut f32,
        capacity: usize,
    ) -> usize;
    fn qb_pdf_original_view(p: Ptr) -> *const u8;
    fn qb_pdf_draw(
        p: Ptr,
        i: usize,
        turns: i32,
        notes: *const c_char,
        pixels: *mut u8,
        w: usize,
        h: usize,
    ) -> i32;
    fn qb_pdf_new(source: Ptr) -> Ptr;
    fn qb_pdf_edit(out: Ptr, i: usize, turns: i32, notes: *const c_char) -> i32;
    fn qb_pdf_append(out: Ptr, p: Ptr, i: usize, turns: i32, notes: *const c_char) -> i32;
    fn qb_pdf_bytes(out: Ptr, redraw: i32, len: *mut usize) -> Ptr;
    fn qb_writer() -> Ptr;
    fn qb_begin(w: Ptr, width: f32, height: f32);
    fn qb_end(w: Ptr);
    fn qb_finish(w: Ptr, len: *mut usize) -> Ptr;
    fn qb_geom(kind: i32, rc: *const f32, color: u32);
    fn qb_picture(data: *const u8, len: usize, rc: *const f32);
    fn qb_font_available(name: *const c_char) -> i32;
    fn qb_line_ratio(family: *const c_char) -> f32;
    fn qb_text_width(text: *const c_char, size: f32, flags: i32, family: *const c_char) -> f32;
    fn qb_text(
        text: *const c_char,
        rc: *const f32,
        color: u32,
        size: f32,
        flags: i32,
        align: i32,
        draw: i32,
        family: *const c_char,
        baseline: f32,
    ) -> f32;
}
pub(crate) fn line_ratio(name: &str) -> f32 {
    unsafe { qb_line_ratio(c(name).as_ptr()) }.clamp(1., 2.)
}
pub(crate) fn font_available(name: &str) -> bool {
    unsafe { qb_font_available(c(name).as_ptr()) != 0 }
}
struct Handle(Ptr);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { qb_release(self.0) }
    }
}
fn string(p: *mut c_char) -> Option<String> {
    if p.is_null() {
        return None;
    }
    unsafe {
        let result = CStr::from_ptr(p).to_string_lossy().into_owned();
        qb_free(p.cast());
        Some(result)
    }
}
fn c(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap()
}
fn data(get: impl FnOnce(*mut usize) -> Ptr) -> Result<Vec<u8>> {
    let mut len = 0;
    let p = get(&mut len);
    ensure!(!p.is_null(), "生成 PDF 失败");
    unsafe {
        let v = std::slice::from_raw_parts(p.cast::<u8>(), len).to_vec();
        qb_free(p);
        Ok(v)
    }
}
pub fn open_files(ext: &str) -> Vec<PathBuf> {
    string(unsafe { qb_dialog(null(), c(ext).as_ptr()) })
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}
pub fn save_file(name: &str, ext: &str) -> Option<PathBuf> {
    let mut p = PathBuf::from(string(unsafe {
        qb_dialog(c(name).as_ptr(), c(ext).as_ptr())
    })?);
    if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext)) {
        p.set_extension(ext);
    }
    Some(p)
}

#[derive(Clone, serde::Serialize)]
pub struct Note {
    pub x: f32,
    pub y: f32,
    pub text: String,
    pub inline: bool,
    pub size: f32,
}
pub(crate) struct Source {
    handle: Handle,
    snapshot: Option<File>,
    pub(crate) checks: crate::pdf_source::SourceChecks,
    pub(crate) count: usize,
    pub(crate) len: usize,
    flags: i32,
    pub(crate) form_hint: bool,
}
#[derive(Clone)]
pub struct Page {
    pub(crate) src: Rc<Source>,
    pub(crate) index: usize,
    pub(crate) turns: i32,
    pub(crate) items: crate::pdf_edit::Cache,
    pub(crate) preserve_content: bool,
    pub(crate) merged: bool,
    pub notes: Vec<Note>,
    text: Rc<OnceCell<String>>,
    original_notes: Rc<OnceCell<Vec<String>>>,
    size: Rc<OnceCell<[f32; 2]>>,
}
impl Page {
    pub(crate) fn copy_source_to(&self, out: &mut File, _target: &Path) -> Result<()> {
        if let Some(mut file) = self.src.snapshot.as_ref() {
            file.rewind()?;
            ensure!(
                io::copy(&mut file, out)? == self.src.len as u64,
                "PDF 副本写入不完整"
            );
        } else {
            out.write_all(self.source_bytes()?)?;
        }
        Ok(())
    }

    pub(crate) fn source_bytes(&self) -> Result<&[u8]> {
        let ptr = unsafe { qb_pdf_original_view(self.src.handle.0) };
        ensure!(!ptr.is_null(), "无法读取 PDF 原始数据");
        // SAFETY: Both native readers retain an immutable NSData of exactly this
        // length. The page keeps QBSource alive for the entire borrow.
        Ok(unsafe { std::slice::from_raw_parts(ptr, self.src.len) })
    }
    pub fn size(&self) -> [f32; 2] {
        let mut wh = *self.size.get_or_init(|| {
            let mut wh = [0f32; 2];
            unsafe { qb_pdf_size(self.src.handle.0, self.index, wh.as_mut_ptr()) };
            if wh.iter().any(|&n| !(1.0..=50000.).contains(&n)) {
                [595., 842.]
            } else {
                wh
            }
        });
        if self.turns % 2 != 0 {
            wh.swap(0, 1)
        }
        wh
    }
    pub fn copyable(&self) -> bool {
        self.src.flags & 2 != 0
    }
    pub fn text(&self) -> &str {
        if !self.copyable() {
            return "";
        }
        self.text.get_or_init(|| {
            string(unsafe { qb_pdf_text(self.src.handle.0, self.index) }).unwrap_or_default()
        })
    }
    pub(crate) fn comparison_text(&self) -> Result<String> {
        ensure!(self.copyable(), "此 PDF 不允许提取文字");
        string(unsafe { qb_pdf_compare_text(self.src.handle.0, self.index) })
            .ok_or_else(|| anyhow::anyhow!("无法读取 PDF 页面文字"))
    }
    pub(crate) fn character_rects(&self) -> Result<(String, Vec<[f32; 4]>, i32)> {
        let text = self.comparison_text()?;
        let n = text.encode_utf16().count();
        ensure!(
            n <= crate::pdf_edit::MAX_SELECTION_UNITS,
            "单页文字过多，请使用复制本页文字"
        );
        let mut rects = vec![[0.; 4]; n];
        // SAFETY: one rect (four floats) per UTF-16 unit, validated by PDFKit.
        let turns = unsafe {
            qb_pdf_character_rects(
                self.src.handle.0,
                self.index,
                self.turns,
                rects.as_mut_ptr().cast(),
                n,
            )
        };
        ensure!((0..4).contains(&turns), "无法定位本页文字");
        Ok((text, rects, turns))
    }
    pub(crate) fn comparison_rects(&self, range: std::ops::Range<usize>) -> Vec<[f32; 4]> {
        let mut rects = vec![[0.; 4]; 64];
        let n = unsafe {
            qb_pdf_compare_rects(
                self.src.handle.0,
                self.index,
                self.turns,
                range.start,
                range.len(),
                rects.as_mut_ptr().cast(),
                rects.len(),
            )
        };
        rects.truncate(n);
        rects
    }
    pub fn existing_notes(&self) -> &[String] {
        self.original_notes.get_or_init(|| {
            string(unsafe { qb_pdf_notes(self.src.handle.0, self.index) })
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default()
        })
    }
    pub(crate) fn native_links(&self) -> Vec<crate::pdf_edit::navigation::NativeLink> {
        string(unsafe { qb_pdf_links(self.src.handle.0, self.index, self.turns) })
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
    pub fn destination_point(&self, point: [f32; 2]) -> Option<[f32; 2]> {
        let mut crop = [0.; 4];
        let rotation = unsafe {
            qb_pdf_link_crop(self.src.handle.0, self.index, self.turns, crop.as_mut_ptr())
        };
        let space = crate::pdf_edit::Space { crop, rotation };
        let xy = space.to_view(point);
        (rotation >= 0 && xy.iter().all(|v| v.is_finite())).then_some(xy)
    }
    pub fn rotate(&mut self) {
        self.turns = (self.turns + 1) % 4;
        self.items = Default::default();
        for n in &mut self.notes {
            (n.x, n.y) = (1. - n.y, n.x);
        }
    }
    fn notes_json(&self) -> Option<CString> {
        if self.notes.is_empty() {
            return None;
        }
        Some(c(&serde_json::to_string(&self.notes).unwrap_or_default()))
    }
    pub fn render(&self, width: usize) -> Result<([usize; 2], Vec<u8>)> {
        let [width, height] = self.render_size(width);
        let mut pixels = vec![255; width * height * 4];
        let notes = self.notes_json();
        let ok = unsafe {
            qb_pdf_draw(
                self.src.handle.0,
                self.index,
                self.turns,
                notes.as_ref().map_or(null(), |s| s.as_ptr()),
                pixels.as_mut_ptr(),
                width,
                height,
            )
        };
        ensure!(ok == 1, "本页渲染失败");
        Ok(([width, height], pixels))
    }
}
#[derive(Clone)]
pub struct Pdf {
    pub pages: Vec<Page>,
}
impl Pdf {
    pub(crate) fn open(path: &Path) -> Result<Self> {
        let (file, len) = crate::pdf_source::snapshot::open(path)?;
        let mut count = 0;
        let mut flags = 0;
        // SAFETY: The anonymous snapshot never changes. NSData owns the
        // mapping independently of the descriptor used for streaming copies.
        let handle =
            Handle(unsafe { qb_pdf_open_file(file.as_raw_fd(), len, &mut count, &mut flags) });
        Self::from_source(handle, count, flags, len, Some(file))
    }
    pub fn read(data: &[u8]) -> Result<Self> {
        let mut count = 0;
        let mut flags = 0;
        let handle =
            Handle(unsafe { qb_pdf_open(data.as_ptr(), data.len(), &mut count, &mut flags) });
        Self::from_source(handle, count, flags, data.len(), None)
    }
    fn from_source(
        handle: Handle,
        count: usize,
        flags: i32,
        len: usize,
        snapshot: Option<File>,
    ) -> Result<Self> {
        ensure!(
            !handle.0.is_null() && count > 0,
            "无法打开此 PDF，请检查密码保护或文件完整性"
        );
        ensure!(count <= 50000, "PDF 页数超过上限");
        let src = Rc::new(Source {
            handle,
            snapshot,
            checks: Default::default(),
            count,
            len,
            flags,
            form_hint: flags & 8 != 0,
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
                    text: Rc::default(),
                    original_notes: Rc::default(),
                    size: Rc::default(),
                })
                .collect(),
        })
    }
    pub(crate) fn native_editable(&self) -> bool {
        self.pages.iter().all(|p| p.src.flags & 1 != 0)
    }
    pub fn printable(&self) -> bool {
        self.pages.iter().all(|p| p.src.flags & 4 != 0)
    }
    pub fn bytes(&self) -> Result<Vec<u8>> {
        ensure!(!self.pages.is_empty(), "至少需要一页");
        let src = &self.pages[0].src;
        if let Some(page) = self.unaltered_source() {
            return Ok(page.source_bytes()?.to_vec());
        }
        let same_pages = self.source_in_order();
        ensure!(self.editable(), "此 PDF 限制编辑");
        if (!same_pages
            || (self.has_form_hint() || self.pages[0].merged)
                && self.pages.iter().all(|p| p.notes.is_empty()))
            && self.complete_source()
        {
            return self.reordered_bytes();
        }
        ensure!(
            same_pages || self.pages.iter().all(|p| !p.src.form_hint),
            "无法拆分交互表单，已保留原件"
        );
        let original = if same_pages {
            src.handle.0
        } else {
            std::ptr::null_mut()
        };
        let out = Handle(unsafe { qb_pdf_new(original) });
        ensure!(!out.0.is_null(), "无法创建 PDF 文档");
        for p in &self.pages {
            if same_pages && p.turns == 0 && p.notes.is_empty() {
                continue;
            }
            let notes = p.notes_json();
            let ptr = notes.as_ref().map_or(null(), |s| s.as_ptr());
            let result = unsafe {
                if same_pages {
                    qb_pdf_edit(out.0, p.index, p.turns, ptr)
                } else {
                    qb_pdf_append(out.0, p.src.handle.0, p.index, p.turns, ptr)
                }
            };
            ensure!(result == 1, "写入 PDF 页面失败");
        }
        let redraw = same_pages && self.pages.iter().any(|p| p.notes.iter().any(|a| a.inline));
        let bytes = data(|n| unsafe { qb_pdf_bytes(out.0, i32::from(redraw), n) })?;
        self.restore_content(bytes)
    }
}

pub(crate) struct Writer(Handle, bool);
impl Writer {
    pub fn new() -> Result<Self> {
        let w = Handle(unsafe { qb_writer() });
        ensure!(!w.0.is_null(), "无法建立 PDF 输出");
        Ok(Self(w, false))
    }
    pub fn page(&mut self, w: f32, h: f32) {
        unsafe {
            if self.1 {
                qb_end(self.0.0)
            }
            qb_begin(self.0.0, w, h)
        }
        self.1 = true;
    }
    pub fn geom(&self, kind: i32, r: [f32; 4], color: u32) {
        unsafe { qb_geom(kind, r.as_ptr(), color) }
    }
    pub fn picture(&self, bytes: &[u8], r: [f32; 4]) {
        unsafe { qb_picture(bytes.as_ptr(), bytes.len(), r.as_ptr()) }
    }
    pub fn advance(&self, text: &str, style: Style) -> f32 {
        let font = style.font.map(c);
        unsafe {
            qb_text_width(
                c(text).as_ptr(),
                style.size,
                style.bold as i32 + 2 * style.italic as i32,
                font.as_ref().map_or(std::ptr::null(), |s| s.as_ptr()),
            )
        }
    }
    pub fn line(&mut self, text: &str, r: [f32; 4], style: Style) {
        self.line_at(text, r, style, None);
    }
    pub fn line_at(&mut self, text: &str, r: [f32; 4], style: Style, baseline: Option<f32>) {
        self.draw_text(text, r, style, 2, baseline);
    }
    pub fn text(&self, s: &str, r: [f32; 4], st: Style, draw: bool) -> f32 {
        self.draw_text(s, r, st, draw as i32, None)
    }
    fn draw_text(&self, s: &str, r: [f32; 4], st: Style, draw: i32, baseline: Option<f32>) -> f32 {
        let flags = st.bold as i32 + 2 * st.italic as i32 + 4 * st.underline as i32;
        let align = match st.align {
            Align::Left => 0,
            Align::Center => 1,
            Align::Right => 2,
        };
        let font = st.font.map(c);
        unsafe {
            qb_text(
                c(s).as_ptr(),
                r.as_ptr(),
                st.color,
                st.size,
                flags,
                align,
                draw,
                font.as_ref().map_or(std::ptr::null(), |s| s.as_ptr()),
                baseline.unwrap_or(-1.),
            )
        }
    }
    pub fn finish(mut self) -> Result<Vec<u8>> {
        if self.1 {
            unsafe { qb_end(self.0.0) }
            self.1 = false
        }
        data(|n| unsafe { qb_finish(self.0.0, n) })
    }
}
impl Drop for Writer {
    fn drop(&mut self) {
        if self.1 {
            unsafe { qb_end(self.0.0) }
        }
    }
}

impl Pdf {
    pub(crate) fn print_original(&self, title: &str) -> Result<()> {
        print_document(Some(&self.pages[0].src), &[], title)
    }
}

pub fn print_panel(data: &[u8], title: &str) -> Result<()> {
    print_document(None, data, title)
}

fn print_document(source: Option<&Source>, data: &[u8], title: &str) -> Result<()> {
    let handle = source.map_or(std::ptr::null_mut(), |s| s.handle.0);
    // SAFETY: The synchronous print operation borrows the live document.
    // Generated output instead supplies immutable bytes copied by PDFKit.
    ensure!(
        unsafe { qb_print_panel(handle, data.as_ptr(), data.len(), c(title).as_ptr()) } != 0,
        "无法打开打印对话框，或当前 PDF 禁止打印"
    );
    Ok(())
}
