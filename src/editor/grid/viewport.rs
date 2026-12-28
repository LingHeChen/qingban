//! One coalescing viewport request per displayed sheet. No decoding or
//! waiting for another reader in the render loop.
use super::*;
use std::{
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread::{self, JoinHandle},
};

#[derive(Default)]
pub(super) struct Viewport {
    active: Option<Job>,
    pub error: Option<String>,
    sheet: Option<usize>,
    pub edge: Option<(Key, bool)>,
    pinned: usize,
}
struct Job {
    stop: Arc<AtomicBool>,
    range: Range<usize>,
    handle: JoinHandle<Result<()>>,
}
impl Drop for Viewport {
    fn drop(&mut self) {
        self.cancel()
    }
}
impl Viewport {
    pub fn cancel(&mut self) {
        if let Some(task) = &self.active {
            task.stop.store(true, Relaxed)
        }
    }
    pub fn poll(&mut self, ctx: &CanvasContext, index: usize) {
        if self.sheet != Some(index) {
            *self = Self::default();
            self.sheet = Some(index);
        }
        if self
            .active
            .as_ref()
            .is_some_and(|job| job.handle.is_finished())
        {
            let job = self.active.take().unwrap();
            let result = job.handle.join();
            if !job.stop.load(Relaxed) {
                match result {
                    Ok(Ok(())) => (),
                    Ok(Err(e)) => self.error = Some(format!("{e:#}")),
                    Err(_) => self.error = Some("读取工作表时出现异常".into()),
                }
            }
        }
        if self.active.is_some() {
            ctx.request_repaint_after(Duration::from_millis(35));
        }
    }

    pub fn request(&mut self, ctx: &CanvasContext, sh: &Sheet, range: Range<usize>, focus: usize) {
        if self.error.is_some() {
            return;
        }
        let end = self.edge.is_some();
        if let Some(job) = &self.active {
            if end != (job.range.end == usize::MAX)
                || !end && (range.start >= job.range.end || range.end <= job.range.start)
            {
                self.cancel();
            }
            return;
        }
        let range = if end {
            0..usize::MAX
        } else {
            range.start.saturating_sub(16)..(range.end + 44).min(ROWS)
        };
        let mut slice = range.clone();
        let pinned = self.pinned;
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let sheet = sh.reader();
        let wake = ctx.waker();
        let result = thread::Builder::new()
            .name("xlsx-viewport".into())
            .spawn(move || {
                let result = (|| {
                    if end {
                        sheet.finish_index(&flag)?;
                        if flag.load(Relaxed) {
                            return Ok(());
                        }
                        let bottom = sheet.view_extent().0;
                        slice = bottom.saturating_sub(32)..(bottom + 1);
                    }
                    sheet.prepare_visible(slice.clone(), &flag)?;
                    if !flag.load(Relaxed) && pinned > 0 {
                        sheet.prepare_visible(0..pinned, &flag)?;
                    }
                    if !flag.load(Relaxed) && !sheet.ready(0) {
                        sheet.prepare(0..1, &flag)?;
                    }
                    if !flag.load(Relaxed)
                        && !slice.contains(&focus)
                        && sheet.indexed_through() > focus
                        && !sheet.ready(focus)
                    {
                        sheet.prepare(focus..focus + 1, &flag)?;
                    }
                    Ok(())
                })();
                wake.request_repaint();
                result
            });
        match result {
            Ok(handle) => {
                self.active = Some(Job {
                    range,
                    handle,
                    stop,
                })
            }
            Err(e) => self.error = Some(e.to_string()),
        }
        ctx.request_repaint_after(Duration::from_millis(18));
    }

    pub fn projected(
        &mut self,
        ctx: &CanvasContext,
        sh: &Sheet,
        rows: &[usize],
        visible: Range<usize>,
        focus: usize,
        pinned: usize,
    ) {
        if !sh.paged() || self.error.is_some() {
            return;
        }
        if let Some(job) = &self.active {
            if visible.start >= job.range.end || visible.end <= job.range.start {
                self.cancel();
            }
            return;
        }
        let mut need: Vec<_> = (0..pinned)
            .chain([focus])
            .chain(visible.clone())
            .filter_map(|idx| rows.get(idx).copied())
            .filter(|&r| !sh.ready(r))
            .collect();
        if need.is_empty() {
            return;
        }
        need.sort_unstable();
        need.dedup();
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let sheet = sh.reader();
        let wake = ctx.waker();
        match thread::Builder::new()
            .name("sheet-view-rows".into())
            .spawn(move || {
                for r in need {
                    if cancel.load(Relaxed) {
                        break;
                    }
                    sheet.prepare(r..r + 1, &cancel)?;
                    wake.request_repaint();
                }
                Ok(())
            }) {
            Ok(handle) => {
                self.active = Some(Job {
                    stop,
                    range: visible,
                    handle,
                })
            }
            Err(e) => self.error = Some(e.to_string()),
        }
        ctx.request_repaint_after(Duration::from_millis(30));
    }
    pub fn update(
        &mut self,
        ctx: &CanvasContext,
        sh: &Sheet,
        visible: Range<usize>,
        at: usize,
        move_to_selection: bool,
        pinned: usize,
    ) {
        if !sh.paged() {
            return;
        }
        self.pinned = pinned;
        let changed = move_to_selection && at >= pinned && !visible.contains(&at);
        let wanted = if changed {
            at.saturating_sub(23)..(at + 1)
        } else {
            visible
        };
        let missing = self.edge.is_some()
            || sh.visible_rows(wanted.clone()).any(|row| !sh.ready(row))
            || sh.visible_rows(0..pinned).any(|row| !sh.ready(row))
            || !sh.ready(at) && at < sh.indexed_through()
            || !sh.complete() && wanted.end.saturating_add(12) > sh.indexed_through();
        if missing {
            self.request(ctx, sh, wanted, at)
        } else if self
            .active
            .as_ref()
            .is_some_and(|job| job.range.end <= wanted.start || job.range.start >= wanted.end)
        {
            self.cancel();
        }
    }
}
