//! The visible table geometry is shared by the dots, hit targets and guide
//! lines. Nothing is added to the Markdown document until the user clicks.
use super::*;
use table::Insert;

#[derive(Default)]
pub(super) struct Edges(Vec<Band>);

struct Band {
    first: usize,
    rect: Rect,
    handles: Vec<Handle>,
}

struct Handle {
    center: Location,
    at: usize,
    action: Insert,
}

impl Edges {
    pub(super) fn row(
        &mut self,
        first: usize,
        index: usize,
        rect: Rect,
        cells: &[live::Cell],
        columns: &[(f32, Arc<ParagraphLayout>)],
    ) {
        if self.0.last().is_none_or(|table| table.first != first) {
            self.0.push(Band {
                first,
                rect,
                handles: Vec::new(),
            });
        }
        let table = self.0.last_mut().unwrap();
        table.rect = table.rect.union(rect);
        // The header is always first. Each horizontal boundary inserts below
        // its preceding row, including the one immediately below the header.
        table.handles.push(Handle {
            center: rect.left_bottom() - vec2(11., 0.),
            at: cells[0].start,
            action: Insert::Below,
        });
        if first != index {
            return;
        }
        let mut center = rect.left_top() - vec2(0., 11.);
        table.handles.push(Handle {
            center,
            at: cells[0].start,
            action: Insert::Left,
        });
        for (cell, (width, _)) in cells.iter().zip(columns) {
            center.x += width;
            table.handles.push(Handle {
                center,
                at: cell.start,
                action: Insert::Right,
            });
        }
    }

    pub(super) fn show(&self, ui: &Pane) -> Option<(usize, Insert)> {
        if !ui.is_enabled() || Popup::is_any_open(ui.ctx()) {
            return None;
        }
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let p = ui.painter();
        for band in &self.0 {
            let near = pointer.is_some_and(|pos| band.rect.expand(24.).contains(pos));
            for h in &band.handles {
                let c = h.center;
                if !ui.clip_rect().contains(c) {
                    continue;
                }
                // Register the targets before hover, so even a quick tap on a
                // trackpad lands here instead of moving the document caret.
                let row = matches!(h.action, Insert::Below);
                let hit = ui.interact(
                    Rect::from_center_size(c, Delta::splat(24.)),
                    ui.id()
                        .with(("md-insert", h.at, row, matches!(h.action, Insert::Left))),
                    Interaction::click(),
                );
                if !hit.hovered() {
                    if near {
                        p.circle_filled(c, 2.2, pair(0x95b4ac, 0x719e94));
                    }
                    continue;
                }
                let end = if row {
                    pos2(band.rect.right(), c.y)
                } else {
                    pos2(c.x, band.rect.bottom())
                };
                p.line_segment([c, end], Stroke::new(1.6, GREEN));
                p.circle_filled(c, 9.5, GREEN);
                for axis in [vec2(4.25, 0.), vec2(0., 4.25)] {
                    p.line_segment([c - axis, c + axis], Stroke::new(1.8, WHITE));
                }
                if hit
                    .on_hover_cursor(Cursor::PointingHand)
                    .on_hover_text(if row { "插入一行" } else { "插入一列" })
                    .clicked()
                {
                    return Some((h.at, h.action));
                }
            }
        }
        None
    }
}
