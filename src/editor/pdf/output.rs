//! One authoritative export task. Use the same close protection, cancellation
//! and atomic publication for split PDF files, individual images and long images.
use super::*;
use qingban::pdf_edit::PageFiles;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
};

enum Request {
    Split(Vec<usize>),
    Images(ImageExport),
}

pub(in crate::editor) fn split(app: &mut App, ends: Vec<usize>) -> Result<()> {
    choose(app, Request::Split(ends))
}

pub(in crate::editor) fn images(app: &mut App, plan: ImageExport) -> Result<()> {
    choose(app, Request::Images(plan))
}

fn choose(app: &mut App, request: Request) -> Result<()> {
    let Some(index) = app.current else {
        return Ok(());
    };
    let tab = &mut app.tabs[index];
    tab.finish_pdf_input()?;
    let Body::Pdf(doc) = &tab.body else {
        return Ok(());
    };
    match &request {
        Request::Split(_) => ensure!(
            doc.editable() && doc.pages.iter().all(|p| p.copyable()) && !doc.has_form_hint(),
            "此 PDF 受保护或含交互表单，无法安全拆分"
        ),
        Request::Images(_) => ensure!(
            doc.printable() && doc.pages.iter().all(|p| p.copyable()),
            "此 PDF 限制打印或复制，无法输出为图片"
        ),
    }
    let id = tab.id;
    let revision = tab.states[tab.at].revision;
    app.choose_folder(move |app, _, folder| {
        ensure!(!app.io.saving(), "请等待保存完成");
        let tab = app
            .tabs
            .get_mut(index)
            .filter(|t| t.id == id && t.states[t.at].revision == revision)
            .context("文件已变化，请重新选择页面")?;
        let Body::Pdf(doc) = &tab.body else {
            anyhow::bail!("文件已关闭，请重新选择页面")
        };
        let name = tab.name.clone();
        app.io.split = Some(match request {
            Request::Split(ends) => PageOutputJob::split(doc, folder, ends, name)?,
            Request::Images(plan) => {
                PageOutputJob::from_images(&mut tab.view.pdf.images, folder, plan, name)?
            }
        });
        Ok(())
    });
    Ok(())
}

pub(in crate::editor) struct PageOutputJob {
    task: JoinHandle<Result<PageFiles>>,
    cancel: Arc<AtomicBool>,
    completed: Arc<AtomicUsize>,
    total: usize,
    name: String,
    action: &'static str,
    result: String,
}

impl PageOutputJob {
    fn split(doc: &Pdf, folder: PathBuf, ends: Vec<usize>, name: String) -> Result<Self> {
        let total = ends.len();
        let source = doc.search_source()?;
        Self::start(
            name,
            total,
            "拆分",
            format!("已拆分为 {total} 个 PDF"),
            move |stop, count| {
                Ok(thread::Builder::new()
                    .name("pdf-split".into())
                    .spawn(move || source.stage_split(&folder, &ends, &stop, &count))?)
            },
        )
    }

    pub(in crate::editor) fn from_images(
        images: &mut Option<Box<images::Dialog>>,
        folder: PathBuf,
        plan: ImageExport,
        name: String,
    ) -> Result<Self> {
        let total = plan.pages.len();
        let result = if plan.joined {
            format!("已将 {total} 页合成长图")
        } else {
            format!("已导出 {total} 张图片")
        };
        // Reuse the exact preview snapshot and native renderer. A cancelled
        // folder chooser never gets here and leaves the dialog intact.
        Self::start(name, total, "导出", result, |stop, count| {
            images
                .take()
                .context("请重新选择要导出的页面")?
                .export(folder, plan, stop, count)
        })
    }

    fn start(
        name: String,
        total: usize,
        action: &'static str,
        result: String,
        launch: impl FnOnce(Arc<AtomicBool>, Arc<AtomicUsize>) -> Result<JoinHandle<Result<PageFiles>>>,
    ) -> Result<Self> {
        let cancel = Arc::new(AtomicBool::new(false));
        let completed = Arc::new(AtomicUsize::new(0));
        let task = launch(cancel.clone(), completed.clone())?;
        Ok(Self {
            task,
            cancel,
            completed,
            total,
            name,
            action,
            result,
        })
    }

    pub(in crate::editor) fn ready(&self) -> bool {
        self.task.is_finished()
    }

    pub(in crate::editor) fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub(in crate::editor) fn status(&self, ctx: &CanvasContext) {
        ctx.request_repaint_after(Duration::from_millis(60));
        let done = self.completed.load(Ordering::Relaxed);
        let stopping = self.cancel.load(Ordering::Relaxed);
        let title = if done == self.total {
            "正在写入并核对文件…".to_string()
        } else if self.action == "拆分" {
            format!("正在拆分 PDF  ·  {done} / {}", self.total)
        } else {
            format!("正在导出图片  ·  {done} / {} 页", self.total)
        };
        let dialog = Modal::new(Id::new("pdf-page-output"))
            .frame(Frame::new().corner_radius(10).inner_margin(20).fill(WHITE))
            .show(ctx, |u| {
                u.set_width(332.);
                u.label(Caption::new(title).font(heavy(16.)));
                u.add_space(10.);
                u.add(
                    ProgressMeter::new(done as f32 / self.total.max(1) as f32)
                        .desired_height(4.)
                        .fill(GREEN),
                );
                u.add_space(10.);
                if stopping {
                    u.label(Caption::new("正在取消并清理临时文件…").color(SUB));
                } else if action(u, None, &format!("取消{}", self.action), false) {
                    self.cancel();
                }
            });
        if dialog.should_close() {
            self.cancel();
        }
    }

    pub(in crate::editor) fn finish(self) -> Result<String> {
        let staged = self
            .task
            .join()
            .map_err(|_| anyhow::anyhow!("处理 PDF 时出现异常"))?;
        if self.cancel.load(Ordering::Relaxed) {
            return Ok(format!("已取消{}", self.action));
        }
        let dir = staged?.publish(&self.name)?;
        Ok(format!("{}  ·  {}", self.result, filename(&dir)))
    }
}
