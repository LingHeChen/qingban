mod cache;
use cache::Ticket;
use super::*;
use qingban::office::sheet::query::{FilterIndex, Group, Groups, Op, Progress, Projection, Query, Rule, SelectionIndex};
use std::{
    collections::HashSet,
    sync::{Arc, atomic::Ordering::Relaxed},
    thread::JoinHandle,
};

struct Job {
    progress: Arc<Progress>,
    handle: Option<JoinHandle<Result<Projection>>>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.progress.stop.store(true, Relaxed);
    }
}
#[derive(Clone, PartialEq, Debug)]
struct GroupKey {
    col: usize,
    header: Option<usize>,
    rules: Vec<Rule>,
}
impl GroupKey {
    fn new(col: usize, header: Option<usize>, rules: &[Rule]) -> Self {
        Self {
            col,
            header,
            rules: rules.iter().filter(|r| r.col != col).cloned().collect(),
        }
    }
}
struct GroupJob {
    progress: Arc<Progress>,
    handle: Option<JoinHandle<Result<Projection>>>,
    key: GroupKey,
}
impl Drop for GroupJob {
    fn drop(&mut self) {
        self.progress.stop.store(true, Relaxed);
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum GroupSort {
    #[default]
    Count,
    Name,
}
#[derive(Clone)]
struct Picked {
    all: bool,
    set: HashSet<String>,
}
impl Picked {
    fn from_rule(rule: &Rule) -> Self {
        match rule.op {
            Op::AnyOf => Self {
                all: false,
                set: rule.values.iter().cloned().collect(),
            },
            Op::NotAnyOf => Self {
                all: true,
                set: rule.values.iter().cloned().collect(),
            },
            Op::Equal => Self {
                all: false,
                set: [rule.value.clone()].into(),
            },
            Op::NotEqual => Self {
                all: true,
                set: [rule.value.clone()].into(),
            },
            _ => Self {
                all: false,
                set: HashSet::new(),
            },
        }
    }
    fn checked(&self, value: &str) -> bool {
        self.all ^ self.set.contains(value)
    }
    fn toggle(&mut self, value: &str) {
        if !self.set.remove(value) {
            self.set.insert(value.to_owned());
        }
    }
    fn summary(&self, total: usize, checked: usize) -> String {
        if total == 0 || checked == total {
            "全部".into()
        } else if checked == 0 {
            "未选择任何值".into()
        } else if self.all {
            format!("排除 {} 项", total - checked)
        } else {
            format!("已选 {} 项", checked)
        }
    }
}
#[derive(Default, Clone, Copy)]
struct Counts {
    checked: usize,
    visible: usize,
    rows: usize,
}

#[derive(Default)]
struct SearchResults {
    generation: Option<u64>,
    search: String,
    positions: Vec<usize>,
}
impl SearchResults {
    fn update(&mut self, items: &[Group], generation: u64, search: &str) -> &[usize] {
        let same = self.generation == Some(generation);
        if same && self.search == search {
            return &self.positions;
        }
        let tokens: Vec<_> = search.split_whitespace().map(str::to_lowercase).collect();
        let matches = |&i: &usize| {
            if tokens.is_empty() { return true; }
            let text = if items[i].value.is_empty() { "(空白)".into() } else { items[i].value.to_lowercase() };
            tokens.iter().all(|t| text.contains(t))
        };
        if same && search.is_ascii() && search.starts_with(&self.search) {
            self.positions.retain(matches);
        } else {
            self.positions = (0..items.len()).filter(matches).collect();
        }
        self.search.clear();
        self.search.push_str(search);
        self.generation = Some(generation);
        &self.positions
    }
}

// A calendar path limits the checklist, never the actual query until confirmed.
fn calendar(value: &str) -> Option<[u16; 3]> {
    let date = value.trim().split([' ', 'T']).next()?.trim_end_matches('日');
    let mut fields = date.split(['-', '/', '.', '年', '月']);
    let year = fields.next()?;
    if year.len() != 4 { return None; }
    let y = year.parse::<u16>().ok()?;
    let m = fields.next()?.parse::<u16>().ok()?;
    let d = fields.next()?.parse::<u16>().ok()?;
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = match m { 2 if leap => 29, 2 => 28, 4 | 6 | 9 | 11 => 30, 1..=12 => 31, _ => return None };
    (fields.next().is_none() && y > 0 && d > 0 && d <= days).then_some([y, m, d])
}
#[derive(Default)]
struct GroupState {
    counts: Option<Counts>,
    results: SearchResults,
    dates: std::collections::BTreeSet<[u16; 3]>,
    path: Vec<u16>,
    cached_path: Vec<u16>,
    order: u64,
    selection_index: Option<Ticket<Arc<SelectionIndex>>>,
    key: Option<GroupKey>,
    loaded: Option<GroupKey>,
    job: Option<GroupJob>,
    items: Vec<Group>,
    total: usize,
    need_start: bool,
    sort: GroupSort,
    duplicates: bool,
    search: String,
    generation: u64,
    visible: Vec<usize>,
    cached_search: String,
    cached_duplicates: bool,
    cached_sort: GroupSort,
    cached_generation: u64,
    cache: Vec<Ticket<(GroupKey, Groups)>>,
}
impl GroupState {
    fn park(&mut self) {
        if self.ready() && let Some(old) = self.key.take() {
            let items = std::mem::take(&mut self.items);
            let total = self.total;
            let bytes = size_of::<(GroupKey, Groups)>() + items.capacity() * size_of::<Group>()
                + items.iter().map(|g| g.value.capacity()).sum::<usize>()
                + old.rules.iter().map(|r| size_of::<Rule>() + r.value.capacity()
                    + r.values.capacity() * size_of::<String>()
                    + r.values.iter().map(String::capacity).sum::<usize>()).sum::<usize>();
            self.cache.retain(|t| t.matches(|(k, _)| k != &old).unwrap_or(false));
            if let Some(ticket) = Ticket::put((old, Groups { items, total }), bytes.max(32 * 1024)) {
                self.cache.push(ticket);
            }
        }
        self.loaded = None;
        self.key = None;
        self.job = None;
        self.need_start = false;
        self.total = 0;
        self.counts = None;
        self.visible = Vec::new();
        self.results = Default::default();
        self.dates.clear();
    }
    fn request(&mut self, col: usize, header: Option<usize>, rules: &[Rule]) {
        // The query cannot change while its flyout is open. Applying a rule
        // closes the flyout; edits invalidate the entire group state.
        if self.key.as_ref().is_some_and(|k| k.col == col && k.header == header) {
            return;
        }
        let key = GroupKey::new(col, header, rules);
        self.park();
        self.path.clear();
        self.generation += 1;
        if let Some(pos) = self.cache.iter().position(|t| t.matches(|(k, _)| k == &key).unwrap_or(false))
            && let Some((_, groups)) = self.cache.remove(pos).take() {
            self.items = groups.items;
            self.total = groups.total;
            self.loaded = Some(key.clone());
        } else {
            self.need_start = true;
        }
        self.key = Some(key);
    }
    fn invalidate(&mut self) {
        self.counts = None;
        self.results = Default::default();
        self.dates.clear();
        self.selection_index = None;
        self.key = None;
        self.loaded = None;
        self.job = None;
        self.items = Vec::new();
        self.visible = Vec::new();
        self.total = 0;
        self.need_start = false;
        self.generation += 1;
        self.cache.clear();
    }
    fn ready(&self) -> bool {
        self.loaded.is_some()
    }
    fn scoped(&self) -> bool {
        self.duplicates || !self.path.is_empty() || !self.search.trim().is_empty()
    }
    fn counts(&mut self, p: &Picked) -> Counts {
        *self.counts.get_or_insert_with(|| {
            let mut counts = Counts::default();
            for item in &self.items {
                if p.checked(&item.value) {
                    counts.checked += 1;
                    counts.rows += item.count;
                }
            }
            counts.visible = if self.visible.len() == self.items.len() { counts.checked }
                else { self.visible.iter().filter(|&&i| p.checked(&self.items[i].value)).count() };
            counts
        })
    }
    fn refresh(&mut self) {
        if self.cached_generation == self.generation
            && self.cached_duplicates == self.duplicates
            && self.cached_sort == self.sort
            && self.cached_search == self.search
            && self.cached_path == self.path
        {
            return;
        }
        self.counts = None;
        if self.cached_generation != self.generation {
            self.dates = self.items.iter().filter_map(|g| calendar(&g.value)).collect();
        }
        if self.cached_sort != self.sort || self.cached_generation != self.generation {
            self.order += 1;
            match self.sort {
                GroupSort::Count => self.items.sort_by_cached_key(|g| {
                    (std::cmp::Reverse(g.count), g.value.to_lowercase())
                }),
                GroupSort::Name => self.items.sort_by_cached_key(|g| {
                    (g.value.is_empty(), g.value.to_lowercase())
                }),
            }
        }
        self.visible = self.results.update(&self.items, self.order, &self.search).iter().copied()
            .filter(|&i| (!self.duplicates || self.items[i].count >= 2) &&
                (self.path.is_empty() || calendar(&self.items[i].value).is_some_and(|d| d.starts_with(&self.path))))
            .collect();
        self.cached_path.clone_from(&self.path);
        self.cached_generation = self.generation;
        self.cached_duplicates = self.duplicates;
        self.cached_sort = self.sort;
        self.cached_search = self.search.clone();
    }
}
#[derive(Clone)]
enum DraftCond {
    Values(Picked),
    Text { op: Op, value: String },
}
struct HeaderDraft {
    cond: DraftCond,
}
#[derive(Clone)]
struct CustomRow {
    op: Op,
    value: String,
}
struct CustomFilter {
    suggestions: SearchResults,
    range: bool,
    col: usize,
    rows: [CustomRow; 2],
    suggest: Option<usize>,
}
#[derive(Default)]
pub(super) struct HeaderState {
    row_input: Option<String>,
    changed: bool,
    pub(super) open: Option<usize>,
    fresh: bool,
    draft: Option<HeaderDraft>,
    dialog: Option<CustomFilter>,
}
struct ColumnScan {
    progress: Arc<Progress>,
    result: std::sync::mpsc::Receiver<Result<Vec<bool>>>,
}
impl Drop for ColumnScan {
    fn drop(&mut self) {
        self.progress.stop.store(true, Relaxed);
    }
}
struct Preload {
    sheet: usize,
    progress: Arc<Progress>,
    ready: Arc<std::sync::OnceLock<Ticket<Arc<FilterIndex>>>>,
}
impl Drop for Preload {
    fn drop(&mut self) {
        self.progress.stop.store(true, Relaxed);
    }
}
impl Filter {
    fn snapshot(&self) -> Option<Arc<FilterIndex>> {
        self.preload.as_ref()?.ready.get()?.get()
    }

    fn warm(&mut self, book: &Book, i: usize, ctx: &CanvasContext) {
        if self.preload.as_ref().is_some_and(|p| p.sheet != i) {
            self.preload = None;
        }
        if self.preload.is_some() || !book.sheets[i].paged() {
            return;
        }
        // Debounce editing and let the first viewport paint before scanning.
        let since = self.idle_since.get_or_insert_with(std::time::Instant::now);
        if let Some(delay) = Duration::from_millis(350).checked_sub(since.elapsed()) {
            ctx.request_repaint_after(delay);
            return;
        }
        let progress = Arc::new(Progress::default());
        let ready = Arc::new(std::sync::OnceLock::new());
        self.preload = Some(Preload { sheet: i, progress: progress.clone(), ready: ready.clone() });
        let source = book.clone();
        // Best effort: a foreground request never waits on the warmer.
        let _ = std::thread::Builder::new().name("sheet-preload".into()).spawn(move || {
            // Only one speculative build at a time. Huge sheets instead retain
            // the groups and selection indexes of user-requested columns.
            static BUILD: std::sync::Mutex<()> = std::sync::Mutex::new(());
            let Ok(_guard) = BUILD.lock() else { return; };
            if progress.stop.load(Relaxed) || !cache::can_preload() { return; }
            let sh = &source.sheets[i];
            if sh.finish_index(&progress.stop).is_err() { return; }
            let (last, right) = sh.view_extent();
            let cells = (last + 1).saturating_mul(right + 1);
            if !(32_768..=2_396_000).contains(&cells) || right >= 128 { return; }
            let budget = (cells * 36).clamp(8 << 20, 64 << 20);
            if let Ok(index) = source.preload_filter_with_budget(i, &progress, budget)
                && !progress.stop.load(Relaxed) && cache::can_preload() {
                let bytes = index.buffer_bytes();
                if let Some(ticket) = Ticket::put(Arc::new(index), bytes) {
                    let _ = ready.set(ticket);
                }
            }
        });
    }
}
#[derive(Default)]
pub(super) struct Filter {
    preload: Option<Preload>,
    idle_since: Option<std::time::Instant>,
    pub(super) enabled: bool,
    pub(super) columns: Option<Arc<Vec<bool>>>,
    scan: Option<ColumnScan>,
    pub query: Query,
    pub result: Option<Projection>,
    pub stale: bool,
    applied: Option<Query>,
    job: Option<Job>,
    groups: GroupState,
    pub(super) header: HeaderState,
    apply: bool,
    restore: bool,
}
impl GridState {
    pub(in crate::editor) fn projected(&self) -> bool {
        self.filter.result.is_some()
    }
    pub(in crate::editor) fn rows(&self) -> Option<Arc<Vec<usize>>> {
        self.filter.result.as_ref().map(|r| r.rows.clone())
    }
    pub(super) fn empty_projection(&self) -> bool {
        self.filter
            .result
            .as_ref()
            .is_some_and(|r| r.rows.is_empty())
    }
    pub(super) fn projected_header(&self) -> bool {
        self.filter
            .applied
            .as_ref()
            .is_some_and(|q| q.header.is_some())
    }
    pub(in crate::editor) fn clear_projection(&mut self) {
        if self.projected() {
            let pos = if self.empty_projection() {
                (0, self.at.1)
            } else {
                self.physical(self.at)
            };
            self.filter.result = None;
            self.select(pos);
            self.viewport = Default::default();
        }
        self.filter = Default::default();
    }
    pub(in crate::editor) fn mark_changed(&mut self, edit: Option<Coord>) {
        self.measured = Default::default();
        self.invalidate_after(edit);
        self.filter.job = None;
        self.filter.stale = self.projected();
        self.filter.groups.invalidate();
        self.filter.preload = None;
        self.filter.idle_since = None;
        self.filter.columns = None;
        self.filter.scan = None;
    }
    pub(in crate::editor) fn physical(&self, at: Coord) -> Coord {
        mapped(self.filter.result.as_ref().map(|p| p.rows.as_slice()), at)
    }
    pub(super) fn last(&self, max: usize) -> usize {
        self.filter
            .result
            .as_ref()
            .map_or(max, |r| r.rows.len().saturating_sub(1))
    }
    fn start(&mut self, book: &Book, i: usize, ctx: &CanvasContext) -> Result<()> {
        let q = self.filter.query.clone();
        let index = self.filter.groups.selection_index.as_ref().and_then(Ticket::get);
        let snapshot = self.filter.snapshot();
        let progress = Arc::new(Progress::default());
        let stop = progress.clone();
        let source = book.clone();
        let wake = ctx.waker();
        let handle = std::thread::Builder::new()
            .name("sheet-query".into())
            .spawn(move || {
                let result = index.as_ref().and_then(|idx| idx.apply(&q, &stop))
                    .unwrap_or_else(|| source.project_indexed(i, &q, &stop, snapshot.as_deref()));
                wake.request_repaint();
                result
            })?;
        self.filter.job = Some(Job {
            progress,
            handle: Some(handle),
        });
        self.reset();
        ctx.request_repaint();
        Ok(())
    }
    fn start_groups(
        &mut self,
        book: &Book,
        i: usize,
        key: GroupKey,
        ctx: &CanvasContext,
    ) -> Result<()> {
        let q = Query {
            header: key.header,
            rules: key.rules.clone(),
            group: Some(key.col),
            stats_only: true,
            ..Default::default()
        };
        let progress = Arc::new(Progress::default());
        let stop = progress.clone();
        let source = book.clone();
        let wake = ctx.waker();
        let snapshot = self.filter.snapshot();
        let handle = std::thread::Builder::new()
            .name("sheet-groups".into())
            .spawn(move || {
                let result = source.project_indexed(i, &q, &stop, snapshot.as_deref());
                wake.request_repaint();
                result
            })?;
        self.filter.groups.job = Some(GroupJob {
            progress,
            handle: Some(handle),
            key,
        });
        self.filter.groups.need_start = false;
        ctx.request_repaint();
        Ok(())
    }
}
pub(super) fn mapped(rows: Option<&[usize]>, (r, c): Coord) -> Coord {
    (
        rows.map_or(r, |rows| rows.get(r).copied().unwrap_or(ROWS)),
        c,
    )
}

pub(super) fn toolbar(ui: &mut Pane, v: &mut View, book: &mut Book, cmd: &mut Command) {
    let current = v.grid.at.1;
    let filtered = v.grid.projected();
    let enabled = v.grid.filter.enabled;
    if compact(ui, Some(Icon::Filter), "筛选", enabled) {
        if enabled {
            restore(v);
        } else {
            if !v.grid.projected() && !v.grid.filter.busy() {
                v.grid.filter.query.header = resolve_header(v, &book.sheets[v.index]);
            }
            v.grid.filter.enabled = true;
        }
        ui.ctx().request_repaint();
    }
    if filtered && compact(ui, None, "恢复原表", false) {
        restore(v);
    }
    if v.grid.filter.job.is_some() && compact(ui, None, "取消筛选", false) {
        v.grid.filter.job = None;
    }
    ui.add_space(5.);
    edit::dropdown(ui, "数据", |u| {
        super::clean::menu(u, v, &book.sheets[v.index]);
        u.separator();
        if u.button("两列对账…")
            .on_hover_text("列出两列不相等的记录，合计数值差额")
            .clicked()
        {
            let i = v.index;
            compare_column(v, book, i, current, u.ctx());
            u.close();
        }
        for (label, desc) in [("当前列升序", false), ("当前列降序", true)] {
            if u.button(label).clicked() {
                sort(v, book, current, desc, u.ctx());
                u.close();
            }
        }
        let allowed = can_shift(v, book);
        u.add_enabled_ui(allowed, |u| {
            u.menu_button("插入或删除行列", |u| {
                use qingban::office::sheet::Shift::*;
                for (name, action) in [
                    ("在上方插入行", InsertRow),
                    ("在左侧插入列", InsertCol),
                    ("删除当前行", DeleteRow),
                    ("删除当前列", DeleteCol),
                ] {
                    if u.button(name).clicked() {
                        if let Err(e) = prepare::structure(v, book, action) {
                            v.message(e.to_string());
                        }
                        u.close();
                    }
                }
            })
        })
        .inner
        .response
        .on_disabled_hover_text("请先恢复原表，分页工作簿暂不支持整行整列增删");
        if v.grid.empty_projection() {
            return;
        }
        let sh = &mut book.sheets[v.index];
        let frozen = v
            .grid
            .frozen
            .unwrap_or_else(|| sh.frozen_header() || v.grid.projected_header());
        if u.selectable_label(frozen, "冻结首行")
            .on_hover_text("仅对当前视图生效")
            .clicked()
        {
            v.grid.frozen = Some(!frozen);
            u.close();
        }
        if u.button(shortcut("向下填充    ⌘D")).clicked() {
            super::fill(v, sh, false);
            u.close();
        }
        if u.button(shortcut("向右填充    ⌘R")).clicked() {
            super::fill(v, sh, true);
            u.close();
        }
        u.separator();
        if u.button(if v.grid.projected() {
            "导出筛选结果 CSV…"
        } else {
            "导出当前表 CSV…"
        })
        .clicked()
        {
            *cmd = Command::ExportCsv;
            u.close();
        }
    });
    sep(ui);
}
pub(super) fn can_shift(v: &View, book: &Book) -> bool {
    !v.grid.projected()
        && (!book.is_large() || book.sheets[v.index].is_csv())
        && v.grid.filter.job.is_none()
        && v.grid.replacing.is_none()
        && !v.grid.preparing()
}

pub(super) fn open_column(v: &mut View, sh: &Sheet, col: usize) {
    v.grid.filter.job = None;
    v.grid.filter.open_header(col, sh);
    v.jump = true;
}

pub(super) fn compare_column(
    v: &mut View,
    book: &Book,
    i: usize,
    col: usize,
    ctx: &CanvasContext,
) {
    let header = current_header(v, &book.sheets[i]);
    v.grid.filter.job = None;
    v.grid.filter.query = Query {
        header,
        rules: vec![Rule {
            col,
            op: Op::Different(adjacent(col)),
            ..Default::default()
        }],
        ..Default::default()
    };
    if let Err(e) = v.grid.start(book, i, ctx) {
        v.message(e.to_string());
    }
}

pub(super) fn set_header(v: &mut View, book: &Book, i: usize, row: usize, ctx: &CanvasContext) {
    change_header(v, &book.sheets[i], Some(Some(row)));
    ctx.request_repaint();
}

pub(super) fn sort(v: &mut View, book: &Book, col: usize, desc: bool, ctx: &CanvasContext) {
    v.grid.filter.query.header = current_header(v, &book.sheets[v.index]);
    v.grid.filter.query.sort = Some((col, desc));
    if let Err(e) = v.grid.start(book, v.index, ctx) {
        v.message(e.to_string());
    }
}

pub(super) fn by_value(v: &mut View, book: &Book, at: Coord, ctx: &CanvasContext) {
    let real = v.grid.physical(at);
    let i = v.index;
    let sh = &book.sheets[i];
    let mut calc = Calc::grid(
        sh,
        &book.sheets[..i],
        &book.sheets[i + 1..],
        &v.grid.recalc.values,
    );
    // A formatted amount (or a cached, unfinished formula) is not a
    // round-trippable filter key. Keep IDs and CSV fields verbatim.
    let value = if sh.is_csv() || sh.is_literal(real) {
        calc.display(real)
    } else if !sh.is_formula(real) {
        sh.input(real).into_owned()
    } else {
        match calc.number(real) {
            Ok(n) => n.to_string(),
            Err(CalcError::Pending) => {
                v.message("此单元格正在重算，请稍后再筛选");
                return;
            }
            Err(_) => calc.display(real),
        }
    };
    let rule = Rule {
        col: at.1,
        op: if value.is_empty() {
            Op::Empty
        } else {
            Op::Equal
        },
        value,
        ..Default::default()
    };
    let mut q = if let Some(q) = &v.grid.filter.applied {
        q.clone()
    } else {
        let header = current_header(v, sh);
        Query {
            header,
            ..Default::default()
        }
    };
    if let Some(old) = q
        .rules
        .iter_mut()
        .find(|r| r.col == at.1 || (r.op == Op::Contains && r.value.is_empty()))
    {
        *old = rule;
    } else {
        q.rules.push(rule);
    }
    v.grid.filter.query = q;
    if let Err(e) = v.grid.start(book, v.index, ctx) {
        v.message(e.to_string());
    }
}

fn adjacent(col: usize) -> usize {
    if col + 1 < COLS { col + 1 } else { col - 1 }
}
fn op_name(op: Op) -> &'static str {
    use Op::*;
    match op {
        Contains => "包含",
        Excludes => "不包含",
        Equal => "等于",
        NotEqual => "不等于",
        Greater => "大于",
        Less => "小于",
        AtLeast => "大于等于",
        AtMost => "小于等于",
        Empty => "为空",
        NonEmpty => "不为空",
        Duplicate => "重复值",
        Different(_) => "不同于列",
        AnyOf => "属于",
        NotAnyOf => "不属于",
    }
}
fn poll(ui: &Pane, v: &mut View) {
    let Some(job) = &v.grid.filter.job else {
        return;
    };
    if !job.handle.as_ref().unwrap().is_finished() {
        ui.ctx().request_repaint_after(Duration::from_millis(45));
        return;
    }
    let mut job = v.grid.filter.job.take().unwrap();
    // Dropping a running job signals cancellation. A finished job is joined
    // before installing its mapping.
    let result = job
        .handle
        .take()
        .unwrap()
        .join()
        .unwrap_or_else(|_| Err(anyhow::anyhow!("读取数据时出现异常")));
    match result {
        Err(e) => v.message(format!("{e:#}")),
        Ok(proj) => {
            v.find.pause();
            v.find.stale = true;
            v.grid.filter.result = Some(proj);
            v.grid.filter.stale = false;
            v.grid.filter.applied = Some(v.grid.filter.query.clone());
            v.grid.viewport = Default::default();
            v.grid.select((0, v.grid.at.1));
            v.jump = true;
        }
    }
    ui.ctx().request_repaint();
}
fn poll_groups(ui: &Pane, v: &mut View) {
    let Some(job) = &v.grid.filter.groups.job else {
        return;
    };
    if !job.handle.as_ref().unwrap().is_finished() {
        ui.ctx().request_repaint_after(Duration::from_millis(45));
        return;
    }
    let mut job = v.grid.filter.groups.job.take().unwrap();
    let result = job
        .handle
        .take()
        .unwrap()
        .join()
        .unwrap_or_else(|_| Err(anyhow::anyhow!("统计分组时出现异常")));
    match result {
        Ok(projection) => {
            let groups = &mut v.grid.filter.groups;
            if groups.key.as_ref() == Some(&job.key) {
                groups.selection_index = projection.selection_index.and_then(|index| {
                    let bytes = index.buffer_bytes();
                    Ticket::put(index, bytes)
                });
                groups.items = projection.groups.items;
                groups.total = projection.groups.total;
                groups.loaded = Some(job.key.clone());
                groups.generation += 1;
                groups.need_start = false;
            }
        }
        Err(e) => {
            v.message(format!("{e:#}"));
            let groups = &mut v.grid.filter.groups;
            if groups.key.as_ref() == Some(&job.key) {
                groups.key = None;
                groups.loaded = None;
                groups.need_start = false;
            }
        }
    }
    ui.ctx().request_repaint();
}
fn resolve_header(v: &View, sh: &Sheet) -> Option<usize> {
    v.sheet_headers.get(&sh.name).copied().unwrap_or_else(|| suggest_header(sh))
        .filter(|&row| row <= sh.view_extent().0)
}

pub(super) fn current_header(v: &View, sh: &Sheet) -> Option<usize> {
    if v.grid.filter.enabled || v.grid.projected() || v.grid.filter.busy() {
        v.grid.filter.query.header
    } else {
        resolve_header(v, sh)
    }
}

fn change_header(v: &mut View, sh: &Sheet, choice: Option<Option<usize>>) {
    if let Some(row) = choice {
        v.sheet_headers.insert(sh.name.clone(), row);
    } else {
        v.sheet_headers.remove(&sh.name);
    }
    let header = resolve_header(v, sh);
    let f = &mut v.grid.filter;
    f.close_header();
    f.groups.invalidate();
    f.query.header = header;
    f.apply = f.result.is_some() || f.job.is_some();
    f.job = None;
}

fn field_name(text: &str) -> bool {
    matches!(text, "姓名" | "名称" | "项目" | "城市" | "地区" | "省" | "市" | "省份" | "部门" | "类别" | "类型" | "产品" | "客户" | "商品" | "品牌" | "状态" | "备注" | "活动" | "应收" | "实收" | "序号" | "单价" | "单位" | "规格" | "性别" | "年龄" | "地址" | "电话")
        || ["编号", "名称", "编码", "代码", "单号", "数量", "金额", "日期", "时间", "区域"].iter().any(|suffix| text.ends_with(suffix))
        || matches!(text.to_ascii_lowercase().as_str(), "id" | "name" | "date" | "amount" | "city" | "price" | "status" | "code" | "quantity" | "value")
}

fn data_like(s: &str) -> bool {
    s.starts_with('=') || s.chars().any(|c| c.is_ascii_digit())
}

// Sample resident cells only. A row of text alone is not evidence of a
// header: exported identifiers and repeated location names are text too.
fn suggest_header(sh: &Sheet) -> Option<usize> {
    let (bottom, right) = sh.view_extent();
    let rows: Vec<_> = (0..=bottom.min(19)).take_while(|&r| sh.ready(r))
        .map(|r| (0..=right.min(35)).map(|c| sh.input((r,c))).collect::<Vec<_>>()).collect();
    let first = rows.iter().position(|row| row.iter().any(|v| !v.trim().is_empty()))?;
    let candidate = rows.iter().position(|row| row.iter().filter(|s| !s.trim().is_empty()).take(2).count() == 2)
        .unwrap_or(first);
    let mut fields = 0;
    let mut names = 0;
    let mut contrasts = 0;
    let mut repeated = 0;
    let mut coded = 0;
    for (c, cell) in rows[candidate].iter().enumerate() {
        let text = cell.trim();
        if text.is_empty() { continue; }
        let mut samples = 0;
        let mut values = 0;
        let mut duplicate = false;
        for row in &rows[candidate + 1..] {
            let value = row[c].trim();
            if value.is_empty() { continue; }
            samples += 1;
            values += usize::from(data_like(value));
            duplicate |= value == text;
        }
        if samples == 0 { continue; }
        fields += 1;
        repeated += usize::from(duplicate);
        coded += usize::from(data_like(text));
        names += usize::from(field_name(text));
        contrasts += usize::from(!data_like(text) && values * 2 > samples);
    }
    let strong = names >= 2 || (names == 1 && fields <= 2) || contrasts * 2 >= fields;
    (fields > 0 && repeated * 3 < fields && coded * 2 < fields && strong
        && (candidate == first || names >= 2)).then_some(candidate)
}

pub(super) fn compact(ui: &mut Pane, icon: Option<Icon>, text: &str, active: bool) -> bool {
    let width = ui
        .painter()
        .layout_no_wrap(text.into(), font(13.5), TEXT)
        .size()
        .x;
    let (r, resp) = ui.allocate_exact_size(
        vec2(width + if icon.is_some() { 38. } else { 19. }, 30.),
        Interaction::click(),
    );
    if active || resp.hovered() {
        ui.painter()
            .rect_filled(r, 5, if active { MINT } else { HOVER });
    }
    let col = if active { GREEN } else { TEXT };
    let mut pt = r.center();
    if let Some(ic) = icon {
        on_center(ui.painter(), ic, r.left_center() + vec2(16., 0.), 17., col);
        pt.x += 10.;
    }
    label(
        ui.painter(),
        pt,
        Align2::CENTER_CENTER,
        text,
        font(13.5),
        col,
    );
    resp.on_hover_cursor(Cursor::PointingHand).clicked()
}

pub(super) fn restore(v: &mut View) {
    v.find.pause();
    v.find.stale = true;
    let preload = v.grid.filter.preload.take();
    v.grid.clear_projection();
    v.grid.filter.preload = preload;
    v.jump = true;
}

impl Filter {
    fn draft_from_rules(col: usize, rules: &[Rule]) -> DraftCond {
        let on: Vec<&Rule> = rules
            .iter()
            .filter(|r| r.col == col && !(r.op == Op::Contains && r.value.is_empty()))
            .collect();
        if let Some(rule) = on.first() {
            match rule.op {
                Op::AnyOf | Op::NotAnyOf | Op::Equal | Op::NotEqual => {
                    DraftCond::Values(Picked::from_rule(rule))
                }
                _ => DraftCond::Text {
                    op: rule.op,
                    value: rule.value.clone(),
                },
            }
        } else {
            DraftCond::Values(Picked {
                all: true,
                set: HashSet::new(),
            })
        }
    }
    pub(super) fn open_header(&mut self, col: usize, _sh: &Sheet) {
        let cond = if self.query.rules.iter().filter(|r| r.col == col).nth(1).is_some() {
            // Never replace both range bounds with just the first on confirm.
            DraftCond::Values(Picked { all: true, set: HashSet::new() })
        } else { Self::draft_from_rules(col, &self.query.rules) };
        self.header.open = Some(col);
        self.header.fresh = true;
        self.header.changed = false;
        self.groups.counts = None;
        self.groups.path.clear();
        self.header.draft = Some(HeaderDraft { cond });
        self.header.dialog = None;
        self.groups.search.clear();
        self.groups.duplicates = false;
        self.groups.sort = GroupSort::Count;
    }
    pub(super) fn close_header(&mut self) {
        if self.header.dialog.is_none() { self.groups.park(); }
        self.header.open = None;
        self.header.fresh = false;
        self.header.draft = None;
    }
    pub(super) fn column_filtered(&self, col: usize) -> bool {
        self.applied.as_ref().is_some_and(|q| {
            q.rules
                .iter()
                .any(|r| r.col == col && !(r.op == Op::Contains && r.value.is_empty()))
        })
    }
    pub(super) fn header_draft_active(&self) -> bool {
        let Some(draft) = self.header.draft.as_ref() else {
            return false;
        };
        match &draft.cond {
            DraftCond::Values(picked) => !picked.all || !picked.set.is_empty(),
            DraftCond::Text { op, value } => !op.needs_value() || !value.trim().is_empty(),
        }
    }
    fn set_column_rules(&mut self, col: usize, rules: Vec<Rule>) {
        let mut q = self.query.clone();
        q.rules
            .retain(|r| r.col != col && !(r.op == Op::Contains && r.value.is_empty()));
        q.rules.extend(rules);
        q.group = None;
        self.query = q;
        self.close_header();
        self.header.dialog = None;
        if self.query.rules.is_empty()
            && self.query.sort.is_none()
            && self.query.total.is_none()
        {
            self.restore = true;
        } else {
            self.apply = true;
        }
    }
    pub(super) fn clear_column(&mut self, col: usize) {
        self.set_column_rules(col, Vec::new());
    }
    fn sort_column(&mut self, col: usize, desc: bool) {
        let mut q = self.query.clone();
        q.rules
            .retain(|r| !(r.op == Op::Contains && r.value.is_empty()));
        q.sort = Some((col, desc));
        q.group = None;
        self.query = q;
        self.close_header();
        self.header.dialog = None;
        self.apply = true;
    }
    pub(super) fn busy(&self) -> bool {
        self.job.is_some()
    }
    pub(super) fn summary(&self) -> Option<String> {
        if let Some(job) = &self.job {
            let n = job.progress.rows.load(Relaxed);
            return Some(format!("筛选中    已读取 {n} 行"));
        }
        let r = self.result.as_ref()?;
        let q = self.applied.as_ref()?;
        let count = r.rows.len().saturating_sub(usize::from(q.header.is_some()));
        let mut info = format!("筛选   {count} / {} 行", r.scanned);
        for rule in q.rules.iter().take(4) {
            let detail = match rule.op {
                Op::AnyOf => format!("选 {} 项", rule.values.len()),
                Op::NotAnyOf => format!("排除 {} 项", rule.values.len()),
                _ => format!("{}{}", op_name(rule.op), truncate(&rule.value, 10)),
            };
            info.push_str(&format!("   {}: {detail}", column(rule.col)));
        }
        if q.rules.len() > 4 { info.push_str(&format!(" 等 {} 条条件", q.rules.len())); }
        if self.stale {
            info.push_str("      数据已修改，请重新应用");
            return Some(info);
        }
        if let Some(d) = &r.difference
            && d.numbers > 0
        {
            info.push_str(&format!(
                "      {} − {} 差额   {}   ({} 笔)",
                column(d.left),
                column(d.right),
                display_decimal(d.sum),
                d.numbers
            ));
        }
        if let Some(col) = q.total {
            info.push_str(&format!(
                "      {} 列合计   {}   ({} 笔)",
                column(col),
                display_decimal(r.sum),
                r.numbers
            ));
        }
        if r.cached {
            info.push_str("      含未重算公式");
        }
        Some(info)
    }
}
fn checklist(col: usize, picked: Picked, groups: &GroupState, previous: &[Rule]) -> Vec<Rule> {
    if picked.all && picked.set.is_empty() { return Vec::new(); }
    // The complement of a subset is not the complement of the whole sheet.
    let restricted = groups.key.as_ref().is_some_and(|k| !k.rules.is_empty());
    let exclusions = previous.iter().any(|r| r.col == col && matches!(r.op, Op::NotEqual | Op::NotAnyOf));
    let (op, mut values) = if picked.all && restricted && !exclusions {
        (Op::AnyOf, groups.items.iter().filter(|g| picked.checked(&g.value)).map(|g| g.value.clone()).collect::<Vec<_>>())
    } else {
        (if picked.all { Op::NotAnyOf } else { Op::AnyOf }, picked.set.into_iter().collect())
    };
    values.sort_unstable();
    vec![Rule { col, op, values, ..Default::default() }]
}
fn value_row(
    ui: &mut Pane,
    checked: bool,
    text: &str,
    count: usize,
    total: usize,
    width: f32,
) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(width, 27.), Interaction::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, 4, HOVER);
    }
    let b = ui.painter();
    let mark = Rect::from_center_size(r.left_center() + vec2(13., 0.), Delta::splat(15.));
    b.rect(
        mark,
        4,
        if checked { GREEN } else { WHITE },
        Stroke::new(1., if checked { GREEN } else { rgb(0xb7c4c8) }),
        StrokeKind::Inside,
    );
    if checked {
        b.add(Primitive::line(
            vec![
                mark.min + vec2(3.5, 7.5),
                mark.min + vec2(6.5, 10.5),
                mark.min + vec2(12., 4.5),
            ],
            Stroke::new(1.7, WHITE),
        ));
    }
    let info = if total > 0 {
        format!("({}, {:.1}%)", count, count as f64 * 100. / total as f64)
    } else {
        format!("({count})")
    };
    let info_layout = b.layout_no_wrap(info, font(12.), SUB);
    let info_x = r.right() - 8. - info_layout.size().x;
    b.paragraph(
        pos2(info_x, r.center().y - info_layout.size().y * 0.5),
        info_layout,
    );
    let clip = Rect::from_min_max(
        pos2(r.left() + 27., r.top()),
        pos2((info_x - 6.).max(r.left() + 30.), r.bottom()),
    );
    let brush = b.with_clip_rect(clip);
    let layout = brush.layout_no_wrap(text.to_owned(), font(13.), INK);
    brush.paragraph(
        pos2(r.left() + 27., r.center().y - layout.size().y * 0.5),
        layout,
    );
    resp.on_hover_cursor(Cursor::PointingHand).clicked()
}
fn pending_groups(v: &mut View) -> Option<GroupKey> {
    let groups = &mut v.grid.filter.groups;
    if groups.need_start {
        groups.key.clone()
    } else {
        None
    }
}
fn column_label(sh: &Sheet, header: Option<usize>, col: usize) -> String {
    let letter = column(col);
    let Some(r) = header.filter(|&r| sh.ready(r)) else {
        return letter.into();
    };
    let value = sh.input((r, col));
    if value.trim().is_empty() || sh.is_formula((r, col)) {
        letter.into()
    } else {
        format!(
            "{letter}  {}",
            truncate(value.trim(), 16).replace(['\r', '\n'], " ")
        )
    }
}
fn custom_rows(col: usize, rules: &[Rule]) -> [CustomRow; 2] {
    let mut rows = [
        CustomRow {
            op: Op::Contains,
            value: String::new(),
        },
        CustomRow {
            op: Op::Contains,
            value: String::new(),
        },
    ];
    let on: Vec<&Rule> = rules
        .iter()
        .filter(|r| r.col == col && !r.op.is_set() && !(r.op == Op::Contains && r.value.is_empty()))
        .collect();
    for (i, rule) in on.into_iter().take(2).enumerate() {
        rows[i] = CustomRow {
            op: rule.op,
            value: rule.value.clone(),
        };
    }
    rows
}
enum HeaderPick {
    Text(Op),
    Custom,
    Range,
}
fn date_choices(u: &mut Pane, groups: &mut GroupState) {
    if groups.dates.is_empty() { return; }
    u.horizontal(|u| {
        if u.button("全部日期").clicked() { groups.path.clear(); }
        for (depth, unit) in ["年", "月", "日"].into_iter().enumerate() {
            if depth > groups.path.len() { break; }
            let label = groups.path.get(depth).map_or_else(|| format!("选择{unit}"), |v| format!("{v}{unit}"));
            u.menu_button(label, |u| {
                let mut previous = None;
                for date in &groups.dates {
                    if !date.starts_with(&groups.path[..depth]) || previous == Some(date[depth]) { continue; }
                    previous = Some(date[depth]);
                    if u.button(format!("{}{unit}", date[depth])).clicked() {
                        groups.path.truncate(depth);
                        groups.path.push(date[depth]);
                        u.close();
                        break;
                    }
                }
            });
        }
    });
}

fn change_scope(groups: &GroupState, p: &mut Picked, checked: Option<bool>) {
    if !groups.scoped() {
        if let Some(all) = checked {
            p.all = all;
            p.set.clear();
        } else { p.all = !p.all; }
        return;
    }
    for &i in &groups.visible {
        let value = &groups.items[i].value;
        if checked != Some(p.checked(value)) { p.toggle(value); }
    }
}
pub(super) fn header_panel(hit: &Hit, anchor: Rect, v: &mut View, sh: &Sheet) {
    let Some(col) = v.grid.filter.header.open else {
        return;
    };
    let id = hit.id.with("value-panel");
    let exists = Popup::is_open(&hit.ctx, id);
    let fresh = std::mem::take(&mut v.grid.filter.header.fresh);
    let open = !exists && (hit.clicked() || fresh);
    if !exists && !open && !hit.is_pointer_button_down_on() {
        v.grid.filter.close_header();
        hit.ctx.request_repaint();
        return;
    }
    let position = pos2(anchor.left(), anchor.bottom() + 2.);
    let mode = v.sheet_headers.get(&sh.name).copied();
    let mut change = None;
    let mut specify = false;
    let f = &mut v.grid.filter;
    hit.flyout_panel(open, position, vec2(372., 540.), |u| {
        let width = 360.;
        u.set_width(width);
        f.groups.request(col, f.query.header, &f.query.rules);
        let ready = f.groups.ready();
        let mut sort = None;
        u.horizontal(|u| {
            u.spacing_mut().item_spacing.x = 4.;
            for (desc, name) in [(false, "升序"), (true, "降序")] {
                let active = f.query.sort == Some((col, desc));
                if u.add(Button::selectable(active, Caption::new(name).size(13.)).frame(false))
                    .clicked()
                {
                    sort = Some(desc);
                }
            }
            u.menu_button(Caption::new("表头设置").size(13.), |u| {
                for (choice, label) in [(None, "自动识别"), (Some(Some(0)), "第一行为表头"), (Some(None), "无表头")] {
                    if u.add(Button::selectable(mode == choice, label).frame(false)).clicked() {
                        change = Some(choice);
                        Popup::close_depth(u.ctx(), 1);
                    }
                }
                if u.button("指定表头行…").clicked() {
                    specify = true;
                    Popup::close_depth(u.ctx(), 1);
                }
            });
            let status = f.query.header.map_or_else(|| "无表头".to_owned(), |r| format!("第 {} 行", r + 1));
            let source = if mode.is_none() { "自动" } else { "手动" };
            u.label(Caption::new(format!("{source}：{status}")).size(12.).color(SUB));
        });
        if specify || change.is_some() { u.close(); return; }
        if let Some(desc) = sort {
            f.sort_column(col, desc);
            u.close();
            return;
        }
        let mut pick: Option<HeaderPick> = None;
        let mut clear = false;
        let mut clear_all = false;
        u.horizontal(|u| {
            u.spacing_mut().item_spacing.x = 6.;
            u.label(
                Caption::new("按内容")
                    .size(13.)
                    .font(heavy(13.))
                    .color(GREEN),
            );
            u.menu_button(Caption::new("文本筛选").size(13.), |u| {
                for op in [Op::Equal, Op::NotEqual, Op::Contains, Op::Excludes] {
                    if u.button(op_name(op)).clicked() {
                        pick = Some(HeaderPick::Text(op));
                        Popup::close_depth(u.ctx(), 1);
                    }
                }
                u.separator();
                if u.button("自定义筛选…").clicked() {
                    pick = Some(HeaderPick::Custom);
                    Popup::close_depth(u.ctx(), 1);
                }
            });
            if u.add(Button::new(Caption::new("清除全部条件").size(13.)).frame(false)).clicked() {
                clear_all = true;
            }
            if u.add(Button::new(Caption::new("清除筛选").size(13.)).frame(false))
                .clicked()
            {
                clear = true;
            }
        });
        if clear_all {
            f.query.rules.clear();
            f.query.sort = None;
            f.query.total = None;
            f.clear_column(col);
            u.close();
            return;
        }
        if clear {
            f.clear_column(col);
            u.close();
            return;
        }
        if let Some(pick) = pick {
            match pick {
                HeaderPick::Text(op) => {
                    let keep = match f.header.draft.as_ref().map(|d| &d.cond) {
                        Some(DraftCond::Text { op: cur, value }) if *cur == op => value.clone(),
                        _ => String::new(),
                    };
                    if let Some(d) = f.header.draft.as_mut() {
                        d.cond = DraftCond::Text { op, value: keep };
                    }
                    u.ctx().request_repaint();
                }
                HeaderPick::Custom | HeaderPick::Range => {
                    let rows = custom_rows(col, &f.query.rules);
                    f.header.dialog = Some(CustomFilter {
                        suggestions: Default::default(),
                        range: false,
                        col,
                        rows,
                        suggest: None,
                    });
                    f.close_header();
                    u.close();
                    return;
                }
            }
        }
        u.separator();
        let is_text = matches!(
            f.header.draft.as_ref().map(|d| &d.cond),
            Some(DraftCond::Text { .. })
        );
        if is_text {
            let (op, value) = match &f.header.draft.as_ref().unwrap().cond {
                DraftCond::Text { op, value } => (*op, value.clone()),
                _ => unreachable!(),
            };
            let mut text = value;
            let mut apply_text = false;
            let mut back = false;
            u.horizontal(|u| {
                u.spacing_mut().item_spacing.x = 6.;
                u.label(Caption::new(op_name(op)).size(13.).color(INK));
                let field = TextField::singleline(&mut text)
                    .id_salt(("hf-text", col))
                    .hint_text("输入内容")
                    .margin(Margin::symmetric(8, 5))
                    .desired_width(170.)
                    .min_size(vec2(170., 30.))
                    .vertical_align(Align::Center)
                    .show(u);
                if field.response.lost_focus() && u.input(|i| i.key_pressed(Key::Enter)) {
                    apply_text = true;
                }
                if action(u, None, "确定", true) {
                    apply_text = true;
                }
                if action(u, None, "返回", false) {
                    back = true;
                }
            });
            if let Some(d) = f.header.draft.as_mut() {
                if let DraftCond::Text { value, .. } = &mut d.cond {
                    *value = text.clone();
                }
            }
            if back {
                f.groups.counts = None;
                f.header.changed = true;
                if let Some(d) = f.header.draft.as_mut() {
                    d.cond = DraftCond::Values(Picked {
                        all: true,
                        set: HashSet::new(),
                    });
                }
            } else if apply_text {
                let rules = if op.needs_value() && text.trim().is_empty() {
                    Vec::new()
                } else {
                    vec![Rule {
                        col,
                        op,
                        value: text.clone(),
                        ..Default::default()
                    }]
                };
                f.set_column_rules(col, rules);
                u.close();
                return;
            }
        } else {
            let mut sort_toggle = None;
            u.horizontal(|u| {
                u.spacing_mut().item_spacing.x = 6.;
                TextField::singleline(&mut f.groups.search)
                    .id_salt(("hf-search", col))
                    .hint_text("同时含所有关键字，空格分隔")
                    .margin(Margin::symmetric(8, 5))
                    .desired_width(212.)
                    .min_size(vec2(212., 30.))
                    .vertical_align(Align::Center)
                    .show(u);
                for (sort, name) in [(GroupSort::Name, "名称↓"), (GroupSort::Count, "计数↓")] {
                    if u.add(
                        Button::selectable(f.groups.sort == sort, Caption::new(name).size(12.))
                            .frame(false),
                    )
                    .clicked()
                    {
                        sort_toggle = Some(sort);
                    }
                }
            });
            if let Some(sort) = sort_toggle {
                f.groups.sort = sort;
            }
        }
        if ready {
            f.groups.refresh();
            date_choices(u, &mut f.groups);
            f.groups.refresh();
        }
        let scoped = f.groups.scoped();
        let all_checked = match f.header.draft.as_ref().map(|d| &d.cond) {
            Some(DraftCond::Values(p)) if ready => !f.groups.visible.is_empty() && f.groups.counts(p).visible == f.groups.visible.len(),
            _ => false,
        };
        let mut check_all = all_checked;
        let mut toggle_all = false;
        let mut invert = false;
        let mut only_results = false;
        let mut more: Option<HeaderPick> = None;
        u.horizontal(|u| {
            u.spacing_mut().item_spacing.x = 6.;
            if u.checkbox(
                &mut check_all,
                Caption::new(if scoped { format!("全选结果 ({})", f.groups.visible.len()) } else { format!("全选 ({})", f.groups.items.len()) }).size(12.5),
            )
            .clicked()
            {
                toggle_all = true;
            }
            if scoped && u.add(Button::new(Caption::new("仅选结果").size(12.5)).frame(false)).clicked() {
                only_results = true;
            }
            if u.add(Button::new(Caption::new("反选").size(12.5)).frame(false))
                .clicked()
            {
                invert = true;
            }
            if u.add(
                Button::selectable(f.groups.duplicates, Caption::new("重复项").size(12.5))
                    .frame(false),
            )
            .clicked()
            {
                f.groups.duplicates = !f.groups.duplicates;
            }
            u.menu_button(Caption::new("更多").size(12.5), |u| {
                if !f.query.rules.is_empty() {
                    u.menu_button("当前全部条件", |u| {
                        for r in &f.query.rules {
                            let detail = match r.op {
                                Op::AnyOf => format!("选 {} 项", r.values.len()),
                                Op::NotAnyOf => format!("排除 {} 项", r.values.len()),
                                _ => format!("{}{}", op_name(r.op), truncate(&r.value, 24)),
                            };
                            u.label(format!("{}: {detail}", column(r.col)));
                        }
                    });
                }
                if u.button("数字区间…").clicked() {
                    more = Some(HeaderPick::Range);
                    Popup::close_depth(u.ctx(), 1);
                }
                if u.button("为空").clicked() {
                    more = Some(HeaderPick::Text(Op::Empty));
                    u.close();
                }
                if u.button("不为空").clicked() {
                    more = Some(HeaderPick::Text(Op::NonEmpty));
                    u.close();
                }
                if u.button("自定义筛选…").clicked() {
                    more = Some(HeaderPick::Custom);
                    Popup::close_depth(u.ctx(), 1);
                }
            });
        });
        if ready && !f.groups.visible.is_empty() && (toggle_all || invert || only_results)
            && let Some(d) = f.header.draft.as_mut() {
            if only_results || !matches!(d.cond, DraftCond::Values(_)) {
                d.cond = DraftCond::Values(Picked { all: false, set: HashSet::new() });
            }
            if let DraftCond::Values(p) = &mut d.cond {
                change_scope(&f.groups, p, if invert { None } else { Some(only_results || check_all) });
                f.header.changed = true;
                f.groups.counts = None;
            }
        }
        if let Some(pick) = more {
            match pick {
                HeaderPick::Text(op) if !op.needs_value() => {
                    f.set_column_rules(
                        col,
                        vec![Rule {
                            col,
                            op,
                            ..Default::default()
                        }],
                    );
                    u.close();
                    return;
                }
                HeaderPick::Custom | HeaderPick::Range => {
                    let range = matches!(pick, HeaderPick::Range);
                    let rows = if range {
                        [Op::AtLeast, Op::AtMost].map(|op| CustomRow {
                            op, value: f.query.rules.iter().find(|r| r.col == col && r.op == op)
                                .map(|r| r.value.clone()).unwrap_or_default(),
                        })
                    } else { custom_rows(col, &f.query.rules) };
                    f.header.dialog = Some(CustomFilter {
                        range,
                        suggestions: Default::default(),
                        col,
                        rows,
                        suggest: None,
                    });
                    f.close_header();
                    u.close();
                    return;
                }
                _ => {}
            }
        }
        if !ready {
            let n = f
                .groups
                .job
                .as_ref()
                .map_or(0, |j| j.progress.rows.load(Relaxed));
            u.add_space(4.);
            u.label(Caption::new(format!("正在统计… 已读取 {n} 行")).size(13.).color(SUB));
            u.ctx().request_repaint_after(Duration::from_millis(60));
        } else {
            f.groups.refresh();
            let count = f.groups.visible.len();
            if count == 0 {
                u.add_space(4.);
                u.label(Caption::new("没有匹配的值").size(13.).color(SUB));
            } else {
                let mut clicked = None;
                {
                    let groups = &f.groups;
                    let draft = f.header.draft.as_ref().unwrap();
                    Scroller::vertical()
                        .id_salt(("hf-values", col))
                        .max_height(260.)
                        .show_rows(u, 27., count, |u, range| {
                            for pos in range {
                                let gi = groups.visible[pos];
                                let item = &groups.items[gi];
                                let checked = match &draft.cond {
                                    DraftCond::Values(p) => p.checked(&item.value),
                                    _ => false,
                                };
                                let text = if item.value.is_empty() {
                                    "(空白)"
                                } else {
                                    item.value.as_str()
                                };
                                u.horizontal(|u| {
                                    u.spacing_mut().item_spacing.x = 2.;
                                    if value_row(u, checked, text, item.count, groups.total, width - 70.) {
                                        clicked = Some((pos, false));
                                    }
                                    if u.add(Button::new(Caption::new("仅选此项").size(12.).color(GREEN)).frame(false)).clicked() {
                                        clicked = Some((pos, true));
                                    }
                                });
                            }
                        });
                }
                if let Some((pos, only)) = clicked {
                    let gi = f.groups.visible[pos];
                    let value = f.groups.items[gi].value.clone();
                    f.header.changed = true;
                    f.groups.counts = None;
                    if let Some(d) = f.header.draft.as_mut() {
                        match &mut d.cond {
                            DraftCond::Values(p) if !only => p.toggle(&value),
                            other => {
                                *other = DraftCond::Values(Picked {
                                    all: false,
                                    set: [value].into(),
                                })
                            }
                        }
                    }
                }
            }
        }
        let (summary, can_confirm) = match f.header.draft.as_ref().map(|d| &d.cond) {
            Some(DraftCond::Values(_)) if !f.header.changed && f.query.rules.iter().filter(|r| r.col == col).nth(1).is_some() => {
                ("保留当前组合条件".into(), true)
            }
            Some(DraftCond::Values(p)) if ready => {
                let counts = f.groups.counts(p);
                (p.summary(f.groups.items.len(), counts.checked), true)
            }
            Some(DraftCond::Values(_)) => (String::new(), false),
            Some(DraftCond::Text { op, value }) => (
                if op.needs_value() {
                    format!("{} \"{}\"", op_name(*op), truncate(value, 20))
                } else {
                    op_name(*op).into()
                },
                !op.needs_value() || !value.trim().is_empty(),
            ),
            None => (String::new(), false),
        };
        u.separator();
        let mut confirm = false;
        let mut cancel = false;
        u.horizontal(|u| {
            u.label(Caption::new(summary).size(12.5).color(SUB));
            if let Some(counts) = f.groups.counts && ready && !is_text
                && (f.header.changed || f.query.rules.iter().filter(|r| r.col == col).nth(1).is_none()) {
                u.label(Caption::new(format!("匹配 {} 行", counts.rows)).size(12.).color(GREEN));
            }
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                if can_confirm && action(u, None, "确定", true) {
                    confirm = true;
                }
                if action(u, None, "取消", false) {
                    cancel = true;
                }
            });
        });
        if cancel {
            f.close_header();
            u.close();
            return;
        }
        if confirm {
            if let Some(draft) = f.header.draft.take() {
                match draft.cond {
                    DraftCond::Values(picked) => {
                        if f.header.changed {
                            f.set_column_rules(col, checklist(col, picked, &f.groups, &f.query.rules));
                        } else {
                            f.close_header();
                        }
                    }
                    DraftCond::Text { op, value } => {
                        let rules = if op.needs_value() && value.trim().is_empty() {
                            Vec::new()
                        } else {
                            vec![Rule {
                                col,
                                op,
                                value,
                                ..Default::default()
                            }]
                        };
                        f.set_column_rules(col, rules);
                    }
                }
            }
            u.close();
        }
    });
    if let Some(choice) = change {
        change_header(v, sh, choice);
        hit.ctx.request_repaint();
    } else if specify {
        f.close_header();
        f.header.row_input = Some(String::new());
        hit.ctx.request_repaint();
    }
}

fn row_dialog(ui: &mut Pane, v: &mut View, sh: &Sheet) {
    let Some(mut input) = v.grid.filter.header.row_input.take() else { return; };
    let mut confirm = None;
    let mut cancel = false;
    let last = sh.view_extent().0 + 1;
    let result = Modal::new(Id::new("filter-header-row"))
        .backdrop_color(Ink::from_black_alpha(55))
        .frame(Frame::new().fill(WHITE).corner_radius(13).inner_margin(20))
        .show(ui.ctx(), |u| {
            u.set_width(320.);
            u.label(Caption::new("指定表头行").font(heavy(16.)));
            u.label(format!("原表行号（1–{last}），此行之前的内容不参与筛选"));
            let field = TextField::singleline(&mut input).id_salt("header-row-number")
                .hint_text("输入行号").desired_width(200.).show(u);
            let row = input.trim().parse::<usize>().ok().filter(|r| (1..=last).contains(r));
            if !input.is_empty() && row.is_none() { u.label("行号超出范围或格式错误"); }
            u.horizontal(|u| {
                if action(u, None, "取消", false) { cancel = true; }
                if action(u, None, "确定", true) || (field.response.lost_focus() && u.input(|i| i.key_pressed(Key::Enter))) {
                    confirm = row;
                }
            });
        });
    if cancel || result.should_close() {
        ui.ctx().memory_mut(|m| m.stop_text_input());
    } else if let Some(row) = confirm {
        ui.ctx().memory_mut(|m| m.stop_text_input());
        change_header(v, sh, Some(Some(row - 1)));
    } else {
        v.grid.filter.header.row_input = Some(input);
    }
}

fn custom_dialog(ui: &mut Pane, book: &Book, v: &mut View) {
    let index = v.index;
    let sh = &book.sheets[index];
    let f = &mut v.grid.filter;
    let Some(mut dialog) = f.header.dialog.take() else {
        return;
    };
    let col = dialog.col;
    let header = f.query.header;
    f.groups.request(col, header, &f.query.rules);
    let groups = &f.groups;
    let mut cancel = false;
    let mut apply = false;
    let result = Modal::new(Id::new("custom-filter"))
        .backdrop_color(Ink::from_black_alpha(55))
        .frame(Frame::new().fill(WHITE).corner_radius(13).inner_margin(20))
        .show(ui.ctx(), |u| {
            let width = 440.;
            u.set_width(width);
            u.spacing_mut().item_spacing = vec2(9., 8.);
            u.horizontal(|u| {
                u.label(Caption::new(if dialog.range { "数字区间" } else { "自定义筛选" }).font(heavy(16.)).color(INK));
                u.with_layout(Layout::right_to_left(Align::Center), |u| {
                    if tool(u, Icon::Close, "取消") {
                        cancel = true;
                    }
                });
            });
            u.label(
                Caption::new(format!("显示行：{}", column_label(sh, header, col))).size(13.).color(SUB),
            );
            for i in 0..2 {
                if i == 1 {
                    u.label(Caption::new("并且").size(12.5).color(SUB));
                }
                let mut op = dialog.rows[i].op;
                let mut value = dialog.rows[i].value.clone();
                let mut open_now = false;
                u.horizontal(|u| {
                    u.spacing_mut().item_spacing.x = 8.;
                    if dialog.range {
                        u.label(if i == 0 { "最小值（含）" } else { "最大值（含）" });
                    } else {
                    Choice::from_id_salt(("cf-op", i))
                        .selected_text(op_name(op))
                        .width(132.)
                        .height(320.)
                        .show_ui(u, |u| {
                            for op2 in [
                                Op::Contains,
                                Op::Excludes,
                                Op::Equal,
                                Op::NotEqual,
                                Op::Greater,
                                Op::AtLeast,
                                Op::Less,
                                Op::AtMost,
                                Op::Empty,
                                Op::NonEmpty,
                                Op::Duplicate,
                            ] {
                                u.selectable_value(&mut op, op2, op_name(op2));
                            }
                        });
                    }
                    if op.needs_value() {
                        let field = TextField::singleline(&mut value)
                            .id_salt(("cf-value", i))
                            .hint_text(if dialog.range { "留空表示不限" } else { "输入条件" })
                            .margin(Margin::symmetric(8, 5))
                            .desired_width(210.)
                            .min_size(vec2(210., 30.))
                            .vertical_align(Align::Center)
                            .show(u);
                        menus::text(&field, &value);
                        let hit = field.response;
                        let arrow = Rect::from_center_size(
                            pos2(hit.rect.right() - 14., hit.rect.center().y),
                            vec2(24., hit.rect.height()),
                        );
                        let arrow_hit = u
                            .interact(
                                arrow,
                                u.id().with(("cf-arrow", i)),
                                Interaction::click(),
                            )
                            .on_hover_cursor(Cursor::PointingHand);
                        let pt = arrow.center();
                        u.painter().add(Primitive::line(
                            vec![
                                pt - vec2(4., 1.),
                                pt + vec2(0., 3.),
                                pt + vec2(4., -1.),
                            ],
                            Stroke::new(1.3, rgb(0x637377)),
                        ));
                        if arrow_hit.clicked() {
                            if dialog.suggest == Some(i) {
                                dialog.suggest = None;
                            } else {
                                dialog.suggest = Some(i);
                                open_now = true;
                            }
                        }
                        if dialog.suggest == Some(i) {
                            let sid = arrow_hit.id.with("value-panel");
                            let exists = Popup::is_open(u.ctx(), sid);
                            if !exists && !open_now && !arrow_hit.is_pointer_button_down_on() {
                                dialog.suggest = None;
                            } else {
                                let pos = pos2(hit.rect.left(), hit.rect.bottom() + 3.);
                                let mut picked_value: Option<String> = None;
                                arrow_hit.flyout_panel(
                                    open_now,
                                    pos,
                                    vec2(280., 250.),
                                    |u| {
                                        u.set_width(270.);
                                        if !groups.ready() {
                                            let n = groups.job.as_ref().map_or(0, |j| {
                                                j.progress.rows.load(Relaxed)
                                            });
                                            u.label(
                                                Caption::new(format!(
                                                    "正在统计… 已读取 {n} 行"
                                                ))
                                                .size(13.)
                                                .color(SUB),
                                            );
                                            u.ctx().request_repaint_after(
                                                Duration::from_millis(60),
                                            );
                                            return;
                                        }
                                        let matched = dialog.suggestions.update(&groups.items, groups.generation, &value);
                                        if matched.is_empty() {
                                            u.label(
                                                Caption::new("没有匹配的值")
                                                    .size(13.)
                                                    .color(SUB),
                                            );
                                            return;
                                        }
                                        let count = matched.len();
                                        Scroller::vertical()
                                            .id_salt(("cf-suggest", i))
                                            .max_height(210.)
                                            .show_rows(u, 27., count, |u, range| {
                                                for pos in range {
                                                    let g = &groups.items[matched[pos]];
                                                    let text = if g.value.is_empty() {
                                                        "(空白)"
                                                    } else {
                                                        g.value.as_str()
                                                    };
                                                    if value_row(
                                                        u,
                                                        value == g.value,
                                                        text,
                                                        g.count,
                                                        groups.total,
                                                        270.,
                                                    ) {
                                                        picked_value = Some(g.value.clone());
                                                    }
                                                }
                                            });
                                    },
                                );
                                if let Some(picked) = picked_value {
                                    value = picked;
                                    dialog.suggest = None;
                                }
                            }
                        }
                    } else {
                        u.label(Caption::new("无需输入").size(13.).color(SUB));
                    }
                });
                dialog.rows[i] = CustomRow { op, value };
            }
            let invalid = dialog.range && !valid_range(&dialog.rows);
            if invalid {
                u.label("请输入有效数字，且最小值不能大于最大值");
                apply = false;
            }
            u.add_space(2.);
            u.horizontal(|u| {
                u.with_layout(Layout::right_to_left(Align::Center), |u| {
                    if !invalid && action(u, None, "确定", true) {
                        apply = true;
                    }
                    if action(u, None, "取消", false) {
                        cancel = true;
                    }
                });
            });
        });
    if cancel || result.should_close() {
        ui.ctx().memory_mut(|m| m.stop_text_input());
    } else if apply {
        let mut rules = Vec::new();
        for row in &dialog.rows {
            if row.op.needs_value() && row.value.trim().is_empty() {
                continue;
            }
            rules.push(Rule {
                col,
                op: row.op,
                value: if dialog.range { row.value.trim().to_owned() } else { row.value.clone() },
                ..Default::default()
            });
        }
        f.set_column_rules(col, rules);
        ui.ctx().memory_mut(|m| m.stop_text_input());
    } else {
        f.header.dialog = Some(dialog);
    }
    ui.ctx().request_repaint();
}

fn valid_range(rows: &[CustomRow; 2]) -> bool {
    let parse = |i: usize, default: f64| {
        let text = rows[i].value.trim();
        if text.is_empty() { Some(default) } else { text.parse::<f64>().ok().filter(|v| v.is_finite()) }
    };
    parse(0, f64::NEG_INFINITY).zip(parse(1, f64::INFINITY)).is_some_and(|(lo, hi)| lo <= hi)
}

#[cfg(test)]
mod filter_regressions {
    use super::*;

    #[test]
    fn filter_keeps_selected_cities_when_province_is_cleared() -> Result<()> {
        use qingban::{Body, Kind};
        let csv = "省,市\n广东,广州\n广东,深圳\n广东,佛山\n北京,北京\n上海,上海";
        let Body::Sheet(b) = Body::read(Kind::Csv, csv.as_bytes().to_vec())? else { panic!() };
        let mut q = Query { header: Some(0), group: Some(1), stats_only: true,
            rules: vec![Rule { col: 0, op: Op::Equal, value: "广东".into(), ..Default::default() }], ..Default::default() };
        let mut g = GroupState::default();
        g.request(1, q.header, &q.rules);
        g.items = b.project(0, &q, &Progress::default())?.groups.items;
        let picked = Picked { all: true, set: ["佛山".to_owned()].into() };
        q.rules = checklist(1, picked.clone(), &g, &[]);
        q.group = None;
        q.stats_only = false;
        assert_eq!(b.project(0, &q, &Progress::default())?.rows.as_slice(), [0, 1, 2]);
        let previous = Rule { col: 1, op: Op::NotAnyOf, values: vec!["北京".into()], ..Default::default() };
        let mut negative = Picked::from_rule(&previous);
        negative.toggle("佛山");
        q.rules = checklist(1, negative, &g, &[previous]);
        assert_eq!(b.project(0, &q, &Progress::default())?.rows.as_slice(), [0, 1, 2, 5]);
        let positive = Picked { all: false, set: ["广州".into(), "深圳".into()].into() };
        q.rules = checklist(1, positive, &g, &[]);
        assert_eq!(b.project(0, &q, &Progress::default())?.rows.as_slice(), [0, 1, 2]);
        Ok(())
    }

    #[test]
    fn filter_scope_preserves_unrelated_checks_and_counts() {
        let mut g = GroupState::default();
        g.items = [("2024-02-29", 3), ("2024-03-01", 2), ("2025/01/01", 1)]
            .map(|(s, count)| Group { value: s.into(), count }).into();
        g.generation = 1;
        g.path = vec![2024];
        g.refresh();
        assert_eq!(g.visible.len(), 2);
        let mut p = Picked { all: true, set: HashSet::new() };
        change_scope(&g, &mut p, Some(false));
        assert_eq!(g.counts(&p).rows, 1);
        g.path.push(2);
        g.refresh();
        assert_eq!(g.visible.len(), 1);
        change_scope(&g, &mut p, None);
        g.path.clear();
        g.search = "2024".into();
        g.refresh();
        assert_eq!(g.counts(&p).rows, 4);
        g.search.push_str(" 03");
        g.refresh();
        assert_eq!(g.visible.len(), 1);
        assert_eq!(g.counts(&p).visible, 0);
        assert_eq!(calendar("2025-02-29"), None);
        assert_eq!(calendar("2024年2月29日"), Some([2024,2,29]));
        assert_eq!(calendar("2026-12-20 12:00"), Some([2026,12,20]));
    }

    #[test]
    fn filter_range_checks_numbers_and_order() {
        let valid = |a: &str, b: &str| valid_range(&[
            CustomRow { op: Op::AtLeast, value: a.into() },
            CustomRow { op: Op::AtMost, value: b.into() },
        ]);
        assert!(valid("", "2") && valid("-3", "-3") && valid("1.5", ""));
        assert!(!valid("4", "1") && !valid("NaN", "") && !valid("", "inf"));
    }
}

fn refresh_columns(f: &mut Filter, sh: &Sheet, ctx: &CanvasContext) -> Result<()> {
    if !f.enabled {
        return Ok(());
    }
    // A lazy sheet can grow beyond its declared width as more rows load.
    if let Some(cols) = &f.columns {
        if sh.view_extent().1 < cols.len() {
            return Ok(());
        }
        f.columns = None;
    }
    if let Some(scan) = &f.scan {
        match scan.result.try_recv() {
            Ok(result) => {
                f.scan = None;
                f.columns = Some(Arc::new(result?));
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(e) => return Err(e.into()),
        }
        return Ok(());
    }
    let (last, right) = sh.view_extent();
    let progress = Arc::new(Progress::default());
    if sh.complete() && (last + 1).saturating_mul(right + 1) <= 4096 {
        f.columns = Some(Arc::new(sh.populated_columns(&progress.stop)?));
    } else {
        let source = sh.clone();
        let stop = progress.clone();
        let wake = ctx.waker();
        let (tx, result) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("sheet-filter-columns".into())
            .spawn(move || {
                let _ = tx.send(source.populated_columns(&stop.stop));
                wake.request_repaint();
            })?;
        f.scan = Some(ColumnScan { progress, result });
    }
    Ok(())
}

pub(super) fn refresh(ui: &mut Pane, book: &Book, v: &mut View) {
    row_dialog(ui, v, &book.sheets[v.index]);
    if v.grid.filter.header.open.is_none() && v.grid.filter.header.dialog.is_none()
        && v.grid.filter.groups.key.is_some() {
        v.grid.filter.groups.park();
    }
    v.grid.filter.warm(book, v.index, ui.ctx());
    if let Err(e) = refresh_columns(&mut v.grid.filter, &book.sheets[v.index], ui.ctx()) {
        v.grid.filter.enabled = false;
        v.grid.filter.scan = None;
        v.message(format!("无法识别非空列：{e:#}"));
    }
    poll(ui, v);
    poll_groups(ui, v);
    if let Some(key) = pending_groups(v) {
        if let Err(e) = v.grid.start_groups(book, v.index, key, ui.ctx()) {
            v.message(e.to_string());
        }
    }
    if std::mem::take(&mut v.grid.filter.restore) {
        let columns = v.grid.filter.columns.take();
        let enabled = v.grid.filter.enabled;
        let header = v.grid.filter.query.header;
        restore(v);
        v.grid.filter.enabled = enabled;
        v.grid.filter.columns = columns;
        v.grid.filter.query.header = header;
    } else if std::mem::take(&mut v.grid.filter.apply)
        && let Err(e) = v.grid.start(book, v.index, ui.ctx())
    {
        v.message(e.to_string());
    }
    if v.grid.filter.header.dialog.is_some() {
        custom_dialog(ui, book, v);
    }
}
