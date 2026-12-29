//! Expensive checks belong to the immutable PDF input, shared by all its
//! pages and undo snapshots. Reading, scrolling, and copying a file verbatim
//! need neither the content editor nor a scan of every byte.
use crate::native::{Page, Pdf};
use std::{cell::OnceCell, rc::Rc};

pub(crate) const MAX_EDIT_BYTES: usize = 256 * 1024 * 1024;

#[derive(Default)]
pub(crate) struct SourceChecks {
    editable: OnceCell<bool>,
    preserve: OnceCell<bool>,
}

impl Page {
    pub(crate) fn preserves_content(&self) -> bool {
        self.preserve_content
            || *self.src.checks.preserve.get_or_init(|| {
                // Err on the side of preserving content if the source is inaccessible.
                self.source_bytes()
                    .map_or(true, crate::pdf_edit::has_objects)
            })
    }
}

#[cfg(target_os = "macos")]
pub(crate) mod snapshot {
    use anyhow::{Context, Result, ensure};
    use std::{
        fs::{File, OpenOptions, Permissions},
        io::{self, Read},
        os::unix::{
            fs::{OpenOptionsExt, PermissionsExt},
            io::AsRawFd,
        },
        path::Path,
    };

    // An APFS clone has its own inode, but initially shares the disk blocks
    // of the original. Unlink it before mapping. A writer truncating the
    // user's original can neither SIGBUS the reader nor invalidate undo.
    fn clone_file(source: &File) -> io::Result<File> {
        let dir = tempfile::Builder::new()
            .permissions(Permissions::from_mode(0o700))
            .tempdir()?;
        let parent = File::open(dir.path())?;
        const CLONE_NOOWNERCOPY: u32 = 2;
        // SAFETY: Both descriptors and the NUL-terminated name stay live for the call.
        let status = unsafe {
            libc::fclonefileat(
                source.as_raw_fd(),
                parent.as_raw_fd(),
                c"input".as_ptr(),
                CLONE_NOOWNERCOPY,
            )
        };
        if status != 0 {
            return Err(io::Error::last_os_error());
        }
        let cloned = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(dir.path().join("input"))?;
        dir.close()?;
        Ok(cloned)
    }

    pub(crate) fn open(path: &Path) -> Result<(File, usize)> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)?;
        let before = file.metadata()?;
        let len = before.len();
        ensure!(before.is_file() && len > 0, "请选择非空 PDF 文件");
        ensure!(
            len <= u32::MAX as u64,
            "PDF 文件过大，仅支持小于 4 GiB 的文件"
        );
        let copy = match clone_file(&file) {
            Ok(snapshot) => snapshot,
            Err(_) => {
                // A network share or an external volume may not support
                // cloning into the system temp directory. Bound the read and
                // back the immutable mapping with an anonymous disk file.
                let mut temp = tempfile::tempfile()?;
                let copied = io::copy(&mut (&file).take(len + 1), &mut temp)
                    .context("创建 PDF 阅读副本失败")?;
                ensure!(copied == len, "PDF 在打开时发生变化，请重新打开");
                temp
            }
        };
        let after = file.metadata()?;
        ensure!(
            copy.metadata()?.len() == len
                && after.len() == len
                && after.modified()? == before.modified()?,
            "PDF 在打开时发生变化，请重新打开"
        );
        Ok((copy, len as usize))
    }
}

impl Pdf {
    /// Display hint only. An operation that changes a PDF must call editable().
    pub fn edit_available(&self) -> bool {
        self.native_editable()
            && self
                .pages
                .iter()
                .all(|p| p.src.len <= MAX_EDIT_BYTES && p.src.checks.editable.get() != Some(&false))
    }

    pub fn edit_size_exceeded(&self) -> bool {
        self.pages.iter().any(|p| p.src.len > MAX_EDIT_BYTES)
    }

    /// Enforce the existing editor size budget and signature policy before
    /// allowing a change, including rotations and notes handled by native code.
    pub fn editable(&self) -> bool {
        self.edit_available()
            && self.pages.iter().all(|p| {
                *p.src.checks.editable.get_or_init(|| {
                    p.source_bytes()
                        .is_ok_and(|data| !crate::pdf_edit::signed_or_unreadable(data))
                })
            })
    }

    pub(crate) fn source_in_order(&self) -> bool {
        self.pages.first().is_some_and(|first| {
            first.src.count == self.pages.len()
                && self
                    .pages
                    .iter()
                    .enumerate()
                    .all(|(i, p)| p.ordinal() == i && Rc::ptr_eq(&p.src, &first.src))
        })
    }

    /// Keep the file-backed input alive until the system dialog closes.
    /// A reordered or annotated book must print the edited revision.
    pub fn print_panel(&self, title: &str) -> anyhow::Result<()> {
        anyhow::ensure!(
            !self.pages.is_empty() && self.printable(),
            "此 PDF 禁止打印"
        );
        if self.unaltered_source().is_some() {
            return self.print_original(title);
        }
        anyhow::ensure!(self.editable(), "此 PDF 不允许重新生成打印副本");
        crate::native::print_panel(&self.bytes()?, title)
    }

    pub(crate) fn unaltered_source(&self) -> Option<&Page> {
        self.pages.first().filter(|_| {
            self.source_in_order()
                && self
                    .pages
                    .iter()
                    .all(|p| p.turns == 0 && p.notes.is_empty())
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::{Body, Kind};
    use anyhow::Result;
    use std::fs;

    #[test]
    fn file_reading_and_verbatim_save_do_not_scan_or_depend_on_the_path() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("original.pdf");
        let copy = dir.path().join("copy.pdf");
        let data = Kind::Pdf.example().1;
        fs::write(&path, data)?;
        let body = Body::open(&path)?;
        let Body::Pdf(pdf) = &body else {
            unreachable!()
        };
        let first = &pdf.pages[0];
        let checks = &first.src.checks;
        assert!(pdf.edit_available());
        first.render(192)?;
        body.save(&copy)?;
        assert_eq!(fs::read(&copy)?, data);
        body.save(&path)?;
        assert_eq!(fs::read(&path)?, data);
        // A subsequent in-place write to the destination must not affect
        // unvisited pages in the old tab or in its undo snapshots.
        fs::write(&path, b"replaced")?;
        pdf.pages.last().unwrap().render(192)?;
        body.save(&copy)?;
        assert_eq!(fs::read(&copy)?, data);
        assert!(checks.editable.get().is_none() && checks.preserve.get().is_none());

        let mut edit = pdf.clone();
        assert!(edit.editable());
        assert_eq!(checks.editable.get(), Some(&true));
        let [w, h] = first.size();
        edit.pages[0].rotate();
        Body::Pdf(edit).save(&copy)?;
        let Body::Pdf(reopened) = Body::open(&copy)? else {
            unreachable!()
        };
        assert_eq!(reopened.pages[0].size(), [h, w]);
        assert_eq!(body.bytes()?, data);
        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn truncating_a_mapped_original_leaves_the_snapshot_readable() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("replace.pdf");
        let bytes = Kind::Pdf.example().1;
        fs::write(&path, bytes)?;
        let body = Body::open(&path)?;
        fs::write(&path, [])?;
        let Body::Pdf(pdf) = &body else {
            unreachable!()
        };
        pdf.pages.last().unwrap().render(160)?;
        assert_eq!(body.bytes()?, bytes);
        Ok(())
    }
}
