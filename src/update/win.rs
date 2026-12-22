use super::*;
use crate::update::{archive::LIMIT, layout::WIN_FILES};
use windows_sys::Win32::System::Registry::*;

pub const EXE: &str = "Qingban.exe";
pub const TARGET: &str = crate::update::WIN;

pub fn root(exe: &Path) -> Result<PathBuf> {
    ensure!(
        exe.file_name().is_some_and(|s| s.eq_ignore_ascii_case(EXE)),
        "请使用轻办安装版或免安装版"
    );
    Ok(parent_of_exe(exe)?.canonicalize()?)
}
fn parent_of_exe(exe: &Path) -> Result<&Path> {
    exe.parent().context("找不到安装目录")
}

pub fn parent(root: &Path) -> Result<&Path> {
    archive::directory(root)?;
    Ok(root)
}

pub fn check(root: &Path, version: &Version) -> Result<()> {
    let data = archive::installed(root, "README.txt", None)?;
    ensure!(
        std::str::from_utf8(&data)?
            .trim_start_matches('\u{feff}')
            .starts_with(&format!("轻办 {version} ")),
        "Windows 版本信息不一致"
    );
    let needle: Vec<u8> = version
        .to_string()
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    for &name in WIN_FILES
        .iter()
        .filter(|name| name.ends_with(".dll") || **name == EXE)
    {
        let bytes = archive::installed(root, name, None)?;
        ensure!(
            bytes.starts_with(b"MZ") && bytes.len() >= 64,
            "缺少 Windows 程序文件"
        );
        let offset = u32::from_le_bytes(bytes[60..64].try_into().unwrap()) as usize;
        ensure!(
            bytes.get(offset..offset + 6) == Some(b"PE\0\0\x64\x86"),
            "此安装包不适用于 Windows x64"
        );
        if name == EXE {
            ensure!(
                bytes.windows(needle.len()).any(|v| v == needle),
                "Windows 主程序版本不匹配"
            );
        }
    }
    Ok(())
}

// Preserve the uninstaller, shortcuts and any documents kept alongside a
// portable copy. Roll back changed files in reverse order, even on a partial move.
pub struct Change {
    root: PathBuf,
    next: PathBuf,
    previous: PathBuf,
    moved: Vec<&'static str>,
}

impl Change {
    pub fn new(root: &Path, next: &Path, work: &Path) -> Result<Self> {
        let previous = work.join("previous");
        fs::create_dir(&previous)?;
        for sub in ["Notices", "FFmpeg"] {
            fs::create_dir(previous.join(sub))?;
        }
        Ok(Self {
            root: root.into(),
            next: next.into(),
            previous,
            moved: Vec::new(),
        })
    }

    pub fn apply(&mut self) -> Result<()> {
        for name in WIN_FILES.iter().copied().filter(|n| *n != EXE).chain([EXE]) {
            let installed = self.root.join(name);
            let incoming = self.next.join(name);
            if archive::installed(&self.root, name, None)?
                == archive::read_file(&incoming, LIMIT / 2)?
            {
                continue;
            }
            fs::rename(&installed, self.previous.join(name))
                .context("程序文件正被占用，请关闭其他轻办窗口")?;
            self.moved.push(name);
            fs::rename(&incoming, &installed).context("无法写入新版程序")?;
        }
        Ok(())
    }

    pub fn restore(&mut self) -> Result<()> {
        let mut ok = true;
        for name in self.moved.drain(..).rev() {
            let installed = self.root.join(name);
            if installed.exists() {
                ok &= fs::rename(&installed, self.next.join(name)).is_ok();
            }
            ok &= fs::rename(self.previous.join(name), installed).is_ok();
        }
        ensure!(ok, "无法恢复原程序");
        Ok(())
    }
}

pub fn clean_previous(work: PathBuf) {
    let _ = thread::Builder::new()
        .name("update-cleanup".into())
        .spawn(move || {
            let committed = work.join("committed");
            for _ in 0..240 {
                thread::sleep(Duration::from_millis(250));
                if !work.exists() {
                    return;
                }
                if !committed.is_file() {
                    continue;
                }
                let mut done = true;
                for sub in ["next.app", "previous"] {
                    let dir = work.join(sub);
                    if !dir.exists() {
                        continue;
                    }
                    if archive::directory(&dir).is_err() {
                        return;
                    }
                    for folder in ["Notices", "FFmpeg", ""] {
                        let group = dir.join(folder);
                        if !group.exists() {
                            continue;
                        }
                        if archive::directory(&group).is_err() {
                            return;
                        }
                        for &name in WIN_FILES {
                            if Path::new(name).parent() == Some(Path::new(folder)) {
                                let _ = fs::remove_file(dir.join(name));
                            }
                        }
                        done &= fs::remove_dir(group).is_ok();
                    }
                }
                if done {
                    let _ = fs::remove_file(committed);
                    let _ = fs::remove_dir(work);
                    return;
                }
            }
        });
}

pub fn record_version(root: &Path, version: &Version) {
    use std::ptr::null_mut;
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let subkey = wide(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\QingbanDesktop");
    let mut buffer = [0u16; 1024];
    let mut len = std::mem::size_of_val(&buffer) as u32;
    // Do not register portable builds, or change another installed copy.
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            wide("InstallLocation").as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut len,
        )
    };
    if code != 0 {
        return;
    }
    let path =
        String::from_utf16_lossy(&buffer[..buffer.iter().position(|&n| n == 0).unwrap_or(0)]);
    if path.is_empty() || Path::new(&path).canonicalize().as_deref().ok() != Some(root) {
        return;
    }
    let data = wide(&version.to_string());
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            wide("DisplayVersion").as_ptr(),
            REG_SZ,
            data.as_ptr().cast(),
            (data.len() * 2) as u32,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_tree(root: &Path, value: &[u8]) -> Result<()> {
        for &name in WIN_FILES {
            let file = root.join(name);
            fs::create_dir_all(file.parent().unwrap())?;
            fs::write(file, value)?;
        }
        Ok(())
    }

    #[test]
    fn portable_and_installed_files_survive_partial_move_and_rollback() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("轻办 免安装版");
        write_tree(&root, b"before")?;
        fs::write(root.join("Uninstall.exe"), b"installer")?;
        fs::write(root.join("Notices/user data"), b"preserve")?;
        for partial in [true, false] {
            let work = tempfile::tempdir_in(&root)?;
            let next = work.path().join("next.app");
            write_tree(&next, b"after")?;
            fs::write(next.join("LICENSE.txt"), b"before")?;
            if partial {
                fs::remove_file(next.join(EXE))?;
            }
            let mut change = Change::new(&root, &next, work.path())?;
            assert_eq!(change.apply().is_err(), partial);
            assert!(!change.moved.is_empty() && !change.moved.contains(&"LICENSE.txt"));
            assert_eq!(
                fs::read(root.join(EXE))?,
                if partial {
                    &b"before"[..]
                } else {
                    &b"after"[..]
                }
            );
            change.restore()?;
            for &name in WIN_FILES {
                assert_eq!(fs::read(root.join(name))?, b"before", "{name}");
            }
            assert_eq!(fs::read(root.join("Uninstall.exe"))?, b"installer");
            assert_eq!(fs::read(root.join("Notices/user data"))?, b"preserve");
        }
        Ok(())
    }
}
