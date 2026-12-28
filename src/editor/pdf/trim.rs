//! Non-destructive page cropping. Margin changes only repaint a mask on
//! the thumbnail. The native PDF is touched once, on explicit confirmation.
use super::*;
use qingban::{
    pdf_edit::{PageTrim, PageTrimInput, PageTrimPreview, PageTrimRevision},
    printing::{PageChoice, page_numbers},
};
use std::{sync::Arc, thread::JoinHandle};

mod preview;
const PT_PER_MM: f32 = 72. / 25.4;

struct Rendering {
    key: (usize, bool),
    job: JoinHandle<Result<PageTrimPreview>>,
}

pub(super) struct Dialog {
    source: Arc<PageTrimInput>,
    range: String,
    at: usize,
    restore: bool,
    mm: [String; 4],
    preview: Option<preview::Page>,
    rendering: Option<Rendering>,
    writing: Option<JoinHandle<Result<PageTrimRevision>>>,
    error: Option<String>,
}

pub(super) fn start(ctx: &CanvasContext, d: &Pdf, v: &mut View) -> Result<()> {
    v.pdf.check_placement()?;
    let source = Arc::new(d.page_trim_input()?);
    let range = v.pdf.pages.range(v.index);
    v.pdf.editor.disable();
    v.pdf.notes = false;
    v.pdf.adding = false;
    v.pdf.selection = Default::default();
    v.pdf.trim = Some(Box::new(Dialog {
        source,
        range,
        at: v.index,
        restore: false,
        mm: std::array::from_fn(|_| "5".into()),
        preview: None,
        rendering: None,
        writing: None,
        error: None,
    }));
    ctx.memory_mut(|m| m.stop_text_input());
    ctx.request_repaint();
    Ok(())
}

impl Dialog {
    fn options(&self) -> Result<PageTrim> {
        if self.restore {
            return Ok(PageTrim::Restore);
        }
        let mut values = [0.; 4];
        for (input, out) in self.mm.iter().zip(&mut values) {
            let mm: f32 = input.trim().parse().context("请填写有效的毫米数")?;
            ensure!(mm.is_finite() && mm >= 0., "边距不能为负数");
            *out = mm * PT_PER_MM;
        }
        ensure!(values.iter().any(|v| *v > 0.), "请设置要裁去的边距");
        Ok(PageTrim::Margins(values))
    }

    fn fields(&mut self, u: &mut Pane, current: usize, total: usize) -> Result<Vec<usize>> {
        u.spacing_mut().item_spacing = vec2(8., 9.);
        u.horizontal(|u| {
            u.selectable_value(&mut self.restore, false, "裁去边缘");
            u.selectable_value(&mut self.restore, true, "恢复原页");
        });
        if self.restore {
            u.label(
                Caption::new("恢复到轻办首次裁边前的页面范围。")
                    .size(12.5)
                    .color(SUB),
            );
            u.label(
                Caption::new("未裁边的页面将自动跳过。")
                    .size(12.5)
                    .color(SUB),
            );
        } else {
            u.horizontal(|u| {
                u.label(Caption::new("四边预设").size(12.5).color(SUB));
                for n in ["0", "5", "10", "15"] {
                    if u.selectable_label(self.mm.iter().all(|v| v == n), n)
                        .clicked()
                    {
                        self.mm = std::array::from_fn(|_| n.into());
                        u.memory_mut(|m| m.stop_text_input());
                    }
                }
                u.label(Caption::new("毫米").size(12.5).color(SUB));
            });
            for row in [[("上", 1), ("下", 3)], [("左", 0), ("右", 2)]] {
                u.horizontal(|u| {
                    for (name, i) in row {
                        u.label(name);
                        decoration::entry(
                            u,
                            u.id().with(("trim-mm", i)),
                            false,
                            &mut self.mm[i],
                            "0",
                            80.,
                            8,
                        );
                    }
                });
            }
            u.label(
                Caption::new("也可拖动预览框四角或移动选框。")
                    .size(12.5)
                    .color(SUB),
            );
        }
        u.separator();
        u.horizontal(|u| {
            u.label(Caption::new("页面范围").size(13.).color(SUB));
            if u.selectable_label(false, "当前页").clicked() {
                self.range = (current + 1).to_string();
                self.at = current;
            }
            if u.selectable_label(false, "全部页").clicked() {
                self.range = if total == 1 {
                    "1".into()
                } else {
                    format!("1-{total}")
                };
            }
        });
        u.horizontal(|u| {
            decoration::entry(
                u,
                u.id().with("trim-range"),
                false,
                &mut self.range,
                "1, 3-5",
                134.,
                4096,
            );
            if let Ok(pages) = page_numbers(PageChoice::Custom, current, total, &self.range) {
                u.label(
                    Caption::new(format!("已选 {} 页", pages.len()))
                        .size(12.5)
                        .color(SUB),
                );
            }
        });
        let pages = page_numbers(PageChoice::Custom, current, total, &self.range)?;
        if !pages.contains(&self.at) {
            self.at = pages[0];
        }
        Ok(pages)
    }

    fn render(&mut self, ctx: &CanvasContext) -> Result<()> {
        let key = (self.at, self.restore);
        if self.rendering.as_ref().is_some_and(|r| r.job.is_finished()) {
            let result = self.rendering.take().unwrap();
            if result.key == key {
                let data = result
                    .job
                    .join()
                    .map_err(|_| anyhow::anyhow!("无法加载页面预览"))??;
                self.preview = Some(preview::Page::new(data));
            }
        }
        if self.preview.is_some() || self.error.is_some() {
            return Ok(());
        }
        if self.rendering.is_none() {
            let input = self.source.clone();
            let job = std::thread::Builder::new()
                .name("pdf-trim-preview".into())
                .spawn(move || input.preview(key.0, key.1, 620))?;
            self.rendering = Some(Rendering { key, job });
        }
        ctx.request_repaint_after(Duration::from_millis(35));
        Ok(())
    }

    fn controls(&mut self, u: &mut Pane, current: usize, total: usize, width: f32) -> Result<bool> {
        let old_key = (self.at, self.restore);
        let old_fields = (self.mm.clone(), self.range.clone());
        let (body, _) = u.allocate_exact_size(vec2(width, 265.), Interaction::hover());
        let left = Rect::from_min_size(body.min, vec2(257., body.height()));
        let right = Rect::from_min_max(pos2(left.right() + 8., body.top()), body.max);
        let pages = self.fields(&mut sub(u, left, "trim-fields"), current, total);
        let valid = pages.as_deref().unwrap_or_default();
        let pos = valid.iter().position(|i| *i == self.at).unwrap_or(0);
        let bar = Rect::from_min_size(
            right.left_bottom() - vec2(0., 32.),
            vec2(right.width(), 32.),
        );
        let mut nav = strip(u, bar, "trim-navigation");
        if button(&mut nav, Icon::Left, "预览上一页", false, pos > 0) {
            self.at = valid[pos - 1];
        }
        nav.label(Caption::new(format!("预览第 {} 页", self.at + 1)).size(13.));
        if button(
            &mut nav,
            Icon::Right,
            "预览下一页",
            false,
            pos + 1 < valid.len(),
        ) {
            self.at = valid[pos + 1];
        }
        if old_key != (self.at, self.restore) {
            self.preview = None;
            self.error = None;
        } else if old_fields.0 != self.mm || old_fields.1 != self.range {
            self.error = None;
        }
        if !valid.is_empty() {
            self.render(u.ctx())?;
        }
        let canvas = Rect::from_min_max(right.min, pos2(right.right(), bar.top() - 4.));
        let opts = self.options();
        if let Some(page) = &mut self.preview {
            if let Some(mm) = page.draw(
                &mut sub(u, canvas, "trim-preview"),
                canvas.size(),
                opts.as_ref().ok().copied(),
            ) {
                self.mm = mm;
                self.error = None;
            }
        } else {
            u.painter().rect_filled(canvas, 6, HOVER);
            let hint = if self.error.is_some() || valid.is_empty() {
                "暂无预览"
            } else {
                "正在加载预览…"
            };
            label(
                u.painter(),
                canvas.center(),
                Align2::CENTER_CENTER,
                hint,
                font(13.),
                SUB,
            );
        }
        let options = self.options();
        let info = (|| -> Result<String> {
            if let Some(msg) = &self.error {
                anyhow::bail!("{msg}")
            }
            let pages = pages.as_ref().map_err(|e| anyhow::anyhow!("{e}"))?;
            let op = *options.as_ref().map_err(|e| anyhow::anyhow!("{e}"))?;
            let Some(preview) = &self.preview else {
                return Ok(String::new());
            };
            if self.restore && !preview.restorable {
                ensure!(pages.len() > 1, "此页没有轻办裁边记录");
                return Ok("此页无需恢复，应用时会跳过。".into());
            }
            let [w, h] = op.size(preview.points)?;
            Ok(format!(
                "{}尺寸  {:.1} × {:.1} 毫米",
                if self.restore { "恢复后" } else { "裁后" },
                w / PT_PER_MM,
                h / PT_PER_MM
            ))
        })();
        match &info {
            Ok(text) => {
                u.label(Caption::new(text).size(13.).color(SUB));
            }
            Err(e) => {
                let text = format!("{e:#}");
                u.label(Caption::new(truncate(&text, 34)).size(13.).color(RED))
                    .on_hover_text(text);
            }
        }
        let title = if self.restore {
            "确认恢复"
        } else {
            "应用裁边"
        };
        let mut apply = false;
        let mut close = false;
        u.horizontal(|u| {
            u.add_enabled_ui(self.preview.is_some() && info.is_ok(), |u| {
                apply = action(u, None, title, true);
            });
            close = action(u, None, "取消", false);
        });
        if apply && let (Ok(pages), Ok(options)) = (pages, options) {
            u.memory_mut(|m| m.stop_text_input());
            let input = self.source.clone();
            self.writing = Some(
                std::thread::Builder::new()
                    .name("pdf-trim-write".into())
                    .spawn(move || input.prepare(&pages, options))?,
            );
            u.ctx().request_repaint();
        }
        Ok(close)
    }
}

pub(super) fn show(ctx: &CanvasContext, d: &mut Pdf, v: &mut View) {
    let Some(mut form) = v.pdf.trim.take() else {
        return;
    };
    if form.writing.as_ref().is_some_and(JoinHandle::is_finished) {
        let result = form
            .writing
            .take()
            .unwrap()
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("裁边任务中断，已保留原稿")))
            .and_then(|r| r.apply(d));
        match result {
            Ok(n) => {
                v.pdf.pages.reset();
                v.rendered.clear();
                v.edit();
                v.jump = true;
                let operation = if form.restore { "恢复" } else { "裁边" };
                v.message(format!("已{operation} {n} 页 · 可撤销"));
                ctx.memory_mut(|m| m.stop_text_input());
                ctx.request_repaint();
                return;
            }
            Err(e) => form.error = Some(format!("{e:#}")),
        }
    }
    let mut close = false;
    let dialog = Modal::new(Id::new("pdf-page-trim"))
        .frame(Frame::new().inner_margin(18).corner_radius(10).fill(WHITE))
        .show(ctx, |u| {
            let width = (ctx.content_rect().width() - 54.).clamp(469., 596.);
            u.set_width(width);
            u.label(Caption::new("页面裁边").font(heavy(16.)));
            u.label(
                Caption::new("裁边仅隐藏边缘，原内容仍可提取，不能用于安全脱敏。")
                    .size(12.5)
                    .color(SUB),
            );
            u.add_space(7.);
            if form.writing.is_some() {
                u.label("正在应用并核对页面…");
                ctx.request_repaint_after(Duration::from_millis(40));
                close = action(u, None, "取消", false);
            } else {
                match form.controls(u, v.index, d.pages.len(), width) {
                    Ok(cancel) => close = cancel,
                    Err(e) => {
                        form.error = Some(format!("{e:#}"));
                        ctx.request_repaint();
                    }
                }
            }
        });
    if close || dialog.should_close() {
        ctx.memory_mut(|m| m.stop_text_input());
        ctx.request_repaint();
    } else {
        v.pdf.trim = Some(form);
    }
}
