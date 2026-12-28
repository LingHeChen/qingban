//! Dragging an outline uses the same formula-aware engine as cut and paste,
//! but never reads or overwrites the system or application clipboard.
use super::*;

pub(super) struct Drag {
    source: Area,
    grab: Coord,
    offset: Delta,
    copy: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Drop {
    pub source: Area,
    pub to: Area,
    pub copy: bool,
}

impl Drag {
    /// Attach to the real outline, not to a viewport or frozen-pane clip.
    pub(super) fn near(outline: Rect, point: Location) -> bool {
        outline.expand(2.5).contains(point) && !outline.shrink(2.5).contains(point)
    }
    pub(super) fn start(
        source: Area,
        press: Location,
        at: Coord,
        cell: impl Fn(Coord) -> Rect,
        copy: bool,
    ) -> Self {
        let grab = (
            at.0.clamp(source.lo.0, source.hi.0),
            at.1.clamp(source.lo.1, source.hi.1),
        );
        // Map the grip to the cell centre. Otherwise a one-pixel slip across
        // the line would already move the range by one column.
        let offset = cell(grab).center() - press;
        Self {
            source,
            grab,
            offset,
            copy,
        }
    }

    pub(super) fn update(
        &mut self,
        u: &Pane,
        point: Location,
        coordinate: impl Fn(Location) -> Coord,
    ) -> Option<Drop> {
        let at = coordinate(point + self.offset);
        let a = self.source;
        let (rows, cols) = (a.hi.0 - a.lo.0, a.hi.1 - a.lo.1);
        let lo = (
            at.0.saturating_sub(self.grab.0 - a.lo.0)
                .min(ROWS - 1 - rows),
            at.1.saturating_sub(self.grab.1 - a.lo.1)
                .min(COLS - 1 - cols),
        );
        // Latch copy if the user lets go of the modifier just before release.
        self.copy |= u.input(|i| i.modifiers.command);
        (lo != a.lo).then_some(Drop {
            source: a,
            to: Area {
                lo,
                hi: (lo.0 + rows, lo.1 + cols),
                slot: 0,
            },
            copy: self.copy,
        })
    }
}

impl Drop {
    fn verb(&self) -> &'static str {
        if self.copy { "复制" } else { "移动" }
    }

    pub(super) fn outline(&self, p: &Brush, rect: Rect) {
        let tint = if self.copy { rgb(0x1764d9) } else { GREEN };
        p.rect_filled(rect, 0, tint.fade(0.08));
        p.rect_stroke(rect, 0, Stroke::new(2., tint), StrokeKind::Inside);
    }

    pub(super) fn hint(&self, u: &Pane, cells: Rect, at: Location) {
        let caption = format!("{}到 {}  ·  Esc 取消", self.verb(), self.to.address(None));
        let p = u.painter().with_clip_rect(cells);
        let size = vec2(
            p.layout_no_wrap(caption.clone(), font(12.), TEXT).size().x + 22.,
            27.,
        );
        let start = pos2(
            (at.x + 13.).min(cells.right() - size.x).max(cells.left()),
            (at.y + 18.).min(cells.bottom() - size.y).max(cells.top()),
        );
        let r = Rect::from_min_size(start, size);
        frame(&p, r, 5, WHITE, LINE);
        label(
            &p,
            r.center(),
            Align2::CENTER_CENTER,
            caption,
            font(12.),
            TEXT,
        );
    }
}

/// Keep the result separate from the live workbook until the user accepts
/// overwriting existing data. Cancelling simply drops this snapshot.
pub(super) struct Candidate {
    pub intent: Drop,
    pub sheets: Vec<Sheet>,
    pub changed: bool,
    pub occupied: usize,
}

impl Candidate {
    pub(super) fn ready(self, tab: &mut Tab) {
        if !self.changed {
            tab.view.message("目标内容相同，未修改");
        } else if self.occupied > 0 {
            tab.view.grid.overwrite = Some(self);
        } else {
            self.apply(tab);
        }
    }
    fn apply(self, tab: &mut Tab) {
        let Body::Sheet(book) = &mut tab.body else {
            return;
        };
        let v = &mut tab.view;
        book.sheets = self.sheets;
        v.grid
            .pick(self.intent.to.lo, self.intent.to.hi, false, false);
        v.grid.old_ext = None;
        v.jump = true;
        v.message(format!(
            "已{}到 {} · 可撤销",
            self.intent.verb(),
            self.intent.to.address(None)
        ));
        v.edit();
        tab.record();
    }
}

pub(super) fn poll(ctx: &CanvasContext, tab: &mut Tab) {
    let Some(candidate) = tab.view.grid.overwrite.take() else {
        return;
    };
    let mut confirm = false;
    let mut cancel = false;
    let dialog = Modal::new(Id::new(("drag-cells", tab.id)))
        .backdrop_color(Ink::from_black_alpha(40))
        .frame(Frame::new().fill(WHITE).corner_radius(12).inner_margin(20))
        .show(ctx, |u| {
            u.set_width(378.);
            u.spacing_mut().item_spacing = vec2(8., 12.);
            u.label(
                Caption::new(format!(
                    "覆盖目标区域的 {} 个非空单元格？",
                    candidate.occupied
                ))
                .font(heavy(16.)),
            );
            let d = candidate.intent;
            u.label(format!(
                "将 {} {}到 {}",
                d.source.address(None),
                d.verb(),
                d.to.address(None)
            ));
            u.horizontal(|u| {
                cancel = action(u, None, "取消", false);
                confirm = action(u, None, "确认覆盖", true);
            });
        });
    if cancel || dialog.should_close() {
        tab.view.message("已取消，原内容保留");
    } else if confirm {
        candidate.apply(tab);
    } else {
        tab.view.grid.overwrite = Some(candidate);
        return;
    }
    ctx.request_repaint();
}
