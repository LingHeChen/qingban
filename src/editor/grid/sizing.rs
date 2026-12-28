//! Row and column geometry is expressed in physical worksheet coordinates.
//! Sorted results can be discontinuous, so never apply a bounding range there.
use super::*;
use std::ops::Range;

#[derive(Clone, Copy)]
pub(super) enum Change {
    Height(Option<f32>),
    Width(f32),
    Rows(bool),
    Columns(bool),
}

pub(super) fn menu(
    u: &mut Pane,
    sh: &Sheet,
    (lo, hi): (Coord, Coord),
    enabled: bool,
) -> Option<Change> {
    let mut change = None;
    u.add_enabled_ui(enabled && (!sh.complete() || !sh.readonly()), |u| {
        u.menu_button("行列设置", |u| {
            u.set_min_width(163.);
            let mut height = sh
                .custom_row_height(lo.0)
                .or_else(|| sh.default_row_height())
                .unwrap_or(23.25);
            let mut width = sh.column_width(lo.1);
            u.add_enabled_ui(hi.0 - lo.0 < 100_000, |u| {
                u.horizontal(|u| {
                    u.label("行高");
                    if u.add_sized(
                        [93., 27.],
                        DragValue::new(&mut height)
                            .range(4.5..=409.5)
                            .speed(0.25)
                            .max_decimals(2)
                            .suffix(" 磅"),
                    )
                    .changed()
                    {
                        change = Some(Change::Height(Some(height)));
                    }
                });
                if menus::item(u, "自动调整行高", "", true) {
                    change = Some(Change::Height(None));
                }
            });
            u.horizontal(|u| {
                u.label("列宽");
                if u.add_sized(
                    [93., 27.],
                    DragValue::new(&mut width)
                        .range(8.0..=640.0)
                        .speed(1.)
                        .max_decimals(0)
                        .suffix(" px"),
                )
                .changed()
                {
                    change = Some(Change::Width(width));
                }
            });
            if !sh.is_csv() {
                u.separator();
                let rows = hi.0 - lo.0 < 100_000;
                for (label, cmd, enabled) in [
                    ("隐藏行", Change::Rows(true), rows),
                    (
                        "取消隐藏行",
                        Change::Rows(false),
                        rows && (!sh.complete() || sh.has_hidden_rows()),
                    ),
                    ("隐藏列", Change::Columns(true), true),
                    (
                        "取消隐藏列",
                        Change::Columns(false),
                        sh.has_hidden_columns(),
                    ),
                ] {
                    if menus::item(u, label, "", enabled) {
                        change = Some(cmd);
                    }
                }
            }
        })
    })
    .inner
    .response
    .on_disabled_hover_text("请在原表中选中一块连续区域");
    change
}

fn include_neighbors(
    range: Range<usize>,
    max: usize,
    visible: impl Fn(usize, bool) -> Option<usize>,
) -> Range<usize> {
    let first = range
        .start
        .checked_sub(1)
        .and_then(|x| visible(x, true))
        .map_or(0, |x| x + 1);
    let end = if range.end >= max {
        max
    } else {
        visible(range.end, false).unwrap_or(max)
    };
    first..end
}

pub(super) fn apply(v: &mut View, sh: &mut Sheet, change: Change) {
    if v.grid.projected() || v.grid.multiple() {
        return;
    }
    let (lo, hi) = v.grid.region();
    prepare::change(v, sh, move |v, sh| {
        let result = match change {
            Change::Height(height) => {
                height_for(v, sh, lo.0..hi.0 + 1, height);
                return;
            }
            Change::Width(w) => {
                let mut changed = false;
                for c in lo.1..=hi.1 {
                    changed |= sh.set_width(c, w);
                }
                if changed && !sh.is_csv() {
                    v.typing((1 << 60) + lo.1 as u64);
                }
                return;
            }
            Change::Rows(hide) => {
                let mut range = lo.0..hi.0 + 1;
                if !hide {
                    range = include_neighbors(range, ROWS, |r, b| sh.visible_row(r, b));
                }
                sh.set_rows_hidden(range, hide)
            }
            Change::Columns(hide) => {
                let mut range = lo.1..hi.1 + 1;
                if !hide {
                    range = include_neighbors(range, COLS, |c, b| sh.visible_column(c, b));
                }
                sh.set_columns_hidden(range, hide)
            }
        };
        match result {
            Ok(true) => {
                let row = sh
                    .visible_row(lo.0, false)
                    .or_else(|| sh.visible_row(lo.0, true))
                    .unwrap_or(0);
                let col = sh
                    .visible_column(lo.1, false)
                    .or_else(|| sh.visible_column(lo.1, true))
                    .unwrap_or(0);
                v.grid.select((row, col));
                v.jump = true;
                v.edit();
            }
            Ok(false) => v.message("请选择包含隐藏行列的区域，或选择其相邻行列"),
            Err(e) => v.message(e.to_string()),
        }
    });
}

fn height_for(v: &mut View, sh: &mut Sheet, range: Range<usize>, height: Option<f32>) {
    let id = (1 << 59) + range.start as u64;
    if sh.set_row_heights(range, height) {
        v.grid.measured = Default::default();
        if !sh.is_csv() {
            if height.is_none() {
                v.edit()
            } else {
                v.typing(id)
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Divider {
    Row(usize),
    Column(usize),
}

pub(super) struct Drag {
    divider: Divider,
    range: Range<usize>,
    header: Rect,
    press: Location,
    scale: f32,
}

impl Divider {
    fn range(self, grid: &GridState) -> Range<usize> {
        let (a, b) = grid.region();
        let (axis, at, span) = match self {
            Self::Row(r) => (context::Target::Row, r, a.0..b.0 + 1),
            Self::Column(c) => (context::Target::Column, c, a.1..b.1 + 1),
        };
        if grid.header_selection == Some(axis) && !grid.multiple() && span.contains(&at) {
            span
        } else {
            at..at + 1
        }
    }

    pub(super) fn interact(self, hit: &Hit, header: Rect, v: &mut View, fit: &mut Option<Self>) {
        if hit.double_clicked() {
            *fit = Some(self);
        } else if let Some(press) = hit.drag_origin() {
            let range = self.range(&v.grid);
            if range.len() > 100_000 {
                v.message("每次最多调整 10 万行，请缩小选区");
                return;
            }
            v.grid.resizing = Some(Drag {
                divider: self,
                range,
                header,
                press,
                scale: v.zoom,
            });
        } else if hit.hovered() && !hit.dragged() {
            hit.on_hover_text(match self {
                Self::Row(_) => "拖动调整行高，双击自动调整",
                Self::Column(_) => "拖动调整列宽，双击适应内容",
            });
        }
    }

    pub(super) fn fit(
        self,
        ui: &Pane,
        v: &mut View,
        sh: &mut Sheet,
        before: &[Sheet],
        after: &[Sheet],
        used: Coord,
    ) {
        let range = self.range(&v.grid);
        match self {
            Self::Row(_) if range.len() > 100_000 => v.message("每次最多调整 10 万行，请缩小选区"),
            Self::Row(_) => {
                prepare::change(v, sh, move |v, sh| height_for(v, sh, range, None));
            }
            // Sizing uses the native font system on the UI thread. Limit its
            // sampling work even if someone selected the entire worksheet.
            Self::Column(_) if range.len() > 128 => {
                v.message("每次最多自动调整 128 列，请缩小选区")
            }
            Self::Column(_) => {
                let mut calc = Calc::grid(sh, before, after, &v.grid.recalc.values);
                let samples = (4096 / range.len()).min(1024);
                let widths: Vec<_> = range
                    .filter(|&c| !sh.column_hidden(c))
                    .map(|c| {
                        (
                            c,
                            fitted_width(ui.painter(), sh, &mut calc, used, c, samples),
                        )
                    })
                    .collect();
                prepare::change(v, sh, move |v, sh| widths_for(v, sh, widths));
            }
        }
        ui.ctx().request_repaint();
    }
}

fn widths_for(v: &mut View, sh: &mut Sheet, values: impl IntoIterator<Item = (usize, f32)>) {
    let mut changed = false;
    for (column, width) in values {
        changed |= sh.set_width(column, width);
    }
    if changed {
        v.grid.measured = Default::default();
        if !sh.is_csv() {
            v.edit();
        }
    }
}

/// A drag moves just a guide. Mutating a column on every event would
/// remeasure wrapped rows, move the captured handle and fork undo history.
pub(super) fn drag(ui: &Pane, grid: Rect, v: &mut View, sh: &mut Sheet) {
    let Some(d) = v.grid.resizing.take() else {
        return;
    };
    let (pointer, held, released, cancel) = ui.input(|i| {
        (
            i.pointer.interact_pos(),
            i.pointer.primary_down(),
            i.pointer.any_released(),
            i.key_pressed(Key::Escape),
        )
    });
    let Some(pos) = pointer else {
        return;
    };
    if !ui.is_enabled() || cancel || v.zoom != d.scale || v.grid.preparing() {
        return;
    }
    let diff = pos - d.press;
    let p = ui.painter().with_clip_rect(grid);
    let count = d.range.len();
    let (value, end, text) = match d.divider {
        Divider::Row(_) => {
            let pt = ((d.header.height() + diff.y) * 0.75 / d.scale).clamp(4.5, 409.5);
            let y = d.header.top() + pt * d.scale / 0.75;
            ui.ctx().set_cursor_icon(Cursor::ResizeVertical);
            line(&p, pos2(grid.left(), y), pos2(grid.right(), y), GREEN);
            (
                pt,
                pos2(d.header.right(), y),
                format!("{count} 行  ·  {pt:.2} 磅"),
            )
        }
        Divider::Column(_) => {
            let px = ((d.header.width() + diff.x) / d.scale)
                .round()
                .clamp(8., 640.);
            let x = d.header.left() + px * d.scale;
            ui.ctx().set_cursor_icon(Cursor::ResizeHorizontal);
            line(&p, pos2(x, grid.top()), pos2(x, grid.bottom()), GREEN);
            (
                px,
                pos2(x, d.header.bottom()),
                format!("{count} 列  ·  {px:.0} px"),
            )
        }
    };
    if held {
        let size = vec2(155., 27.);
        let origin = pos2(
            (end.x + 9.).min(grid.right() - size.x).max(grid.left()),
            (end.y + 9.).min(grid.bottom() - size.y).max(grid.top()),
        );
        let chip = Rect::from_min_size(origin, size);
        frame(&p, chip, 5, WHITE, GREEN);
        label(
            &p,
            chip.center(),
            Align2::CENTER_CENTER,
            text,
            font(12.),
            GREEN,
        );
        v.grid.resizing = Some(d);
    } else if released {
        prepare::change(v, sh, move |v, sh| match d.divider {
            Divider::Column(_) => widths_for(v, sh, d.range.map(|c| (c, value))),
            Divider::Row(_) => {
                if sh.set_row_heights(d.range, Some(value)) {
                    v.grid.measured = Default::default();
                    if !sh.is_csv() {
                        v.edit();
                    }
                }
            }
        });
        ui.ctx().request_repaint();
    }
}
