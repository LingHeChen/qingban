use super::*;
#[derive(Default)]
pub(in crate::editor::grid) struct Handle {
    cancelled: bool,
}
#[derive(Clone, Copy)]
pub(in crate::editor::grid) struct Gesture {
    source: Area,
    end: Coord,
    mode: FillMode,
    release: bool,
    auto: bool,
}
impl Handle {
    pub(in crate::editor::grid) fn interact(
        &mut self,
        u: &Pane,
        corner: Location,
        clip: Rect,
    ) -> Option<Hit> {
        let rect = Rect::from_center_size(corner, Delta::splat(14.)).intersect(clip.expand(3.));
        let hit = u
            .interact(
                rect,
                u.id().with("grid-fill-handle"),
                Interaction::click_and_drag(),
            )
            .on_hover_cursor(Cursor::Crosshair)
            .on_hover_text(
                "拖动填充，双击填到相邻数据末尾\n按住 Alt 复制，Shift 延续序列，Esc 取消",
            );
        if hit.primary_drag_began() || hit.double_clicked() {
            self.cancelled = false;
        }
        if !hit.dragged_by(PointerButton::Primary) && !hit.drag_stopped() && !hit.double_clicked() {
            return None;
        }
        if u.input(|i| i.key_pressed(Key::Escape)) {
            self.cancelled = true;
        }
        (!self.cancelled).then_some(hit)
    }
}
impl Gesture {
    pub(in crate::editor::grid) fn new(
        hit: &Hit,
        u: &Pane,
        source: Area,
        mut to: Coord,
        pos: Location,
        rect: Rect,
    ) -> Option<Self> {
        let auto = hit.double_clicked();
        if !auto {
            let dx = (rect.left() - pos.x).max(pos.x - rect.right());
            let dy = (rect.top() - pos.y).max(pos.y - rect.bottom());
            if dx.max(dy) < 3. {
                return None;
            }
            if dy > dx {
                to.1 = source.hi.1;
            } else {
                to.0 = source.hi.0;
            }
            if source.contains(to) {
                return None;
            }
        }
        let mode = u.input(|i| {
            if i.modifiers.alt {
                FillMode::Copy
            } else if i.modifiers.shift {
                FillMode::Series
            } else {
                FillMode::Auto
            }
        });
        Some(Self {
            source,
            end: to,
            mode,
            release: hit.drag_stopped() || auto,
            auto,
        })
    }
    pub(in crate::editor::grid) fn range(self) -> Area {
        let a = self.source;
        Area {
            lo: (a.lo.0.min(self.end.0), a.lo.1.min(self.end.1)),
            hi: (a.hi.0.max(self.end.0), a.hi.1.max(self.end.1)),
            ..a
        }
    }
    pub(in crate::editor::grid) fn status(self, rows: Option<&[usize]>) -> String {
        let label = match self.mode {
            FillMode::Auto => "自动填充",
            FillMode::Copy => "复制单元格",
            FillMode::Series => "填充序列",
            FillMode::Formats => "仅格式",
        };
        format!(
            "{label}  {}  ·  松开应用，Esc 取消",
            self.range().address(rows)
        )
    }
    pub(in crate::editor::grid) fn stop(self, v: &mut View, sh: &mut Sheet) {
        if !self.release {
            return;
        }
        let (lo, hi) = (self.source.lo, self.source.hi);
        if !self.auto {
            apply(v, sh, lo, hi, self.end, self.mode, true);
            return;
        }
        prepare::change(v, sh, move |v, sh| {
            let last = v.grid.last(sh.view_extent().0);
            let map = |row, col| v.grid.physical((row, col));
            // Double-click may only extend into blank rows adjacent to data.
            let side = [
                lo.1.checked_sub(1),
                hi.1.checked_add(1).filter(|&c| c < COLS),
            ]
            .into_iter()
            .flatten()
            .find(|&col| {
                !sh.column_hidden(col) && hi.0 < last && !sh.input(map(hi.0 + 1, col)).is_empty()
            });
            let Some(side) = side else {
                v.message("两侧没有可连续填充的数据，请直接拖动填充柄");
                return;
            };
            let mut row = hi.0;
            for next in hi.0 + 1..=last {
                if region_size(lo, (next, hi.1)) > 100_000 {
                    v.message("连续数据过多，请分批拖动填充");
                    return;
                }
                if sh.row_hidden(map(next, side).0) {
                    continue;
                }
                if sh.input(map(next, side)).is_empty()
                    || (lo.1..=hi.1).any(|c| !sh.input(map(next, c)).is_empty())
                {
                    break;
                }
                row = next;
            }
            if row == hi.0 {
                v.message("下方没有连续空白区域");
                return;
            }
            apply(v, sh, lo, hi, (row, hi.1), self.mode, true);
        })
    }
}
