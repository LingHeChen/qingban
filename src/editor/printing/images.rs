//! Image export uses the exact reviewed print bytes and original page numbers.
//! Retain this preview throughout the image dialog, folder chooser and save.
use super::*;

impl Preview {
    pub(super) fn image_overlay(&mut self, app: &mut App, ctx: &CanvasContext, dismiss: bool) {
        // The print screen owns the frame and therefore also owns polling
        // the normal page-output job. Cancellation wins on its final frame.
        if let Some(job) = &app.io.split {
            if dismiss {
                job.cancel();
            }
            job.status(ctx);
            if job.ready() {
                self.message = Some(match app.io.split.take().unwrap().finish() {
                    Ok(text) => (text, false),
                    Err(e) => (format!("{e:#}"), true),
                });
                ctx.request_repaint();
            }
            return;
        }
        if dismiss {
            self.images = None;
            ctx.memory_mut(|m| m.stop_text_input());
            ctx.request_repaint();
            return;
        }
        let Some(plan) = pdf::image_options(ctx, &mut self.images) else {
            return;
        };
        let tab_id = self.tab_id;
        app.choose_folder(move |app, _, folder| {
            ensure!(!app.io.saving(), "请等待保存完成");
            let session = app
                .preview
                .as_mut()
                .filter(|p| p.tab_id == tab_id && p.original.is_none())
                .context("打印预览已关闭，请重新选择页面")?;
            app.io.split = Some(pdf::PageOutputJob::from_images(
                &mut session.images,
                folder,
                plan,
                session.name.clone(),
            )?);
            session.message = None;
            Ok(())
        });
    }
}
