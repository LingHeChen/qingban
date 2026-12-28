//! Resize only on release. The document is not serialized while the pointer
//! moves and an interrupted gesture leaves both the text and selection intact.
use super::*;
use qingban::office::word::CellSize;

pub(super) fn menu(u: &mut Pane, at: usize, p: &Paragraph, paper: &Paper) -> Option<Action> {
    let row = paper.rows.get(at)?;
    let mut result = None;
    u.menu_button("行高与列宽", |u| {
        let Some(initial) = p.cell_size(row.table_area) else {
            return;
        };
        let key = u.id().with(("cell-measure", at));
        let frame = u.ctx().frame_id();
        let mut size = u
            .ctx()
            .data(|d| d.get_temp::<(u64, CellSize, CellSize)>(key))
            .filter(|(n, old, _)| *n + 1 >= frame && *old == initial)
            .map_or(initial, |(_, _, s)| s);
        let [lo, hi] = size.width_range();
        if lo < hi {
            u.horizontal(|u| {
                u.label("列宽");
                u.add(
                    DragValue::new(&mut size.width)
                        .range(lo..=hi)
                        .max_decimals(1)
                        .speed(0.5)
                        .suffix(" pt"),
                );
            });
            let next = if size.previous { "左列" } else { "右列" };
            u.label(
                Caption::new(format!("与{next}联动，表宽不变"))
                    .size(12.)
                    .color(SUB),
            );
            u.separator();
        }
        u.horizontal(|u| {
            u.label("行高");
            u.add(
                DragValue::new(&mut size.minimum_height)
                    .range(0.0..=CellSize::MAX_HEIGHT)
                    .max_decimals(1)
                    .speed(0.5)
                    .suffix(" pt"),
            );
        });
        u.label(Caption::new("最小行高，0 表示自动").size(12.).color(SUB));
        u.horizontal(|u| {
            if u.button("自动行高").clicked() {
                size.minimum_height = 0.;
            }
            if u.button("应用尺寸").clicked() {
                result = Some(Action::Size(at, size));
                u.close();
            }
        });
        u.ctx()
            .data_mut(|d| d.insert_temp(key, (frame, initial, size)));
    });
    result
}

#[derive(Clone, Copy)]
struct Divider {
    index: usize,
    column: bool,
    rect: Rect,
}
impl Divider {
    fn id(self, u: &Pane, revision: u64) -> Id {
        u.id()
            .with(("word-divider", revision, self.index, self.column))
    }
    fn cursor(self) -> Cursor {
        if self.column {
            Cursor::ResizeHorizontal
        } else {
            Cursor::ResizeVertical
        }
    }
    fn handle(self) -> Rect {
        let r = self.rect;
        let y = (r.height() * 0.18).min(3.8);
        if self.column {
            Rect::from_center_size(
                r.right_center(),
                vec2((r.width() * 0.32).min(8.), r.height() - 2. * y),
            )
        } else {
            Rect::from_center_size(r.center_bottom(), vec2(r.width(), y * 2.))
        }
    }
}
#[derive(Clone, Copy)]
struct Drag {
    divider: Divider,
    guide: Rect,
    original: CellSize,
    anchor: Location,
    scale: f32,
    cancelled: bool,
}
impl Drag {
    fn update(self, ui: &Pane, origin: Delta, pointer: Location, done: bool) -> Option<Action> {
        let mut next = self.original;
        let column = self.divider.column;
        let rect = self.guide.translate(origin);
        let delta = (pointer - origin - self.anchor) / self.scale;
        let (name, n, a, b) = if column {
            let [lo, hi] = next.width_range();
            next.width = (next.width + delta.x).clamp(lo, hi);
            let x = rect.right() + (next.width - self.original.width) * self.scale;
            (
                "列宽",
                next.width,
                pos2(x, rect.top()),
                pos2(x, rect.bottom()),
            )
        } else {
            let raw = rect.height() / self.scale - next.border_height;
            next.minimum_height = (raw + delta.y).clamp(0., CellSize::MAX_HEIGHT);
            let y = rect.top() + (next.minimum_height + next.border_height) * self.scale;
            (
                "行高",
                next.minimum_height,
                pos2(rect.left(), y),
                pos2(rect.right(), y),
            )
        };
        if done {
            let distance = if column { delta.x } else { delta.y };
            return (distance.abs() * self.scale >= 1. && next != self.original)
                .then_some(Action::Size(self.divider.index, next));
        }
        let clip = ui.clip_rect();
        ui.painter().line_segment([a, b], Stroke::new(2., GREEN));
        if clip.width() > 120. && clip.height() > 36. {
            let pt = pos2(
                pointer.x.clamp(clip.left() + 57., clip.right() - 57.),
                (pointer.y - 24.).clamp(clip.top() + 15., clip.bottom() - 15.),
            );
            ui.painter()
                .rect_filled(Rect::from_center_size(pt, vec2(110., 24.)), 4, GREEN);
            label(
                ui.painter(),
                pt,
                Align2::CENTER_CENTER,
                format!("{name} {n:.1} pt"),
                font(12.),
                WHITE,
            );
        }
        let follow = |p: f32, dir: f32, lo: f32, hi: f32| {
            if dir < -1. && p < lo + 18. {
                lo - 16.
            } else if dir > 1. && p > hi - 18. {
                hi + 16.
            } else {
                p.clamp(lo, hi)
            }
        };
        if clip.is_positive() {
            let pt = if column {
                pos2(
                    follow(pointer.x, delta.x, clip.left(), clip.right()),
                    clip.center().y,
                )
            } else {
                pos2(
                    clip.center().x,
                    follow(pointer.y, delta.y, clip.top(), clip.bottom()),
                )
            };
            if !clip.contains(pt) {
                ui.scroll_to_rect(Rect::from_min_size(pt, Delta::ZERO), None);
            }
        }
        None
    }
}

pub(in crate::editor::word) fn interact(
    ui: &mut Pane,
    doc: &Word,
    v: &View,
    paper: &Paper,
    visible: &[usize],
    origin: Delta,
) -> Option<Action> {
    let key = ui.id().with(("word-table-drag", v.revision));
    let scale = paper.geometry[1];
    let down = ui.input(|input| input.pointer.primary_down());
    let mut active = ui.ctx().data_mut(|state| {
        let existing = state.get_temp::<Drag>(key);
        state.remove::<Drag>(key);
        existing
    });
    if !ui.is_enabled() || v.changed || v.word_tracking || v.word_brush.is_some() {
        return None;
    }
    let clip = ui.clip_rect().translate(-origin);
    let mut hit = None;
    if let Some(current) = active {
        let edge = current.divider;
        hit = Some(ui.interact(
            edge.handle().translate(origin),
            edge.id(ui, v.revision),
            Interaction::click_and_drag(),
        ));
    } else {
        for &index in visible {
            let p = &doc.lines[index];
            let row = &paper.rows[index];
            let Some(cell) = p.cell.filter(|_| p.regular_table()) else {
                continue;
            };
            let Some(r) = row.cell_rect.filter(|r| r.intersects(clip)) else {
                continue;
            };
            for column in [true, false] {
                if column && (cell.col + 1 == cell.cols || !p.can_resize_columns()) {
                    continue;
                }
                let edge = Divider {
                    index,
                    column,
                    rect: r,
                };
                let response = ui.interact(
                    edge.handle().translate(origin),
                    edge.id(ui, v.revision),
                    Interaction::click_and_drag(),
                );
                if response.hovered() {
                    ui.ctx().set_cursor_icon(edge.cursor());
                }
                if !column && response.double_clicked() {
                    let mut size = p.cell_size(row.table_area)?;
                    size.minimum_height = 0.;
                    return Some(Action::Size(index, size));
                }
                if response.dragged() || response.drag_stopped() {
                    let pointer = response.interact_pointer_pos()?;
                    let center = response.drag_rect()?.center();
                    // Draw across the affected row, or to the end of the
                    // table's visible page fragment. Do not join columns of a
                    // multi-column section or different tables on the page.
                    let guide = visible
                        .iter()
                        .filter_map(|&other| {
                            let candidate = paper.rows.get(other)?;
                            let bounds = candidate.cell_rect?;
                            let q = doc.lines.get(other)?;
                            let same = if column {
                                candidate.page == row.page
                                    && (bounds.right() - r.right()).abs() < 0.1
                            } else {
                                q.cell?.row == cell.row
                                    && (bounds.bottom() - r.bottom()).abs() < 0.1
                                    && (bounds.top() - r.top()).abs() < 0.1
                            };
                            (same && q.same_table(p)).then_some(bounds)
                        })
                        .fold(r, Rect::union);
                    active = Some(Drag {
                        divider: edge,
                        guide,
                        original: p.cell_size(row.table_area)?,
                        anchor: center + (center - pointer) - origin,
                        scale,
                        cancelled: false,
                    });
                    hit = Some(response);
                }
            }
        }
    }
    let hit = hit?;
    let mut drag = active?;
    drag.cancelled |= scale != drag.scale || ui.input(|i| i.key_pressed(Key::Escape));
    if down {
        ui.ctx().data_mut(|s| s.insert_temp(key, drag));
    }
    if drag.cancelled || !(hit.dragged() || hit.drag_stopped()) {
        return None;
    }
    ui.ctx().set_cursor_icon(drag.divider.cursor());
    drag.update(ui, origin, hit.interact_pointer_pos()?, hit.drag_stopped())
}
