//! PDF pages to PNG/JPEG, either numbered separately or joined in reading order.
use super::*;
use qingban::{
    pdf_edit::{ImagePreview, PageFiles},
    printing::{MAX_OUTPUT_PAGES, PageChoice, page_numbers},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize},
    },
    thread::JoinHandle,
};

mod worker;
use worker::Worker;

#[derive(Clone, Copy, PartialEq)]
enum Scope {
    Current,
    Selected,
    All,
    Custom,
    Print,
}

pub(in crate::editor) struct Dialog {
    count: usize,
    current: usize,
    selected: Vec<usize>,
    scope: Scope,
    custom: String,
    joined: bool,
    jpeg: bool,
    quality: u8,
    dpi: u16,
    gray: bool,
    at: usize,
    worker: Worker,
    last: Option<(ImageExport, usize)>,
    ready: Option<Result<Picture, String>>,
}

pub(super) fn start(ctx: &CanvasContext, d: &Pdf, v: &mut View) -> Result<()> {
    v.pdf.check_placement()?;
    ensure!(
        d.printable() && d.pages.iter().all(|p| p.copyable()),
        "此 PDF 限制打印或复制，无法输出为图片"
    );
    let source = d.search_source()?;
    let worker = Worker::new(move |stop| source.image_renderer(stop))?;
    let scope = if v.pdf.pages.multiple() {
        Scope::Selected
    } else {
        Scope::Current
    };
    v.pdf.images = Some(Dialog::new(
        worker,
        d.pages.len(),
        v.index,
        v.pdf.pages.list(v.index).into_iter().collect(),
        scope,
        v.pdf.pages.range(v.index),
    ));
    v.pdf.editor.disable();
    v.pdf.notes = false;
    v.pdf.adding = false;
    v.pdf.selection = Default::default();
    ctx.memory_mut(|m| m.stop_text_input());
    ctx.request_repaint();
    Ok(())
}

impl Dialog {
    fn new(
        worker: Worker,
        count: usize,
        current: usize,
        selected: Vec<usize>,
        scope: Scope,
        custom: String,
    ) -> Box<Self> {
        let at = selected.binary_search(&current).unwrap_or(0);
        Box::new(Self {
            count,
            current,
            selected,
            scope,
            custom,
            joined: false,
            jpeg: false,
            quality: 85,
            dpi: 150,
            gray: false,
            at,
            worker,
            last: None,
            ready: None,
        })
    }

    pub(in crate::editor) fn from_print(
        data: Vec<u8>,
        pages: Vec<usize>,
        current: usize,
    ) -> Result<Box<Self>> {
        let labels = pages.clone();
        let worker = Worker::new(move |stop| {
            qingban::pdf_edit::ImageRenderer::from_print(data, labels, stop)
        })?;
        Ok(Self::new(
            worker,
            pages.len(),
            current,
            pages,
            Scope::Print,
            String::new(),
        ))
    }

    pub(super) fn export(
        self,
        folder: PathBuf,
        plan: ImageExport,
        cancel: Arc<AtomicBool>,
        count: Arc<AtomicUsize>,
    ) -> Result<JoinHandle<Result<PageFiles>>> {
        ensure!(
            self.last.is_some_and(|(shown, _)| shown == plan) && matches!(self.ready, Some(Ok(_))),
            "页面已变化，请重新预览"
        );
        self.worker.export(folder, plan, cancel, count)
    }

    fn controls(&mut self, u: &mut Pane) -> Result<ImageExport> {
        let before = self.scope;
        u.horizontal(|u| {
            if self.scope == Scope::Print {
                u.label(
                    Caption::new(format!("打印预览已选 {} 页", self.selected.len()))
                        .font(heavy(14.)),
                );
                return;
            }
            u.spacing_mut().item_spacing.x = 3.;
            u.selectable_value(&mut self.scope, Scope::Current, "当前页");
            if self.selected.len() > 1 {
                u.selectable_value(&mut self.scope, Scope::Selected, "所选页");
            }
            u.selectable_value(&mut self.scope, Scope::All, "全部页");
            u.selectable_value(&mut self.scope, Scope::Custom, "自定义");
        });
        u.add_space(4.);
        if self.scope == Scope::Custom {
            let previous = self.custom.clone();
            decoration::entry(
                u,
                u.id().with("pdf-image-range"),
                before != self.scope,
                &mut self.custom,
                "页码，如 1, 3-5",
                316.,
                4096,
            );
            if self.custom != previous {
                self.at = 0;
            }
        } else {
            let hint = match self.scope {
                Scope::Print => "已保留当前排版，调整页码请返回打印预览".to_string(),
                Scope::Current => format!("当前第 {} 页，共 {} 页", self.current + 1, self.count),
                Scope::Selected => format!("已选 {} 页，按文档顺序输出", self.selected.len()),
                _ => format!("全部 {} 页，按文档顺序输出", self.count),
            };
            let (r, _) = u.allocate_exact_size(vec2(316., 31.), Interaction::hover());
            label(
                u.painter(),
                r.left_center(),
                Align2::LEFT_CENTER,
                hint,
                font(13.),
                SUB,
            );
        }
        if before != self.scope {
            self.at = 0;
            if self.scope != Scope::Custom {
                u.ctx().memory_mut(|m| m.stop_text_input());
            }
        }
        u.add_space(7.);
        u.separator();
        let row = |u: &mut Pane, title: &str, choices: &mut dyn FnMut(&mut Pane)| {
            u.add_space(6.);
            u.horizontal(|u| {
                let (r, _) = u.allocate_exact_size(vec2(59., 27.), Interaction::hover());
                label(
                    u.painter(),
                    r.left_center(),
                    Align2::LEFT_CENTER,
                    title,
                    font(13.),
                    SUB,
                );
                u.spacing_mut().item_spacing.x = 4.;
                choices(u);
            });
        };
        row(u, "输出方式", &mut |u| {
            u.selectable_value(&mut self.joined, false, "逐页输出");
            u.selectable_value(&mut self.joined, true, "合成长图");
        });
        row(u, "图片格式", &mut |u| {
            u.selectable_value(&mut self.jpeg, false, "PNG");
            u.selectable_value(&mut self.jpeg, true, "JPG");
        });
        row(u, "清晰度", &mut |u| {
            for dpi in [96, 150, 300] {
                u.selectable_value(&mut self.dpi, dpi, format!("{dpi} DPI"));
            }
        });
        row(u, "颜色", &mut |u| {
            u.selectable_value(&mut self.gray, false, "彩色");
            u.selectable_value(&mut self.gray, true, "灰度");
        });
        if self.jpeg {
            row(u, "JPG 品质", &mut |u| {
                for (quality, name) in [(70, "小文件"), (85, "均衡"), (95, "精细")] {
                    u.selectable_value(&mut self.quality, quality, name);
                }
            });
        } else {
            u.add_space(9.);
            u.label(
                Caption::new("PNG 无损保存，适合文字和线条。")
                    .size(12.5)
                    .color(SUB),
            );
        }
        let pages = match self.scope {
            Scope::Current => vec![self.current],
            Scope::Selected | Scope::Print => {
                ensure!(
                    self.selected.len() <= MAX_OUTPUT_PAGES,
                    "一次最多输出 {MAX_OUTPUT_PAGES} 页，请分批选择"
                );
                self.selected.clone()
            }
            Scope::All => page_numbers(PageChoice::All, self.current, self.count, "")?,
            Scope::Custom => {
                page_numbers(PageChoice::Custom, self.current, self.count, &self.custom)?
            }
        };
        Ok(ImageExport {
            pages,
            joined: self.joined,
            dpi: self.dpi,
            jpeg: self.jpeg.then_some(self.quality),
            grayscale: self.gray,
        })
    }

    fn update(&mut self, ctx: &CanvasContext, plan: &ImageExport) {
        let at = if plan.joined { 0 } else { self.at };
        if self
            .last
            .as_ref()
            .is_none_or(|(shown, i)| shown != plan || *i != at)
        {
            self.last = Some((plan.clone(), at));
            self.ready = self
                .worker
                .preview(plan, at)
                .err()
                .map(|e| Err(e.to_string()));
        }
        if self.ready.is_none() {
            self.ready = self.worker.poll().map(|r| r.map(Picture::from));
            if self.ready.is_none() {
                ctx.request_repaint_after(Duration::from_millis(32));
            }
        }
    }

    fn preview(&mut self, u: &mut Pane, r: Rect, plan: Option<&ImageExport>) {
        let header = Rect::from_min_size(r.min, vec2(r.width(), 32.));
        let body = Rect::from_min_max(header.left_bottom() + vec2(0., 3.), r.max - vec2(0., 25.));
        let mut bar = strip(u, header, "images-navigation");
        if let Some(plan) = plan {
            if self.joined {
                bar.label(Caption::new(format!("长图预览  ·  {} 页", plan.pages.len())).size(13.));
            } else {
                self.at = self.at.min(plan.pages.len() - 1);
                if button(&mut bar, Icon::Left, "预览上一页", false, self.at > 0) {
                    self.at -= 1;
                }
                let next = self.at + 1 < plan.pages.len();
                let name = format!("预览第 {} 页", plan.pages[self.at] + 1);
                bar.label(Caption::new(name).size(13.));
                if button(&mut bar, Icon::Right, "预览下一页", false, next) {
                    self.at += 1;
                    u.ctx().request_repaint();
                }
            }
            self.update(u.ctx(), plan);
        } else {
            self.ready = None;
            self.last = None;
        }
        u.painter().rect_filled(body, 7, pair(0xf1f4f5, 0x151b1f));
        if let Some(Ok(pic)) = &self.ready {
            pic.show(u, body.shrink(8.), self.joined);
            let [w, h] = pic.size;
            let cap = if pic.capped {
                "  ·  单页长边上限 4096"
            } else {
                ""
            };
            label(
                u.painter(),
                r.center_bottom(),
                Align2::CENTER_BOTTOM,
                format!("{w} × {h} 像素{cap}"),
                font(12.),
                SUB,
            );
        } else {
            let hint = if plan.is_none() || self.ready.is_some() {
                "暂无预览"
            } else {
                "正在生成预览…"
            };
            label(
                u.painter(),
                body.center(),
                Align2::CENTER_CENTER,
                hint,
                font(13.),
                SUB,
            );
        }
    }
}

struct Picture {
    size: [usize; 2],
    capped: bool,
    tiles: Vec<([usize; 2], PictureHandle)>,
}

impl From<ImagePreview> for Picture {
    fn from(p: ImagePreview) -> Self {
        Self {
            size: p.output_size,
            capped: p.capped,
            tiles: p
                .tiles
                .into_iter()
                .map(|t| (t.output_size, PictureHandle::from_rgba(t.size, t.rgba)))
                .collect(),
        }
    }
}

impl Picture {
    fn show(&self, u: &mut Pane, area: Rect, joined: bool) {
        let [w, h] = self.size.map(|n| n as f32);
        let wide = (area.width() - 9.) / w;
        let scroll = joined && h * wide > area.height();
        let scale = if scroll {
            wide
        } else {
            (area.width() / w).min(area.height() / h)
        };
        let mut pane = sub(u, area, "images-preview");
        let paint = |u: &mut Pane, rect: Rect| {
            let p = u.painter();
            p.rect_filled(rect, 0, PAPER);
            let mut y = 0;
            for ([tw, th], image) in &self.tiles {
                let x = (self.size[0] - tw) / 2;
                let dest = Rect::from_min_size(
                    rect.min + vec2(x as f32, y as f32) * scale,
                    vec2(*tw as f32, *th as f32) * scale,
                );
                if dest.intersects(u.clip_rect()) {
                    p.image(image, dest);
                }
                y += th;
            }
            p.rect_stroke(rect, 0, Stroke::new(1., LINE), StrokeKind::Inside);
        };
        let size = vec2(w, h) * scale;
        if scroll {
            Scroller::vertical()
                .id_salt("image-strip")
                .auto_shrink([false, false])
                .show(&mut pane, |u| {
                    let (r, _) = u.allocate_exact_size(size, Interaction::hover());
                    paint(u, r);
                });
        } else {
            paint(&mut pane, Rect::from_center_size(area.center(), size));
        }
    }
}

pub(super) fn dialog(ctx: &CanvasContext, v: &mut View, cmd: &mut Command) {
    if let Some(plan) = show(ctx, &mut v.pdf.images) {
        *cmd = Command::PdfImages(plan);
    }
}

pub(in crate::editor) fn show(
    ctx: &CanvasContext,
    state: &mut Option<Box<Dialog>>,
) -> Option<ImageExport> {
    let form = state.as_mut()?;
    let mut submit = None;
    let mut close = false;
    let modal = Modal::new(Id::new("pdf-image-export"))
        .frame(Frame::new().inner_margin(20).corner_radius(10).fill(WHITE))
        .show(ctx, |u| {
            let width = (ctx.content_rect().width() - 64.).clamp(550., 624.);
            u.set_width(width);
            let title = if form.scope == Scope::Print {
                "导出图片"
            } else {
                "PDF 转图片"
            };
            u.label(Caption::new(title).font(heavy(16.)));
            u.add_space(8.);
            let enter = u.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
            let (r, _) = u.allocate_exact_size(vec2(width, 300.), Interaction::hover());
            let left = Rect::from_min_size(r.min, vec2(330., r.height()));
            let right = Rect::from_min_max(pos2(left.right() + 12., r.top()), r.max);
            let plan = form.controls(&mut sub(u, left, "images-controls"));
            form.preview(u, right, plan.as_ref().ok());
            let mut valid = false;
            let error = match (&plan, &form.ready) {
                (Err(e), _) => Some(e.to_string()),
                (_, Some(Err(e))) => Some(e.clone()),
                (Ok(plan), Some(Ok(_))) => {
                    valid = true;
                    let mode = if plan.joined {
                        format!("{} 页拼成一张长图", plan.pages.len())
                    } else {
                        format!("按原页码生成 {} 张图片", plan.pages.len())
                    };
                    u.label(
                        Caption::new(format!(
                            "{mode}，存入新文件夹。重名自动编号，原件保持不变。"
                        ))
                        .size(12.5)
                        .color(SUB),
                    );
                    None
                }
                _ => {
                    u.label(Caption::new("正在核对输出尺寸…").size(12.5).color(SUB));
                    None
                }
            };
            if let Some(message) = error {
                u.label(Caption::new(truncate(&message, 42)).size(13.).color(RED))
                    .on_hover_text(message);
            }
            u.add_space(8.);
            u.horizontal(|u| {
                u.add_enabled_ui(valid, |u| {
                    if (action(u, None, "选择输出目录…", true) || enter)
                        && valid
                        && let Ok(plan) = plan
                    {
                        submit = Some(plan);
                        ctx.memory_mut(|m| m.stop_text_input());
                    }
                });
                close = action(u, None, "取消", false);
            });
        });
    if close || modal.should_close() {
        *state = None;
        ctx.memory_mut(|m| m.stop_text_input());
        ctx.request_repaint();
        return None;
    }
    submit
}
