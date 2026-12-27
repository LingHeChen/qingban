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
#[derive(Clone, Copy)]
enum Action {
    Edit,
    Copy,
    Cut,
    Paste,
    Clear,
    Wrap(bool),
    Outline(borders::Choice),
    Fill(bool),
    Shift(Change),
    Filter,
    Value,
    Header,
    Sort(bool),
    Compare,
    Clean(clean::Tool),
    Fit,
    Freeze,
    Restore,
}

pub(super) struct Menu {
    active: bool,
    region: (Coord, Coord),
    areas: Vec<Area>,
    border_pen: Border,
    append: bool,
    projected: bool,
    filter_columns: Option<std::sync::Arc<Vec<bool>>>,
    can_shift: bool,
    frozen: bool,
    used: Coord,
    last_row: usize,
    selection: Option<(Coord, Coord)>,
    command: Option<(Action, Coord)>,
}

impl Menu {
    pub(super) fn new(
        ctx: &CanvasContext,
        v: &View,
        used: Coord,
        can_shift: bool,
        frozen: bool,
    ) -> Self {
        Self {
            active: Popup::is_any_open(ctx),
            region: v.grid.region(),
            areas: v.grid.areas(),
            border_pen: v.grid.border_pen,
            append: false,
            projected: v.grid.projected(),
            filter_columns: v.grid.filter.columns.clone(),
            can_shift,
            frozen,
            used,
            last_row: v.grid.last(used.0),
            selection: None,
            command: None,
        }
    }

    pub(super) fn show(&mut self, resp: &Hit, at: Coord, target: Target, sh: &Sheet, real: Coord) {
        use Action::*;
        use Target::*;
        let trigger = resp.secondary_clicked();
        if !trigger && !self.active && !(target != Cell && resp.clicked()) {
            return;
        }
        let (lo, hi) = self.region;
        let new_range = match target {
            Cell if self.areas.iter().any(|a| a.contains(at)) => None,
            Cell => Some((at, at)),
            Row => Some((at, (at.0, self.used.1))),
            Column => Some((at, (self.last_row, at.1))),
        };
        if trigger || target != Cell && resp.clicked() {
            self.append = !trigger && resp.ctx.input(|i| i.modifiers.command);
            self.selection = new_range;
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
                u.separator();
            }
            item(u, "剪切", "⌘X", writable && small && !multi, Cut);
            item(u, "复制", "⌘C", small, Copy);
            item(u, "粘贴", "⌘V", writable && !multi, Paste);
            item(u, "清空内容", "Delete", writable && small, Clear);
            let mut border = None;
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
                    u.menu_button("边框", |u| {
                        border = borders::menu(u, &mut self.border_pen);
                    });
                });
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
                    item(
                        u,
                        if self.frozen {
                            "取消冻结首行"
                        } else {
                            "冻结首行"
                        },
                        "",
                        true,
                        Freeze,
                    );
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
                    if self.filter_columns.as_ref()
                        .is_some_and(|cols| cols.get(at.1) == Some(&true))
                    {
                        item(u, "筛选此列…", "", true, Filter);
                    }
                    if target == Column {
                        item(u, "升序", "", true, Sort(false));
                        item(u, "降序", "", true, Sort(true));
                        item(u, "两列对账…", "", true, Compare);
                    } else {
                        u.menu_button("排序与对账", |u| {
                            u.set_min_width(142.);
                            item(u, "当前列升序", "", true, Sort(false));
                            item(u, "当前列降序", "", true, Sort(true));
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
                    u.set_min_width(142.);
                    if target != Column {
                        item(u, "在上方插入行", "", true, Shift(Change::InsertRow));
                    }
                    if target != Row {
                        item(u, "在左侧插入列", "", true, Shift(Change::InsertCol));
                    }
                    if target != Column {
                        item(u, "删除当前行", "", true, Shift(Change::DeleteRow));
                    }
                    if target != Row {
                        item(u, "删除当前列", "", true, Shift(Change::DeleteCol));
                    }
                };
                if target == Cell {
                    u.menu_button("插入或删除行列", shifts);
                } else {
                    shifts(u);
                }
            }
            if let Some(choice) = border {
                self.command = Some((Outline(choice), at));
            }
        });
    }

    pub(super) fn select(&self, grid: &mut GridState) -> Option<bool> {
        let (at, anchor) = self.selection?;
        grid.dragging = false;
        Some(grid.pick(at, anchor, self.append, true))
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
            Copy | Cut => {
                let (before, rest) = b.sheets.split_at_mut(i);
                let (sh, after) = rest.split_first_mut().unwrap();
                clipboard(ui, v, sh, before, after, matches!(action, Cut));
            }
            Paste => ui.ctx().send(HostCommand::RequestPaste),
            Clear => each(v, &mut b.sheets[i], |s, at| s.set(at, String::new())),
            Wrap(on) => set_wrap(v, &mut b.sheets[i], on),
            Outline(choice) => borders::apply(v, &mut b.sheets[i], choice),
            Fill(right) => fill(v, &mut b.sheets[i], right),
            Edit => {
                v.grid.select(at);
                v.grid.edit(&b.sheets[i]);
            }
            Shift(which) => {
                if v.grid.at != at {
                    v.grid.select(at);
                }
                if let Err(err) = prepare::structure(v, b, which) {
                    v.message(err.to_string());
                }
            }
            Filter => filter::open_column(v, &b.sheets[i], at.1),
            Compare => filter::compare_column(v, b, i, at.1, ui.ctx()),
            Clean(which) => clean::open(v, &b.sheets[i], which),
            Header => {
                let header = v.grid.physical(at).0;
                filter::set_header(v, b, i, header, ui.ctx());
            }
            Sort(desc) => filter::sort(v, b, at.1, desc, ui.ctx()),
            Value => filter::by_value(v, b, at, ui.ctx()),
            Freeze => v.grid.frozen = Some(!self.frozen),
            Restore => filter::restore(v),
            Fit => {
                let (left, rest) = b.sheets.split_at_mut(i);
                let (sh, right) = rest.split_first_mut().unwrap();
                let mut calc = Calc::grid(sh, left, right, &v.grid.recalc.values);
                let width = fitted_width(ui.painter(), sh, &mut calc, self.used, at.1);
                resize_column(v, sh, at.1, width);
            }
        }
        ui.ctx().request_repaint();
    }
}
