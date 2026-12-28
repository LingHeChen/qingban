//! A preview belongs to one selection, document revision and option set.
//! Swapping a prepared snapshot is a single atomic edit. The workbook never
//! receives intermediate output while typing a separator or cancelling a job.
use super::*;
use qingban::clean::{Delimiter, Fill, Marks, Operation, Preview, Request, Split};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread::JoinHandle,
};
mod dialog;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Tool {
    Split,
    Fill,
    Dedup,
    Highlight,
}
pub(super) const TOOLS: [(Tool, &str); 4] = [
    (Tool::Split, "数据分列…"),
    (Tool::Fill, "填充空白…"),
    (Tool::Dedup, "数据去重…"),
    (Tool::Highlight, "重复项高亮…"),
];

pub(super) fn menu(u: &mut Pane, v: &mut View, sh: &Sheet) {
    let single = !v.grid.multiple() && !v.grid.empty_projection();
    let (lo, hi) = v.grid.region();
    for (which, name) in TOOLS {
        let valid = single && (which != Tool::Split || lo.1 == hi.1);
        let resp = u.add_enabled(valid, Button::new(name));
        if !valid {
            resp.on_disabled_hover_text(if !single {
                "请先选择一个连续区域"
            } else {
                "请只选择一列"
            });
        } else if resp.clicked() {
            open(v, sh, which);
            u.close();
        }
    }
    if let Some(h) = &v.grid.highlights {
        let enabled = h.marks.first().is_some() && !v.grid.empty_projection();
        if u.add_enabled(enabled, Button::new("下一个重复项"))
            .clicked()
        {
            let rows = v.grid.rows();
            if let Some(at) = h
                .marks
                .next_after(v.grid.at, rows.as_deref().map(Vec::as_slice))
            {
                v.grid.select(at);
                v.jump = true;
            } else {
                v.message("当前筛选结果中没有重复项");
            }
            u.close();
        }
        if u.button("清除重复高亮").clicked() {
            v.grid.highlights = None;
            u.close();
        }
    }
}

struct Job {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<Result<Preview>>>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}
impl Job {
    fn start(ctx: &CanvasContext, book: &Book, req: &Request) -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let source = book.clone();
        let copy = req.clone();
        let wake = ctx.waker();
        let handle = std::thread::Builder::new()
            .name("sheet-clean".into())
            .spawn(move || {
                let result = copy.prepare(source, &flag);
                if !flag.load(Relaxed) {
                    wake.request_repaint();
                }
                result
            })?;
        Ok(Self {
            stop,
            handle: Some(handle),
        })
    }
    fn poll(&mut self, ctx: &CanvasContext) -> Option<Result<Preview>> {
        let handle = self.handle.as_ref()?;
        if !handle.is_finished() {
            ctx.request_repaint_after(Duration::from_millis(45));
            return None;
        }
        Some(
            self.handle
                .take()?
                .join()
                .unwrap_or_else(|_| Err(anyhow::anyhow!("预览未完成，原表已保留"))),
        )
    }
}

pub(super) struct Dialog {
    which: Tool,
    original: Area,
    req: Request,
    whole: bool,
    version: Option<(u64, usize)>,
    approved: bool,
    due: Instant,
    job: Option<Job>,
    ready: Option<Result<Preview>>,
}
pub(super) fn open(v: &mut View, sh: &Sheet, which: Tool) {
    if v.grid.multiple() || v.grid.empty_projection() {
        v.message("请先选择一个连续区域");
        return;
    }
    if v.grid.replacing.is_some() || v.grid.preparing() || v.grid.filter.busy() {
        v.message("请等待当前操作完成");
        return;
    }
    let original = v.grid.active_area();
    let (lo, hi) = (original.lo, original.hi);
    if which == Tool::Split && lo.1 != hi.1 {
        v.message("请只选择一列数据");
        return;
    }
    let whole = lo == hi;
    let end = v.grid.last(sh.view_extent().0);
    let through_end = whole || (lo.0 == 0 && hi.0 == end && !sh.complete());
    let first = if whole { 0 } else { lo.0 };
    let header = first == 0
        && end > 0
        && if v.grid.projected() {
            v.grid.projected_header()
        } else {
            suggest_header(sh, lo.1, hi.1)
        };
    let keys = (lo.1..=hi.1).filter(|&c| !sh.column_hidden(c)).collect();
    let req = Request {
        sheet: v.index,
        from: (first, lo.1),
        to: (if whole { end } else { hi.0 }, hi.1),
        visible: v.grid.rows(),
        through_end,
        include_hidden: false,
        header,
        trim: false,
        ignore_case: false,
        keys,
        operation: match which {
            Tool::Split => Operation::Split(Split::default()),
            Tool::Fill => Operation::Fill(Fill::Above),
            Tool::Dedup => Operation::Deduplicate { keep_last: false },
            Tool::Highlight => Operation::Highlight { by_row: false },
        },
    };
    v.find.pause();
    v.grid.reset();
    v.grid.cleanup = Some(Box::new(Dialog {
        which,
        original,
        req,
        whole,
        version: None,
        approved: false,
        due: Instant::now(),
        job: None,
        ready: None,
    }));
}
fn suggest_header(sh: &Sheet, first: usize, last: usize) -> bool {
    if sh.frozen_header() {
        return true;
    }
    if !sh.ready(0) || !sh.ready(1) {
        return false;
    }
    // A repeated first value (or a first row containing data) must stay in
    // the comparison by default. The user can always change this choice.
    for c in first..=last.min(first + 15) {
        let value = sh.input((0, c));
        let s = value.trim();
        if s.is_empty()
            || s == sh.input((1, c)).trim()
            || s.contains([',', '，', ';', '；', '|', '\t', '、'])
        {
            continue;
        }
        if [
            "编号", "单号", "订单", "日期", "名称", "客户", "姓名", "手机", "邮箱", "地址", "地区",
            "城市", "产品", "信息", "金额", "编码", "备注", "部门", "状态", "门店", "分类", "商品",
            "条码", "规格", "内容",
        ]
        .iter()
        .any(|word| s.contains(word))
            || matches!(
                s.to_ascii_lowercase().as_str(),
                "id" | "name"
                    | "date"
                    | "region"
                    | "code"
                    | "email"
                    | "status"
                    | "value"
                    | "order_id"
                    | "store_id"
            )
            || (sh.is_literal((0, c)) && sh.input((1, c)).parse::<f64>().is_ok())
        {
            return true;
        }
    }
    false
}

impl Dialog {
    fn invalidate(&mut self) {
        self.approved = false;
        self.job = None;
        self.ready = None;
        self.due = Instant::now() + Duration::from_millis(100);
    }
    fn update(&mut self, ctx: &CanvasContext, book: &Book) {
        if self.ready.is_some() {
            return;
        }
        if let Some(wait) = self.due.checked_duration_since(Instant::now()) {
            ctx.request_repaint_after(wait);
            return;
        }
        if self.job.is_none() {
            match Job::start(ctx, book, &self.req) {
                Ok(job) => self.job = Some(job),
                Err(e) => self.ready = Some(Err(e)),
            }
        }
        if let Some(job) = &mut self.job
            && let Some(result) = job.poll(ctx)
        {
            self.ready = Some(result);
            self.job = None;
            // The summary above the preview is laid out before this poll.
            ctx.request_repaint();
        }
    }
    fn can_apply(&self) -> bool {
        matches!(&self.ready,Some(Ok(p)) if p.affected>0 && (self.approved || !p.needs_confirmation()))
    }
    fn apply(mut self, tab: &mut Tab) {
        if !self.can_apply() {
            return;
        }
        let Some(Ok(mut p)) = self.ready.take() else {
            return;
        };
        let v = &mut tab.view;
        if self.which == Tool::Highlight {
            v.message(format!(
                "已高亮 {} 组重复项，共 {} 处",
                p.groups, p.affected
            ));
            v.grid.highlights = Some(Box::new(Highlight::new(self.req, p)));
            return;
        }
        let Some(book) = p.output.take() else {
            return;
        };
        let col = p.target.0;
        let r = if self.which == Tool::Dedup {
            let first_visible = if self.req.visible.is_some() {
                0
            } else {
                p.first_row
            };
            first_visible.min(book.sheets[v.index].view_extent().0)
        } else {
            p.examples[0].at.0
        };
        let frozen = v.grid.frozen;
        let highlights = if matches!(self.which, Tool::Split | Tool::Fill) {
            v.grid.highlights.take()
        } else {
            None
        };
        tab.body = Body::Sheet(book);
        v.find.pause();
        v.grid = GridState {
            frozen,
            highlights,
            ..Default::default()
        };
        v.grid.select((r, col));
        if self.which == Tool::Fill {
            v.grid.select(p.examples[0].at);
            v.message(format!("已填充 {} 个空白单元格，可一次撤销", p.affected));
        } else if self.which == Tool::Split {
            v.grid.anchor = (r, p.target.1);
            v.message(format!(
                "已分列 {} 行，结果位于 {} 至 {} 列",
                p.affected,
                column(col),
                column(p.target.1)
            ));
        } else {
            v.message(format!(
                "已删除 {} 个重复行，保留 {} 行",
                p.affected,
                p.rows - p.affected
            ));
        }
        v.jump = true;
        v.revision += 1;
        v.edit();
        tab.record();
    }
}

pub(super) fn poll(ctx: &CanvasContext, tab: &mut Tab) {
    let Some(mut state) = tab.view.grid.cleanup.take() else {
        return;
    };
    let Body::Sheet(book) = &tab.body else {
        return;
    };
    let version = (tab.serial, tab.at);
    if *state.version.get_or_insert(version) != version || state.req.sheet != tab.view.index {
        tab.view.message("工作表已变化，请重新预览");
        ctx.request_repaint();
        return;
    }
    let mut cancel = false;
    let mut apply = false;
    let result = Modal::new(Id::new("sheet-clean"))
        .backdrop_color(Ink::from_black_alpha(55))
        .frame(Frame::new().fill(WHITE).corner_radius(13).inner_margin(20))
        .show(ctx, |u| state.draw(u, book, &mut cancel, &mut apply));
    if cancel || result.should_close() {
        ctx.memory_mut(|m| m.stop_text_input());
        ctx.request_repaint();
    } else if apply && state.can_apply() {
        ctx.memory_mut(|m| m.stop_text_input());
        state.apply(tab);
        ctx.request_repaint();
    } else {
        tab.view.grid.cleanup = Some(state);
    }
}

// Recompute only after an edit or undo. Marks are keyed by physical row,
// so scrolling, sorting or filtering never paints a different record.
pub(super) struct Highlight {
    request: Request,
    marks: Marks,
    groups: usize,
    count: usize,
    due: Option<Instant>,
    job: Option<Job>,
}
impl Highlight {
    fn new(request: Request, p: Preview) -> Self {
        Self {
            request,
            marks: p.marks,
            groups: p.groups,
            count: p.affected,
            due: None,
            job: None,
        }
    }
    pub(super) fn contains(&self, at: Coord) -> bool {
        self.marks.contains(at)
    }
    pub(super) fn summary(&self) -> String {
        if self.due.is_some() || self.job.is_some() {
            "正在检查重复项…".into()
        } else {
            format!("重复 {} 组 · 高亮 {} 处", self.groups, self.count)
        }
    }
    pub(super) fn invalidate(&mut self) {
        self.marks = Marks::default();
        self.job = None;
        self.due = Some(Instant::now() + Duration::from_millis(140));
    }
    pub(super) fn pause(&mut self) {
        if self.job.take().is_some() {
            self.due = Some(Instant::now());
        }
    }
    fn refresh(&mut self, ctx: &CanvasContext, book: &Book) -> Result<()> {
        if let Some(due) = self.due {
            if let Some(wait) = due.checked_duration_since(Instant::now()) {
                ctx.request_repaint_after(wait);
                return Ok(());
            }
            self.job = Some(Job::start(ctx, book, &self.request)?);
            self.due = None;
        }
        if let Some(job) = &mut self.job
            && let Some(result) = job.poll(ctx)
        {
            let p = result?;
            self.marks = p.marks;
            self.count = p.affected;
            self.groups = p.groups;
            self.job = None;
        }
        Ok(())
    }
}
pub(super) fn refresh(ctx: &CanvasContext, book: &Book, v: &mut View) {
    if let Some(h) = &mut v.grid.highlights {
        if h.request.sheet != v.index {
            v.grid.highlights = None;
        } else if let Err(e) = h.refresh(ctx, book) {
            v.message(format!("重复高亮已停止 · {e:#}"));
            v.grid.highlights = None;
        }
    }
}
