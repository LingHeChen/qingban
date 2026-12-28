//! One worker owns the native PDF from the first preview until export finishes.
//! Reuse the snapshot for the actual files; even large documents are copied once.
use super::*;
use qingban::pdf_edit::{ImagePreview, ImageRenderer};
use std::{
    sync::{atomic::Ordering, mpsc},
    thread,
};

enum Request {
    Preview(ImageExport, usize, Arc<AtomicBool>),
    Stage(ImageExport, PathBuf, Arc<AtomicBool>, Arc<AtomicUsize>),
}

type Reply = (Arc<AtomicBool>, Result<ImagePreview, String>);

pub(super) struct Worker {
    request: mpsc::Sender<Request>,
    replies: mpsc::Receiver<Reply>,
    loading: Arc<AtomicBool>,
    rendering: Arc<AtomicBool>,
    job: Option<JoinHandle<Result<PageFiles>>>,
}

impl Worker {
    pub(super) fn new(
        open: impl FnOnce(&AtomicBool) -> Result<ImageRenderer> + Send + 'static,
    ) -> Result<Self> {
        let (request, work) = mpsc::channel();
        let (send, replies) = mpsc::channel();
        let loading = Arc::new(AtomicBool::new(false));
        let stop = loading.clone();
        let job = thread::Builder::new()
            .name("pdf-images".into())
            .spawn(move || {
                let renderer = open(&stop);
                while let Ok(message) = work.recv() {
                    // Rapid changes to page numbers or quality need only the newest preview.
                    match work.try_iter().last().unwrap_or(message) {
                        Request::Preview(plan, at, cancel) => {
                            if cancel.load(Ordering::Relaxed) {
                                continue;
                            }
                            let reply = match &renderer {
                                Ok(r) => r.preview(&plan, at, &cancel),
                                Err(e) => Err(anyhow::anyhow!("{e:#}")),
                            };
                            if !cancel.load(Ordering::Relaxed) {
                                let _ = send.send((cancel, reply.map_err(|e| format!("{e:#}"))));
                            }
                        }
                        Request::Stage(plan, folder, cancel, count) => {
                            return renderer?.stage(&folder, &plan, &cancel, &count);
                        }
                    }
                }
                anyhow::bail!("已关闭图片预览")
            })?;
        Ok(Self {
            request,
            replies,
            loading,
            rendering: Arc::new(AtomicBool::new(false)),
            job: Some(job),
        })
    }

    pub(super) fn preview(&mut self, plan: &ImageExport, at: usize) -> Result<()> {
        self.rendering.store(true, Ordering::Relaxed);
        self.rendering = Arc::new(AtomicBool::new(false));
        self.request
            .send(Request::Preview(plan.clone(), at, self.rendering.clone()))
            .map_err(|_| anyhow::anyhow!("预览未能启动，请重新打开「PDF 转图片」"))
    }

    pub(super) fn poll(&self) -> Option<Result<ImagePreview, String>> {
        loop {
            match self.replies.try_recv() {
                Ok((token, result)) if Arc::ptr_eq(&token, &self.rendering) => return Some(result),
                Ok(_) => continue,
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    return Some(Err("预览意外中止，请重新打开「PDF 转图片」".into()));
                }
            }
        }
    }

    pub(super) fn export(
        mut self,
        folder: PathBuf,
        plan: ImageExport,
        cancel: Arc<AtomicBool>,
        count: Arc<AtomicUsize>,
    ) -> Result<JoinHandle<Result<PageFiles>>> {
        self.request
            .send(Request::Stage(plan, folder, cancel, count))
            .map_err(|_| anyhow::anyhow!("导出未能启动，请重新打开「PDF 转图片」"))?;
        self.job.take().context("图片已在导出")
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if self.job.is_some() {
            self.loading.store(true, Ordering::Relaxed);
        }
        self.rendering.store(true, Ordering::Relaxed);
    }
}
