//! The editor owns update permissions and jobs. Luau sees display strings,
//! progress and actions only, never credentials, download URLs or file paths.
use super::*;
use crate::update::{self, Check, Prepared, Release};
use serde::{Deserialize, Serialize};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed},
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
    step: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
}
impl Drop for Transfer {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

type Prepare = fn(&Release, &AtomicBool, &mut dyn FnMut(usize, u64)) -> Result<Prepared>;

enum Stage {
    Idle,
    Checking(Job<Check>),
    Current,
    Available,
    Downloading(Transfer),
    Ready(Prepared),
    Installing(Job<Result<()>>),
    Retry(String),
    Failed(String),
}

pub(super) struct Updates {
    path: Option<PathBuf>,
    prefs: Preferences,
    deferred: bool,
    auto_install: bool,
    fallback: bool,
    save_failed: bool,
    stage: Stage,
    release: Option<Release>,
    check: fn() -> Check,
    prepare: Prepare,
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
            auto_install: false,
            fallback: false,
            save_failed: false,
            stage: Stage::Idle,
            release: None,
            check,
            prepare: |release, stop, progress| update::prepare(release, stop, progress),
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
        self.auto_install = false;
        self.fallback = false;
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

    fn download(&mut self, ctx: &CanvasContext, auto_install: bool) {
        if !matches!(self.stage, Stage::Available) {
            return;
        }
        self.auto_install = auto_install;
        self.begin_transfer(ctx);
    }

    fn begin_transfer(&mut self, ctx: &CanvasContext) {
        let Some(release) = self.release.clone() else {
            return;
        };
        let received = Arc::new(AtomicU64::new(0));
        let step = Arc::new(AtomicUsize::new(1));
        let stop = Arc::new(AtomicBool::new(false));
        let (progress, index, cancel) = (received.clone(), step.clone(), stop.clone());
        let wake = ctx.waker();
        let timeout = Duration::from_secs(180 * release.deltas.len().max(1) as u64);
        let prepare = self.prepare;
        let job = Job::start(ctx, Some(timeout), move || {
            prepare(&release, &cancel, &mut |i, bytes| {
                index.store(i, Relaxed);
                progress.store(bytes, Relaxed);
                wake.request_repaint();
            })
        });
        self.stage = Stage::Downloading(Transfer {
            job,
            received,
            step,
            stop,
        });
    }

    fn failed(&mut self, ctx: &CanvasContext, error: anyhow::Error, installing: bool) {
        let issue = error.downcast_ref::<update::InstallIssue>();
        if !matches!(issue, Some(update::InstallIssue::Rollback(_)))
            && self.release.as_mut().is_some_and(Release::switch_to_full)
        {
            self.fallback = true;
            self.begin_transfer(ctx);
        } else {
            self.auto_install = false;
            self.stage = if installing || issue.is_some() {
                Stage::Failed(error.to_string())
            } else {
                Stage::Retry(error.to_string())
            };
        }
    }

    fn install(&mut self, ctx: &CanvasContext) {
        if !matches!(self.stage, Stage::Ready(_)) {
            return;
        }
        let Stage::Ready(prepared) = std::mem::replace(&mut self.stage, Stage::Idle) else {
            unreachable!()
        };
        self.auto_install = true;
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
                    Err(update::Error::Network) => Stage::Retry("暂时无法连接更新服务".into()),
                    Err(update::Error::Catalog) => Stage::Retry("暂时无法读取发布信息".into()),
                };
            }
            Stage::Downloading(transfer) => {
                let Some(result) = transfer.job.poll(ctx) else {
                    return false;
                };
                match result.and_then(|r| r) {
                    Ok(p) => self.stage = Stage::Ready(p),
                    Err(e) => self.failed(ctx, e, false),
                }
            }
            Stage::Installing(job) => {
                let Some(result) = job.poll(ctx) else {
                    return false;
                };
                match result {
                    Ok(Ok(())) => return true,
                    Ok(Err(e)) => self.failed(ctx, e, true),
                    // The worker stopped without reporting whether it rolled back.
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
                    let label = if r.deltas.is_empty() {
                        "完整更新"
                    } else {
                        "增量更新"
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
            Stage::Failed(_) | Stage::Retry(_) if self.release.is_some() && !self.deferred => {
                return "更新未完成".into();
            }
            _ => {}
        }
        String::new()
    }

    fn percent(&self, t: &Transfer) -> u64 {
        let size = self.release.as_ref().map_or(1, Release::size).max(1);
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
            blocked: blocker.is_some(),
            percent: 0,
        };
        if let Some(r) = &self.release {
            d.notes = r.notes.clone();
            let kind = match r.deltas.len() {
                0 if self.fallback => "已切换至完整更新".into(),
                0 => "完整更新".into(),
                1 => "增量更新".into(),
                n => format!("链式增量更新  ·  {n} 步"),
            };
            d.package = format!("{kind}  ·  {}", size(r.size()));
            if !r.deltas.is_empty()
                && let Some(full) = &r.full
            {
                d.package += &format!("    完整包 {}", size(full.size));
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
                d.state = "available";
                let itinerary = if (2..=5).contains(&r.deltas.len()) {
                    let mut path = r.deltas[0].from.to_string();
                    for step in &r.deltas {
                        path += &format!(" → {}", step.to);
                    }
                    path + "\n"
                } else {
                    String::new()
                };
                let hint = if blocker.is_some() {
                    "可以先下载。请保存文档并等文件处理完成后再重启安装。"
                } else if !r.deltas.is_empty() && r.full.is_some() {
                    "增量更新失败时会自动尝试完整包。校验通过后只重启一次。"
                } else {
                    "校验通过后会自动安装并重启轻办。"
                };
                d.hint = itinerary + hint;
            }
            Stage::Downloading(t) => {
                d.state = "downloading";
                d.percent = self.percent(t);
                let n = self.release.as_ref().unwrap().deltas.len();
                let step = if n > 1 {
                    format!("  {}/{}", t.step.load(Relaxed), n)
                } else {
                    String::new()
                };
                d.title = if d.percent == 100 {
                    format!("正在校验并还原新版{step}…")
                } else {
                    let package = if n == 0 { "完整包" } else { "增量包" };
                    format!("正在下载{package}{step}  {}%", d.percent)
                };
                d.hint = if self.auto_install {
                    "校验后自动重启。选择后台下载可改为稍后安装。"
                } else {
                    "可以继续编辑，下载完成后再选择重启安装。"
                }
                .into();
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
            Stage::Failed(s) | Stage::Retry(s) => {
                let install = matches!(self.stage, Stage::Failed(_));
                d.state = if install { "failed" } else { "offline" };
                d.title = if install {
                    "无法安装更新"
                } else if self.release.is_some() {
                    "更新包下载或校验失败"
                } else {
                    "检查更新失败"
                }
                .into();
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
    pub(super) fn poll_updates(&mut self, ctx: &CanvasContext) -> bool {
        // Automatic restart is scoped to an explicit download-and-install
        // action. Closing the modal, backgrounding or becoming busy defers it.
        if self.updates.auto_install
            && (!matches!(self.prompt, Some(Prompt::Updates)) || self.restart_blocker().is_some())
        {
            self.updates.auto_install = false;
        }
        if self.updates.poll(ctx) {
            return true;
        }
        if self.updates.auto_install && matches!(self.updates.stage, Stage::Ready(_)) {
            self.updates.install(ctx);
        }
        false
    }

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
            "dialog_cancel" => {
                u.auto_install = false;
                self.prompt = None;
            }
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
            "update_site" if matches!(u.stage, Stage::Failed(_)) => {
                ctx.send(HostCommand::OpenLink(update::DOWNLOAD_PAGE.to_owned()))
            }
            "update_download" => u.download(ctx, !blocked),
            "update_stop" if matches!(u.stage, Stage::Downloading(_)) => {
                u.auto_install = false;
                u.stage = Stage::Available;
            }
            "update_install" if !blocked => u.install(ctx),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
