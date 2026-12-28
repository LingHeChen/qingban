//! A drag stays captured by its first field. Hit-test the current visible
//! fields with their actual shaped layouts, including after scrolling.
use super::*;

// Keep display time out of Selection: changing that value itself requests
// another layout of the GPUI toolbar in the same display frame.
#[derive(Clone, Copy)]
struct ScrollTime(f64);

pub(in crate::editor::word) struct Drag {
    position: Option<Location>,
    press: bool,
    unit: Option<UnitDrag>,
    extend: Option<Point>,
    down: bool,
    nearest: Option<(f32, Point)>,
}
impl Drag {
    pub(in crate::editor::word) fn begin(ui: &Pane, v: &mut View, base: Id) -> Self {
        let (pointer, press, shift, composing) = ui.input(|i| {
            (
                i.pointer,
                i.events.iter().any(|e| {
                    matches!(
                        e,
                        Event::PointerButton {
                            button: PointerButton::Primary,
                            pressed: true,
                            ..
                        }
                    )
                }),
                i.modifiers.shift,
                i.preedit.is_some(),
            )
        });
        let press = press && !composing;
        let down = ui.is_enabled() && !composing && pointer.primary_down();
        if press || composing || !down && !pointer.any_released() {
            v.word_selection.dragging = None;
        }
        if press {
            ui.ctx().data_mut(|s| s.remove::<ScrollTime>(base));
        }
        let extend = if press && shift {
            v.word_selection.cross.map(|(a, _)| a).or_else(|| {
                let id = base.with(("paragraph", v.revision, v.index));
                TextField::range(ui.ctx(), id).map(|r| (v.index, r.secondary.index))
            })
        } else {
            None
        };
        let position = if press || v.word_selection.dragging.is_some() {
            pointer.interact_pos()
        } else {
            None
        };
        let unit = v
            .word_selection
            .dragging
            .filter(|_| matches!(pointer.primary_click_count(), 2 | 3))
            .and_then(|((j, _), _)| {
                TextField::unit_drag(ui.ctx(), base.with(("paragraph", v.revision, j)))
            });
        Self {
            position,
            press,
            unit,
            extend,
            down,
            nearest: None,
        }
    }
    pub(in crate::editor::word) fn observe(
        &mut self,
        v: &mut View,
        j: usize,
        out: &FieldResult,
        clip: Rect,
        cell: Option<Rect>,
    ) {
        let Some(pos) = self.position else {
            return;
        };
        let target = cell.unwrap_or(out.response.rect);
        if !clip.intersects(target) && !clip.intersects(out.response.rect) {
            return;
        }
        if (out.response.dragged() || out.response.drag_stopped())
            && let Some((_, active)) = &mut v.word_selection.dragging
        {
            *active = true;
        }
        let distance = if cell.is_some() && target.contains(pos) {
            // Within a tall cell, prefer its own text over an adjacent row,
            // but keep the nearest paragraph in a multiparagraph cell.
            -1. / (1. + out.response.rect.distance_sq_to_pos(pos))
        } else {
            out.response.rect.distance_sq_to_pos(pos)
        };
        let starts = self.press && out.response.interact_pointer_pos().is_some();
        if !starts && self.nearest.is_some_and(|(best, _)| best <= distance) {
            return;
        }
        let delta = pos - out.paragraph_pos;
        let at = out.paragraph.cursor_from_pos(delta);
        let head = (
            j,
            if self.unit.is_some() {
                TextField::unit_index(&out.paragraph, delta, at)
            } else {
                at.index
            },
        );
        if starts {
            v.word_selection = Selection {
                dragging: Some((self.extend.unwrap_or(head), self.extend.is_some())),
                ..Selection::default()
            };
            v.graphic.close();
        }
        self.nearest = Some((distance, head));
    }
    pub(in crate::editor::word) fn released(&self, v: &View) -> bool {
        !self.down && self.position.is_some() && v.word_selection.dragging.is_some()
    }
    pub(in crate::editor::word) fn finish(self, ui: &mut Pane, d: &Word, v: &mut View, base: Id) {
        let Some((mut anchor, active)) = v.word_selection.dragging else {
            return;
        };
        if !self.down {
            v.word_selection.dragging = None;
        }
        if !active {
            return;
        }
        let cross = v.word_selection.cross;
        if let Some((_, mut head)) = self.nearest
            && (anchor.0 != head.0 || self.extend.is_some() || cross.is_some())
        {
            if let Some(unit) = self.unit {
                let r = unit.extend(&d.lines[head.0].text, head.1, head.0.cmp(&anchor.0));
                anchor.1 = r.secondary.index;
                head.1 = r.primary.index;
            }
            if cross != Some((anchor, head)) {
                // Do not leave an off-screen anchor field in charge of editing.
                let cursor = focus(v, d, anchor, head);
                v.jump = false;
                v.focus = None;
                v.word_reveal = None;
                if anchor.0 == head.0 {
                    v.word_range = Some((head.0, cursor.as_sorted_char_range()));
                }
                let id = base.with(("paragraph", v.revision, head.0));
                edit::focus(ui, id, cursor.secondary.index, cursor.primary.index);
                if v.word_selection.cross != cross {
                    ui.ctx().request_repaint();
                }
            }
        }
        if self.down
            && !self.press
            && let Some(pos) = self.position
        {
            scroll(ui, base, pos);
        }
    }
}

// Keep scrolling through page margins even when no text field is visible.
// The scroller requests another frame only while its offset keeps changing.
fn scroll(ui: &Pane, base: Id, pos: Location) {
    let clip = ui.clip_rect();
    if !clip.is_positive() || clip.shrink(18.).contains(pos) {
        return;
    }
    // Match the original 60 Hz speed, counting elapsed time only once when
    // GPUI relays several input batches or redraws the new selection. Bound
    // the first step after a stall so it cannot skip a screen of text.
    let elapsed = ui.input(|i| i.time).map_or(1., |now| {
        ui.ctx().data_mut(|s| {
            let last = s.get_temp::<ScrollTime>(base);
            s.insert_temp(base, ScrollTime(now));
            last.map_or(1., |t| ((now - t.0) * 60.).clamp(0., 2.) as f32)
        })
    });
    let edge = |at: f32, lo: f32, hi: f32| {
        if at < lo + 18. {
            lo - (lo + 18. - at).min(28.) * elapsed
        } else if at > hi - 18. {
            hi + (at - hi + 18.).min(28.) * elapsed
        } else {
            at
        }
    };
    let pt = pos2(
        edge(pos.x, clip.left(), clip.right()),
        edge(pos.y, clip.top(), clip.bottom()),
    );
    ui.scroll_to_rect(Rect::from_min_size(pt, Delta::ZERO), None);
}
