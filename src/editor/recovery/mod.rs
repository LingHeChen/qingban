//! Local crash recovery. Tabs are identified by stable IDs. A single background
//! writer serializes immutable history revisions. Only the foreground may
//! publish or retire a recovery point, so a late write can never undo a save.
use super::*;
use qingban::office::sheet::{Book, RecoveryBase};
use snapshot::{Capture, Pending, Restored};
use std::{
    sync::Arc,
    thread::{Builder, JoinHandle},
};
use store::{Entry, Lease, Record};

mod dialog;
mod snapshot;
mod store;
#[cfg(test)]
mod tests;

const QUIET: Duration = Duration::from_secs(5);
const INTERVAL: Duration = Duration::from_secs(45);
const RETRY: Duration = Duration::from_secs(120);

#[derive(Default)]
pub(super) struct Manager {
    root: Option<PathBuf>,
    found: Vec<Entry>,
    live: HashMap<usize, Live>,
    saving: Option<Writing>,
    reading: Option<Reading>,
    page: usize,
    delete: Option<PathBuf>,
    notice: Option<String>,
}

struct Writing {
    id: usize,
    revision: u64,
    manual: bool,
    cancelled: bool,
    lease: Arc<Lease>,
    task: JoinHandle<Result<Pending>>,
}

struct Reading {
    entry: Entry,
    lease: Arc<Lease>,
    task: JoinHandle<Result<Restored>>,
}

#[derive(Default)]
struct Live {
    lease: Option<Arc<Lease>>,
    record: Option<Record>,
    base: Option<RecoveryBase>,
    backed: Option<u64>,
    changed: Option<(u64, Instant)>,
    first: Option<Instant>,
    retry: Option<Instant>,
    manual: bool,
    error: Option<String>,
}

fn revision(tab: &Tab) -> u64 {
    tab.states[tab.at].revision
}

impl Live {
    fn due(&mut self, rev: u64, now: Instant) -> Option<Instant> {
        if self.backed == Some(rev) {
            self.manual = false;
            self.changed = None;
            self.first = None;
            self.error = None;
            self.retry = None;
            return None;
        }
        let idle = match self.changed {
            Some((r, time)) if r == rev => time,
            _ => {
                self.changed = Some((rev, now));
                now
            }
        };
        if self.manual {
            return Some(now);
        }
        let first = *self.first.get_or_insert(now);
        Some(
            (first + INTERVAL)
                .min(idle + QUIET)
                .max(self.retry.unwrap_or(now)),
        )
    }

    fn failed(&mut self, error: anyhow::Error, now: Instant) {
        self.error = Some(format!("{error:#}"));
        self.retry = Some(now + RETRY);
        self.manual = false;
    }

    fn launch(&mut self, root: &Path, tab: &Tab) -> Result<Writing> {
        let capture = Capture::new(tab, self)?;
        if self.lease.is_none() {
            self.lease = Some(Lease::create(root)?);
        }
        let lease = self.lease.as_ref().unwrap().clone();
        let target = lease.clone();
        let task = Builder::new()
            .name("qingban-backup".into())
            .spawn(move || capture.stage(&target))?;
        let manual = std::mem::take(&mut self.manual);
        self.first = None;
        self.changed = None;
        self.retry = None;
        self.error = None;
        Ok(Writing {
            id: tab.id,
            revision: revision(tab),
            manual,
            cancelled: false,
            lease,
            task,
        })
    }
}

impl Manager {
    pub fn load() -> Self {
        if home::isolated() {
            return Self::default();
        }
        let settings = home::settings();
        if !settings.is_absolute() {
            return Self::default();
        }
        #[cfg(windows)]
        if ["QINGBAN_GPUI_PROFILE", "LOCALAPPDATA", "APPDATA"]
            .iter()
            .all(|k| std::env::var_os(k).is_none_or(|p| p.is_empty()))
        {
            return Self::default();
        }
        Self::at(settings.with_file_name("Recovery.noindex"))
    }

    fn at(root: PathBuf) -> Self {
        Self {
            found: store::scan(&root),
            root: Some(root),
            ..Self::default()
        }
    }

    pub fn count(&self) -> usize {
        self.found.len()
    }

    pub fn private_path(&self, path: &Path) -> bool {
        let Some(root) = self.root.as_ref() else {
            return false;
        };
        if path.starts_with(root) {
            return true;
        }
        let Some(parent) = path.parent() else {
            return false;
        };
        if let Ok(real_root) = root.canonicalize() {
            return parent
                .canonicalize()
                .is_ok_and(|dir| dir.starts_with(&real_root))
                || path
                    .canonicalize()
                    .is_ok_and(|file| file.starts_with(&real_root));
        }
        false
    }

    pub fn status(&self, tab: &Tab) -> Option<&'static str> {
        let live = self.live.get(&tab.id)?;
        if live.error.is_some() {
            Some("未保存 · 备份失败")
        } else if live.backed == Some(revision(tab)) && !tab.uncommitted() {
            Some("未保存 · 已备份")
        } else {
            None
        }
    }

    pub fn clear(&mut self, id: usize) {
        if let Some(live) = self.live.remove(&id)
            && let Some(lease) = live.lease
            && let Err(e) = lease.retire()
        {
            self.notice = Some(format!("上次备份清理失败，原文件未受影响。{e}"));
        }
    }

    fn finish(&mut self, now: Instant) {
        if let Some(job) = self.saving.take_if(|job| job.task.is_finished()) {
            let staged = job
                .task
                .join()
                .map_err(|_| anyhow::anyhow!("备份任务已停止"))
                .and_then(|r| r);
            let Some(live) = self.live.get_mut(&job.id) else {
                return;
            };
            if job.cancelled
                || !live
                    .lease
                    .as_ref()
                    .is_some_and(|l| Arc::ptr_eq(l, &job.lease))
            {
                return;
            }
            match staged.and_then(|p| Ok((p.files.publish(&job.lease)?, p.base))) {
                Ok((record, base)) => {
                    live.record = Some(record);
                    live.base = base;
                    live.backed = Some(job.revision);
                    live.error = None;
                }
                Err(e) => live.failed(e, now),
            }
        }
    }

    fn tick(&mut self, tabs: &[Tab], automatic: bool, now: Instant) -> Option<Duration> {
        self.root.as_ref()?;
        for tab in tabs {
            if tab.saved == Some(revision(tab)) && self.live.contains_key(&tab.id) {
                self.clear(tab.id);
            }
        }
        if let Some(job) = &mut self.saving
            && (!automatic && !job.manual
                || tabs
                    .iter()
                    .any(|t| t.id == job.id && revision(t) < job.revision))
        {
            // Keep the previous recovery point after an undo or opt-out.
            // The filesystem worker owns its temporary files until it exits.
            job.cancelled = true;
        }
        self.finish(now);
        let mut next: Option<(Instant, &Tab)> = None;
        for tab in tabs {
            if tab.saved == Some(revision(tab))
                || !automatic && !self.live.get(&tab.id).is_some_and(|s| s.manual)
                || self
                    .saving
                    .as_ref()
                    .is_some_and(|job| job.id == tab.id && job.revision == revision(tab))
            {
                continue;
            }
            let live = self.live.entry(tab.id).or_default();
            if let Some(due) = live.due(revision(tab), now)
                && next.is_none_or(|(t, _)| due < t)
            {
                next = Some((due, tab));
            }
        }
        if self.saving.is_none() {
            let (due, tab) = next?;
            if due > now {
                return Some(due - now);
            }
            let live = self.live.get_mut(&tab.id).unwrap();
            match live.launch(self.root.as_ref().unwrap(), tab) {
                Ok(job) => self.saving = Some(job),
                Err(e) => live.failed(e, now),
            }
        }
        Some(Duration::from_millis(125))
    }

    fn restore(&mut self, entry: Entry) -> Result<()> {
        ensure!(self.reading.is_none(), "正在恢复另一份备份");
        let lease = Lease::take(&entry)?;
        let source = lease.clone();
        let record = entry.record.clone();
        let task = Builder::new()
            .name("qingban-recover".into())
            .spawn(move || Restored::read(&source, &record))?;
        self.reading = Some(Reading { entry, lease, task });
        self.notice = None;
        self.delete = None;
        Ok(())
    }

    fn discard(&mut self, entry: &Entry) -> Result<()> {
        let lease = Lease::take(entry)?;
        lease.retire()?;
        self.found.retain(|e| e.dir != entry.dir);
        self.delete = None;
        self.notice = None;
        Ok(())
    }
}

impl App {
    fn show_recovered(&mut self, reading: Reading) -> Result<()> {
        let restored = reading
            .task
            .join()
            .map_err(|_| anyhow::anyhow!("恢复任务已停止"))??;
        let body = restored.body()?;
        let record = reading.entry.record;
        let kind = record.kind()?;
        let base = if let Body::Sheet(book) = &body {
            book.recovery_base().filter(|_| record.base.is_some())
        } else {
            None
        };
        let stem = Path::new(&record.label)
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("未命名")
            .trim_end_matches("（恢复）");
        self.add(format!("{stem}（恢复）.{}", kind.ext()), None, body);
        let tab = self.tabs.last_mut().unwrap();
        tab.saved = None;
        tab.recovery_origin = record.original.clone();
        self.recovery.live.insert(
            tab.id,
            Live {
                lease: Some(reading.lease),
                record: Some(record),
                base,
                backed: Some(revision(tab)),
                ..Live::default()
            },
        );
        self.recovery.found.retain(|e| e.dir != reading.entry.dir);
        self.prompt = None;
        self.say("已打开恢复副本，请另存为新文件", false);
        Ok(())
    }

    pub(super) fn poll_recovery(&mut self, ctx: &CanvasContext) {
        if let Some(job) = self.recovery.reading.take_if(|r| r.task.is_finished()) {
            if self.prompt == Some(Prompt::Recovery)
                && let Err(e) = self.show_recovered(job)
            {
                self.recovery.notice = Some(format!("未能恢复，已保留备份。{e:#}"));
            }
            ctx.request_repaint();
        } else if self.recovery.reading.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        let busy = self.recovery.saving.is_some();
        if let Some(delay) =
            self.recovery
                .tick(&self.tabs, !self.home.files.recovery_off, Instant::now())
        {
            ctx.request_repaint_after(delay);
        }
        if busy && self.recovery.saving.is_none() {
            ctx.request_repaint();
        }
    }

    pub(super) fn open_recovery(&mut self, ctx: &CanvasContext) {
        if let Some(root) = &self.recovery.root {
            self.recovery.found = store::scan(root);
        }
        self.recovery.page = 0;
        self.recovery.delete = None;
        self.prompt = Some(Prompt::Recovery);
        ctx.request_repaint();
    }
}
