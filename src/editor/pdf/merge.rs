//! Select source page ranges and insertion point without editing the open
//! document. The file chooser, worker, and final history entry are separate.
use super::*;
use qingban::{
    pdf_edit::{MergeDocument, MergeRevision},
    printing::{PageChoice, page_numbers},
};
use std::{
    io::Read,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
};

struct Source {
    key: usize,
    name: String,
    file: MergeDocument,
    range: String,
}

enum Completed {
    Open(Vec<Source>),
    Merged(MergeRevision),
}

#[derive(Clone, Copy, PartialEq)]
enum Place {
    End,
    Start,
    Before,
    After,
    Page,
}

pub(super) struct Dialog {
    sources: Vec<Source>,
    job: Option<JoinHandle<Result<Completed>>>,
    stop: Arc<AtomicBool>,
    place: Place,
    target: String,
    error: Option<String>,
    focus: bool,
}

impl Drop for Dialog {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn load(paths: Vec<PathBuf>, stop: &AtomicBool) -> Result<Completed> {
    let mut remaining = 256 * 1024 * 1024;
    let mut files = Vec::new();
    for (key, path) in paths.iter().enumerate() {
        ensure!(!stop.load(Ordering::Relaxed), "已取消");
        let name = filename(path);
        let file = std::fs::File::open(path).with_context(|| format!("无法打开 {name}"))?;
        let meta = file.metadata()?;
        ensure!(
            meta.is_file() && meta.len() <= remaining,
            "请选择总大小不超过 256 MiB 的 PDF 文件"
        );
        let mut bytes = Vec::new();
        file.take(remaining + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= remaining, "源文件合计超过 256 MiB");
        remaining -= bytes.len() as u64;
        let file = MergeDocument::read(bytes).with_context(|| format!("无法合并 {name}"))?;
        files.push(Source {
            key,
            name,
            file,
            range: String::new(),
        });
    }
    Ok(Completed::Open(files))
}

pub(in crate::editor) fn start(d: &Pdf, v: &mut View, paths: Vec<PathBuf>) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    v.pdf.check_placement()?;
    ensure!(
        d.editable() && !d.has_form_hint(),
        "受保护的 PDF 或交互表单不能合并"
    );
    ensure!(
        d.complete_source(),
        "请先将整理后的 PDF 另存，再合并其他文件"
    );
    let stop = Arc::new(AtomicBool::new(false));
    let signal = stop.clone();
    let job = std::thread::Builder::new()
        .name("pdf-merge-open".into())
        .spawn(move || load(paths, &signal))?;
    v.pdf.merge = Some(Box::new(Dialog {
        sources: Vec::new(),
        job: Some(job),
        stop,
        place: Place::End,
        target: (v.index + 1).to_string(),
        focus: true,
        error: None,
    }));
    Ok(())
}

impl Source {
    fn pages(&self) -> Result<Option<Vec<usize>>> {
        if self.range.trim().is_empty() {
            return Ok(None);
        }
        page_numbers(PageChoice::Custom, 0, self.file.page_count(), &self.range)
            .map(Some)
            .with_context(|| format!("{} 页码有误", truncate(&self.name, 24)))
    }
}

impl Dialog {
    fn position(&self, current: usize, total: usize) -> Result<usize> {
        Ok(match self.place {
            Place::End => total,
            Place::Start => 0,
            Place::Before => current,
            Place::After => current + 1,
            Place::Page => self
                .target
                .trim()
                .parse::<usize>()
                .ok()
                .filter(|n| (1..=total).contains(n))
                .with_context(|| format!("插入位置应在第 1 至 {total} 页之间"))?,
        })
    }
    fn plan(&self, current: usize, total: usize) -> Result<(usize, usize)> {
        let mut count = 0;
        for source in &self.sources {
            count += source
                .pages()?
                .map_or(source.file.page_count(), |p| p.len());
            ensure!(count + total <= 50_000, "合并后超过 50000 页，请缩小范围");
        }
        ensure!(count > 0, "请选择要插入的页面");
        Ok((self.position(current, total)?, count))
    }
    fn submit(&mut self, d: &Pdf, at: usize) -> Result<()> {
        let parts = self
            .sources
            .iter()
            .map(|s| -> Result<_> {
                let pages = s
                    .pages()?
                    .unwrap_or_else(|| (0..s.file.page_count()).collect());
                Ok((s.file.clone(), pages))
            })
            .collect::<Result<Vec<_>>>()?;
        let input = d.merge_input()?;
        let signal = self.stop.clone();
        self.job = Some(
            std::thread::Builder::new()
                .name("pdf-merge".into())
                .spawn(move || input.prepare(at, parts, &signal).map(Completed::Merged))?,
        );
        self.error = None;
        Ok(())
    }
    fn files(&mut self, u: &mut Pane, width: f32) {
        let n = self.sources.len();
        let mut change = None;
        let focus = std::mem::take(&mut self.focus);
        Scroller::vertical()
            .id_salt("pdf-import-sources")
            .max_height((u.ctx().content_rect().height() - 330.).clamp(76., 240.))
            .show(u, |u| {
                for (i, s) in self.sources.iter_mut().enumerate() {
                    u.push_id(s.key, |u| {
                        u.horizontal(|u| {
                            let room = width - 268.;
                            let (r, hit) =
                                u.allocate_exact_size(vec2(room, 31.), Interaction::hover());
                            let title = format!("{} 页    {}", s.file.page_count(), s.name);
                            label(
                                u.painter(),
                                r.left_center(),
                                Align2::LEFT_CENTER,
                                truncate(&title, (room / 13.) as usize),
                                font(13.),
                                INK,
                            );
                            hit.on_hover_text(&s.name);
                            let id = u.id().with("pages");
                            decoration::entry(
                                u,
                                id,
                                focus && i == 0,
                                &mut s.range,
                                "全部",
                                136.,
                                4096,
                            );
                            if button(u, Icon::Up, "上移文件", false, i > 0) {
                                change = Some((i, Some(i.saturating_sub(1))));
                            }
                            if button(u, Icon::Down, "下移文件", false, i + 1 < n) {
                                change = Some((i, Some(i + 1)));
                            }
                            if button(u, Icon::Close, "移除文件", false, n > 1) {
                                change = Some((i, None));
                            }
                        })
                    });
                }
            });
        if let Some((i, next)) = change {
            if let Some(to) = next {
                self.sources.swap(i, to);
            } else {
                self.sources.remove(i);
            }
            self.error = None;
        }
    }
}

pub(super) fn show(ctx: &CanvasContext, d: &mut Pdf, v: &mut View) {
    let Some(mut form) = v.pdf.merge.take() else {
        return;
    };
    let mut close = false;
    let mut submit = None;
    let dialog = Modal::new(Id::new("pdf-merge-pages"))
        .frame(Frame::new().corner_radius(10).inner_margin(20).fill(WHITE))
        .show(ctx, |u| {
            let width = (ctx.content_rect().width() - 72.).clamp(420., 510.);
            u.set_width(width);
            u.label(Caption::new("合并 PDF").font(heavy(16.)));
            u.add_space(7.);
            if form.job.is_some() {
                u.label(
                    Caption::new(if form.sources.is_empty() {
                        "正在读取文件…"
                    } else {
                        "正在合并并校验页面、书签和链接…"
                    })
                    .size(13.)
                    .color(SUB),
                );
                ctx.request_repaint_after(Duration::from_millis(35));
            } else if !form.sources.is_empty() {
                let enter = u.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
                u.label(
                    Caption::new("每份文件可指定页码，如 1, 3-5。留空插入全部页面。")
                        .size(13.)
                        .color(SUB),
                );
                u.add_space(6.);
                form.files(u, width);
                u.add_space(7.);
                let previous = form.place;
                u.horizontal(|u| {
                    for (place, title) in [
                        (Place::End, "文档末尾"),
                        (Place::Start, "文档开头"),
                        (Place::Before, "当前页前"),
                        (Place::After, "当前页后"),
                        (Place::Page, "指定页后"),
                    ] {
                        u.selectable_value(&mut form.place, place, title);
                    }
                });
                if form.place == Place::Page {
                    u.horizontal(|u| {
                        u.label("插入到第");
                        let id = u.id().with("slot");
                        decoration::entry(
                            u,
                            id,
                            previous != form.place,
                            &mut form.target,
                            "页码",
                            72.,
                            5,
                        );
                        u.label(format!("页后，共 {} 页", d.pages.len()));
                    });
                }
                u.add_space(6.);
                let plan = form.plan(v.index, d.pages.len());
                match &plan {
                    Ok((at, n)) => u.label(
                        Caption::new(format!(
                            "将插入 {n} 页，合并后为第 {}–{} 页，共 {} 页",
                            at + 1,
                            at + n,
                            d.pages.len() + n
                        ))
                        .color(GREEN)
                        .size(13.),
                    ),
                    Err(e) => u.label(Caption::new(format!("{e:#}")).color(RED).size(13.)),
                };
                u.add(
                    Label::new(
                        Caption::new("保留选中页的书签、链接及批注。可撤销，保存时另存为副本。")
                            .color(SUB)
                            .size(13.),
                    )
                    .wrap(),
                );
                u.add_space(8.);
                u.horizontal(|u| {
                    u.add_enabled_ui(plan.is_ok(), |u| {
                        if (action(u, None, "插入页面", true) || enter)
                            && let Ok((at, _)) = plan
                        {
                            submit = Some(at);
                        }
                    });
                    close = action(u, None, "取消", false);
                });
            }
            if let Some(error) = &form.error {
                u.add(Label::new(Caption::new(error).color(RED).size(13.)).wrap());
            }
            if form.sources.is_empty() || form.job.is_some() {
                close = action(
                    u,
                    None,
                    if form.job.is_some() {
                        "取消"
                    } else {
                        "关闭"
                    },
                    false,
                );
            }
        });
    if close || dialog.should_close() {
        ctx.memory_mut(|m| m.stop_text_input());
        ctx.request_repaint();
        return;
    }
    if let Some(at) = submit {
        if let Err(e) = form.submit(d, at) {
            form.error = Some(format!("{e:#}"));
        }
        ctx.memory_mut(|m| m.stop_text_input());
        ctx.request_repaint();
    } else if form.job.as_ref().is_some_and(JoinHandle::is_finished) {
        let outcome = form
            .job
            .take()
            .unwrap()
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("合并任务中断，已保留原稿")));
        match outcome {
            Ok(Completed::Open(sources)) => form.sources = sources,
            Ok(Completed::Merged(revision)) => match revision.apply(d) {
                Ok(added) => {
                    v.goto(added.start);
                    v.edit();
                    v.message(format!("已插入 {} 页，可撤销或另存副本", added.len()));
                    ctx.request_repaint();
                    return;
                }
                Err(e) => form.error = Some(format!("{e:#}")),
            },
            Err(e) => form.error = Some(format!("{e:#}")),
        }
        ctx.request_repaint();
    }
    v.pdf.merge = Some(form);
}
