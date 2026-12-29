use super::*;
use crop::{corner, corners, shifted};

pub(super) struct Page {
    image: PictureHandle,
    pub(super) points: [f32; 2],
    pub(super) restorable: bool,
    drag: Option<(Rect, Location)>,
}

impl Page {
    pub(super) fn new(data: PageTrimPreview) -> Self {
        Self {
            image: PictureHandle::from_rgba(data.pixels, data.rgba),
            points: data.points,
            restorable: data.restorable,
            drag: None,
        }
    }

    fn selection(&self, op: Option<PageTrim>) -> Rect {
        if let Some(PageTrim::Margins([left, top, right, bottom])) = op
            && op.is_some_and(|value| value.size(self.points).is_ok())
        {
            let [w, h] = self.points;
            Rect::from_min_max(
                pos2(left / w, top / h),
                pos2(1. - right / w, 1. - bottom / h),
            )
        } else {
            Rect::from_min_size(pos2(0., 0.), Delta::splat(1.))
        }
    }

    fn margins(&self, rect: Rect) -> [String; 4] {
        let [w, h] = self.points;
        [
            rect.left() * w,
            rect.top() * h,
            (1. - rect.right()) * w,
            (1. - rect.bottom()) * h,
        ]
        .map(|pt| format!("{:.2}", pt.max(0.) / PT_PER_MM))
    }

    pub(super) fn draw(
        &mut self,
        u: &mut Pane,
        available: Delta,
        op: Option<PageTrim>,
    ) -> Option<[String; 4]> {
        let [w, h] = self.points;
        let (bounds, hit) = u.allocate_exact_size(available, Interaction::click_and_drag());
        let fit = bounds.shrink(11.);
        let scale = (fit.width() / w).min(fit.height() / h);
        let image = Rect::from_center_size(fit.center(), vec2(w, h) * scale);
        let p = u.painter();
        p.rect_filled(bounds, 6, pair(0xe7ecee, 0x151b1f));
        p.rect_filled(image, 0, PAPER);
        p.image(&self.image, image);
        if matches!(op, Some(PageTrim::Restore)) {
            p.rect_stroke(image, 0, Stroke::new(1., LINE), StrokeKind::Inside);
            return None;
        }
        let screen = |rect: Rect| {
            Rect::from_min_max(
                image.min + vec2(rect.left() * image.width(), rect.top() * image.height()),
                image.min + vec2(rect.right() * image.width(), rect.bottom() * image.height()),
            )
        };
        let norm = |at: Location| {
            pos2(
                ((at.x - image.left()) / image.width()).clamp(0., 1.),
                ((at.y - image.top()) / image.height()).clamp(0., 1.),
            )
        };
        let mut rect = self.selection(op);
        let mut changed = None;
        if let (Some(range), Some(last)) = (hit.drag_rect(), hit.interact_pointer_pos()) {
            if self.drag.is_none() || hit.drag_started_by(PointerButton::Primary) {
                let first = range.min + (range.max - last);
                if image.expand(11.).contains(first) {
                    self.drag = Some((rect, first));
                    u.memory_mut(|m| m.stop_text_input());
                }
            }
            if let Some((prior, first)) = self.drag {
                let old = screen(prior);
                let next = match corner(old, first) {
                    Some(i) => {
                        let a = corners(prior)[(i + 2) % 4];
                        let b = norm(last);
                        Rect::from_min_max(
                            pos2(a.x.min(b.x), a.y.min(b.y)),
                            pos2(a.x.max(b.x), a.y.max(b.y)),
                        )
                    }
                    None if old.contains(first) => {
                        let by = last - first;
                        shifted(prior, vec2(by.x / image.width(), by.y / image.height()))
                    }
                    None => {
                        let a = norm(first);
                        let b = norm(last);
                        Rect::from_min_max(
                            pos2(a.x.min(b.x), a.y.min(b.y)),
                            pos2(a.x.max(b.x), a.y.max(b.y)),
                        )
                    }
                };
                if screen(next).width() >= 12. && screen(next).height() >= 12. {
                    rect = next;
                    changed = Some(self.margins(next));
                }
            }
        }
        if hit.drag_stopped() {
            self.drag = None;
        }
        let selected = screen(rect);
        if let Some(pos) = hit.hover_pos() {
            hit.on_hover_cursor(match corner(selected, pos) {
                Some(0 | 2) => Cursor::ResizeNwSe,
                Some(_) => Cursor::ResizeNeSw,
                None if selected.contains(pos) => Cursor::Grab,
                _ => Cursor::Crosshair,
            });
        }
        for mask in [
            Rect::from_min_max(image.min, pos2(image.right(), selected.top())),
            Rect::from_min_max(pos2(image.left(), selected.bottom()), image.max),
            Rect::from_min_max(pos2(image.left(), selected.top()), selected.left_bottom()),
            Rect::from_min_max(selected.right_top(), pos2(image.right(), selected.bottom())),
        ] {
            if mask.is_positive() {
                p.rect_filled(mask, 0, rgb(0x14292b).fade(0.6));
            }
        }
        p.rect_stroke(selected, 0, Stroke::new(1.5, GREEN), StrokeKind::Inside);
        for c in corners(selected) {
            frame(
                p,
                Rect::from_center_size(c, Delta::splat(9.)),
                2,
                PAPER,
                GREEN,
            );
        }
        changed
    }
}
