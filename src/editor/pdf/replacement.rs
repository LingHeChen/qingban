//! A replacement is a draft until the user accepts the actual PDF preview.
//! One worker owns the source snapshot and never touches an open native view.
use super::*;
use qingban::pdf_edit::{CropInput, CropRevision};
use std::{
    sync::Arc,
    thread::{self, JoinHandle},
};

#[derive(Clone)]
struct Source {
    image: Picture,
    mapping: (u8, bool),
}

struct Rendered {
    revision: CropRevision,
    rect: [f32; 4],
    pixels: [usize; 2],
    rgba: Vec<u8>,
}

enum Done {
    Loaded(Source),
    Preview(Rendered),
}

struct Proof {
    revision: CropRevision,
    rect: [f32; 4],
    image: PictureHandle,
}

pub(super) struct Dialog {
    page: usize,
    size: Delta,
    input: Arc<CropInput>,
    item: Item,
    fit: ImageFit,
    source: Option<Source>,
    job: Option<(ImageFit, JoinHandle<Result<Done>>)>,
    proof: Option<Proof>,
    error: Option<String>,
}

pub(in crate::editor) fn start(d: &Pdf, v: &mut View, path: PathBuf) -> Result<()> {
    let draft = v.pdf.editor.draft.as_ref().context("请先选择图片")?;
    let page = v.index;
    let [w, h] = d.pages[page].size();
    let input = Arc::new(d.crop_input(page, draft.item.id)?);
    let source = input.clone();
    let fit = v
        .pdf
        .replacement
        .as_ref()
        .map_or(draft.fit, |current| current.fit);
    let job = thread::Builder::new()
        .name("pdf-photo-load".into())
        .spawn(move || {
            let image = Picture::from_path(&path).context("无法读取新图片")?;
            let mapping = source.replacement_mapping()?;
            Ok(Done::Loaded(Source { image, mapping }))
        })?;
    v.pdf.replacement = Some(Box::new(Dialog {
        page,
        size: vec2(w, h),
        input,
        item: draft.item.clone(),
        fit,
        source: None,
        job: Some((fit, job)),
        proof: None,
        error: None,
    }));
    Ok(())
}

impl Source {
    fn render(self, input: &CropInput, item: &Item, fit: ImageFit) -> Result<Rendered> {
        let [_, _, w, h] = item.rect;
        let fill = (fit == ImageFit::Fill).then_some([w, h]);
        let pic = image_fit::mapped(self.image, fill, self.mapping)?;
        let placed = content::replacement(item, fit, pic, self.mapping.0 % 2 == 1);
        let Content::Image(data) = placed.content else {
            anyhow::bail!("请选择有效的图片")
        };
        let revision = input.replace_pixels(placed.rect, data)?;
        let (pixels, rgba) = revision.preview()?;
        Ok(Rendered {
            revision,
            rect: placed.rect,
            pixels,
            rgba,
        })
    }
}

impl Dialog {
    fn poll(&mut self) -> Result<()> {
        if self.job.as_ref().is_some_and(|(_, job)| job.is_finished()) {
            let (fit, job) = self.job.take().unwrap();
            let done = job
                .join()
                .map_err(|_| anyhow::anyhow!("图片预览失败，已保留原稿"))?;
            if fit == self.fit || self.source.is_none() {
                match done? {
                    Done::Loaded(source) => self.source = Some(source),
                    Done::Preview(result) => {
                        self.proof = Some(Proof {
                            revision: result.revision,
                            rect: result.rect,
                            image: PictureHandle::from_rgba(result.pixels, result.rgba),
                        })
                    }
                }
            }
        }
        if self.job.is_none()
            && self.proof.is_none()
            && self.error.is_none()
            && let Some(source) = self.source.clone()
        {
            let input = self.input.clone();
            let item = self.item.clone();
            let fit = self.fit;
            let job = thread::Builder::new()
                .name("pdf-photo-preview".into())
                .spawn(move || source.render(&input, &item, fit).map(Done::Preview))?;
            self.job = Some((fit, job));
        }
        Ok(())
    }

    fn draw(&self, u: &mut Pane, size: Delta) {
        let (area, _) = u.allocate_exact_size(size, Interaction::hover());
        let p = u.painter();
        p.rect_filled(area, 6, PALE);
        let Some(proof) = &self.proof else {
            let msg = if self.error.is_some() {
                "无法预览"
            } else {
                "正在生成换图预览…"
            };
            label(p, area.center(), Align2::CENTER_CENTER, msg, font(13.), SUB);
            return;
        };
        // Both the miniature and the zoomed frame use the same texture.
        let r = area.shrink(12.);
        let boundary = r.left() + r.width() * 0.38;
        let thumb = Rect::from_min_max(r.min, pos2(boundary - 7., r.bottom()));
        let zoom = Rect::from_min_max(pos2(boundary + 7., r.top()), r.max);
        let [x, y, w, h] = self.item.rect;
        let factor = (thumb.width() / self.size.x).min(thumb.height() / self.size.y);
        let paper = Rect::from_center_size(thumb.center(), self.size * factor);
        let border = Rect::from_min_size(paper.min + vec2(x, y) * factor, vec2(w, h) * factor);
        p.image(&proof.image, paper);
        p.rect_stroke(paper, 0, Stroke::new(1., LINE), StrokeKind::Inside);
        p.rect_stroke(border, 0, Stroke::new(1.5, GREEN), StrokeKind::Inside);
        let factor = (zoom.width() / w).min(zoom.height() / h);
        let spot = Rect::from_center_size(zoom.center(), vec2(w, h) * factor);
        let window = Rect::from_min_size(spot.min - vec2(x, y) * factor, self.size * factor);
        p.with_clip_rect(spot).image(&proof.image, window);
        p.rect_stroke(spot, 0, Stroke::new(1., LINE), StrokeKind::Inside);
    }
}

pub(super) fn show(ctx: &CanvasContext, d: &mut Pdf, v: &mut View) {
    let Some(mut form) = v.pdf.replacement.take() else {
        return;
    };
    if let Err(e) = form.poll() {
        form.error = Some(format!("{e:#}"));
    }
    if form.job.is_some() {
        ctx.request_repaint_after(Duration::from_millis(40));
    }
    let mut apply = false;
    let mut close = false;
    let mut pick = false;
    let dialog = Modal::new(Id::new("pdf-photo-preview"))
        .frame(Frame::new().inner_margin(19).fill(WHITE).corner_radius(10))
        .show(ctx, |u| {
            let width = (ctx.content_rect().width() - 76.).clamp(325., 592.);
            let height = (ctx.content_rect().height() - 251.).clamp(124., 310.);
            u.set_width(width);
            u.label(Caption::new(format!("替换图片  ·  第 {} 页", form.page + 1)).font(heavy(16.)));
            u.add_space(6.);
            let fit = form.fit;
            inspector::fit_controls(u, &mut form.fit);
            if fit != form.fit && form.source.is_some() {
                form.proof = None;
                form.error = None;
                ctx.request_repaint();
            }
            form.draw(u, vec2(width, height));
            if let Some(error) = &form.error {
                u.label(
                    Caption::new(truncate(error, (width / 13.) as usize))
                        .color(RED)
                        .size(12.5),
                )
                .on_hover_text(error);
            } else if let Some(proof) = &form.proof {
                let [_, _, w, h] = proof.rect;
                u.label(
                    Caption::new(format!("替换后 {w:.1} × {h:.1} pt   ·   仅修改当前图片"))
                        .color(SUB)
                        .size(13.),
                );
            } else {
                u.label(Caption::new("原图保持不变").color(SUB).size(13.));
            }
            u.horizontal(|u| {
                u.add_enabled_ui(form.proof.is_some(), |u| {
                    apply = action(u, None, "应用换图", true)
                        || u.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
                });
                pick = action(u, None, "重新选图…", false);
                close = action(u, None, "取消", false);
            });
        });
    if close || dialog.should_close() {
        ctx.request_repaint();
        return;
    }
    if apply && let Some(proof) = form.proof.take() {
        match proof.revision.apply(d) {
            Ok(id) => {
                if v.index != form.page {
                    v.goto(form.page);
                }
                v.edit();
                v.rendered.clear();
                focus_item(d, v, id);
                v.message("已替换图片，可撤销或保存");
                ctx.request_repaint();
                return;
            }
            Err(e) => form.error = Some(format!("{e:#}")),
        }
    }
    v.pdf.replacement = Some(form);
    if pick {
        content::replace_image(v);
    }
}
