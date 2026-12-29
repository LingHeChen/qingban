//! Sidebar hits must precede the document (a click can change the page).
//! Paint the bitmaps *after* it, so this very frame's page textures can be
//! reused at no extra PDF decode or GPU upload cost. Native pages stay on
//! their owning thread. Only visible, still-missing tiles get a render budget.
use super::*;

// Page raster keys start at 240. Keep one replaceable thumbnail per page,
// regardless of the DPI or the number of widths visited during a resize.
pub(super) const SLOT: usize = 0;
const CACHE_BYTES: usize = 24 * 1024 * 1024;
const CACHE_PAGES: usize = 40;
const LONG_EDGE: f32 = 768.;

pub(super) fn best(v: &View, i: usize) -> Option<&PictureHandle> {
    v.rendered
        .iter()
        .filter(|&(&(page, _), _)| page == i)
        .max_by_key(|&(_, image)| image.size_vec2().x as usize)
        .map(|(_, image)| image)
}

struct Row {
    index: usize,
    bounds: Rect,
    selected: bool,
    hovered: bool,
}
impl Row {
    fn page(&self, size: [f32; 2]) -> Rect {
        let [pw, ph] = size;
        let scale = ((self.bounds.height() - 44.) / ph).min((self.bounds.width() - 34.) / pw);
        Rect::from_center_size(self.bounds.center() - vec2(0., 6.), vec2(pw, ph) * scale)
    }

    fn outline(&self, p: &Brush, rect: Rect) {
        p.rect_stroke(
            rect.expand(2.),
            3,
            Stroke::new(
                if self.selected { 1.8_f32 } else { 1.0_f32 },
                if self.selected {
                    GREEN
                } else if self.hovered {
                    SUB
                } else {
                    LINE
                },
            ),
            StrokeKind::Outside,
        );
        label(
            p,
            self.bounds.center_bottom() - vec2(0., 8.),
            Align2::CENTER_CENTER,
            self.index + 1,
            font(12.),
            if self.selected { GREEN } else { SUB },
        );
    }
}

fn target_width(page: Rect, density: f32) -> usize {
    // Discrete tiers avoid decoding a new bitmap for every pixel of resize.
    // Bound both axes, including long receipts with very narrow media boxes.
    let requested = page.width() * density;
    let tier = [210., 320., 448., 576.]
        .into_iter()
        .find(|&w| w >= requested)
        .unwrap_or(LONG_EDGE);
    tier.min(LONG_EDGE * page.width() / page.height()).max(1.) as usize
}

pub(super) struct Batch {
    clip: Rect,
    moving: bool,
    rows: Vec<Row>,
}
impl Batch {
    pub(super) fn new(clip: Rect, moving: bool) -> Self {
        Self {
            clip,
            moving,
            rows: Vec::new(),
        }
    }
    pub(super) fn add(&mut self, index: usize, bounds: Rect, selected: bool, hovered: bool) {
        // Scroller::show_rows includes a guard row. It still receives a
        // stable hit ID but must not open an offscreen native PDF page.
        if self.clip.intersects(bounds) {
            self.rows.push(Row {
                index,
                bounds,
                selected,
                hovered,
            });
        }
    }

    pub(super) fn paint(mut self, ui: &Pane, d: &Pdf, v: &mut View) {
        let Some((first, last)) = self.rows.first().zip(self.rows.last()) else {
            return;
        };
        let visible = first.index..=last.index;
        v.pdf.thumbnail_errors.retain(|i| visible.contains(i));
        // Never starve a cold sidebar during a long gesture. Use already
        // decoded pages immediately, fill holes before sharpening scaled tiles.
        let moving = self.moving || v.pdf.flow.quick() || sidebar::dragging(v);
        let start = Instant::now();
        let mut budget = if moving { 1 } else { 4 };
        self.rows
            .sort_unstable_by_key(|r| (best(v, r.index).is_some(), r.index.abs_diff(v.index)));
        let painter = ui.painter().with_clip_rect(self.clip);
        for r in self.rows {
            let i = r.index;
            // Deleting or reordering pages can change the list on this frame.
            let Some(page) = d.pages.get(i) else { continue };
            let rect = r.page(page.size());
            r.outline(&painter, rect);
            if !rect.is_positive() || !rect.intersects(self.clip) {
                continue;
            }
            let width = target_width(rect, ui.ctx().pixels_per_point());
            let cached = best(v, i);
            let needs_image =
                cached.is_none_or(|image| !moving && (image.size_vec2().x as usize) < width);
            if needs_image && !v.pdf.thumbnail_errors.contains(&i) {
                if budget == 0 {
                    ui.ctx().request_repaint();
                } else {
                    match page.render(width) {
                        Ok((size, bytes)) => {
                            v.rendered
                                .insert((i, SLOT), PictureHandle::from_rgba(size, bytes));
                        }
                        Err(e) => {
                            // A damaged page must not keep requesting frames
                            // or prevent the next visible page from rendering.
                            v.pdf.thumbnail_errors.push(i);
                            v.message(e.to_string());
                        }
                    }
                    budget -= 1;
                    if start.elapsed() >= Duration::from_millis(5) {
                        budget = 0;
                    }
                }
            }
            if let Some(image) = best(v, i) {
                painter.image(image, rect);
            } else {
                painter.rect_filled(rect, 1, HOVER);
                label(
                    &painter,
                    rect.center(),
                    Align2::CENTER_CENTER,
                    i + 1,
                    heavy(18.),
                    SUB,
                );
            }
        }
        let mut count = 0;
        let mut bytes = 0;
        for (&(_, slot), image) in &v.rendered {
            if slot == SLOT {
                count += 1;
                bytes += image.byte_size();
            }
        }
        if count > CACHE_PAGES || bytes > CACHE_BYTES {
            v.rendered
                .retain(|&(i, slot), _| slot != SLOT || visible.contains(&i));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn frame(ctx: &CanvasContext, d: &mut Pdf, v: &mut View, events: Vec<Event>) -> DocumentFrame {
        let frame = FrameInput {
            screen_rect: Some(Rect::from_min_size(Location::ZERO, vec2(1160., 774.))),
            time: Some(ctx.frame_id() as f64 / 60.),
            events,
            ..Default::default()
        };
        ctx.run(frame, |ctx| {
            show(&mut Pane::root(ctx), d, v, &mut Command::None);
        })
    }

    #[test]
    fn pdf_thumbnails_see_body_in_same_frame_and_fill_visible_pages_during_motion() -> Result<()> {
        let mut d = Pdf::read(Kind::Pdf.example().1)?;
        d.pages = vec![d.pages[0].clone(); 100];
        let ctx = CanvasContext::default();
        let mut v = View::new(Kind::Pdf);
        let mut events = vec![
            Event::PointerMoved(pos2(660., 320.)),
            Event::Magnify {
                delta: 0.08,
                smart: false,
            },
        ];
        // Four rows intersect this viewport. Even while pinching, one more
        // missing tile is filled per frame without touching the guard row.
        for tiles in 1..=4 {
            let output = frame(&ctx, &mut d, &mut v, std::mem::take(&mut events));
            assert!(v.pdf.flow.quick());
            assert!(!v.rendered.contains_key(&(0, SLOT)));
            let main = best(&v, 0).context("正文未出图")?;
            let copies = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    Primitive::Picture(r, image) if Arc::ptr_eq(image, &main.0) => Some(*r),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(copies.len(), 2);
            assert!(copies.iter().any(|r| r.right() < 174.));
            assert!(copies.iter().any(|r| r.left() > 174.));
            assert_eq!(v.rendered.len(), 1 + tiles.min(3));
            assert!(v.rendered.keys().all(|&(i, _)| i < 4));
        }
        Ok(())
    }

    #[test]
    fn pdf_thumbnails_resize_keeps_first_page_visible_and_reuses_tiles() -> Result<()> {
        let ctx = CanvasContext::default();
        let mut d = Pdf::read(Kind::Pdf.example().1)?;
        d.pages = vec![d.pages[0].clone(); 100];
        let mut v = View::new(Kind::Pdf);
        for i in [0, 1, 0] {
            v.goto(i);
            frame(&ctx, &mut d, &mut v, vec![]);
            let mut full_pages = v.rendered.keys().filter(|(_, w)| *w != SLOT);
            assert_eq!(full_pages.next().map(|(page, _)| *page), Some(i));
            assert!(full_pages.next().is_none(), "整页适配时不应光栅化相邻页");
        }
        v.pdf.width_mode = true;
        let press = |x, pressed| Event::PointerButton {
            pos: pos2(x, 330.),
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(
            &ctx,
            &mut d,
            &mut v,
            vec![Event::PointerMoved(pos2(174., 330.))],
        );
        frame(&ctx, &mut d, &mut v, vec![press(174., true)]);
        let old = best(&v, 0).context("无首页")?.0.clone();
        let old_tile = v.rendered[&(1, SLOT)].size_vec2().x;
        let output = frame(
            &ctx,
            &mut d,
            &mut v,
            vec![Event::PointerMoved(pos2(420., 330.))],
        );
        assert_eq!(v.rail.preferred, Some(420.));
        assert!(output.shapes.iter().any(|s| matches!(&s.shape,
            Primitive::Picture(r, image) if Arc::ptr_eq(image,&old)
                && (r.center().x - 210.).abs() < 1. && r.top() > 39. && r.height() > 200.
        )));
        assert_eq!(v.rendered[&(1, SLOT)].size_vec2().x, old_tile);
        frame(&ctx, &mut d, &mut v, vec![press(420., false)]);
        assert!(!sidebar::dragging(&v));
        for _ in 0..7 {
            frame(&ctx, &mut d, &mut v, vec![]);
        }
        assert!(v.rendered[&(1, SLOT)].size_vec2().x > old_tile);
        assert!(!v.changed);
        Ok(())
    }
}
