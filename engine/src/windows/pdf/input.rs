//! PDFium keeps a borrowed FPDF_FILEACCESS for the life of the document.
//! Keep it and its context in one stable allocation shared by every view.
use super::{Api, Ptr, pdfium::FileAccess};
use anyhow::{Context, Result, ensure};
use std::{
    cell::{OnceCell, RefCell},
    fs::File,
    io::{self, Read, Seek, Write},
    os::windows::fs::{FileExt, OpenOptionsExt},
    path::Path,
    ptr,
    rc::Rc,
};
use windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION;

pub(super) struct Input {
    pub(super) len: usize,
    access: Option<FileAccess>,
    bytes: OnceCell<Vec<u8>>,
    disk: RefCell<Option<Disk>>,
}

struct Disk {
    file: File,
    private: bool,
    // PDFium probes many small, adjacent ranges while reading the xref and
    // parsing page dictionaries. Keep one window, independent of file size.
    window: Vec<u8>,
    start: usize,
    used: usize,
}

impl Input {
    pub(super) fn memory(data: Vec<u8>) -> Rc<Self> {
        Rc::new(Self {
            len: data.len(),
            access: None,
            bytes: OnceCell::from(data),
            disk: RefCell::new(None),
        })
    }

    pub(super) fn file(path: &Path) -> Result<Rc<Self>> {
        // Deny in-place writes, but permit a new version to replace the path.
        // Our handle stays on the original file even after a rename.
        const FILE_SHARE_READ: u32 = 1;
        const FILE_SHARE_DELETE: u32 = 4;
        let (mut file, private) = match File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
            .open(path)
        {
            Ok(file) => (file, false),
            Err(e) if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32) => {
                // An existing writer may still permit reads. Only hold a
                // shared lock while taking a private delete-on-close copy.
                let file = File::open(path)?;
                file.try_lock_shared().context("PDF 正在写入，请稍后重试")?;
                (file, true)
            }
            Err(e) => return Err(e.into()),
        };
        let meta = file.metadata()?;
        ensure!(meta.is_file() && meta.len() > 0, "需要非空的 PDF 文件");
        ensure!(meta.len() <= u32::MAX as u64, "无法打开 4 GiB 及以上的 PDF");
        let len = meta.len() as usize;
        if private {
            let copy = snapshot(&mut file, len)?;
            file.unlock()?;
            file = copy;
        }
        Ok(Rc::<Self>::new_cyclic(|this| Self {
            len,
            access: Some(FileAccess {
                len: len as u32,
                get_block,
                param: this.as_ptr().cast_mut().cast(),
            }),
            bytes: OnceCell::new(),
            disk: RefCell::new(Some(Disk {
                file,
                private,
                window: vec![0; len.min(64 * 1024)],
                start: 0,
                used: 0,
            })),
        }))
    }

    pub(super) fn open(&self, api: &Api) -> Result<Ptr> {
        if let Some(bytes) = self.bytes.get() {
            return api.open(bytes);
        }
        let access = self.access.as_ref().context("PDF 文件不可用")?;
        let doc = unsafe { (api.FPDF_LoadCustomDocument)(access, ptr::null()) };
        ensure!(!doc.is_null(), "无法读取 PDF，请检查文件是否加密或损坏");
        Ok(doc)
    }

    pub(super) fn to_vec(&self) -> Result<Vec<u8>> {
        if let Some(bytes) = self.bytes.get() {
            return Ok(bytes.clone());
        }
        let mut disk = self.disk.borrow_mut();
        let file = &mut disk.as_mut().context("PDF 文件不可用")?.file;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(self.len)
            .context("读取 PDF 的内存不足")?;
        file.rewind()?;
        file.take(self.len as u64).read_to_end(&mut bytes)?;
        ensure!(bytes.len() == self.len, "PDF 文件读取不完整");
        Ok(bytes)
    }

    pub(super) fn bytes(&self) -> Result<&[u8]> {
        if let Some(bytes) = self.bytes.get() {
            return Ok(bytes);
        }
        // The edit/snapshot path needs contiguous bytes. Switch all existing
        // callbacks to them before closing the handle for atomic replacement.
        let bytes = self.to_vec()?;
        let original = self.bytes.get_or_init(|| bytes);
        self.disk.take();
        Ok(original)
    }

    pub(super) fn copy_to(&self, out: &mut File, target: &Path) -> Result<()> {
        if let Some(bytes) = self.bytes.get() {
            out.write_all(bytes)?;
            return Ok(());
        }
        let mut state = self.disk.borrow_mut();
        let disk = state.as_mut().context("PDF 文件不可用")?;
        // MoveFileEx can fail when the destination is still open. Detach
        // only on an actual replacement (including hard-link aliases).
        if !disk.private
            && target.try_exists()?
            && same_file::Handle::from_file(disk.file.try_clone()?)?
                == same_file::Handle::from_path(target)?
        {
            disk.file = snapshot(&mut disk.file, self.len)?;
            disk.private = true;
        }
        copy_exact(&mut disk.file, out, self.len)
    }
}

fn copy_exact(file: &mut File, out: &mut File, len: usize) -> Result<()> {
    file.rewind()?;
    let copied = io::copy(&mut file.take(len as u64), out)?;
    ensure!(
        copied == len as u64 && file.metadata()?.len() == copied,
        "PDF 文件读取不完整"
    );
    Ok(())
}

fn snapshot(file: &mut File, len: usize) -> Result<File> {
    let modified = file.metadata()?.modified()?;
    let mut copy = tempfile::tempfile()?;
    copy_exact(file, &mut copy, len)?;
    ensure!(
        file.metadata()?.modified()? == modified,
        "原 PDF 已发生变化，请重新打开"
    );
    copy.sync_all()?;
    Ok(copy)
}

impl Disk {
    fn block(&mut self, pos: usize) -> Option<&[u8]> {
        if pos < self.start || pos - self.start >= self.used {
            // Align the window so a backwards scan of the trailer can reuse
            // it too. Keep reading after short reads until pos is covered.
            self.start = pos - pos % self.window.len();
            self.used = 0;
            while self.start + self.used <= pos {
                let offset = (self.start + self.used) as u64;
                match self.file.seek_read(&mut self.window[self.used..], offset) {
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Ok(0) | Err(_) => return None,
                    Ok(n) => self.used += n,
                }
            }
        }
        self.window.get(pos - self.start..self.used)
    }
}

// Called synchronously under PDFium's lock. Do not call back into PDFium.
// The C output buffer need not be initialized, so copy into it via raw
// pointers rather than constructing a Rust byte slice over its contents.
unsafe extern "C" fn get_block(param: Ptr, offset: u32, out: *mut u8, size: u32) -> i32 {
    if param.is_null() || (size != 0 && out.is_null()) {
        return 0;
    }
    // Rc::new_cyclic supplies this address. Source closes both document
    // handles before releasing its Rc<Input>, including on error paths.
    let input = unsafe { &*param.cast::<Input>() };
    let start = offset as usize;
    let Some(end) = start.checked_add(size as usize).filter(|n| *n <= input.len) else {
        return 0;
    };
    if size == 0 {
        return 1;
    }
    if let Some(bytes) = input.bytes.get() {
        unsafe { ptr::copy_nonoverlapping(bytes.as_ptr().add(start), out, size as usize) };
        return 1;
    }
    let Ok(mut state) = input.disk.try_borrow_mut() else {
        return 0;
    };
    let Some(disk) = state.as_mut() else {
        return 0;
    };
    let mut pos = start;
    while pos < end {
        let Some(block) = disk.block(pos) else {
            return 0;
        };
        let n = block.len().min(end - pos);
        unsafe { ptr::copy_nonoverlapping(block.as_ptr(), out.add(pos - start), n) };
        pos += n;
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn read(input: &Input, at: u32, out: &mut [u8]) -> bool {
        let access = input.access.as_ref().unwrap();
        unsafe { (access.get_block)(access.param, at, out.as_mut_ptr(), out.len() as u32) != 0 }
    }

    #[test]
    fn ranges_survive_streaming_save_and_replacement() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("original.pdf");
        let original: Vec<_> = (0..140_000).map(|i| (i % 251) as u8).collect();
        fs::write(&path, &original)?;
        let input = Input::file(&path)?;
        let mut block = vec![0; 70_000];
        assert!(read(&input, 15, &mut block));
        assert_eq!(block, original[15..70_015]);
        assert!(!read(&input, u32::MAX, &mut block));
        assert!(!read(&input, 70_001, &mut block));
        assert!(File::options().write(true).open(&path).is_err());

        let copy = dir.path().join("copy.pdf");
        input.copy_to(&mut File::create(&copy)?, &copy)?;
        assert_eq!(fs::read(&copy)?, original);
        assert!(File::options().write(true).open(&path).is_err());

        let mut staged = tempfile::NamedTempFile::new_in(dir.path())?;
        input.copy_to(staged.as_file_mut(), &path)?;
        staged.persist(&path)?;
        assert_eq!(fs::read(&path)?, original);
        fs::write(&path, b"replaced")?;
        assert!(input.bytes.get().is_none());
        assert!(read(&input, 70_000, &mut block));
        assert_eq!(block, original[70_000..]);
        assert_eq!(input.bytes()?, original);
        assert!(input.disk.borrow().is_none());
        assert!(read(&input, 0, &mut block));
        assert_eq!(block, original[..70_000]);
        Ok(())
    }

    #[test]
    fn existing_writer_gets_an_isolated_snapshot() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("shared.pdf");
        let mut writer = File::create(&path)?;
        writer.write_all(b"initial")?;
        let input = Input::file(&path)?;
        writer.rewind()?;
        writer.write_all(b"changed")?;
        let mut out = [0; 7];
        assert!(read(&input, 0, &mut out));
        assert_eq!(&out, b"initial");
        assert!(input.bytes.get().is_none());
        Ok(())
    }
}
