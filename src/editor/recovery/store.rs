//! One private directory and one process lock per unsaved tab. Only the
//! final atomic replacement of head.json publishes a new generation. Old
//! generations stay readable if the process exits mid-write.
use super::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    sync::atomic::{AtomicBool, Ordering},
};
use tempfile::{Builder, NamedTempFile};

const HEAD: &str = "head.json";
const LOCK: &str = "session.lock";
const MAX_BLOB: u64 = 256 * 1024 * 1024;
const MAX_HEADER: u64 = 128 * 1024;

#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub(super) struct Blob {
    name: String,
    pub bytes: u64,
    sha256: [u8; 32],
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub(super) struct Record {
    version: u8,
    pub label: String,
    pub original: Option<PathBuf>,
    pub written: SystemTime,
    pub payload: Blob,
    pub base: Option<Blob>,
}

#[derive(Clone)]
pub(super) struct Entry {
    pub dir: PathBuf,
    pub record: Record,
}

pub(super) struct Lease {
    pub dir: PathBuf,
    lock: Option<File>,
    discard: AtomicBool,
}

fn generated(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix)
        .is_some_and(|s| s.len() == 12 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
}

fn valid_data(name: &str) -> bool {
    name.split_once('.').is_some_and(|(key, ext)| {
        generated(key, "part-")
            && (ext == "changes" || Kind::ALL.iter().any(|kind| kind.ext() == ext))
    })
}

fn regular(path: &Path) -> Result<u64> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(meta.file_type().is_file(), "恢复文件类型无效");
    Ok(meta.len())
}

fn hash(path: &Path) -> Result<[u8; 32]> {
    let mut h = Sha256::new();
    std::io::copy(&mut File::open(path)?.take(MAX_BLOB + 1), &mut h)?;
    Ok(h.finalize().into())
}

impl Blob {
    pub fn path(&self, lease: &Lease) -> Result<PathBuf> {
        ensure!(valid_data(&self.name), "恢复记录中的文件名无效");
        let p = lease.dir.join(&self.name);
        ensure!(
            self.bytes <= MAX_BLOB && regular(&p)? == self.bytes,
            "本地备份大小不符"
        );
        Ok(p)
    }

    pub fn verify(&self, lease: &Lease) -> Result<PathBuf> {
        let path = self.path(lease)?;
        ensure!(
            hash(&path)? == self.sha256,
            "本地备份校验失败，已保留原文件和备份"
        );
        Ok(path)
    }

    fn describe(file: &NamedTempFile) -> Result<Self> {
        let path = file.path();
        let bytes = regular(path)?;
        ensure!(bytes <= MAX_BLOB, "备份文件超过 256 MiB，请另存副本");
        Ok(Self {
            name: filename(path),
            bytes,
            sha256: hash(path)?,
        })
    }
}

impl Record {
    pub fn kind(&self) -> Result<Kind> {
        let ext = &self.base.as_ref().unwrap_or(&self.payload).name;
        ensure!(
            self.version == 1
                && self.payload.bytes <= MAX_BLOB
                && self.base.as_ref().is_none_or(|b| b.bytes <= MAX_BLOB)
                && valid_data(ext)
                && valid_data(&self.payload.name)
                && self.base.is_some() == self.payload.name.ends_with(".changes"),
            "无法识别恢复记录"
        );
        let k = Kind::from_path(Path::new(ext)).context("不支持这种恢复文件")?;
        ensure!(
            self.base.is_none() || matches!(k, Kind::Sheet | Kind::Csv),
            "无效的恢复底稿"
        );
        Ok(k)
    }

    fn contains(&self, name: &str) -> bool {
        self.payload.name == name || self.base.as_ref().is_some_and(|b| b.name == name)
    }
}

impl Lease {
    pub fn create(root: &Path) -> Result<Arc<Self>> {
        let mut mkdir = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            mkdir.mode(0o700);
        }
        mkdir.recursive(true).create(root)?;
        ensure!(
            root.symlink_metadata()?.file_type().is_dir(),
            "本地备份目录无效"
        );
        let temp = Builder::new()
            .prefix("entry-")
            .rand_bytes(12)
            .tempdir_in(root)?;
        let file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .read(true)
            .open(temp.path().join(LOCK))?;
        file.try_lock().context("无法锁定新备份")?;
        Ok(Arc::new(Self {
            dir: temp.keep(),
            lock: Some(file),
            discard: AtomicBool::new(true),
        }))
    }

    fn claim(dir: &Path) -> Result<Self> {
        ensure!(
            generated(&filename(dir), "entry-") && dir.symlink_metadata()?.file_type().is_dir(),
            "恢复位置无效"
        );
        let p = dir.join(LOCK);
        regular(&p)?;
        let file = OpenOptions::new().write(true).read(true).open(p)?;
        file.try_lock().context("另一个轻办窗口正在使用此备份")?;
        Ok(Self {
            dir: dir.to_owned(),
            lock: Some(file),
            discard: AtomicBool::new(false),
        })
    }

    fn record(&self) -> Result<Record> {
        let path = self.dir.join(HEAD);
        ensure!(regular(&path)? <= MAX_HEADER, "本地备份信息过长");
        let record: Record = serde_json::from_reader(File::open(path)?.take(MAX_HEADER + 1))?;
        record.kind()?;
        Ok(record)
    }

    pub fn take(entry: &Entry) -> Result<Arc<Self>> {
        let lease = Self::claim(&entry.dir)?;
        let now = lease.record()?;
        ensure!(now == entry.record, "备份已更新，请重新打开备份列表");
        Ok(Arc::new(lease))
    }

    // Clear the publication point even if a previous save job still holds
    // a reference. That job never publishes anything from its worker thread.
    pub fn retire(&self) -> Result<()> {
        match fs::remove_file(self.dir.join(HEAD)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        self.discard.store(true, Ordering::Release);
        Ok(())
    }

    fn sweep(&self, keep: Option<&Record>) {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return;
        };
        for file in entries.flatten() {
            let name = filename(&file.path());
            if valid_data(&name) && !keep.is_some_and(|r| r.contains(&name)) {
                let _ = fs::remove_file(file.path());
            }
        }
    }

    pub fn temporary(&self, ext: &str) -> Result<NamedTempFile> {
        Ok(Builder::new()
            .prefix("part-")
            .rand_bytes(12)
            .suffix(&format!(".{ext}"))
            .tempfile_in(&self.dir)?)
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if self.discard.load(Ordering::Acquire) {
            self.sweep(None);
            drop(self.lock.take());
            let _ = fs::remove_file(self.dir.join(LOCK));
            let _ = fs::remove_dir(&self.dir);
        }
    }
}

pub(super) fn scan(root: &Path) -> Vec<Entry> {
    let Ok(meta) = root.symlink_metadata() else {
        return vec![];
    };
    if !meta.file_type().is_dir() {
        return vec![];
    }
    let Ok(items) = fs::read_dir(root) else {
        return vec![];
    };
    let mut found = Vec::new();
    for item in items.flatten() {
        let dir = item.path();
        let Ok(lease) = Lease::claim(&dir) else {
            continue;
        };
        if let Ok(record) = lease.record() {
            lease.sweep(Some(&record));
            found.push(Entry { dir, record });
        } else if dir.join(HEAD).try_exists().is_ok_and(|exists| !exists)
            && item
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age.as_secs() > 3600)
        {
            // Unpublished scratch files left by an interrupted first write.
            lease.discard.store(true, Ordering::Release);
        }
    }
    found.sort_by_key(|entry| std::cmp::Reverse(entry.record.written));
    found
}

pub(super) struct Prepared {
    head: NamedTempFile,
    data: Vec<NamedTempFile>,
    record: Record,
}

pub(super) enum Base {
    New(NamedTempFile),
    Reuse(Blob),
}

impl Prepared {
    pub fn stage(
        lease: &Lease,
        label: String,
        original: Option<PathBuf>,
        payload: NamedTempFile,
        base: Option<Base>,
    ) -> Result<Self> {
        let mut data = vec![];
        let base = match base {
            Some(Base::New(file)) => {
                let blob = Blob::describe(&file)?;
                data.push(file);
                Some(blob)
            }
            Some(Base::Reuse(blob)) => {
                blob.path(lease)?;
                Some(blob)
            }
            None => None,
        };
        let record = Record {
            version: 1,
            label,
            original,
            written: SystemTime::now(),
            payload: Blob::describe(&payload)?,
            base,
        };
        record.kind()?;
        let mut head = lease.temporary("changes")?;
        head.write_all(&serde_json::to_vec(&record)?)?;
        head.as_file().sync_all()?;
        ensure!(regular(head.path())? <= MAX_HEADER, "备份路径信息过长");
        data.push(payload);
        Ok(Self { head, data, record })
    }

    pub fn publish(self, lease: &Lease) -> Result<Record> {
        for part in self.data {
            part.keep().map_err(|e| e.error)?;
        }
        self.head
            .persist(lease.dir.join(HEAD))
            .map_err(|e| e.error)?;
        lease.discard.store(false, Ordering::Release);
        lease.sweep(Some(&self.record));
        Ok(self.record)
    }
}
