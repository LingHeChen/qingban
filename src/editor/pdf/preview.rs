//! An isolated PDF transaction produces a whole replacement page bitmap.
//! A draft owns its source and reply channel. Invalidating that channel makes
//! late completions harmless, even after undo, closing a tab or changing pages.
use super::*;
use qingban::pdf_edit::{EditPage, LayoutIssue, PreviewPage, PreviewSource, TextMetrics};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, TryRecvError},
};

const DELAY: Duration = Duration::from_millis(240);
const POLL: Duration = Duration::from_millis(35);

// A cancelled native render cannot be interrupted. Limit concurrent work
// across drafts and tabs instead of queuing up snapshots during fast edits.
static RENDERING: AtomicBool = AtomicBool::new(false);
struct Slot;
impl Slot {
    fn acquire() -> Option<Self> {
        RENDERING
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .ok()
            .map(|_| Self)
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        RENDERING.store(false, Ordering::Release);
    }
}

struct Candidate {
    rect: [f32; 4],
    metrics: TextMetrics,
    image: PictureHandle,
}
impl From<PreviewPage> for Candidate {
    fn from(page: PreviewPage) -> Self {
        Self {
            rect: page.rect,
            metrics: page.metrics,
            image: PictureHandle::from_rgba(page.size, page.rgba),
        }
    }
}

#[derive(Default)]
enum Stage {
    #[default]
    Idle,
    Waiting(Instant),
    Rendering(Receiver<Result<Candidate>>),
    Ready,
    Failed(String),
}

#[derive(Default)]
pub(super) struct Preview {
    source: Option<Result<PreviewSource, String>>,
    stage: Stage,
    width: usize,
    candidate: Option<Candidate>,
    pub(super) issue: Option<LayoutIssue>,
}

impl Preview {
    pub(super) fn invalidate(&mut self, keep_last: bool) {
        self.stage = Stage::Idle;
        self.issue = None;
        if !keep_last {
            self.candidate = None;
        }
    }
    pub(super) fn rect(&self) -> Option<[f32; 4]> {
        self.candidate.as_ref().map(|c| c.rect)
    }
    pub(super) fn ready(&self) -> bool {
        matches!(self.stage, Stage::Ready)
    }
    pub(super) fn metrics(&self) -> Option<&TextMetrics> {
        self.candidate
            .as_ref()
            .filter(|_| self.ready())
            .map(|c| &c.metrics)
    }
    pub(super) fn error(&self) -> Option<&str> {
        match &self.stage {
            Stage::Failed(message) => Some(message),
            _ => None,
        }
    }
    fn start(&mut self, d: &Pdf, index: usize, item: &Item) -> Result<Stage, String> {
        let Some(slot) = Slot::acquire() else {
            return Ok(Stage::Waiting(Instant::now() + POLL));
        };
        // The snapshot is taken once per selected object and contains no
        // document handles. Its byte slice is shared by subsequent renders.
        let source = self
            .source
            .get_or_insert_with(|| d.preview_source(index).map_err(|e| format!("{e:#}")))
            .clone()?;
        let (tx, rx) = mpsc::sync_channel(1);
        let width = self.width;
        let after = item.clone();
        std::thread::Builder::new()
            .name("pdf-preview".into())
            .spawn(move || {
                let _slot = slot;
                let result = source.render(after, width).map(Candidate::from);
                let _ = tx.send(result);
            })
            .map_err(|_| "无法启动预览任务".to_owned())?;
        Ok(Stage::Rendering(rx))
    }
    fn poll(&mut self, ctx: &CanvasContext, d: &Pdf, index: usize, item: &Item, width: usize) {
        if matches!(self.stage, Stage::Idle) || width != self.width {
            self.issue = None;
            self.width = width;
            self.stage = if matches!(&item.content, Content::Text(t) if t.trim().is_empty()) {
                Stage::Failed("要移除整段文字，请点击删除".into())
            } else {
                Stage::Waiting(Instant::now() + DELAY)
            };
        }
        if matches!(self.stage, Stage::Waiting(at) if Instant::now() >= at) {
            self.stage = self.start(d, index, item).unwrap_or_else(Stage::Failed);
        }
        if let Stage::Rendering(rx) = &self.stage {
            match rx.try_recv() {
                Ok(Ok(candidate)) => {
                    self.candidate = Some(candidate);
                    self.stage = Stage::Ready;
                    ctx.request_repaint();
                }
                Ok(Err(e)) => {
                    self.issue = e.downcast_ref::<LayoutIssue>().copied();
                    // The preview transaction has a single isolated page.
                    // Reporting its local page number would misidentify
                    // the selected page in a multipage document.
                    let message = if e.downcast_ref::<EditPage>().is_some() {
                        e.chain()
                            .skip(1)
                            .map(|cause| cause.to_string())
                            .collect::<Vec<_>>()
                            .join("，")
                    } else {
                        format!("{e:#}")
                    };
                    self.stage = Stage::Failed(message);
                }
                Err(TryRecvError::Disconnected) => {
                    self.stage = Stage::Failed("预览任务中断".into())
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        match self.stage {
            Stage::Waiting(at) => {
                ctx.request_repaint_after(at.saturating_duration_since(Instant::now()))
            }
            Stage::Rendering(_) => ctx.request_repaint_after(POLL),
            Stage::Failed(_) => {
                self.candidate = None;
            }
            _ => {}
        }
    }
}

pub(super) fn paint(ui: &Pane, d: &Pdf, v: &mut View, rect: Rect) -> bool {
    let Some(draft) = &mut v.pdf.editor.draft else {
        return false;
    };
    if draft.item.id == ItemId::New || !draft.dirty() {
        return false;
    }
    let [w, h] = d.pages[v.index].size();
    let width = raster_width(ui, rect).min((2304. * w / w.max(h)).max(1.) as usize);
    let had_error = draft.preview.error().is_some();
    draft.preview.poll(ui.ctx(), d, v.index, &draft.item, width);
    // The sidebar is laid out before the viewport.
    if had_error != draft.preview.error().is_some() {
        ui.ctx().request_repaint();
    }
    if let Some(candidate) = &draft.preview.candidate {
        ui.painter().image(&candidate.image, rect);
        true
    } else {
        false
    }
}

#[test]
fn pdf_preview_isolates_pending_text_and_ignores_superseded_jobs() -> Result<()> {
    let mut doc = Pdf::read(Kind::Pdf.example().1)?;
    let id = doc
        .items(0)?
        .iter()
        .find(|it| matches!(&it.content,Content::Text(t) if t == "徒步手册"))
        .context("示例标题未找到")?
        .id;
    let mut v = View::new(Kind::Pdf);
    focus_item(&doc, &mut v, id);
    let ctx = CanvasContext::default();
    let [_, height] = doc.pages[0].size();
    let edit = |v: &mut View, text: &str| {
        let draft = v.pdf.editor.draft.as_mut().unwrap();
        let before = draft.item.clone();
        draft.item.content = Content::Text(text.to_owned());
        draft.changed(before, height);
    };
    let poll = |d: &Pdf, v: &mut View| {
        let draft = v.pdf.editor.draft.as_mut().unwrap();
        draft.preview.poll(&ctx, d, 0, &draft.item, 350);
    };
    let expire = |v: &mut View| {
        let p = &mut v.pdf.editor.draft.as_mut().unwrap().preview;
        assert!(matches!(p.stage, Stage::Waiting(_)));
        p.stage = Stage::Waiting(Instant::now());
    };
    let finish = |d: &Pdf, v: &mut View| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            poll(d, v);
            let p = &v.pdf.editor.draft.as_ref().unwrap().preview;
            if p.ready() || p.error().is_some() {
                break;
            }
            assert!(Instant::now() < deadline, "PDF preview timed out");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    // No PDF snapshot during the debounce interval.
    edit(&mut v, "临时标题");
    poll(&doc, &mut v);
    assert!(
        v.pdf
            .editor
            .draft
            .as_ref()
            .unwrap()
            .preview
            .source
            .is_none()
    );
    expire(&mut v);
    poll(&doc, &mut v);
    edit(&mut v, "旅行指南");
    poll(&doc, &mut v);
    expire(&mut v);
    finish(&doc, &mut v);
    let p = &v.pdf.editor.draft.as_ref().unwrap().preview;
    assert!(p.ready(), "{:?}", p.error());
    let shown = p.candidate.as_ref().unwrap().image.clone();
    assert!(!v.changed && v.pdf.has_pending());
    assert!(doc.pages[0].text().contains("徒步手册"));
    edit(&mut v, "无效\0输入");
    poll(&doc, &mut v);
    expire(&mut v);
    finish(&doc, &mut v);
    let p = &v.pdf.editor.draft.as_ref().unwrap().preview;
    assert!(p.error().is_some() && p.candidate.is_none());
    assert!(!v.changed && v.pdf.has_pending());
    assert!(v.pdf.undo_pending(false));
    commit_pending(&mut doc, &mut v)?;
    assert!(v.changed && !v.pdf.has_pending());
    assert!(doc.pages[0].text().contains("旅行指南"));
    let (size, rgba) = doc.pages[0].render(350)?;
    let applied = PictureHandle::from_rgba(size, rgba);
    assert!(shown.0.as_bytes(0) == applied.0.as_bytes(0));
    Ok(())
}
