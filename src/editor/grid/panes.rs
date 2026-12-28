//! Frozen panes share the same sparse row index as the body. Paint and hit
//! test each quadrant in its own clip; no duplicate table or pixel snapshots.
use super::*;

impl GridState {
    pub(super) fn panes(&self, sh: &Sheet) -> Coord {
        let pinned = self.frozen.unwrap_or_else(|| sh.frozen_panes());
        if self.projected() {
            self.filter
                .frozen
                .unwrap_or_else(|| (usize::from(self.projected_header()), pinned.1))
        } else {
            pinned
        }
    }
}

pub(super) fn choices(ui: &mut Pane, frozen: Coord, at: Coord) -> Option<Coord> {
    let mut choice = None;
    ui.menu_button("冻结窗格", |u| {
        u.set_min_width(164.);
        for (name, split) in [("冻结首行", (1, 0)), ("冻结首列", (0, 1))] {
            if u.selectable_label(frozen == split, name).clicked() {
                choice = Some(split);
                u.close();
            }
        }
        let label = if at == (0, 0) {
            "按当前单元格冻结".into()
        } else {
            format!("冻结至 {} 左上方", address(at))
        };
        if u.add_enabled(at != (0, 0), Button::new(label).frame(false))
            .on_hover_text("固定选中单元格上方的行和左侧的列，例如选中 B2 后固定首行和首列")
            .clicked()
        {
            choice = Some(at);
            u.close();
        }
        u.separator();
        if menus::item(u, "取消冻结", "", frozen != (0, 0)) {
            choice = Some((0, 0));
        }
    });
    choice
}

pub(super) fn freeze(v: &mut View, sh: &mut Sheet, at: Coord) {
    if at == v.grid.panes(sh) {
        return;
    }
    let previous = v.grid.panes(sh);
    if v.grid.projected() {
        v.grid.filter.frozen = Some(at);
        v.message("冻结只对当前筛选结果生效");
    } else if sh.is_csv() || sh.complete() && sh.readonly() {
        v.grid.frozen = Some(at);
        v.message("冻结只对当前视图生效");
    } else {
        prepare::change(v, sh, move |v, sh| {
            if sh.set_frozen_panes(at) {
                v.grid.frozen = None;
                v.edit();
            } else if sh.readonly() {
                v.grid.frozen = Some(at);
                v.message("受保护的工作表仅在当前视图冻结");
            }
        });
    }
    if at.0 < previous.0 || at.1 < previous.1 {
        v.jump = true;
    }
}

pub(super) fn lines(v: &mut View, sh: &mut Sheet, visible: bool) {
    if sh.is_csv() || sh.complete() && sh.readonly() {
        v.grid.grid_lines = Some(visible);
        return;
    }
    prepare::change(v, sh, move |v, sh| {
        if sh.set_grid_lines(visible) {
            v.grid.grid_lines = None;
            v.edit();
        } else if sh.readonly() {
            v.grid.grid_lines = Some(visible);
        }
    });
}

#[derive(Clone, Copy)]
pub(super) struct Panes {
    pub fixed: Coord,
    pub size: Delta,
    pub cells: Rect,
    pub scroll: Rect,
    pub start: Location,
}

impl Panes {
    pub fn new(
        cells: Rect,
        start: Location,
        frozen: Coord,
        xs: &[f32],
        axis: &layout::Axis<'_>,
        count: usize,
    ) -> Self {
        // Never let an imported split or a zoomed, oversized first column
        // swallow the entire scrollable viewport. Keep the file's split
        // unchanged; a larger window automatically restores it.
        let rows = frozen
            .0
            .min(count.saturating_sub(1))
            .min(axis.row(f64::from((cells.height() * 0.78).max(0.)), count));
        let cols = frozen.1.min(xs.len().saturating_sub(2)).min(
            xs.partition_point(|x| *x <= cells.width() * 0.78)
                .saturating_sub(1),
        );
        let size = vec2(xs[cols], axis.top(rows) as f32);
        Self {
            fixed: (rows, cols),
            cells,
            start,
            size,
            scroll: Rect::from_min_max(cells.min + size, cells.max),
        }
    }
    pub fn part(&self, (r, c): Coord) -> usize {
        usize::from(c < self.fixed.1) + 2 * usize::from(r < self.fixed.0)
    }
    pub fn clip(&self, part: usize) -> Rect {
        let mut rect = self.scroll;
        if part & 1 != 0 {
            rect.min.x = self.cells.left();
            rect.max.x = self.scroll.left();
        }
        if part & 2 != 0 {
            rect.min.y = self.cells.top();
            rect.max.y = self.scroll.top();
        }
        rect
    }
    pub fn origin(&self, part: usize) -> Location {
        pos2(
            if part & 1 != 0 {
                self.cells.left()
            } else {
                self.start.x
            },
            if part & 2 != 0 {
                self.cells.top()
            } else {
                self.start.y
            },
        )
    }
    pub fn at(&self, pos: Location) -> Location {
        let part =
            usize::from(pos.x < self.scroll.left()) + 2 * usize::from(pos.y < self.scroll.top());
        self.origin(part)
    }
    /// Continue a held drag at the edge without requiring more physical
    /// travel on a trackpad. Time based so a 120 Hz screen scrolls at the
    /// same speed as a 60 Hz screen. Frozen strips remain selectable.
    pub fn drag_point(
        &self,
        u: &Pane,
        grid: Rect,
        pos: Location,
        last: &mut Option<f64>,
    ) -> Location {
        let (now, down) = u.input(|i| (i.time, i.pointer.primary_down()));
        let dt = now.zip(*last).map_or(1. / 60., |(t, old)| (t - old) as f32);
        *last = now;
        let step = if down { dt.clamp(0., 0.05) } else { 0. };
        let axis = |v: f32, lo: f32, hi: f32, pinned: f32, offset: f32| {
            let end = (hi - 0.5).max(lo);
            let pad = (0.15 * (hi - pinned)).clamp(0., 10.);
            let start = if pinned > lo { lo } else { lo + pad };
            let edge = if v < start {
                v - start
            } else {
                (v - hi + pad).max(0.)
            };
            let distance = edge.clamp(-70., 70.) * 18. * step;
            let hit = if v < lo && offset > 0.5 {
                (pinned + 0.5).min(end)
            } else {
                v.clamp(lo, end)
            };
            (hit, distance)
        };
        let offset = self.cells.min - self.start;
        let (x, dx) = axis(
            pos.x,
            self.cells.left(),
            self.cells.right(),
            self.scroll.left(),
            offset.x,
        );
        let (y, dy) = axis(
            pos.y,
            self.cells.top(),
            self.cells.bottom(),
            self.scroll.top(),
            offset.y,
        );
        if dx != 0. || dy != 0. {
            u.scroll_to_rect(grid.translate(vec2(dx, dy)), Some(Align::Min));
        }
        pos2(x, y)
    }
    pub fn reveal(&self, mut r: Rect, at: Coord, heads: Delta) -> Rect {
        if at == (0, 0) {
            return Rect::from_min_size(self.start - heads, Delta::splat(1.));
        }
        r.min -= heads + self.size;
        r.max += Delta::splat(9.);
        // Keyboard navigation in a frozen strip should not move the
        // independently scrolled body in the locked direction.
        if at.0 < self.fixed.0 {
            r.min.y = self.cells.top();
            r.max.y = r.min.y + 1.;
        }
        if at.1 < self.fixed.1 {
            r.min.x = self.cells.left();
            r.max.x = r.min.x + 1.;
        }
        r
    }
    pub fn separators(&self, p: &Brush, grid: Rect) {
        let color = rgb(0x91b5b0);
        if self.size.x > 0. {
            let x = self.scroll.left();
            line(p, pos2(x, grid.top()), pos2(x, grid.bottom()), color);
        }
        if self.size.y > 0. {
            let y = self.scroll.top();
            line(p, pos2(grid.left(), y), pos2(grid.right(), y), color);
        }
    }
}
