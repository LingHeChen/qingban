use super::*;
use crate::update::layout::MAC_FILES;
use std::{ffi::CString, os::unix::ffi::OsStrExt};

pub const EXE: &str = "Contents/MacOS/Qingban";
pub const TARGET: &str = crate::update::MAC;

pub fn root(exe: &Path) -> Result<PathBuf> {
    let bundle = exe.ancestors().nth(3).context("请使用完整应用包")?;
    ensure!(
        bundle.extension().is_some_and(|s| s == "app") && exe == bundle.join(EXE),
        "请从应用程序文件夹打开轻办"
    );
    Ok(bundle.canonicalize()?)
}

pub fn parent(root: &Path) -> Result<&Path> {
    root.parent().context("找不到安装目录")
}

fn check_tree(root: &Path, dir: &Path) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let relative = path.strip_prefix(root)?;
        let kind = entry.file_type()?;
        if kind.is_dir()
            && MAC_FILES
                .iter()
                .any(|(name, _, _)| Path::new(name).starts_with(relative))
        {
            check_tree(root, &path)?;
        } else {
            ensure!(
                MAC_FILES
                    .iter()
                    .any(|(name, _, link)| relative == Path::new(name)
                        && (if link.is_some() {
                            kind.is_symlink()
                        } else {
                            kind.is_file()
                        })),
                "应用包包含额外文件，请手动安装"
            );
        }
    }
    Ok(())
}

pub fn check(root: &Path, version: &Version) -> Result<()> {
    check_tree(root, root)?;
    let info = Command::new("/usr/bin/plutil")
        .args(["-extract", "CFBundleShortVersionString", "raw"])
        .arg(root.join("Contents/Info.plist"))
        .output()?;
    ensure!(
        info.status.success()
            && String::from_utf8_lossy(&info.stdout).trim() == version.to_string(),
        "Mac 应用版本不匹配"
    );
    let signature=Command::new("/usr/bin/codesign")
        .args(["--verify","--deep","--strict","--all-architectures",
            r#"-R=identifier "local.qingban.gpui" and anchor apple generic and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = "GB42NVZ3UA""#])
        .arg(root).output()?;
    ensure!(signature.status.success(), "Mac 应用签名未通过验证");
    ensure!(
        fs::symlink_metadata(root.join("Contents/CodeResources"))?.is_file()
            && Command::new("/usr/sbin/spctl")
                .args(["--assess", "--type", "execute"])
                .arg(root)
                .output()?
                .status
                .success(),
        "Mac 应用没有通过系统分发检查"
    );
    Ok(())
}

pub struct Change {
    root: CString,
    next: CString,
    swapped: bool,
}

impl Change {
    pub fn new(root: &Path, next: &Path, _work: &Path) -> Result<Self> {
        Ok(Self {
            root: CString::new(root.as_os_str().as_bytes())?,
            next: CString::new(next.as_os_str().as_bytes())?,
            swapped: false,
        })
    }

    pub fn apply(&mut self) -> Result<()> {
        // Both bundled trees are complete and on the same volume.
        let status =
            unsafe { libc::renamex_np(self.root.as_ptr(), self.next.as_ptr(), libc::RENAME_SWAP) };
        if status != 0 {
            return Err(std::io::Error::last_os_error())
                .context("无法替换应用包，请检查目录权限。");
        }
        self.swapped = !self.swapped;
        Ok(())
    }

    pub fn restore(&mut self) -> Result<()> {
        if self.swapped {
            self.apply()?;
        }
        Ok(())
    }
}
