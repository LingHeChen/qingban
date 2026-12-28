//! Filtering is cached and the rows are virtualized. Reading and indexing
//! annotation dictionaries must not occupy the viewport thread.
use super::*;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
};

struct Loading {
    stop: Arc<AtomicBool>,
    job: Option<JoinHandle<Result<ReviewList>>>,
}
impl Drop for Loading {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[derive(Copy, Clone, Default, PartialEq, Eq)]
enum Scope {
    #[default]
    All,
    Current,
    One(usize),
}
impl Scope {
    fn label(self) -> String {
        match self {
            Self::All => "全部页面".into(),
            Self::Current => "当前页".into(),
            Self::One(i) => format!("第 {} 页", i + 1),
        }
    }
}

#[derive(Default)]
struct Filter {
    query: String,
    scope: Scope,
    kind: Option<ReviewKind>,
}

#[derive(Default)]
pub(super) struct List {
    data: Option<Result<ReviewList>>,
    worker: Option<Loading>,
    filter: Filter,
    pages: Vec<usize>,
    visible: Option<Vec<usize>>,
    current: usize,
    reset_scroll: bool,
}

pub(super) fn name(kind: ReviewKind) -> &'static str {
    match kind {
        ReviewKind::Note => "便签",
        ReviewKind::Text => "文字批注",
        ReviewKind::Highlight => "高亮",
        ReviewKind::Underline => "下划线",
        ReviewKind::Strike => "删除线",
        ReviewKind::Ink => "手写",
        ReviewKind::Shape => "图形",
        ReviewKind::Stamp => "图章",
        ReviewKind::Other => "其他",
    }
}

impl List {
    pub(super) fn invalidate(&mut self) {
        self.data = None;
        self.worker = None;
        self.visible = None;
        self.pages.clear();
    }
    pub(super) fn reset_filter(&mut self) {
        self.filter = Filter::default();
        self.visible = None;
        self.reset_scroll = true;
    }
    pub(super) fn page_rows(&self, page: usize) -> Option<&[Review]> {
        let rows = &self.data.as_ref()?.as_ref().ok()?.entries;
        let start = rows.partition_point(|it| it.page < page);
        let end = rows.partition_point(|it| it.page <= page);
        Some(&rows[start..end])
    }

    fn poll(&mut self, ctx: &CanvasContext, d: &Pdf) {
        if let Some(load) = &mut self.worker {
            if load.job.as_ref().is_some_and(JoinHandle::is_finished) {
                let result = load
                    .job
                    .take()
                    .unwrap()
                    .join()
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("批注读取中断")));
                self.worker = None;
                if let Ok(items) = &result {
                    self.pages.extend(items.entries.iter().map(|a| a.page));
                    self.pages.dedup();
                }
                self.data = Some(result);
                return;
            }
        } else if self.data.is_none() {
            let stop = Arc::new(AtomicBool::new(false));
            let token = stop.clone();
            let wake = ctx.waker();
            match d.search_source().and_then(|source| {
                Ok(std::thread::Builder::new()
                    .name("pdf-reviews".into())
                    .spawn(move || {
                        let result = source.reviews(&token);
                        wake.request_repaint();
                        result
                    })?)
            }) {
                Ok(job) => {
                    self.worker = Some(Loading {
                        stop,
                        job: Some(job),
                    })
                }
                Err(e) => self.data = Some(Err(e)),
            }
        } else {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(75));
    }

    pub(super) fn show(&mut self, ui: &mut Pane, d: &Pdf, current: usize) -> Option<Review> {
        self.poll(ui.ctx(), d);
        let Some(result) = &self.data else {
            ui.label(Caption::new("正在读取批注…").color(SUB).size(13.));
            return None;
        };
        let rows = match result {
            Ok(list) => list,
            Err(e) => {
                ui.add(Label::new(Caption::new(format!("{e:#}")).size(13.).color(SUB)).wrap());
                return None;
            }
        };
        if rows.partial {
            ui.add(
                Label::new(
                    Caption::new("部分批注受限或超出读取上限")
                        .color(SUB)
                        .size(12.),
                )
                .wrap(),
            );
        }
        if rows.entries.is_empty() {
            ui.label(Caption::new("没有可显示的批注").color(SUB).size(13.));
            return None;
        }
        if self.filter.controls(ui, &self.pages)
            || (self.filter.scope == Scope::Current && self.current != current)
        {
            self.visible = None;
            self.reset_scroll = true;
        }
        self.current = current;
        let matching = self
            .visible
            .get_or_insert_with(|| self.filter.rows(&rows.entries, current));
        ui.label(
            Caption::new(format!(
                "{} / {} 条批注",
                matching.len(),
                rows.entries.len()
            ))
            .size(12.5)
            .color(SUB),
        );
        if matching.is_empty() {
            if ui
                .add(Button::new(Caption::new("清除筛选").size(13.).color(GREEN)).frame(false))
                .clicked()
            {
                self.reset_filter();
                ui.ctx().request_repaint();
            }
            return None;
        }
        let mut scroller = Scroller::vertical().id_salt("review-results");
        if std::mem::take(&mut self.reset_scroll) {
            scroller = scroller.scroll_offset(Delta::ZERO);
        }
        let mut clicked = None;
        scroller.show_rows(ui, 56., matching.len(), |ui, range| {
            for i in range {
                let row = &rows.entries[matching[i]];
                if entry(ui, row) {
                    clicked = Some(row.clone());
                }
            }
        });
        clicked
    }
}

impl Filter {
    fn controls(&mut self, ui: &mut Pane, pages: &[usize]) -> bool {
        let mut changed = false;
        let width = ui.available_width();
        ui.horizontal(|ui| {
            let w = if self.query.is_empty() {
                width
            } else {
                width - 35.
            };
            let out = TextField::singleline(&mut self.query)
                .id(ui.id().with("review-query"))
                .font(font(13.))
                .hint_text("搜索批注内容或作者")
                .char_limit(128)
                .margin(Margin::symmetric(6, 4))
                .desired_width(w - 12.)
                .min_size(vec2(w, 29.))
                .show(ui);
            menus::text(&out, &self.query);
            changed = out.response.changed();
            if !self.query.is_empty()
                && (tool(ui, Icon::Close, "清空搜索")
                    || out.response.has_focus()
                        && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)))
            {
                self.query.clear();
                changed = true;
            }
        });
        let scope = self.scope;
        let kind = self.kind;
        ui.horizontal(|ui| {
            let w = (width - 6.) * 0.5;
            let label = |s: &str| Caption::new(s).size(12.5);
            Choice::from_id_salt("review-pages")
                .selected_text(label(&scope.label()))
                .width(w)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.scope, Scope::All, "全部页面");
                    ui.selectable_value(&mut self.scope, Scope::Current, "当前页");
                    ui.separator();
                    Scroller::vertical().max_height(189.).show_rows(
                        ui,
                        26.,
                        pages.len(),
                        |ui, rows| {
                            for i in rows {
                                let page = Scope::One(pages[i]);
                                ui.selectable_value(&mut self.scope, page, page.label());
                            }
                        },
                    );
                });
            Choice::from_id_salt("review-kind")
                .selected_text(label(kind.map(name).unwrap_or("全部类型")))
                .width(w)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.kind, None, "全部类型");
                    for k in [
                        ReviewKind::Note,
                        ReviewKind::Text,
                        ReviewKind::Highlight,
                        ReviewKind::Underline,
                        ReviewKind::Strike,
                        ReviewKind::Ink,
                        ReviewKind::Shape,
                        ReviewKind::Stamp,
                        ReviewKind::Other,
                    ] {
                        ui.selectable_value(&mut self.kind, Some(k), name(k));
                    }
                });
        });
        changed || scope != self.scope || kind != self.kind
    }
    fn rows(&self, rows: &[Review], current: usize) -> Vec<usize> {
        let needle = self.query.trim().to_lowercase();
        let page = match self.scope {
            Scope::All => None,
            Scope::Current => Some(current),
            Scope::One(i) => Some(i),
        };
        rows.iter()
            .enumerate()
            .filter(|(_, row)| {
                page.is_none_or(|p| row.page == p)
                    && self.kind.is_none_or(|k| row.kind == k)
                    && (needle.is_empty()
                        || row.value.text.to_lowercase().contains(&needle)
                        || row.author.to_lowercase().contains(&needle))
            })
            .map(|(i, _)| i)
            .collect()
    }
}

fn entry(ui: &mut Pane, row: &Review) -> bool {
    let (r, hit) =
        ui.allocate_exact_size(vec2(ui.available_width() - 4., 56.), Interaction::click());
    let p = ui.painter();
    if hit.hovered() {
        p.rect_filled(r, 5, HOVER);
    } else {
        line(p, r.left_bottom(), r.right_bottom(), LINE);
    }
    p.circle_filled(r.min + vec2(10., 15.), 4.4, rgb(row.value.color));
    let ink = if hit.hovered() { GREEN } else { TEXT };
    label(
        p,
        r.min + vec2(21., 15.),
        Align2::LEFT_CENTER,
        name(row.kind),
        heavy(13.),
        ink,
    );
    let page = format!("第 {} 页", row.page + 1);
    label(
        p,
        r.right_top() + vec2(-5., 15.),
        Align2::RIGHT_CENTER,
        page,
        font(12.),
        SUB,
    );
    let text = if row.value.text.trim().is_empty() {
        if row.author.is_empty() {
            "无文字说明"
        } else {
            row.author.as_str()
        }
    } else {
        row.value.text.trim()
    };
    let title = truncate(text, ((r.width() - 18.) / 13.) as usize).replace(['\n', '\r', '\t'], " ");
    label(
        &p.with_clip_rect(r.shrink(3.)),
        r.min + vec2(5., 37.),
        Align2::LEFT_CENTER,
        title,
        font(13.),
        TEXT,
    );
    hit.on_hover_cursor(Cursor::PointingHand)
        .on_hover_text(if row.writable {
            "定位与编辑"
        } else {
            "定位与查看 · 只读"
        })
        .clicked()
}
