//! The editor owns update permissions and jobs. Luau sees display strings,
//! progress and actions only, never credentials, download URLs or file paths.
use super::*;
use crate::update::{self, Check, Prepared, Release};
use serde::{Deserialize, Serialize};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    mpsc::{self, Receiver, TryRecvError},
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Preferences {
    automatic: bool,
    skipped: Option<semver::Version>,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            automatic: true,
            skipped: None,
        }
    }
}

// Wake only on progress, completion or a deadline. Never wait for network I/O
// on the main thread, including when the system resolver is stuck.
struct Job<T> {
    rx: Receiver<T>,
    deadline: Option<Instant>,
}
impl<T: Send + 'static> Job<T> {
    fn start(
        ctx: &CanvasContext,
        timeout: Option<Duration>,
        task: impl FnOnce() -> T + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::sync_channel(1);
        let wake = ctx.waker();
        let _ = std::thread::Builder::new()
            .name("qingban-update".into())
            .spawn(move || {
                let _ = tx.send(task());
                wake.request_repaint();
            });
        Self {
            rx,
            deadline: timeout.map(|d| Instant::now() + d),
        }
    }
    fn poll(&self, ctx: &CanvasContext) -> Option<Result<T>> {
        match self.rx.try_recv() {
            Ok(v) => Some(Ok(v)),
            Err(TryRecvError::Disconnected) => Some(Err(anyhow::anyhow!("更新任务已停止"))),
            Err(TryRecvError::Empty) => {
                if let Some(at) = self.deadline {
                    if Instant::now() >= at {
                        return Some(Err(anyhow::anyhow!("更新请求超时")));
                    }
                    ctx.request_repaint_after(at.saturating_duration_since(Instant::now()));
                }
                None
            }
        }
    }
}

struct Transfer {
    job: Job<Result<Prepared>>,
    received: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
}
impl Drop for Transfer {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

enum Stage {
    Idle,
    Checking(Job<Check>),
    Current,
    Available,
    Downloading(Transfer),
    Ready(Prepared),
    Installing(Job<Result<()>>),
    Failed(String),
}

pub(super) struct Updates {
    path: Option<PathBuf>,
    prefs: Preferences,
    deferred: bool,
    save_failed: bool,
    stage: Stage,
    release: Option<Release>,
    check: fn() -> Check,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct Details {
    pub state: &'static str,
    pub title: String,
    pub notes: String,
    pub package: String,
    pub hint: String,
    pub automatic: bool,
    pub save_failed: bool,
    pub blocked: bool,
    pub percent: u64,
}

impl Updates {
    pub(super) fn load(ctx: &CanvasContext) -> Self {
        if home::isolated() {
            return Self::new(None, || Ok(None));
        }
        let mut updates = Self::new(
            Some(home::settings().with_file_name("updates.json")),
            update::check,
        );
        updates.startup(ctx);
        updates
    }

    fn new(path: Option<PathBuf>, check: fn() -> Check) -> Self {
        let prefs = path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            path,
            prefs,
            deferred: false,
            save_failed: false,
            stage: Stage::Idle,
            release: None,
            check,
        }
    }
    fn save(&mut self, prefs: Preferences) -> bool {
        let store = |path: &Path| -> Result<()> {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            atomic_save(path, &serde_json::to_vec(&prefs)?)
        };
        self.save_failed = self
            .path
            .as_deref()
            .is_some_and(|path| store(path).is_err());
        if self.save_failed {
            return false;
        }
        self.prefs = prefs;
        true
    }

    fn startup(&mut self, ctx: &CanvasContext) {
        if self.prefs.automatic && matches!(self.stage, Stage::Idle) {
            self.start(ctx);
        }
    }
    fn start(&mut self, ctx: &CanvasContext) {
        if self.busy() {
            return;
        }
        self.release = None;
        self.deferred = false;
        self.stage = Stage::Checking(Job::start(
            ctx,
            Some(update::TIMEOUT + Duration::from_secs(2)),
            self.check,
        ));
    }
    fn open(&mut self, ctx: &CanvasContext) {
        if self.badge().is_empty() {
            self.start(ctx);
        }
    }
    pub(super) fn installing(&self) -> bool {
        matches!(self.stage, Stage::Installing(_))
    }
    fn busy(&self) -> bool {
        matches!(
            self.stage,
            Stage::Checking(_) | Stage::Downloading(_) | Stage::Ready(_) | Stage::Installing(_)
        )
    }

    fn download(&mut self, ctx: &CanvasContext) {
        let Some(release) = self.release.as_ref().filter(|r| r.delta.is_some()).cloned() else {
            return;
        };
        if !matches!(self.stage, Stage::Available) {
            return;
        }
        let received = Arc::new(AtomicU64::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let (progress, cancel) = (received.clone(), stop.clone());
        let wake = ctx.waker();
        let job = Job::start(ctx, Some(Duration::from_secs(180)), move || {
            update::prepare(&release, &cancel, |bytes| {
                progress.store(bytes, Relaxed);
                wake.request_repaint();
            })
        });
        self.stage = Stage::Downloading(Transfer {
            job,
            received,
            stop,
        });
    }

    fn install(&mut self, ctx: &CanvasContext) {
        if !matches!(self.stage, Stage::Ready(_)) {
            return;
        }
        let Stage::Ready(prepared) = std::mem::replace(&mut self.stage, Stage::Idle) else {
            unreachable!()
        };
        let lock = home::settings().with_file_name("update.lock");
        self.stage = Stage::Installing(Job::start(ctx, None, move || prepared.install(&lock)));
    }

    pub(super) fn poll(&mut self, ctx: &CanvasContext) -> bool {
        match &self.stage {
            Stage::Checking(job) => {
                let Some(result) = job.poll(ctx) else {
                    return false;
                };
                self.stage = match result.unwrap_or(Err(update::Error::Network)) {
                    Ok(Some(r)) => {
                        self.release = Some(r);
                        Stage::Available
                    }
                    Ok(None) => Stage::Current,
                    Err(update::Error::Network) => Stage::Failed("暂时无法连接更新服务".into()),
                    Err(update::Error::Catalog) => Stage::Failed("暂时无法读取发布信息".into()),
                };
            }
            Stage::Downloading(transfer) => {
                let Some(result) = transfer.job.poll(ctx) else {
                    return false;
                };
                self.stage = match result.and_then(|r| r) {
                    Ok(p) => Stage::Ready(p),
                    Err(e) => Stage::Failed(e.to_string()),
                };
            }
            Stage::Installing(job) => {
                let Some(result) = job.poll(ctx) else {
                    return false;
                };
                match result.and_then(|r| r) {
                    Ok(()) => return true,
                    Err(e) => self.stage = Stage::Failed(e.to_string()),
                }
            }
            _ => {}
        }
        false
    }

    pub(super) fn badge(&self) -> String {
        match &self.stage {
            Stage::Available if !self.deferred => {
                if let Some(r) = self
                    .release
                    .as_ref()
                    .filter(|r| self.prefs.skipped.as_ref() != Some(&r.version))
                {
                    let label = if r.delta.is_some() {
                        "增量更新"
                    } else {
                        "新版"
                    };
                    return format!("{label} v{}", r.version);
                }
            }
            Stage::Downloading(t) => {
                return if self.percent(t) == 100 {
                    "校验中".into()
                } else {
                    format!("下载中 {}%", self.percent(t))
                };
            }
            Stage::Ready(_) => return "重启安装".into(),
            Stage::Installing(_) => return "正在安装".into(),
            Stage::Failed(_) if self.release.is_some() && !self.deferred => {
                return "更新未完成".into();
            }
            _ => {}
        }
        String::new()
    }

    fn percent(&self, t: &Transfer) -> u64 {
        let size = self
            .release
            .as_ref()
            .and_then(|r| r.delta.as_ref())
            .map_or(1, |a| a.size.max(1));
        (t.received.load(Relaxed).saturating_mul(100) / size).min(100)
    }

    pub(super) fn details(&self, blocker: Option<&str>) -> Details {
        let mut d = Details {
            state: "checking",
            title: "正在检查更新…".into(),
            notes: String::new(),
            package: String::new(),
            hint: String::new(),
            automatic: self.prefs.automatic,
            save_failed: self.save_failed,
            blocked: false,
            percent: 0,
        };
        if let Some(r) = &self.release {
            d.notes = r.notes.clone();
            if let Some(asset) = &r.delta {
                d.package = format!("增量更新  ·  {}", size(asset.size));
                if let Some(full) = r.full_size {
                    d.package += &format!("    完整包 {}", size(full));
                }
            }
        }
        match &self.stage {
            Stage::Idle | Stage::Checking(_) => {}
            Stage::Current => {
                d.state = "current";
                d.title = "已是最新版本".into();
            }
            Stage::Available => {
                let r = self.release.as_ref().unwrap();
                d.title = format!("发现新版本 v{}", r.version);
                if r.delta.is_some() {
                    d.state = "available";
                    d.hint = "下载并校验后，由你选择何时重启安装。".into();
                } else {
                    d.state = "manual";
                    d.hint = "没有适用的增量包，请前往个人站下载完整安装包。".into();
                }
            }
            Stage::Downloading(t) => {
                d.state = "downloading";
                d.percent = self.percent(t);
                d.title = if d.percent == 100 {
                    "正在校验并还原新版…".into()
                } else {
                    format!("正在下载增量包  {}%", d.percent)
                };
                d.hint = "可以收起此面板继续编辑，下载完成后会提示你。".into();
            }
            Stage::Ready(_) => {
                d.state = "ready";
                d.title = format!("v{} 已通过校验", self.release.as_ref().unwrap().version);
                d.percent = 100;
                d.blocked = blocker.is_some();
                d.hint = blocker
                    .unwrap_or("重启将关闭当前窗口和所有已保存的标签页。")
                    .to_string();
            }
            Stage::Installing(_) => {
                d.state = "installing";
                d.title = "正在安装并重启…".into();
                d.hint = "新版启动成功后，当前窗口会自动关闭。".into();
            }
            Stage::Failed(s) => {
                d.state = if self.release.is_some() {
                    "failed"
                } else {
                    "offline"
                };
                d.title = if self.release.is_some() {
                    "无法完成增量更新".into()
                } else {
                    "检查更新失败".into()
                };
                d.notes.clear();
                d.hint = s.clone();
            }
        }
        d
    }
}

fn size(bytes: u64) -> String {
    if bytes < 1_000_000 {
        format!("{} KB", bytes.div_ceil(1000))
    } else {
        format!("{:.2} MB", bytes as f64 / 1_000_000.)
    }
}

impl App {
    fn restart_blocker(&self) -> Option<&'static str> {
        if self.tabs.iter().any(Tab::dirty) {
            Some("还有未保存的更改。请先保存文档，再点「重启安装」。")
        } else if self.io.busy() || self.tabs.iter().any(|t| t.view.grid.preparing()) {
            Some("正在处理文件。请关闭此面板，等待处理完成再安装。")
        } else {
            None
        }
    }
    pub(super) fn update_details(&self) -> Details {
        self.updates.details(self.restart_blocker())
    }
    pub(super) fn open_updates(&mut self, ctx: &CanvasContext) {
        self.updates.open(ctx);
        self.prompt = Some(Prompt::Updates);
    }
    pub(super) fn update_action(&mut self, ctx: &CanvasContext, cmd: &str) {
        let blocked = self.restart_blocker().is_some();
        let u = &mut self.updates;
        if u.installing() {
            return;
        }
        match cmd {
            "dialog_cancel" => self.prompt = None,
            "update_check" => u.start(ctx),
            "update_auto" => {
                u.save(Preferences {
                    automatic: !u.prefs.automatic,
                    ..u.prefs.clone()
                });
            }
            "update_later" => {
                if !u.busy() {
                    u.deferred = true;
                }
                self.prompt = None;
            }
            "update_skip" if matches!(u.stage, Stage::Available) => {
                if u.save(Preferences {
                    skipped: u.release.as_ref().map(|r| r.version.clone()),
                    ..u.prefs.clone()
                }) {
                    self.prompt = None;
                }
            }
            "update_site" => ctx.send(HostCommand::OpenLink(update::DOWNLOAD_PAGE.to_owned())),
            "update_download" => u.download(ctx),
            "update_stop" if matches!(u.stage, Stage::Downloading(_)) => u.stage = Stage::Available,
            "update_install" if !blocked => u.install(ctx),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
