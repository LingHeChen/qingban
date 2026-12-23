//! Recheck the base at commit time, stage on the installation volume and
//! retain the original until a new GPUI window acknowledges this exact version.
use super::{
    CURRENT, Version,
    archive::{self, Item},
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    env,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

#[cfg(target_os = "macos")]
#[path = "mac.rs"]
mod platform;
#[cfg(windows)]
#[path = "win.rs"]
mod platform;

const PREFIX: &str = ".qingban-gpui-update-";
const SESSION: &str = "QINGBAN_GPUI_UPDATE_SESSION";
const RESTART: &str = "--relaunch-after-update";

pub(super) struct Package<'a> {
    pub from: Option<&'a Version>,
    pub to: &'a Version,
    pub bytes: Vec<u8>,
}

// A failed rollback needs manual recovery. Never retry over that directory.
#[derive(Debug)]
pub(crate) enum InstallIssue {
    Location,
    Rollback(PathBuf),
}

impl std::fmt::Display for InstallIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Location => f.write_str("当前应用的位置或安装文件无法通过校验，请重新安装。"),
            Self::Rollback(folder) => write!(f, "恢复未完成，备份保留在 {}", folder.display()),
        }
    }
}

pub(crate) struct Prepared {
    root: PathBuf,
    version: Version,
    from: Version,
    files: Vec<Item>,
}

impl Prepared {
    pub(super) fn verify(
        packages: Vec<Package<'_>>,
        version: &Version,
        stop: &AtomicBool,
        progress: impl FnMut(usize),
    ) -> Result<Self> {
        let root = platform::root(&env::current_exe()?).context(InstallIssue::Location)?;
        let current = Version::parse(CURRENT)?;
        Self::from_root(root, packages, &current, version, stop, progress)
    }

    fn from_root(
        root: PathBuf,
        packages: Vec<Package<'_>>,
        current: &Version,
        version: &Version,
        stop: &AtomicBool,
        progress: impl FnMut(usize),
    ) -> Result<Self> {
        platform::check(&root, current).context(InstallIssue::Location)?;
        let files = reconstruct(
            &root,
            platform::TARGET,
            current,
            version,
            packages,
            stop,
            progress,
        )?;
        Ok(Self {
            root,
            version: version.clone(),
            from: current.clone(),
            files,
        })
    }

    pub(crate) fn install(self, lock: &Path) -> Result<()> {
        if let Some(dir) = lock.parent() {
            fs::create_dir_all(dir)?;
        }
        let guard = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock)?;
        guard.try_lock().context("已有更新正在安装")?;
        ensure!(
            platform::root(&env::current_exe()?)? == self.root,
            "安装位置已变更"
        );
        self.commit(launch)
    }

    fn commit(self, start: impl FnOnce(&Path, &Path, &Version) -> Result<()>) -> Result<()> {
        let work = tempfile::Builder::new()
            .prefix(PREFIX)
            .rand_bytes(16)
            .tempdir_in(platform::parent(&self.root)?)
            .context("安装目录不可写，请从个人站下载")?;
        let next = work.path().join("next.app");
        stage(&next, &self.files).context("无法写入或验证新版程序")?;
        platform::check(&next, &self.version).context("新版程序没有通过系统校验")?;
        // Do not let another window overwrite a later installation or lose a
        // user file added since download, even for a full member of the patch.
        for file in &self.files {
            ensure!(
                archive::digest(&archive::installed(&self.root, file.name, file.link)?)
                    == file.original,
                "安装目录已变化，请重新检查更新"
            );
        }
        platform::check(&self.root, &self.from).context("原程序已变更，请重新检查更新")?;
        let mut change = platform::Change::new(&self.root, &next, work.path())?;
        if let Err(error) = change
            .apply()
            .and_then(|_| start(&self.root, work.path(), &self.version))
        {
            if change.restore().is_err() {
                let folder = work.keep();
                return Err(error.context(InstallIssue::Rollback(folder)));
            }
            return Err(error.context("更新失败，已保留原版"));
        }
        #[cfg(windows)]
        {
            platform::record_version(&self.root, &self.version);
            // A mapped executable can stay locked until the old window closes.
            let dir = work.keep();
            let _ = fs::rename(dir.join("ready"), dir.join("committed"));
        }
        Ok(())
    }
}

// Only intermediate trees live in this private scratch directory. The final
// image follows the same checked, reversible commit as a direct update.
pub(super) fn reconstruct(
    root: &Path,
    target: &str,
    current: &Version,
    version: &Version,
    packages: Vec<Package<'_>>,
    stop: &AtomicBool,
    mut progress: impl FnMut(usize),
) -> Result<Vec<Item>> {
    let count = packages.len();
    ensure!(
        version.cmp_precedence(current).is_gt() && count > 0,
        "更新路径无效"
    );
    let mut source = root.to_path_buf();
    let mut previous = current;
    let mut scratch = None;
    let mut prior_digest = None;
    let mut originals: Vec<(&str, String)> = Vec::new();
    for (i, package) in packages.into_iter().enumerate() {
        ensure!(!stop.load(Ordering::Relaxed), "已取消");
        progress(i + 1);
        let final_step = i + 1 == count;
        ensure!(
            (package.from == Some(previous) || (count == 1 && package.from.is_none()))
                && package.to.cmp_precedence(previous).is_gt()
                && (if final_step {
                    package.to == version
                } else {
                    package.to < version
                }),
            "增量更新链不连续"
        );
        let expected = archive::Expected {
            target,
            from: package.from,
            to: package.to,
            prior_digest: prior_digest.as_deref(),
        };
        let decoded = archive::unpack(&package.bytes, expected, &source, stop)?;
        let mut items = decoded.items;
        ensure!(!stop.load(Ordering::Relaxed), "已取消");
        // The source is no longer needed. Keep at most one staged tree.
        drop(scratch.take());
        if final_step {
            // commit() must compare against the *installed* version, even
            // when the final patch was applied to a temporary baseline.
            if i > 0 {
                ensure!(originals.len() == items.len(), "安装文件清单发生变化");
                for (file, (name, hash)) in items.iter_mut().zip(originals) {
                    ensure!(file.name == name, "安装文件顺序不符");
                    file.original = hash;
                }
            }
            return Ok(items);
        }
        if i == 0 {
            originals = items.iter().map(|f| (f.name, f.original.clone())).collect();
        }
        let work = tempfile::Builder::new()
            .prefix(".qingban-stage-")
            .suffix(".noindex")
            .tempdir()?;
        source = work.path().join("intermediate.app");
        stage(&source, &items).context("无法还原中间版本")?;
        if target == platform::TARGET {
            platform::check(&source, package.to).context("中间版本未通过系统校验")?;
        }
        scratch = Some(work);
        previous = package.to;
        prior_digest = Some(decoded.release_digest);
    }
    bail!("缺少最终更新包")
}

fn stage(next: &Path, items: &[Item]) -> Result<()> {
    fs::create_dir(next)?;
    for file in items {
        let path = next.join(file.name);
        fs::create_dir_all(path.parent().unwrap())?;
        if let Some(link) = file.link {
            #[cfg(unix)]
            std::os::unix::fs::symlink(link, &path)?;
            #[cfg(windows)]
            bail!("Windows 更新包不应包含链接 {link}");
        } else {
            let mut output = File::create_new(&path)?;
            output.write_all(&file.data)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                output.set_permissions(fs::Permissions::from_mode(file.mode & 0o777))?;
            }
            #[cfg(windows)]
            ensure!(file.mode == 0o100644, "文件模式无效");
            output.sync_all()?;
        }
        ensure!(
            archive::installed(next, file.name, file.link)? == file.data,
            "写入文件校验失败"
        );
    }
    Ok(())
}

fn launch(root: &Path, dir: &Path, version: &Version) -> Result<()> {
    let mut command = Command::new(root.join(platform::EXE));
    launch_command(&mut command, root, dir, version).map(drop)
}

fn launch_command(
    command: &mut Command,
    root: &Path,
    dir: &Path,
    version: &Version,
) -> Result<std::process::Child> {
    let ticket = dir.join(format!("launch-{version}"));
    File::create_new(&ticket)?;
    let mut child = command
        .arg(RESTART)
        .env(SESSION, dir.file_name().unwrap())
        .current_dir(platform::parent(root)?)
        .spawn()
        .context("无法启动新版")?;
    let ready = dir.join("ready");
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        ensure!(child.try_wait()?.is_none(), "新版在初始化时退出");
        if ready.is_file() {
            return Ok(child);
        }
        if Instant::now() >= deadline {
            // Moving the ticket prevents a late child from accepting a rollback.
            if fs::rename(&ticket, dir.join("cancelled")).is_err() && ready.is_file() {
                return Ok(child);
            }
            let _ = child.kill();
            let _ = child.wait();
            bail!("新版启动超时");
        }
        thread::sleep(Duration::from_millis(40));
    }
}

pub(crate) fn acknowledge_launch() -> Result<()> {
    if env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new(RESTART)) {
        return Ok(());
    }
    let name = env::var(SESSION).context("缺少更新会话")?;
    ensure!(
        name.strip_prefix(PREFIX)
            .is_some_and(|id| id.len() == 16 && id.bytes().all(|c| c.is_ascii_alphanumeric())),
        "无效的更新会话"
    );
    let root = platform::root(&env::current_exe()?)?;
    let dir = platform::parent(&root)?.join(name);
    archive::directory(&dir)?;
    ensure!(dir.canonicalize()? == dir, "无效的更新目录");
    fs::rename(dir.join(format!("launch-{CURRENT}")), dir.join("ready"))
        .context("更新会话已过期")?;
    #[cfg(windows)]
    platform::clean_previous(dir);
    Ok(())
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    struct Fixture {
        temp: tempfile::TempDir,
        root: PathBuf,
        old: PathBuf,
        new: PathBuf,
        from: Version,
        to: Version,
        delta: Vec<u8>,
    }

    impl Fixture {
        fn load() -> Result<Self> {
            let folder = PathBuf::from(env::var("QB_TEST_ROOT")?);
            let from = Version::parse(&env::var("QB_TEST_BASE")?)?;
            let to = Version::parse(folder.file_name().unwrap().to_str().unwrap())?;
            let old = folder.join("old/macos");
            let new = folder.join("new/macos");
            let delta = fs::read(env::var("QB_TEST_DELTA")?)?;
            let temp = tempfile::tempdir()?;
            let root = temp.path().canonicalize()?.join("轻办.app");
            ensure!(
                Command::new("/usr/bin/ditto")
                    .arg(&old)
                    .arg(&root)
                    .status()?
                    .success(),
                "copy failed"
            );
            Ok(Self {
                temp,
                root,
                old,
                new,
                from,
                to,
                delta,
            })
        }

        fn prepare(&self) -> Result<Prepared> {
            Prepared::from_root(
                self.root.clone(),
                vec![Package {
                    from: Some(&self.from),
                    to: &self.to,
                    bytes: self.delta.clone(),
                }],
                &self.from,
                &self.to,
                &AtomicBool::new(false),
                |_| {},
            )
        }

        fn compare(&self, expected: &Path) -> Result<()> {
            for &(name, _, link) in crate::update::layout::MAC_FILES {
                assert_eq!(
                    archive::digest(&archive::installed(&self.root, name, link)?),
                    archive::digest(&archive::installed(expected, name, link)?),
                    "{name}"
                );
            }
            Ok(())
        }
    }

    #[test]
    #[ignore = "requires two official Mac releases with a signed delta, runs entirely in a temporary directory"]
    fn mac_commit_and_rollback() -> Result<()> {
        let f = Fixture::load()?;
        let prepared = f.prepare()?;
        let user_file = f.root.join("extra.txt");
        fs::write(&user_file, "preserve")?;
        assert!(
            prepared
                .commit(|_, _, _| panic!("unexpected launch"))
                .is_err()
        );
        assert_eq!(fs::read_to_string(&user_file)?, "preserve");
        fs::remove_file(user_file)?;
        f.compare(&f.old)?;
        let mut attempted = false;
        let failed = f.prepare()?.commit(|path, _, v| {
            attempted = true;
            assert_eq!(path, f.root);
            assert_eq!(v, &f.to);
            f.compare(&f.new)?;
            bail!("simulated startup failure")
        });
        assert!(attempted && failed.is_err());
        f.compare(&f.old)?;
        platform::check(&f.root, &f.from)?;
        f.prepare()?.commit(|_, _, _| Ok(()))?;
        f.compare(&f.new)?;
        platform::check(&f.root, &f.to)?;
        assert_eq!(fs::read_dir(f.temp.path())?.count(), 1);
        println!(
            "{} → {}: preserved unexpected files, rolled back and installed successfully",
            f.from, f.to
        );
        Ok(())
    }

    #[test]
    #[ignore = "replays two adjacent signed releases and the matching full packages in an isolated location"]
    fn signed_chain_and_full_update() -> Result<()> {
        use crate::update::{MAC, WIN};
        let f = Fixture::load()?;
        let mid = Version::parse(&env::var("QB_TEST_MID")?)?;
        let site = PathBuf::from(env::var("QB_TEST_RELEASES")?);
        let trees = PathBuf::from(env::var("QB_TEST_ROOT")?);
        for (target, os) in [(WIN, "windows"), (MAC, "macos")] {
            let original = if target == MAC {
                f.root.clone()
            } else {
                trees.join("old/windows")
            };
            let data = |from: Option<&Version>, to: &Version| {
                let suffix = from.map_or_else(String::new, |v| format!("-from-{v}"));
                fs::read(site.join(format!(
                    "v{to}/updates/Qingban-{to}-{target}-update{suffix}.zip"
                )))
            };
            let chain = || -> Result<Vec<Package<'_>>> {
                Ok(vec![
                    Package {
                        from: Some(&f.from),
                        to: &mid,
                        bytes: data(Some(&f.from), &mid)?,
                    },
                    Package {
                        from: Some(&mid),
                        to: &f.to,
                        bytes: data(Some(&mid), &f.to)?,
                    },
                ])
            };
            let stop = AtomicBool::new(false);
            let mut bad = chain()?;
            bad[1].bytes[50] ^= 1;
            let mut steps = vec![];
            let result = reconstruct(&original, target, &f.from, &f.to, bad, &stop, |i| {
                steps.push(i)
            });
            assert_eq!(steps, [1, 2]);
            assert!(result.err().unwrap().to_string().contains("签名无效"));
            f.compare(&f.old)?;
            let full = vec![Package {
                from: None,
                to: &f.to,
                bytes: data(None, &f.to)?,
            }];
            let files = reconstruct(&original, target, &f.from, &f.to, full, &stop, |_| {})?;
            let via_mid = reconstruct(&original, target, &f.from, &f.to, chain()?, &stop, |_| {})?;
            assert_eq!(files.len(), via_mid.len());
            for (a, b) in files.iter().zip(&via_mid) {
                assert_eq!((a.name, a.mode, a.link), (b.name, b.mode, b.link));
                assert_eq!(a.original, b.original);
                assert_eq!(
                    a.original,
                    archive::digest(&archive::installed(&original, a.name, a.link)?)
                );
                let official = archive::installed(&trees.join("new").join(os), a.name, a.link)?;
                assert!(a.data == b.data && a.data == official, "{}", a.name);
            }
            println!(
                "{os} {} → {mid} → {}: rejected corrupt second step, chain and full match all {} official files",
                f.from,
                f.to,
                files.len()
            );
            if target == MAC {
                let prepared = |files| Prepared {
                    root: f.root.clone(),
                    from: f.from.clone(),
                    version: f.to.clone(),
                    files,
                };
                let mut launches = vec![];
                let failed = prepared(files).commit(|_, _, _| bail!("simulated launch failure"));
                assert!(failed.unwrap_err().to_string().contains("已保留原版"));
                f.compare(&f.old)?;
                prepared(via_mid).commit(|_, _, v| {
                    launches.push(v.clone());
                    f.compare(&f.new)
                })?;
                assert_eq!(launches.as_slice(), std::slice::from_ref(&f.to));
                f.compare(&f.new)?;
                println!("Mac: full update rolled back, chain committed the final version once");
            }
        }
        Ok(())
    }

    #[test]
    #[ignore = "launches the signed new GPUI app in an isolated profile and waits for the restart handshake"]
    fn signed_mac_restart() -> Result<()> {
        let f = Fixture::load()?;
        assert_eq!(f.to.to_string(), CURRENT);
        f.prepare()?.commit(|path, dir, v| {
            let mut cmd = Command::new(path.join(platform::EXE));
            cmd.env("QINGBAN_GPUI_PROFILE", f.temp.path().join("profile"))
                .env("QINGBAN_GPUI_SIZE", "830x555");
            let mut app = launch_command(&mut cmd, path, dir, v)?;
            let ready = dir.join("ready").is_file() && app.try_wait()?.is_none();
            app.kill()?;
            app.wait()?;
            ensure!(ready, "new window was not ready");
            Ok(())
        })?;
        f.compare(&f.new)?;
        platform::check(&f.root, &f.to)?;
        println!(
            "{} → {}: launch acknowledged by the new GPUI window",
            f.from, f.to
        );
        Ok(())
    }
}
