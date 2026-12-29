use super::Pdf;
use anyhow::{Result, ensure};
use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf, ptr};
use windows_sys::Win32::{
    Foundation::GlobalFree,
    Graphics::Gdi::{self, DeleteDC, GetDeviceCaps, HORZRES, VERTRES},
    Storage::Xps::{AbortDoc, DOCINFOW, EndDoc, EndPage, StartDocW, StartPage},
    System::Memory::{GlobalLock, GlobalSize, GlobalUnlock},
    UI::{
        Controls::Dialogs::*,
        Input::KeyboardAndMouse::GetActiveWindow,
        WindowsAndMessaging::{IDYES, MB_ICONERROR, MB_ICONWARNING, MB_YESNO, MessageBoxW},
    },
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
// There is no console attached to the GUI executable.
pub fn startup_error(reason: &str) {
    let message = wide(&format!(
        "无法启动轻办。请检查显卡驱动和 OpenGL 3.3 支持。\n\n{reason}"
    ));
    unsafe {
        MessageBoxW(
            ptr::null_mut(),
            message.as_ptr(),
            wide("轻办").as_ptr(),
            MB_ICONERROR,
        );
    }
}
fn selected(buf: &[u16], multi: bool) -> Vec<PathBuf> {
    let mut names = buf
        .split(|&v| v == 0)
        .take_while(|s| !s.is_empty())
        .map(|s| PathBuf::from(OsString::from_wide(s)));
    let Some(first) = names.next() else {
        return vec![];
    };
    if multi {
        let many: Vec<_> = names.map(|s| first.join(s)).collect();
        if !many.is_empty() {
            return many;
        }
    }
    vec![first]
}
fn dialog(name: Option<&str>, ext: &str) -> Vec<PathBuf> {
    let wildcard = ext
        .split(',')
        .map(|s| format!("*.{s}"))
        .collect::<Vec<_>>()
        .join(";");
    let label = if ext.starts_with("jpg,") {
        "图片"
    } else if ext.contains(',') {
        "支持的文件"
    } else {
        "文档"
    };
    let filter = wide(&format!("{label} ({wildcard})\0{wildcard}\0"));
    let default_ext = wide(ext);
    let title = wide(if name.is_some() {
        "另存为"
    } else {
        "打开文件"
    });
    let mut buf = vec![0u16; 65536];
    if let Some(name) = name {
        let initial = wide(name);
        if initial.len() < buf.len() {
            buf[..initial.len()].copy_from_slice(&initial);
        }
    }
    // All pointed-to buffers live through the synchronous common dialog.
    unsafe {
        let mut ofn = OPENFILENAMEW {
            lStructSize: size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: GetActiveWindow(),
            lpstrFilter: filter.as_ptr(),
            lpstrTitle: title.as_ptr(),
            nFilterIndex: 1,
            lpstrFile: buf.as_mut_ptr(),
            nMaxFile: buf.len() as u32,
            lpstrDefExt: if name.is_some() {
                default_ext.as_ptr()
            } else {
                ptr::null()
            },
            Flags: OFN_EXPLORER
                | OFN_NOCHANGEDIR
                | OFN_PATHMUSTEXIST
                | OFN_HIDEREADONLY
                | if name.is_some() {
                    OFN_OVERWRITEPROMPT
                } else {
                    OFN_ALLOWMULTISELECT | OFN_FILEMUSTEXIST
                },
            ..Default::default()
        };
        let ok = if name.is_some() {
            GetSaveFileNameW(&mut ofn)
        } else {
            GetOpenFileNameW(&mut ofn)
        };
        if ok == 0 {
            if CommDlgExtendedError() != 0 {
                MessageBoxW(
                    ofn.hwndOwner,
                    wide("无法选择文件，请重试或减少一次选择的文件数量。").as_ptr(),
                    title.as_ptr(),
                    MB_ICONWARNING,
                );
            }
            return vec![];
        }
        selected(&buf, name.is_none())
    }
}
pub fn open_files(ext: &str) -> Vec<PathBuf> {
    dialog(None, ext)
}

pub fn save_file(name: &str, ext: &str) -> Option<PathBuf> {
    let mut path = dialog(Some(name), ext).pop()?;
    if !path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case(ext))
    {
        path.set_extension(ext);
        // The system prompt covered the name the user typed, not a corrected one.
        if path.exists() {
            let message = wide(&format!("文件「{}」已存在。要替换它吗？", path.display()));
            if unsafe {
                MessageBoxW(
                    GetActiveWindow(),
                    message.as_ptr(),
                    wide("另存为").as_ptr(),
                    MB_YESNO | MB_ICONWARNING,
                )
            } != IDYES
            {
                return None;
            }
        }
    }
    Some(path)
}

struct PrintDialog(PRINTDLGW);
impl Drop for PrintDialog {
    fn drop(&mut self) {
        // The common dialog transfers ownership of all three handles to us.
        unsafe {
            if !self.0.hDC.is_null() {
                DeleteDC(self.0.hDC);
            }
            for h in [self.0.hDevMode, self.0.hDevNames] {
                if !h.is_null() {
                    GlobalFree(h);
                }
            }
        }
    }
}
impl PrintDialog {
    /// The driver owns additional data after DEVMODE. Reuse its own defaults
    /// rather than constructing a partial settings block. This call only asks
    /// for defaults, it never submits a print job.
    fn set_paper(&mut self, [w, h]: [f32; 2]) {
        use Gdi::*;
        unsafe {
            let mut defaults = PrintDialog(PRINTDLGW {
                lStructSize: size_of::<PRINTDLGW>() as u32,
                Flags: PD_RETURNDEFAULT,
                ..Default::default()
            });
            if PrintDlgW(&mut defaults.0) == 0 {
                return;
            }
            let mode = defaults.0.hDevMode;
            if mode.is_null() || GlobalSize(mode) < size_of::<DEVMODEW>() {
                return;
            }
            let ptr = GlobalLock(mode).cast::<DEVMODEW>();
            if ptr.is_null() {
                return;
            }
            let d = &mut *ptr;
            if usize::from(d.dmSize) >= size_of::<DEVMODEW>() {
                d.dmFields |= DM_ORIENTATION;
                d.Anonymous1.Anonymous1.dmOrientation = if w > h {
                    DMORIENT_LANDSCAPE
                } else {
                    DMORIENT_PORTRAIT
                } as i16;
                // Win32 DMPAPER_B5 is JIS, not our ISO B5. Leave it to the driver.
                let papers = [
                    (595., 842., DMPAPER_A4),
                    (842., 1191., DMPAPER_A3),
                    (420., 595., DMPAPER_A5),
                    (612., 792., DMPAPER_LETTER),
                    (612., 1008., DMPAPER_LEGAL),
                ];
                if let Some((_, _, paper)) = papers
                    .into_iter()
                    .find(|(x, y, _)| (w.min(h) - x).abs() < 1.5 && (w.max(h) - y).abs() < 1.5)
                {
                    d.dmFields = (d.dmFields & !(DM_PAPERLENGTH | DM_PAPERWIDTH | DM_FORMNAME))
                        | DM_PAPERSIZE;
                    d.Anonymous1.Anonymous1.dmPaperSize = paper as i16;
                    d.Anonymous1.Anonymous1.dmPaperWidth = 0;
                    d.Anonymous1.Anonymous1.dmPaperLength = 0;
                }
            }
            GlobalUnlock(mode);
            self.0.hDevMode = mode;
            self.0.hDevNames = defaults.0.hDevNames;
            defaults.0.hDevMode = ptr::null_mut();
            defaults.0.hDevNames = ptr::null_mut();
        }
    }
}
pub fn print_panel(data: &[u8], title: &str) -> Result<()> {
    Pdf::read(data)?.print_original(title)
}

impl Pdf {
    pub(crate) fn print_original(&self, title: &str) -> Result<()> {
        print_document(self, title)
    }
}

fn print_document(pdf: &Pdf, title: &str) -> Result<()> {
    ensure!(pdf.printable(), "此 PDF 禁止打印");
    let n = pdf.pages.len() as u16;
    let title = wide(title);
    unsafe {
        let mut dialog = PrintDialog(PRINTDLGW {
            lStructSize: size_of::<PRINTDLGW>() as u32,
            hwndOwner: GetActiveWindow(),
            Flags: PD_NOSELECTION
                | PD_RETURNDC
                | PD_USEDEVMODECOPIESANDCOLLATE
                | PD_HIDEPRINTTOFILE,
            nMinPage: 1,
            nMaxPage: n,
            nFromPage: 1,
            nToPage: n,
            nCopies: 1,
            ..Default::default()
        });
        dialog.set_paper(pdf.pages[0].size());
        let d = &mut dialog.0;
        if PrintDlgW(d) == 0 {
            ensure!(
                CommDlgExtendedError() == 0,
                "无法打开打印对话框，请检查打印机设置"
            );
            return Ok(());
        }
        let dc = d.hDC;
        ensure!(!dc.is_null(), "未找到打印设备");
        let (start, end) = if d.Flags & PD_PAGENUMS != 0 {
            (d.nFromPage, d.nToPage)
        } else {
            (1, n)
        };
        ensure!(start > 0 && end >= start && end <= n, "无效的打印页码");
        let info = DOCINFOW {
            cbSize: size_of::<DOCINFOW>() as i32,
            lpszDocName: title.as_ptr(),
            ..Default::default()
        };
        let width = GetDeviceCaps(dc, HORZRES as i32);
        let height = GetDeviceCaps(dc, VERTRES as i32);
        ensure!(
            width > 0 && height > 0 && StartDocW(dc, &info) > 0,
            "无法启动打印"
        );
        let result: Result<()> = (|| {
            for page in &pdf.pages[start as usize - 1..end as usize] {
                ensure!(StartPage(dc) > 0, "打印机无法接收下一页");
                page.print(dc, width, height)?;
                ensure!(EndPage(dc) > 0, "打印页面失败");
            }
            ensure!(EndDoc(dc) > 0, "结束打印失败");
            Ok(())
        })();
        if result.is_err() {
            AbortDoc(dc);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn print_renders_to_memory_without_a_printer() -> Result<()> {
        use windows_sys::Win32::Graphics::Gdi::{
            BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
            DeleteObject, GdiFlush, SelectObject,
        };
        const WIDTH: i32 = 320;
        const HEIGHT: i32 = 440;
        let pdf = Pdf::read(crate::Kind::Pdf.example().1)?;
        let bitmap = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: WIDTH,
                biHeight: -HEIGHT,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        // Use a memory DC, never the user's default printer or print queue.
        unsafe {
            let dc = CreateCompatibleDC(ptr::null_mut());
            ensure!(!dc.is_null(), "memory DC");
            let mut pixels = ptr::null_mut();
            let image =
                CreateDIBSection(dc, &bitmap, DIB_RGB_COLORS, &mut pixels, ptr::null_mut(), 0);
            if image.is_null() {
                DeleteDC(dc);
                anyhow::bail!("memory bitmap");
            }
            let old = SelectObject(dc, image);
            let bytes = (WIDTH * HEIGHT * 4) as usize;
            ptr::write_bytes(pixels.cast::<u8>(), 255, bytes);
            let result = pdf.pages[0].print(dc, WIDTH, HEIGHT);
            GdiFlush();
            let ink = std::slice::from_raw_parts(pixels.cast::<u8>(), bytes)
                .chunks_exact(4)
                .filter(|p| p[2] < 150)
                .count();
            SelectObject(dc, old);
            DeleteObject(image);
            DeleteDC(dc);
            result?;
            assert!(ink > 1000, "empty printed page");
        }
        Ok(())
    }

    #[test]
    fn unicode_single_and_multiselect() {
        let path = r"C:\资料\文件 名.xlsx";
        let mut buf = wide(path);
        buf.extend(wide("ignored"));
        assert_eq!(selected(&buf, false), [PathBuf::from(path)]);
        let many = wide("C:\\资料\0文件 名.xlsx\0演示.pptx\0");
        assert_eq!(
            selected(&many, true),
            [PathBuf::from(path), PathBuf::from(r"C:\资料\演示.pptx")]
        );
    }
}
