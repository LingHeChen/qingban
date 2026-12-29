//! Preview, applying and subsequently replacing a PDF watermark or page
//! heading all use the same transaction and the same embedded fonts.
use super::*;
use qingban::{
    pdf_edit::{DecorationInput, DecorationKind, PageDecoration, PdfRevision},
    printing::{MAX_OUTPUT_PAGES, PageChoice, page_numbers},
};
use std::{sync::Arc, thread::JoinHandle};

struct Preview {
    key: (PageDecoration, usize),
    image: PictureHandle,
    size: Delta,
}

struct Render {
    key: (PageDecoration, usize),
    job: JoinHandle<Result<([usize; 2], Vec<u8>)>>,
}

pub(super) struct Dialog {
    source: Arc<DecorationInput>,
    options: [PageDecoration; 3],
    selected: usize,
    range: String,
    focus: bool,
    at: usize,
    ready: Instant,
    preview: Option<Preview>,
    rendering: Option<Render>,
    writing: Option<JoinHandle<Result<PdfRevision>>>,
    error: Option<String>,
}

pub(super) fn start(ctx: &CanvasContext, d: &Pdf, v: &mut View, mark: bool) -> Result<()> {
    v.pdf.check_placement()?;
    let source = Arc::new(d.decoration_input()?);
    let range = if v.pdf.pages.multiple() {
        v.pdf.pages.range(v.index)
    } else if d.pages.len() > MAX_OUTPUT_PAGES || d.pages.len() == 1 {
        (v.index + 1).to_string()
    } else {
        format!("1-{}", d.pages.len())
    };
    v.pdf.editor.disable();
    v.pdf.notes = false;
    v.pdf.adding = false;
    v.pdf.selection = Default::default();
    v.pdf.decoration = Some(Box::new(Dialog {
        source,
        options: [
            DecorationKind::Watermark,
            DecorationKind::Header,
            DecorationKind::Footer,
        ]
        .map(PageDecoration::new),
        selected: if mark { 0 } else { 2 },
        range,
        focus: true,
        at: v.index,
        ready: Instant::now(),
        preview: None,
        rendering: None,
        writing: None,
        error: None,
    }));
    ctx.memory_mut(|m| m.stop_text_input());
    ctx.request_repaint();
    Ok(())
}

pub(super) fn entry(
    u: &mut Pane,
    id: Id,
    focus: bool,
    text: &mut String,
    hint: &str,
    width: f32,
    max: usize,
) {
    if focus {
        edit::focus(u, id, 0, text.chars().count());
    }
    let out = TextField::singleline(text)
        .id(id)
        .font(font(14.))
        .hint_text(hint)
        .char_limit(max)
        .margin(Margin::symmetric(7, 4))
        .desired_width(width - 14.)
        .min_size(vec2(width, 31.))
        .vertical_align(Align::Center)
        .show(u);
    menus::text(&out, text);
}

impl Dialog {
    fn controls(&mut self, u: &mut Pane, current: usize, total: usize) -> Result<Vec<usize>> {
        let previous = self.selected;
        u.horizontal(|u| {
            u.selectable_value(&mut self.selected, 0, "文字水印");
            u.selectable_value(&mut self.selected, 1, "页眉");
            u.selectable_value(&mut self.selected, 2, "页脚与页码");
        });
        let spec = &mut self.options[self.selected];
        let mark = spec.kind == DecorationKind::Watermark;
        let focus = std::mem::take(&mut self.focus) || self.selected != previous;
        u.add_space(6.);
        u.horizontal(|u| {
            u.selectable_value(&mut spec.remove, false, "添加或替换");
            u.selectable_value(&mut spec.remove, true, "移除");
        });
        u.add_space(5.);
        if spec.remove {
            u.label(
                Caption::new("仅移除由轻办添加的同类内容。")
                    .size(13.)
                    .color(SUB),
            );
        } else {
            entry(
                u,
                u.id().with(("decoration-text", self.selected)),
                focus,
                &mut spec.text,
                "输入文字",
                312.,
                128,
            );
            if mark {
                u.horizontal(|u| {
                    u.label(Caption::new("角度").size(13.).color(SUB));
                    u.selectable_value(&mut spec.angle, 30, "斜向");
                    u.selectable_value(&mut spec.angle, 0, "水平");
                    u.selectable_value(&mut spec.angle, -30, "反斜");
                });
            } else {
                u.horizontal(|u| {
                    for (caption, token) in [("插入页码", "{页码}"), ("插入总页数", "{总页数}")]
                    {
                        if action(u, None, caption, false)
                            && spec.text.chars().count() + token.chars().count() <= 128
                        {
                            spec.text.push_str(token);
                        }
                    }
                });
                u.horizontal(|u| {
                    u.label(Caption::new("位置").size(13.).color(SUB));
                    u.selectable_value(&mut spec.align, TextAlign::Left, "左侧");
                    u.selectable_value(&mut spec.align, TextAlign::Center, "居中");
                    u.selectable_value(&mut spec.align, TextAlign::Right, "右侧");
                });
            }
            u.horizontal(|u| {
                u.label(Caption::new("字号").size(13.).color(SUB));
                u.add(DragValue::new(&mut spec.size).range(6..=144).suffix(" pt"));
                if mark {
                    u.label(Caption::new("不透明度").size(13.).color(SUB));
                    u.add(DragValue::new(&mut spec.opacity).range(1..=100).suffix("%"));
                } else {
                    u.label(Caption::new("边距").size(13.).color(SUB));
                    u.add(DragValue::new(&mut spec.inset).range(4..=144).suffix(" pt"));
                }
            });
            inspector::swatches(u, &mut spec.color);
        }
        u.add_space(5.);
        u.horizontal(|u| {
            u.label(Caption::new("页码范围").size(13.).color(SUB));
            entry(
                u,
                u.id().with("decoration-range"),
                false,
                &mut self.range,
                "1, 3-5",
                118.,
                4096,
            );
            if u.selectable_label(false, "当前").clicked() {
                self.range = (current + 1).to_string();
            }
            if u.selectable_label(false, "全部").clicked() {
                self.range = if total == 1 {
                    "1".into()
                } else {
                    format!("1-{total}")
                };
            }
        });
        let pages = page_numbers(PageChoice::Custom, current, total, &self.range)?;
        if !pages.contains(&self.at) {
            self.at = pages[0];
        }
        u.label(
            Caption::new(format!("已选 {} 页，共 {total} 页", pages.len()))
                .size(12.)
                .color(SUB),
        );
        Ok(pages)
    }

    fn key(&self) -> (PageDecoration, usize) {
        (self.options[self.selected].clone(), self.at)
    }

    fn render(&mut self, ctx: &CanvasContext) -> Result<()> {
        let key = self.key();
        if self.rendering.as_ref().is_some_and(|r| r.job.is_finished()) {
            let render = self.rendering.take().unwrap();
            let result = render.job.join();
            if render.key == key {
                let (size, pixels) = result.map_err(|_| anyhow::anyhow!("预览中断"))??;
                self.preview = Some(Preview {
                    key: render.key,
                    size: vec2(size[0] as f32, size[1] as f32),
                    image: PictureHandle::from_rgba(size, pixels),
                });
            }
        }
        if self.preview.as_ref().is_some_and(|p| p.key == key) || self.error.is_some() {
            return Ok(());
        }
        if self.rendering.is_none() && Instant::now() >= self.ready {
            let source = self.source.clone();
            let (spec, index) = key.clone();
            let job = std::thread::Builder::new()
                .name("pdf-decoration-preview".into())
                .spawn(move || source.preview(index, &spec, 540))?;
            self.rendering = Some(Render { key, job });
        }
        ctx.request_repaint_after(Duration::from_millis(40));
        Ok(())
    }

    fn picture(&mut self, u: &mut Pane, area: Rect, pages: &[usize]) {
        let p = u.painter();
        p.rect_filled(area, 7, pair(0xf1f4f5, 0x151b1f));
        let available = area.shrink(9.);
        if let Some(preview) = &self.preview {
            let scale =
                (available.width() / preview.size.x).min(available.height() / preview.size.y);
            let dest = Rect::from_center_size(available.center(), preview.size * scale);
            p.image(&preview.image, dest);
            p.rect_stroke(dest, 0, Stroke::new(1., LINE), StrokeKind::Inside);
        } else {
            let hint = if pages.is_empty() || self.error.is_some() {
                "暂无预览"
            } else {
                "正在生成预览…"
            };
            label(
                p,
                area.center(),
                Align2::CENTER_CENTER,
                hint,
                font(13.),
                SUB,
            );
        }
        let row = Rect::from_min_size(area.left_bottom() + vec2(0., 4.), vec2(area.width(), 32.));
        let mut bar = strip(u, row, "decoration-navigation");
        let at = pages.iter().position(|i| *i == self.at).unwrap_or(0);
        if button(&mut bar, Icon::Left, "预览上一张", false, at > 0) {
            self.at = pages[at - 1];
        }
        bar.label(Caption::new(format!("预览第 {} 页", self.at + 1)).size(13.));
        if button(
            &mut bar,
            Icon::Right,
            "预览下一张",
            false,
            at + 1 < pages.len(),
        ) {
            self.at = pages[at + 1];
        }
    }

    fn start_write(&mut self, pages: Vec<usize>) -> Result<()> {
        let spec = self.options[self.selected].clone();
        let source = self.source.clone();
        self.writing = Some(
            std::thread::Builder::new()
                .name("pdf-decoration".into())
                .spawn(move || source.prepare(&pages, &spec))?,
        );
        Ok(())
    }
}

pub(super) fn show(ctx: &CanvasContext, d: &mut Pdf, v: &mut View) {
    let Some(mut form) = v.pdf.decoration.take() else {
        return;
    };
    if form.writing.as_ref().is_some_and(JoinHandle::is_finished) {
        let result = form
            .writing
            .take()
            .unwrap()
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("添加任务中断，已保留原稿")))
            .and_then(|revision| revision.apply(d));
        match result {
            Ok(()) => {
                v.pdf.pages.reset();
                v.rendered.clear();
                v.edit();
                v.message("页面已更新，可撤销或保存到 PDF");
                ctx.memory_mut(|m| m.stop_text_input());
                ctx.request_repaint();
                return;
            }
            Err(e) => form.error = Some(format!("{e:#}")),
        }
    }
    let mut close = false;
    let dialog = Modal::new(Id::new("pdf-decoration"))
        .frame(Frame::new().inner_margin(20).corner_radius(10).fill(WHITE))
        .show(ctx, |u| {
            let width = (ctx.content_rect().width() - 64.).clamp(520., 624.);
            u.set_width(width);
            u.label(Caption::new("水印和页眉页脚").font(heavy(16.)));
            u.add_space(9.);
            if form.writing.is_some() {
                u.label(Caption::new("正在逐页应用并验证 PDF…").size(13.).color(SUB));
                ctx.request_repaint_after(Duration::from_millis(40));
                close = action(u, None, "取消", false);
                return;
            }
            let (r, _) = u.allocate_exact_size(vec2(width, 323.), Interaction::hover());
            let previous = form.key();
            let old_range = form.range.clone();
            let left = Rect::from_min_size(r.min, vec2(325., r.height()));
            let right = Rect::from_min_max(pos2(left.right() + 8., r.top()), r.max - vec2(0., 38.));
            let pages = form.controls(
                &mut sub(u, left, "decoration-fields"),
                v.index,
                d.pages.len(),
            );
            if previous != form.key() || old_range != form.range {
                form.error = None;
                form.preview = None;
                form.ready = Instant::now() + Duration::from_millis(195);
            }
            if pages.is_ok()
                && let Err(e) = form.render(ctx)
            {
                form.error = Some(format!("{e:#}"));
            }
            let before = form.at;
            form.picture(u, right, pages.as_deref().unwrap_or_default());
            if before != form.at {
                form.preview = None;
                form.error = None;
                form.ready = Instant::now();
                ctx.request_repaint();
            }
            let error = pages
                .as_ref()
                .err()
                .map(ToString::to_string)
                .or_else(|| form.error.clone());
            if let Some(message) = &error {
                u.label(Caption::new(truncate(message, 42)).size(13.).color(RED))
                    .on_hover_text(message);
            } else {
                u.label(
                    Caption::new("仅替换所选页面上由轻办添加的同类内容。页码按文档页序计算。")
                        .size(12.)
                        .color(SUB),
                );
            }
            u.add_space(7.);
            u.horizontal(|u| {
                u.add_enabled_ui(error.is_none() && form.preview.is_some(), |u| {
                    let title = if form.options[form.selected].remove {
                        "确认移除"
                    } else {
                        "应用到所选页"
                    };
                    if action(u, None, title, true)
                        && let Ok(ids) = pages
                    {
                        ctx.memory_mut(|m| m.stop_text_input());
                        if let Err(e) = form.start_write(ids) {
                            form.error = Some(e.to_string());
                        }
                        ctx.request_repaint();
                    }
                });
                close = action(u, None, "取消", false);
            });
        });
    if close || dialog.should_close() {
        ctx.memory_mut(|m| m.stop_text_input());
        ctx.request_repaint();
    } else {
        v.pdf.decoration = Some(form);
    }
}
