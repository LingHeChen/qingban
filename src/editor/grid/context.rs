//! A context target is in visible coordinates until the command is applied.
//! This matters for sorted sheets and also for clicks inside an existing range.
use super::*;
use qingban::office::sheet::Shift as Change;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Target {
    Cell,
    Row,
    Column,
}

/// Only header selections opt in to bulk operations. Even a rectangle that
/// happens to cover all data can be an ordinary paste or formula selection.
pub(super) fn shift_menu(u: &mut Pane, target: Target, range: (Coord, Coord)) -> Option<Change> {
    use Change::*;
    let (a, b) = range;
    let rows = b.0.abs_diff(a.0) + 1;
    let cols = b.1.abs_diff(a.1) + 1;
    u.set_min_width(152.);
    for change in [InsertRow, InsertCol, DeleteRow, DeleteCol] {
        if matches!(
            (target, change),
            (Target::Column, InsertRow | DeleteRow) | (Target::Row, InsertCol | DeleteCol)
        ) {
            continue;
        }
        let label = match change {
            InsertRow if rows == 1 => "在上方插入行".into(),
            InsertRow => format!("在上方插入 {rows} 行"),
            InsertCol if cols == 1 => "在左侧插入列".into(),
            InsertCol => format!("在左侧插入 {cols} 列"),
            DeleteRow if rows == 1 => "删除当前行".into(),
            DeleteRow => format!("删除所选 {rows} 行"),
            DeleteCol if cols == 1 => "删除当前列".into(),
            DeleteCol => format!("删除所选 {cols} 列"),
        };
        if menus::item(u, &label, "", true) {
            return Some(change);
        }
    }
    None
}
#[derive(Clone, Copy)]
enum Action {
    Edit,
    Copy,
    CopyPicture,
    Cut,
    Paste,
    PasteValues,
    PasteSpecial,
    ShowDetails,
    Clear,
    Wrap(bool),
    Number(numbers::Choice),
    Outline(borders::Choice),
    Styling(formatting::Change),
    Fill(bool),
    Shift(Change, (Coord, Coord)),
    Filter,
    PickValues,
    Value,
    Header,
    Sort(bool),
    SortOptions,
    Compare,
    Validate,
    Clean(clean::Tool),
    Fit,
    Size(sizing::Change),
    Merge(qingban::office::sheet::Merge),
    Freeze(Coord),
    Restore,
}

pub(super) struct Menu {
    active: bool,
    region: (Coord, Coord),
    areas: Vec<Area>,
    border_pen: Border,
    append: bool,
    projected: bool,
    can_shift: bool,
    frozen: Coord,
    used: Coord,
    last_row: usize,
    selection: Option<(Coord, Coord, Target)>,
    header_selection: Option<Target>,
    header_start: Option<(Target, Coord, Modifiers)>,
    command: Option<(Action, Coord)>,
}

impl Menu {
    pub(super) fn new(
        ctx: &CanvasContext,
        v: &View,
        used: Coord,
        can_shift: bool,
        frozen: Coord,
    ) -> Self {
        Self {
            active: Popup::is_any_open(ctx),
            region: v.grid.region(),
            areas: v.grid.areas(),
            border_pen: v.grid.border_pen,
            append: false,
            projected: v.grid.projected(),
            can_shift,
            frozen,
            used,
            last_row: v.grid.last(used.0),
            selection: None,
            header_selection: v.grid.header_selection,
            header_start: None,
            command: None,
        }
    }

    pub(super) fn show(&mut self, resp: &Hit, at: Coord, target: Target, sh: &Sheet, real: Coord) {
        use Action::*;
        use Target::*;
        let trigger = resp.secondary_clicked();
        if target != Cell
            && (resp.primary_drag_began()
                || resp.clicked() && resp.ctx.input(|i| i.modifiers.shift))
        {
            self.header_start = Some((target, at, resp.ctx.input(|i| i.modifiers)));
            resp.ctx.memory_mut(|m| m.stop_text_input());
            return;
        }
        if !trigger && !self.active && !(target != Cell && resp.clicked()) {
            return;
        }
        let (lo, hi) = self.region;
        let new_range = match target {
            Cell if self.areas.iter().any(|a| a.contains(at)) => None,
            Cell => Some((at, at)),
            Row if (trigger || self.active)
                && lo.0 < hi.0
                && (lo.0..=hi.0).contains(&at.0)
                && lo.1 == 0
                && hi.1 >= self.used.1 =>
            {
                None
            }
            Column
                if (trigger || self.active)
                    && lo.1 < hi.1
                    && (lo.1..=hi.1).contains(&at.1)
                    && lo.0 == 0
                    && hi.0 >= self.last_row =>
            {
                None
            }
            Row => Some((at, (at.0, self.used.1))),
            Column => Some((at, (self.last_row, at.1))),
        };
        if trigger || target != Cell && resp.clicked() {
            self.append = !trigger && resp.ctx.input(|i| i.modifiers.command);
            self.selection = new_range.map(|(a, b)| (a, b, target));
            resp.ctx.memory_mut(|m| m.stop_text_input());
            resp.ctx.request_repaint();
        }
        menus::show(resp, |u| {
            let writable = if target == Cell {
                !sh.locked(real)
            } else {
                !sh.complete() || !sh.readonly()
            };
            let (start, end) = new_range.unwrap_or(self.region);
            let multi = new_range.is_none() && self.areas.len() > 1;
            let small = if multi {
                self.areas
                    .iter()
                    .map(|a| region_size(a.lo, a.hi))
                    .sum::<usize>()
                    <= 100_000
            } else {
                region_size(start, end) <= 100_000
            };
            let mut item = |u: &mut Pane, name: &str, key: &str, enabled: bool, action: Action| {
                if menus::item(u, name, key, enabled) {
                    self.command = Some((action, at));
                }
            };
            if target == Cell {
                item(u, "编辑单元格", "F2", writable, Edit);
                if !multi && pivot::detail::eligible(real, sh) {
                    item(u, "查看汇总明细…", "", true, ShowDetails);
                }
                u.separator();
            }
            item(u, "剪切", "⌘X", writable && small && !multi, Cut);
            item(u, "复制", "⌘C", small, Copy);
            if target == Cell {
                item(u, "复制为图片", "", !multi, CopyPicture);
            }
            item(u, "粘贴", "⌘V", writable && !multi, Paste);
            item(u, "仅粘贴值", "⇧⌘V", writable && !multi, PasteValues);
            item(u, "选择性粘贴…", "⌥ ⌘ V", writable && !multi, PasteSpecial);
            item(u, "清空内容", "Delete", writable && small, Clear);
            let mut border = None;
            let mut number = None;
            let mut styling = None;
            if !sh.is_csv() {
                if target == Cell {
                    let wrap = sh.style(real).wrap;
                    item(
                        u,
                        if wrap {
                            "取消自动换行"
                        } else {
                            "自动换行"
                        },
                        "",
                        writable && small,
                        Wrap(!wrap),
                    );
                }
                u.add_enabled_ui(writable && small, |u| {
                    u.menu_button("数字格式", |u| {
                        number = numbers::menu(u, sh.style(real));
                    });
                    u.menu_button("格式", |u| {
                        styling = formatting::menu(u, sh.style(real), false, multi);
                    });
                    u.menu_button("边框", |u| {
                        border = borders::menu(u, &mut self.border_pen);
                    });
                });
                item(
                    u,
                    "数据验证与下拉列表…",
                    "",
                    writable && !self.projected,
                    Validate,
                );
            }
            if target == Cell && lo != hi && !multi {
                if hi.0 > lo.0 {
                    item(u, "向下填充", "⌘D", writable && small, Fill(false));
                }
                if hi.1 > lo.1 {
                    item(u, "向右填充", "⌘R", writable && small, Fill(true));
                }
            }
            u.separator();
            match target {
                Row => {
                    item(u, "设为表头行…", "", real.0 <= self.used.0, Header);
                }
                Cell | Column => {
                    if target == Cell {
                        item(
                            u,
                            "按此值筛选",
                            "",
                            real.0 <= self.used.0 && at.1 <= self.used.1,
                            Value,
                        );
                    }
                    item(u, "筛选此列…", "", true, Filter);
                    if target == Column {
                        item(u, "勾选筛选值…", "", at.1 <= self.used.1, PickValues);
                        item(u, "升序", "", true, Sort(false));
                        item(u, "降序", "", true, Sort(true));
                        item(u, "多列排序…", "", true, SortOptions);
                        item(u, "两列对账…", "", true, Compare);
                    } else {
                        u.menu_button("排序与对账", |u| {
                            u.set_min_width(142.);
                            item(u, "当前列升序", "", true, Sort(false));
                            item(u, "当前列降序", "", true, Sort(true));
                            item(u, "多列排序…", "", true, SortOptions);
                            item(u, "两列对账…", "", true, Compare);
                        });
                    }
                }
            }
            if self.projected {
                item(u, "恢复原表", "", true, Restore);
            }
            if !multi && target != Row {
                u.menu_button("数据整理", |u| {
                    u.set_min_width(145.);
                    for (tool, name) in clean::TOOLS {
                        item(
                            u,
                            name,
                            "",
                            writable || tool == clean::Tool::Highlight,
                            Clean(tool),
                        );
                    }
                });
            }
            if target == Column {
                u.separator();
                item(u, "自动调整列宽", "", writable, Fit);
            }
            if self.can_shift && writable && !multi {
                if target != Column {
                    u.separator();
                }
                let mut shifts = |u: &mut Pane| {
                    let axis = if target == Cell && new_range.is_none() {
                        self.header_selection.unwrap_or(Cell)
                    } else {
                        target
                    };
                    let range = if axis == Cell { (at, at) } else { (start, end) };
                    if let Some(change) = shift_menu(u, axis, range) {
                        self.command = Some((Shift(change, range), at));
                    }
                };
                if target == Cell {
                    u.menu_button("插入或删除行列", shifts);
                } else {
                    shifts(u);
                }
            }
            if target == Cell && writable && !sh.is_csv() && !multi && !self.projected {
                u.menu_button("合并", |u| {
                    if let Some(mode) = merge::choices(u, (start, end), sh) {
                        self.command = Some((Merge(mode), at));
                    }
                });
            }
            if let Some(change) = sizing::menu(u, sh, (start, end), !self.projected && !multi) {
                self.command = Some((Size(change), at));
            }
            let split = match target {
                Row => ((at.0 + 1).min(ROWS - 1), self.frozen.1),
                Column => (self.frozen.0, (at.1 + 1).min(COLS - 1)),
                Cell => at,
            };
            if let Some(split) = panes::choices(u, self.frozen, split) {
                self.command = Some((Freeze(split), at));
            }
            if let Some(choice) = border {
                self.command = Some((Outline(choice), at));
            }
            if let Some(choice) = number {
                self.command = Some((Number(choice), at));
            }
            if let Some(choice) = styling {
                self.command = Some((Styling(choice), at));
            }
        });
    }

    pub(super) fn select(&self, grid: &mut GridState) -> Option<bool> {
        let (at, anchor, target) = self.selection?;
        grid.dragging = false;
        let picked = grid.pick(at, anchor, self.append, true);
        if picked && !self.append {
            grid.header_selection = (target != Target::Cell).then_some(target);
        }
        Some(picked)
    }

    /// Capture the header independently of its hitbox. The original header
    /// may scroll out of the viewport while the button is held.
    pub(super) fn drag_header(
        &mut self,
        u: &Pane,
        v: &mut View,
        area: Rect,
        panes: &panes::Panes,
        coordinate: impl FnOnce(Location) -> Coord,
    ) {
        let grid = &mut v.grid;
        if let Some((target, from, mods)) = self.header_start.take() {
            if grid.ref_pick.is_some() || grid.preparing() {
                return;
            }
            let fixed = if mods.shift { grid.anchor } else { from };
            let anchor = if target == Target::Row {
                (fixed.0, self.used.1)
            } else {
                (self.last_row, fixed.1)
            };
            if !grid.pick(from, anchor, mods.command && !mods.shift, false) {
                v.message(format!("最多同时选择 {} 个区域", selection::MAX_AREAS));
                return;
            }
            v.graphic.close();
            grid.drag_time = None;
            grid.header_drag = Some(target);
            grid.header_selection = Some(target);
            u.ctx().request_repaint();
        }
        let Some(target) = grid.header_drag else {
            return;
        };
        let (position, held) = u.input(|i| (i.pointer.interact_pos(), i.pointer.primary_down()));
        if let Some(mut p) = position {
            // Only the dragged axis should scroll. Row headers are always
            // outside the viewport and would otherwise pan the sheet left.
            if target == Target::Row {
                p.x = panes.cells.center().x;
            } else {
                p.y = panes.cells.center().y;
            }
            let (r, c) = coordinate(panes.drag_point(u, area, p, &mut grid.drag_time));
            let to = if target == Target::Row {
                (r, 0)
            } else {
                (0, c)
            };
            if grid.at != to {
                grid.at = to;
                u.ctx().request_repaint();
            }
        }
        if !held {
            grid.header_drag = None;
            grid.drag_time = None;
        }
    }

    pub(super) fn apply(self, ui: &Pane, b: &mut Book, v: &mut View) {
        use Action::*;
        v.grid.border_pen = self.border_pen;
        let Some((action, at)) = self.command else {
            return;
        };
        ui.memory_mut(|m| m.stop_text_input());
        let i = v.index;
        match action {
            CopyPicture => snapshot::start(v, b, ui.ctx()),
            Copy | Cut => {
                let (before, rest) = b.sheets.split_at_mut(i);
                let (sh, after) = rest.split_first_mut().unwrap();
                clipboard(ui, v, sh, before, after, matches!(action, Cut));
            }
            Paste => ui.ctx().send(HostCommand::RequestPaste),
            PasteValues => ui.ctx().send(HostCommand::RequestPasteValues),
            PasteSpecial => paste_special(ui.ctx(), v),
            ShowDetails => pivot::detail::open(v, b, v.grid.physical(at)),
            Clear => validation::clear(v, &mut b.sheets[i]),
            Wrap(on) => set_wrap(v, &mut b.sheets[i], on),
            Number(choice) => numbers::apply(v, &mut b.sheets[i], choice),
            Outline(choice) => borders::apply(v, &mut b.sheets[i], choice),
            Styling(choice) => formatting::apply(v, &mut b.sheets[i], choice),
            Fill(right) => fill(v, &mut b.sheets[i], right),
            Edit => {
                v.grid.select(at);
                v.grid.edit(&b.sheets[i]);
            }
            Shift(which, range) => {
                if let Err(err) = prepare::structure(v, b, which, range) {
                    v.message(err.to_string());
                }
            }
            Filter => filter::for_column(v, &b.sheets[i], at.1, false),
            PickValues => filter::pick_values(v, b, at.1, ui.ctx()),
            Compare => filter::for_column(v, &b.sheets[i], at.1, true),
            Validate => validation::open(v, &mut b.sheets[i]),
            Clean(which) => clean::open(v, &b.sheets[i], which),
            Header => {
                let header = v.grid.physical(at).0;
                filter::for_column(v, &b.sheets[i], at.1, false);
                v.grid.filter.query.header = Some(header);
            }
            Sort(desc) => filter::sort(v, b, at.1, desc, ui.ctx()),
            SortOptions => filter::sort_options(v, &b.sheets[i], at.1),
            Value => filter::by_value(v, b, at, ui.ctx()),
            Freeze(at) => panes::freeze(v, &mut b.sheets[i], at),
            Size(change) => sizing::apply(v, &mut b.sheets[i], change),
            Merge(mode) => merge::apply(v, &mut b.sheets[i], mode),
            Restore => filter::restore(v),
            Fit => {
                let (left, rest) = b.sheets.split_at_mut(i);
                let (sh, right) = rest.split_first_mut().unwrap();
                sizing::Divider::Column(at.1).fit(ui, v, sh, left, right, self.used);
            }
        }
        ui.ctx().request_repaint();
    }
}
