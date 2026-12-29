use super::*;
mod order;
mod values;
pub(super) use order::open as sort_options;
use qingban::office::sheet::query::{Op, Progress, Projection, Query, Rule};
use std::{
    sync::{Arc, atomic::Ordering::Relaxed},
    thread::JoinHandle,
};
pub(super) use values::{for_column as pick_values, poll as poll_values};

struct Job {
    progress: Arc<Progress>,
    handle: Option<JoinHandle<Result<Projection>>>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.progress.stop.store(true, Relaxed);
    }
}
#[derive(Default)]
pub(super) struct Filter {
    pub frozen: Option<Coord>,
    pub open: bool,
    sort_first: bool,
    pub query: Query,
    pub result: Option<Projection>,
    pub stale: bool,
    applied: Option<Query>,
    job: Option<Job>,
    picker: Option<Box<values::Picker>>,
}
impl GridState {
    pub(in crate::editor) fn projected(&self) -> bool {
        self.filter.result.is_some()
    }
    pub(in crate::editor) fn rows(&self) -> Option<Arc<Vec<usize>>> {
        self.filter.result.as_ref().map(|r| r.rows.clone())
    }
    pub(in crate::editor) fn empty_projection(&self) -> bool {
        self.filter
            .result
            .as_ref()
            .is_some_and(|r| r.rows.is_empty())
    }
    pub(in crate::editor) fn projected_header(&self) -> bool {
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
    pub(in crate::editor) fn mark_changed(&mut self) {
        self.measured = Default::default();
        self.invalidate_formulas();
        self.filter.job = None;
        self.filter.stale = self.projected();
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
        let progress = Arc::new(Progress::default());
        let stop = progress.clone();
        let source = book.clone();
        let wake = ctx.waker();
        let handle = std::thread::Builder::new()
            .name("sheet-query".into())
            .spawn(move || {
                let result = source.project(i, &q, &stop);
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
    fn prepare_query(&mut self, sh: &Sheet, col: usize) {
        let f = &mut self.filter;
        f.begin_draft();
        if f.query.rules.is_empty() {
            f.query.header = Some(suggest_header(sh));
            f.query.rules.push(Rule {
                col,
                ..Default::default()
            });
        }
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
    let opened = v.grid.filter.open;
    if compact(ui, Some(Icon::Filter), "筛选", opened || filtered) {
        if !opened && !v.grid.filter.busy() {
            v.grid.prepare_query(&book.sheets[v.index], current);
        }
        v.grid.filter.open = !opened;
        v.grid.filter.sort_first = false;
        v.jump = true;
    }
    if filtered && compact(ui, None, "恢复原表", false) {
        restore(v);
    }
    if v.grid.filter.job.is_some() && compact(ui, None, "取消筛选", false) {
        v.grid.filter.job = None;
    }
    ui.add_space(5.);
    edit::dropdown(ui, "数据", |u| {
        super::validation::menu(u, v, &mut book.sheets[v.index]);
        super::clean::menu(u, v, &book.sheets[v.index]);
        u.separator();
        super::pivot::menu(u, v, book);
        super::reconcile::menu(u, v, book);
        super::combine::menu(u, v, book);
        if u.button("两列对账…")
            .on_hover_text("列出两列不相等的记录，合计数值差额")
            .clicked()
        {
            for_column(v, &book.sheets[v.index], current, true);
            u.close();
        }
        for (label, desc) in [("当前列升序", false), ("当前列降序", true)] {
            if u.button(label).clicked() {
                sort(v, book, current, desc, u.ctx());
                u.close();
            }
        }
        order::menu(u, v, book, current);
        let allowed = can_shift(v) && !v.grid.multiple();
        u.add_enabled_ui(allowed, |u| {
            u.menu_button("插入或删除行列", |u| {
                let axis = v.grid.header_selection.unwrap_or(context::Target::Cell);
                let range = if axis == context::Target::Cell {
                    (v.grid.at, v.grid.at)
                } else {
                    v.grid.region()
                };
                if let Some(action) = context::shift_menu(u, axis, range)
                    && let Err(e) = prepare::structure(v, book, action, range)
                {
                    v.message(e.to_string());
                }
            })
        })
        .inner
        .response
        .on_disabled_hover_text(if v.grid.multiple() {
            "请先选择一个连续区域"
        } else {
            "请先完成当前操作并恢复原表顺序"
        });
        if v.grid.empty_projection() {
            return;
        }
        let sh = &mut book.sheets[v.index];
        if let Some(change) = sizing::menu(
            u,
            sh,
            v.grid.region(),
            !v.grid.projected() && !v.grid.multiple(),
        ) {
            sizing::apply(v, sh, change);
        }
        if let Some(frozen) = panes::choices(u, v.grid.panes(sh), v.grid.at) {
            panes::freeze(v, sh, frozen);
        }
        let lines = v.grid.grid_lines.unwrap_or_else(|| sh.show_grid_lines());
        if u.selectable_label(lines, "显示网格线")
            .on_hover_text("不影响单元格边框和打印网格线")
            .clicked()
        {
            panes::lines(v, sh, !lines);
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
            "导出筛选结果 XLSX…"
        } else {
            "导出当前表 XLSX…"
        })
        .on_hover_text("仅导出可见行列中的值，按当前顺序排列，公式转为结果")
        .clicked()
        {
            *cmd = Command::ExportValues { selection: false };
            u.close();
        }
        if u.add_enabled(!v.grid.multiple(), Button::new("导出选区 XLSX…"))
            .on_hover_text("仅导出一个连续选区的可见值")
            .on_disabled_hover_text("请选择一个连续选区")
            .clicked()
        {
            *cmd = Command::ExportValues { selection: true };
            u.close();
        }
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
pub(super) fn can_shift(v: &View) -> bool {
    !v.grid.projected()
        && v.grid.filter.job.is_none()
        && v.grid.replacing.is_none()
        && !v.grid.preparing()
}

pub(super) fn for_column(v: &mut View, sh: &Sheet, col: usize, compare: bool) {
    v.grid.filter.job = None;
    v.grid.prepare_query(sh, col);
    v.grid.filter.open = true;
    v.grid.filter.sort_first = false;
    let q = &mut v.grid.filter.query;
    if let Some(slot) = q
        .rules
        .iter()
        .position(|r| r.col == col && (!compare || matches!(r.op, Op::Different(_))))
    {
        q.rules.swap(0, slot);
    } else {
        if let Some(blank) = q
            .rules
            .iter()
            .position(|r| r.op == Op::Contains && r.value.is_empty())
        {
            q.rules.remove(blank);
        }
        if q.rules.len() < 4 {
            q.rules.insert(
                0,
                Rule {
                    col,
                    op: if compare {
                        Op::Different(adjacent(col))
                    } else {
                        Op::Contains
                    },
                    ..Default::default()
                },
            );
        } else {
            v.message("已有四个筛选条件，请先移除一个");
        }
    }
    v.jump = true;
}

pub(super) fn sort(v: &mut View, book: &Book, col: usize, desc: bool, ctx: &CanvasContext) {
    v.grid.prepare_query(&book.sheets[v.index], col);
    v.grid.filter.query.sort = vec![(col, desc)];
    apply(v, book, ctx);
}

fn apply(v: &mut View, book: &Book, ctx: &CanvasContext) {
    let q = &v.grid.filter.query;
    // Selecting a header by itself is useful for a report with a preamble.
    // Restore the source view only when clearing an existing projection.
    if v.grid
        .filter
        .applied
        .as_ref()
        .is_some_and(|prev| prev.header == q.header)
        && q.sort.is_empty()
        && q.total.is_none()
        && q.rules
            .iter()
            .all(|r| r.op == Op::Contains && r.value.is_empty())
    {
        restore(v);
    } else if let Err(e) = v.grid.start(book, v.index, ctx) {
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
    };
    let mut q = if let Some(q) = &v.grid.filter.applied {
        q.clone()
    } else {
        let header = if v.grid.filter.query.rules.is_empty() {
            Some(suggest_header(&book.sheets[v.index]))
        } else {
            v.grid.filter.query.header
        };
        Query {
            header: header.filter(|&h| h < real.0),
            ..Default::default()
        }
    };
    if let Some(old) = q
        .rules
        .iter_mut()
        .find(|r| r.col == at.1 || (r.op == Op::Contains && r.value.is_empty()))
    {
        *old = rule;
    } else if q.rules.len() < 4 {
        q.rules.push(rule);
    } else {
        v.message("已有四个筛选条件，请先移除一个");
        v.grid.filter.open = true;
        return;
    }
    v.grid.filter.query = q;
    apply(v, book, ctx);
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
        OneOf => "只保留所选",
        Except => "排除所选",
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
            v.grid.filter.frozen = None;
            v.grid.filter.stale = false;
            v.grid.filter.open = false;
            v.grid.filter.applied = Some(v.grid.filter.query.clone());
            v.grid.viewport = Default::default();
            v.grid.select((0, v.grid.at.1));
            v.jump = true;
        }
    }
    ui.ctx().request_repaint();
}
// Keep the grid at its normal height. All filter options live in this
// inspector, and only an active filter indicator remains once it is applied.
pub(super) fn suggest_header(sh: &Sheet) -> usize {
    let (bottom, right) = sh.view_extent();
    for r in 0..=bottom.min(15) {
        if !sh.ready(r) {
            break;
        }
        let mut filled = 0;
        let mut words = 0;
        for c in 0..=right.min(23) {
            let s = sh.input((r, c));
            if s.trim().is_empty() {
                continue;
            }
            filled += 1;
            if !s.starts_with('=') && s.parse::<f64>().is_err() {
                words += 1;
            }
        }
        if filled >= 2 {
            return if words >= 2 { r } else { 0 };
        }
    }
    0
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
    v.grid.clear_projection();
    v.jump = true;
}

impl Filter {
    fn begin_draft(&mut self) {
        if !self.open
            && let Some(applied) = &self.applied
        {
            self.query.clone_from(applied);
        }
    }
    pub(super) fn choosing(&self) -> bool {
        self.picker.is_some()
    }
    // Draw the *applied* view, never a draft in the side panel. Keep the
    // divider and multiselection tags reachable even on narrow columns.
    pub(super) fn header(
        &self,
        ui: &Pane,
        p: &Brush,
        r: Rect,
        bounds: Rect,
        col: usize,
        compact: bool,
    ) -> bool {
        let Some(q) = &self.applied else { return false };
        let active = q
            .rules
            .iter()
            .find(|rule| rule.col == col && !(rule.op == Op::Contains && rule.value.is_empty()));
        let priority = q.sort.iter().position(|s| s.0 == col);
        let (icon, hint) = if let Some(rule) = active {
            let title = match rule.op {
                Op::OneOf | Op::Except => "修改勾选值",
                _ => "查看筛选条件",
            };
            (Icon::Filter, title)
        } else if let Some(slot) = priority {
            if q.sort[slot].1 {
                (Icon::Down, "降序排列 · 查看排序")
            } else {
                (Icon::Up, "升序排列 · 查看排序")
            }
        } else {
            return false;
        };
        if compact || r.width() < 80. {
            p.rect_filled(Rect::from_min_size(r.min, vec2(r.width(), 2.)), 0, GREEN);
            return false;
        }
        let center = r.right_center() - vec2(17., 0.);
        let hitbox = Rect::from_center_size(center, vec2(24., r.height())).intersect(bounds);
        if !hitbox.is_positive() {
            return false;
        }
        let hit = ui.interact(
            hitbox,
            ui.id().with(("filter-mark", col)),
            Interaction::click(),
        );
        if hit.hovered() {
            p.rect_filled(Rect::from_center_size(center, Delta::splat(21.)), 4, MINT);
            let hint = if let Some(index) = priority
                && q.sort.len() > 1
            {
                format!("{hint} · 第 {} 优先级", index + 1)
            } else {
                hint.to_owned()
            };
            hit.on_hover_cursor(Cursor::PointingHand)
                .on_hover_text(hint);
        }
        on_center(p, icon, center, 15., GREEN);
        hit.clicked()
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
        if q.sort.len() > 1 {
            info.push_str(&format!("    {} 列排序", q.sort.len()));
        }
        if self.stale {
            info.push_str("      数据已修改，请重新应用");
            return Some(info);
        }
        if r.unavailable > 0 || r.cached {
            if r.unavailable > 0 {
                info.push_str(&format!("    {} 个公式未算出或报错", r.unavailable));
            }
            if r.cached {
                info.push_str("    含未重算的缓存值");
            }
            if q.total.is_some() || r.difference.is_some() {
                info.push_str("，暂不显示合计或差额");
            }
            return Some(info);
        }
        if let Some(d) = &r.difference
            && d.numbers > 0
        {
            info.push_str(&format!(
                "      {} − {} 差额   {}   ({} 笔)",
                column(d.left),
                column(d.right),
                decimal(d.sum),
                d.numbers
            ));
        }
        if let Some(col) = q.total {
            info.push_str(&format!(
                "      {} 列合计   {}   ({} 笔)",
                column(col),
                decimal(r.sum),
                r.numbers
            ));
        }
        Some(info)
    }
}

pub(super) fn edit_header(v: &mut View, col: usize, ctx: &CanvasContext) {
    let f = &v.grid.filter;
    if f.busy() || v.grid.preparing() || v.grid.original.is_some() {
        return;
    }
    let q = if f.open {
        Some(&f.query)
    } else {
        f.applied.as_ref()
    };
    if let Some(q) = q
        && let Some(slot) = q
            .rules
            .iter()
            .position(|r| r.col == col && matches!(r.op, Op::OneOf | Op::Except))
    {
        values::open(v, q.clone(), slot, ctx);
    } else {
        let sort_first = q.is_some_and(|q| q.sort.iter().any(|s| s.0 == col));
        let f = &mut v.grid.filter;
        f.begin_draft();
        f.sort_first = sort_first;
        f.open = true;
        ctx.request_repaint();
    }
}

fn heading(ui: &mut Pane, s: &str) {
    ui.label(Caption::new(s).font(heavy(13.5)).color(INK));
}
fn rule_line(ui: &mut Pane) {
    ui.add_space(5.);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.), Interaction::hover());
    line(ui.painter(), r.left_center(), r.right_center(), LINE);
    ui.add_space(5.);
}
fn select_header(ui: &mut Pane, sh: &Sheet, row: usize, header: &mut Option<usize>) {
    ui.horizontal(|u| {
        u.label(Caption::new("表头行").color(SUB).size(13.));
        u.with_layout(Layout::right_to_left(Align::Center), |u| {
            let label = header.map_or_else(|| "无表头".to_owned(), |r| format!("第 {} 行", r + 1));
            Choice::from_id_salt("header")
                .selected_text(label)
                .width(121.)
                .height(220.)
                .show_ui(u, |u| {
                    u.selectable_value(header, None, "无表头");
                    let last = sh.view_extent().0;
                    if row > 9 && row <= last {
                        u.selectable_value(header, Some(row), format!("当前行  {}", row + 1));
                    }
                    for r in 0..=last.min(9) {
                        u.selectable_value(header, Some(r), format!("第 {} 行", r + 1));
                    }
                });
        });
    });
}
pub(super) fn column_menu(
    ui: &mut Pane,
    sh: &Sheet,
    header: Option<usize>,
    selected: &mut Option<usize>,
    off: Option<&str>,
    w: f32,
    salt: &str,
) {
    let name = |c: usize| {
        let letter = column(c);
        let Some(r) = header.filter(|&r| sh.ready(r)) else {
            return letter;
        };
        let value = sh.input((r, c));
        if value.trim().is_empty() || sh.is_formula((r, c)) {
            letter
        } else {
            format!(
                "{letter}  {}",
                truncate(value.trim(), 48).replace(['\r', '\n', '\t'], " ")
            )
        }
    };
    let caption = selected
        .map(name)
        .unwrap_or_else(|| off.unwrap_or("选择列").into());
    Choice::from_id_salt(salt)
        .width(w)
        .selected_text(caption)
        .height(264.)
        .show_ui(ui, |u| {
            u.set_min_width(164.);
            if let Some(off) = off {
                u.selectable_value(selected, None, off);
                u.separator();
            }
            let last = sh
                .view_extent()
                .1
                .max(selected.unwrap_or_default())
                .min(COLS - 1);
            Scroller::vertical()
                .id_salt("choose-col")
                .max_height(207.)
                .show_rows(u, 29., last + 1, |u, range| {
                    for c in range {
                        u.selectable_value(selected, Some(c), truncate(&name(c), 16));
                    }
                });
        });
}
fn criterion(ui: &mut Pane, sh: &Sheet, header: Option<usize>, rule: &mut Rule) -> bool {
    let width = ui.available_width();
    let was_picked = matches!(rule.op, Op::OneOf | Op::Except);
    ui.horizontal(|u| {
        let mut selected = Some(rule.col);
        column_menu(
            u,
            sh,
            header,
            &mut selected,
            None,
            width - 104. - u.spacing().item_spacing.x,
            "column",
        );
        if was_picked && selected != Some(rule.col) {
            rule.op = Op::Contains;
        }
        rule.col = selected.unwrap();
        Choice::from_id_salt("op")
            .selected_text(op_name(rule.op))
            .width(104.)
            .height(336.)
            .show_ui(u, |u| {
                use Op::*;
                let other = if let Different(c) = rule.op {
                    c
                } else {
                    adjacent(rule.col)
                };
                for op in [
                    Contains,
                    Excludes,
                    Equal,
                    NotEqual,
                    Different(other),
                    Greater,
                    AtLeast,
                    Less,
                    AtMost,
                    Empty,
                    NonEmpty,
                    Duplicate,
                ] {
                    u.selectable_value(&mut rule.op, op, op_name(op));
                }
            });
    });
    if was_picked {
        if matches!(rule.op, Op::OneOf | Op::Except) {
            let preview = match rule.preview_picks(3).as_deref() {
                Ok([one]) => values::display(one, 14),
                Ok([first, second, rest @ ..]) => format!(
                    "{}、{}{}",
                    values::display(first, 6),
                    values::display(second, 6),
                    if rest.is_empty() { "" } else { "…" }
                ),
                _ => "请重新勾选".to_owned(),
            };
            ui.label(Caption::new(preview).size(12.5).color(SUB));
            return false;
        }
        // Never expose the internal list encoding in a plain text field.
        rule.value.clear();
    }
    if let Op::Different(other) = rule.op {
        let mut selected = Some(other);
        column_menu(ui, sh, header, &mut selected, None, width, "against");
        rule.op = Op::Different(selected.unwrap());
    } else if rule.op.needs_value() {
        let field = TextField::singleline(&mut rule.value)
            .hint_text("输入条件")
            .margin(Margin::symmetric(10, 6))
            .desired_width(width - 20.)
            .min_size(vec2(width, 32.))
            .vertical_align(Align::Center)
            .show(ui);
        menus::text(&field, &rule.value);
        return field.response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    }
    false
}

pub(super) fn panel(ui: &mut Pane, area: &mut Rect, book: &Book, v: &mut View, cmd: &mut Command) {
    poll(ui, v);
    if !v.grid.filter.open {
        return;
    }
    let sh = &book.sheets[v.index];
    let current = v.grid.at.1;
    let selected = v.grid.physical(v.grid.at).0;
    let f = &mut v.grid.filter;
    let panel_w = (area.width() * 0.29).clamp(276., 314.);
    let panel = Rect::from_min_max(
        area.right_top() - vec2(panel_w, 0.),
        area.right_bottom() - vec2(0., if sh.is_csv() { 0. } else { 37. }),
    );
    area.max.x = panel.left();
    let p = ui.painter();
    p.rect_filled(panel, 0, WHITE);
    line(p, panel.left_top(), panel.left_bottom(), LINE);
    let title = Rect::from_min_size(panel.min + vec2(19., 5.), vec2(panel.width() - 31., 43.));
    label(
        p,
        title.left_center(),
        Align2::LEFT_CENTER,
        "筛选与排序",
        heavy(16.),
        INK,
    );
    let mut close = strip(
        ui,
        Rect::from_min_size(title.right_center() - vec2(31., 16.), vec2(32., 32.)),
        "filter-close",
    );
    if tool(&mut close, Icon::Close, "关闭筛选面板")
        || (ui.is_enabled()
            && !ui.ctx().wants_keyboard_input()
            && !Popup::is_any_open(ui.ctx())
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)))
    {
        f.open = false;
        ui.ctx().request_repaint();
        return;
    }
    let footer = Rect::from_min_max(panel.left_bottom() - vec2(0., 63.), panel.max);
    line(ui.painter(), footer.left_top(), footer.right_top(), LINE);
    let mut actions = strip(ui, footer.shrink2(vec2(17., 9.)), "filter-buttons");
    let mut reset = false;
    let mut run = false;
    let content = Rect::from_min_max(
        panel.min + vec2(19., 54.),
        footer.right_top() - vec2(18., 5.),
    );
    if let Some(job) = &f.job {
        let n = job.progress.rows.load(Relaxed).max(sh.indexed_through());
        let mut u = sub(ui, content, "filter-progress");
        u.add_space(16.);
        heading(&mut u, "正在筛选…");
        u.label(Caption::new(format!("已读取 {n} 行")).size(13.).color(SUB));
        if compact(&mut actions, None, "取消", false) {
            f.job = None;
        }
        return;
    }
    let mut body = sub(ui, content, "filter-options");
    let mut pick = None;
    body.style_mut().spacing.item_spacing = vec2(8., 8.);
    body.style_mut().spacing.interact_size.y = 32.;
    body.style_mut().spacing.button_padding = vec2(9., 5.);
    body.style_mut().radius = 5.;
    body.style_mut().border = Stroke::new(1.0_f32, pair(0xd7e0e2, 0x425053));
    body.style_mut().fill = WHITE;
    Scroller::vertical()
        .auto_shrink([false, false])
        .id_salt(("filter-details", f.sort_first))
        .show(&mut body, |u| {
            u.set_width((content.width() - 2.).max(150.));
            let q = &mut f.query;
            select_header(u, sh, selected, &mut q.header);
            rule_line(u);
            if f.sort_first {
                order::panel(u, q, sh, current);
                rule_line(u);
            }
            let mut remove = None;
            let may_add = q.rules.len() < 4;
            let mut add = false;
            for (idx, rule) in q.rules.iter_mut().enumerate() {
                u.push_id(idx, |u| {
                    u.horizontal(|u| {
                        heading(u, if idx == 0 { "筛选条件" } else { "并且" });
                        u.with_layout(Layout::right_to_left(Align::Center), |u| {
                            if idx == 0 {
                                if may_add
                                    && u.add(
                                        Button::new(
                                            Caption::new("+ 添加条件").size(12.5).color(GREEN),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                                {
                                    add = true;
                                }
                            } else if tool(u, Icon::Close, "移除条件") {
                                remove = Some(idx);
                            }
                            let text = if matches!(rule.op, Op::OneOf | Op::Except) {
                                "修改勾选"
                            } else {
                                "勾选值"
                            };
                            if u.add(
                                Button::new(Caption::new(text).size(12.5).color(GREEN))
                                    .frame(false),
                            )
                            .clicked()
                            {
                                pick = Some(idx);
                            }
                        });
                    });
                    run |= criterion(u, sh, q.header, rule);
                });
            }
            if let Some(i) = remove {
                q.rules.remove(i);
            }
            if add && q.rules.len() < 4 {
                q.rules.push(Rule {
                    col: current,
                    ..Default::default()
                });
            }
            rule_line(u);
            let width = u.available_width();
            if !f.sort_first {
                order::panel(u, q, sh, current);
                u.add_space(6.);
            }
            heading(u, "合计");
            column_menu(
                u,
                sh,
                q.header,
                &mut q.total,
                Some("不合计"),
                width,
                "total",
            );
            if f.result.is_some() {
                u.add_space(8.);
                if compact(u, Some(Icon::Export), "导出当前结果 XLSX", false) {
                    *cmd = Command::ExportValues { selection: false };
                }
                if compact(u, Some(Icon::Export), "导出当前结果 CSV", false) {
                    *cmd = Command::ExportCsv;
                }
            }
            u.add_space(7.);
        });
    reset |= compact(&mut actions, None, "重置", false);
    actions.with_layout(Layout::right_to_left(Align::Center), |u| {
        let (r, resp) = u.allocate_exact_size(vec2(102., 34.), Interaction::click());
        u.painter().rect_filled(
            r,
            6,
            if resp.hovered() {
                pair(0x006754, 0x8ae6cd)
            } else {
                GREEN
            },
        );
        label(
            u.painter(),
            r.center(),
            Align2::CENTER_CENTER,
            "应用",
            heavy(14.),
            WHITE,
        );
        run |= resp.on_hover_cursor(Cursor::PointingHand).clicked();
    });
    if reset {
        restore(v);
    } else if let Some(slot) = pick {
        values::from_panel(v, slot, ui.ctx());
    } else if run {
        apply(v, book, ui.ctx());
    }
}
