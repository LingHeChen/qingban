//! An archive clone must have its own logical seek offset. File::try_clone
//! alone would make the editor and the search worker race on the same offset.
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
    sync::Arc,
    time::SystemTime,
};

#[cfg(unix)]
type InputFile = File;

#[cfg(windows)]
pub(super) struct InputFile(std::sync::Mutex<WinFile>);
#[cfg(windows)]
struct WinFile {
    file: File,
    private: bool,
}
#[cfg(windows)]
impl InputFile {
    fn lock(&self) -> io::Result<std::sync::MutexGuard<'_, WinFile>> {
        self.0
            .lock()
            .map_err(|_| io::Error::other("工作簿句柄不可用"))
    }
}

#[derive(Clone)]
pub(super) enum Source {
    Memory(Arc<Vec<u8>>),
    File {
        file: Arc<InputFile>,
        size: u64,
        modified: SystemTime,
    },
}
impl Source {
    pub fn memory(bytes: Vec<u8>) -> Self {
        Self::Memory(Arc::new(bytes))
    }
    pub fn open(path: &Path) -> io::Result<Self> {
        Self::open_bounded(path, 256)
    }
    pub(super) fn open_bounded(path: &Path, max_mib: u64) -> io::Result<Self> {
        Self::file(File::open(path)?, max_mib, false)
    }
    pub(super) fn temporary(file: File) -> io::Result<Self> {
        Self::file(file, 256, true)
    }
    fn file(file: File, max_mib: u64, _private: bool) -> io::Result<Self> {
        let meta = file.metadata()?;
        if !meta.is_file() {
            return Err(io::Error::other("打开工作簿需要普通文件"));
        }
        if meta.len() > max_mib * 1024 * 1024 {
            return Err(io::Error::other(format!(
                "文件超过 {max_mib} MiB，无法以轻量模式打开"
            )));
        }
        #[cfg(windows)]
        let file = InputFile(std::sync::Mutex::new(WinFile {
            file,
            private: _private,
        }));
        Ok(Self::File {
            file: Arc::new(file),
            size: meta.len(),
            modified: meta.modified()?,
        })
    }
    pub fn len(&self) -> u64 {
        match self {
            Self::Memory(b) => b.len() as u64,
            Self::File { size, .. } => *size,
        }
    }
    // Refuse to splice old offsets into bytes changed in place by another app.
    pub fn check(&self) -> io::Result<()> {
        if let Self::File {
            file,
            size,
            modified,
        } = self
        {
            #[cfg(windows)]
            let guard = file.lock()?;
            #[cfg(windows)]
            if guard.private {
                return Ok(());
            }
            #[cfg(windows)]
            let file = &guard.file;
            let meta = file.metadata()?;
            if meta.len() != *size || meta.modified()? != *modified {
                return Err(io::Error::other("原工作簿已被原地修改，请重新打开"));
            }
        }
        Ok(())
    }
    // Windows may reject a rename onto an open file. Only when replacing
    // our own input, retain the original compressed bytes in a private
    // delete-on-close file for the lazy readers and undo history. All
    // cursors see the switch together, with their logical offsets intact.
    #[cfg(windows)]
    pub fn release_destination(&self, target: &Path) -> io::Result<()> {
        let Self::File {
            file,
            size,
            modified,
        } = self
        else {
            return Ok(());
        };
        if !target.try_exists()? {
            return Ok(());
        }
        let mut state = file.lock()?;
        if state.private {
            return Ok(());
        }
        let source = same_file::Handle::from_file(state.file.try_clone()?)?;
        if source != same_file::Handle::from_path(target)? {
            return Ok(());
        }
        let mut backup = tempfile::tempfile()?;
        let original = &mut state.file;
        original.rewind()?;
        let copied = io::copy(&mut original.take(*size), &mut backup)?;
        let meta = original.metadata()?;
        if copied != *size || meta.len() != *size || meta.modified()? != *modified {
            return Err(io::Error::other("原工作簿已发生变化，已停止保存"));
        }
        backup.sync_all()?;
        *state = WinFile {
            file: backup,
            private: true,
        };
        Ok(())
    }
    pub fn cursor(&self) -> SourceCursor {
        SourceCursor {
            data: self.clone(),
            pos: 0,
        }
    }
}

#[derive(Clone)]
pub(super) struct SourceCursor {
    data: Source,
    pos: u64,
}
impl Read for SourceCursor {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let len = self
            .data
            .len()
            .saturating_sub(self.pos)
            .min(buf.len() as u64) as usize;
        if len == 0 {
            return Ok(0);
        }
        let n = match &self.data {
            Source::Memory(bytes) => {
                let i = self.pos as usize;
                buf[..len].copy_from_slice(&bytes[i..i + len]);
                len
            }
            Source::File { file, .. } => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::FileExt;
                    file.read_at(&mut buf[..len], self.pos)?
                }
                #[cfg(windows)]
                {
                    use std::os::windows::fs::FileExt;
                    file.lock()?.file.seek_read(&mut buf[..len], self.pos)?
                }
            }
        };
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "工作簿读取不完整",
            ));
        }
        self.pos += n as u64;
        Ok(n)
    }
}
impl Seek for SourceCursor {
    fn seek(&mut self, target: SeekFrom) -> io::Result<u64> {
        self.pos = match target {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
            SeekFrom::End(n) => self.data.len().checked_add_signed(n),
        }
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "无效的工作簿偏移"))?;
        Ok(self.pos)
    }
    fn stream_position(&mut self) -> io::Result<u64> {
        Ok(self.pos)
    }
}
