//! A native dialog enters a nested application run loop. Never call it while
//! the GPUI App, an editor tab or a layout frame is borrowed. Prepare one
//! request, display it on the foreground executor, then apply its result in a
//! fresh update. File and print pickers share the same modal exclusion.
use super::*;

pub(super) const IMAGES: &str = "jpg,jpeg,png,webp,gif,bmp";
type Apply = Box<dyn FnOnce(&mut App, &CanvasContext) -> Result<()>>;
pub(crate) struct Completion(Apply);
pub(crate) struct Panel(Request);
type FolderAction = Box<dyn FnOnce(&mut App, &CanvasContext, PathBuf) -> Result<()>>;
enum Request {
    Native(Box<dyn FnOnce() -> Completion>),
    Folder(FolderAction),
}

impl Panel {
    #[cfg(test)]
    pub(super) fn select_folder(self, path: PathBuf) -> Completion {
        let Request::Folder(apply) = self.0 else {
            panic!("expected a directory request")
        };
        Completion(Box::new(move |app, ctx| apply(app, ctx, path)))
    }

    fn new<T: 'static>(
        run: impl FnOnce() -> T + 'static,
        apply: impl FnOnce(&mut App, &CanvasContext, T) -> Result<()> + 'static,
    ) -> Self {
        Self(Request::Native(Box::new(move || {
            let result = run();
            Completion(Box::new(move |app, ctx| apply(app, ctx, result)))
        })))
    }
    pub(crate) async fn show_async(self, cx: &gpui::AsyncApp) -> Completion {
        match self.0 {
            Request::Native(run) => run(),
            Request::Folder(apply) => {
                let result: Result<Option<PathBuf>> = async {
                    let answer = cx.update(|app| {
                        app.prompt_for_paths(gpui::PathPromptOptions {
                            files: false,
                            directories: true,
                            multiple: false,
                            prompt: Some("选择输出目录".into()),
                        })
                    })?;
                    Ok(answer
                        .await
                        .context("目录选择已中断")??
                        .and_then(|mut paths| paths.pop()))
                }
                .await;
                Completion(Box::new(move |app, ctx| match result? {
                    Some(path) => apply(app, ctx, path),
                    None => Ok(()),
                }))
            }
        }
    }
}
impl App {
    pub(crate) fn take_panel(&mut self) -> Option<Panel> {
        let panel = self.panel.take()?;
        self.panel_active = true;
        Some(panel)
    }
    pub(crate) fn panel_active(&self) -> bool {
        self.panel_active
    }
    pub(crate) fn complete_panel(&mut self, ctx: &CanvasContext, result: Completion) {
        self.panel_active = false;
        if let Err(e) = (result.0)(self, ctx) {
            if let Some(preview) = &mut self.preview {
                preview.report_error(format!("{e:#}"))
            } else if let Some(review) = self.comparison.as_mut().filter(|s| s.visible) {
                review.error(format!("{e:#}"))
            } else {
                self.say(format!("{e:#}"), true);
            }
        }
        ctx.request_repaint();
    }
    pub(super) fn choose_files(
        &mut self,
        ext: &'static str,
        apply: impl FnOnce(&mut App, &CanvasContext, Vec<PathBuf>) -> Result<()> + 'static,
    ) {
        self.panel = Some(Panel::new(
            move || native::open_files(ext),
            move |app, ctx, paths| {
                if paths.is_empty() {
                    Ok(())
                } else {
                    apply(app, ctx, paths)
                }
            },
        ));
    }
    pub(super) fn choose_folder(
        &mut self,
        apply: impl FnOnce(&mut App, &CanvasContext, PathBuf) -> Result<()> + 'static,
    ) {
        self.panel = Some(Panel(Request::Folder(Box::new(apply))));
    }
    pub(super) fn destination(
        &mut self,
        name: String,
        ext: &'static str,
        apply: impl FnOnce(&mut App, &CanvasContext, PathBuf) -> Result<()> + 'static,
    ) {
        self.panel = Some(Panel::new(
            move || native::save_file(&name, ext),
            move |app, ctx, path| {
                if let Some(path) = path {
                    apply(app, ctx, path)
                } else {
                    Ok(())
                }
            },
        ));
    }
    pub(super) fn print(&mut self, bytes: Vec<u8>, name: String) {
        self.panel = Some(Panel::new(
            move || native::print_panel(&bytes, &name),
            |_, _, r| r,
        ));
    }
    pub(super) fn print_pdf(&mut self, pdf: std::rc::Rc<native::Pdf>, name: String) {
        self.panel = Some(Panel::new(move || pdf.print_panel(&name), |_, _, r| r));
    }
    pub(super) fn attach(&mut self, tab_id: usize, request: Attachment) {
        self.choose_files(request.ext, move |app, _ctx, paths| {
            let tab = app
                .tabs
                .iter_mut()
                .find(|t| t.id == tab_id)
                .context("目标标签已关闭")?;
            (request.apply)(&mut tab.body, &mut tab.view, paths);
            tab.record();
            if let Some(msg) = tab.view.notice.take() {
                app.say(msg, false)
            }
            Ok(())
        })
    }
}

type ApplyAttachment = Box<dyn FnOnce(&mut Body, &mut View, Vec<PathBuf>)>;

pub(super) struct Attachment {
    ext: &'static str,
    apply: ApplyAttachment,
}
impl View {
    pub(super) fn pick(
        &mut self,
        ext: &'static str,
        apply: impl FnOnce(&mut Body, &mut Self, Vec<PathBuf>) + 'static,
    ) {
        self.attachment = Some(Attachment {
            ext,
            apply: Box::new(apply),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, rc::Rc};

    #[test]
    fn modal_work_is_deferred_then_resumed_exactly_once() {
        let ctx = CanvasContext::default();
        let mut app = App::new(&ctx);
        let count = Rc::new(Cell::new(0));
        let n = count.clone();
        app.panel = Some(Panel::new(
            move || {
                n.set(n.get() + 1);
                Kind::Sheet
            },
            |app, ctx, kind| app.execute(ctx, Command::Example(kind)),
        ));
        assert!(app.blocked());
        let queued = app.take_panel().unwrap();
        assert!(app.take_panel().is_none() && app.panel_active() && !app.can_close());
        assert_eq!(count.get(), 0);
        let Request::Native(run) = queued.0 else {
            panic!("unexpected directory request")
        };
        let done = run();
        assert_eq!(count.get(), 1);
        assert!(app.tabs.is_empty());
        app.complete_panel(&ctx, done);
        assert_eq!(app.tabs.len(), 1);
        assert!(!app.blocked());
    }
}
