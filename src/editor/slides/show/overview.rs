//! Audience-facing overview. Hidden pages, notes and editable placeholder
//! prompts must never leak into thumbnails projected to a meeting room.
use super::*;

pub(super) struct Overview {
    pages: Vec<usize>,
    current: usize,
    custom: bool,
    focus: usize,
    reveal: bool,
}
impl Overview {
    pub(super) fn new(d: &Deck, current: usize, route: Option<&[usize]>) -> Option<Self> {
        let custom = route.is_some();
        let pages: Vec<_> = if let Some(pages) = route {
            pages.to_vec()
        } else {
            d.slides
                .iter()
                .enumerate()
                .filter_map(|(i, s)| (!s.scene.hidden).then_some(i))
                .collect()
        };
        if pages.is_empty() {
            return None;
        }
        let focus = if custom {
            current
        } else {
            pages.partition_point(|&p| p < current).min(pages.len() - 1)
        };
        Some(Self {
            pages,
            custom,
            current,
            focus,
            reveal: true,
        })
    }
    pub(super) fn draw(&mut self, ui: &mut Pane, d: &Deck, v: &mut View) -> Option<usize> {
        let r = ui.max_rect();
        let p = &ui.painter().clone();
        p.rect_filled(r, 0, rgb(0x182124));
        let header = Rect::from_min_size(r.min, vec2(r.width(), 58.));
        label(
            p,
            header.left_center() + vec2(22., 0.),
            Align2::LEFT_CENTER,
            "幻灯片总览",
            heavy(18.),
            PAPER,
        );
        if r.width() >= 720. {
            label(
                p,
                header.left_center() + vec2(152., 0.),
                Align2::LEFT_CENTER,
                "方向键选择    Enter 跳转    Esc 返回",
                font(13.),
                rgb(0xc0ced2),
            );
        }
        let back = Rect::from_center_size(header.right_center() - vec2(61., 0.), vec2(92., 32.));
        let response = hit(ui, back, "overview-back").on_hover_cursor(Cursor::PointingHand);
        p.rect_filled(
            back,
            6,
            PAPER.fade(if response.hovered() { 0.21 } else { 0.1 }),
        );
        label(
            p,
            back.center(),
            Align2::CENTER_CENTER,
            "返回放映",
            font(13.5),
            PAPER,
        );
        let area = Rect::from_min_max(header.left_bottom() + vec2(16., 4.), r.max - vec2(9., 12.));
        let key =
            |k| ui.is_enabled() && ui.input(|i| i.modifiers == Modifiers::NONE && i.key_pressed(k));
        if response.clicked() || key(Key::Escape) {
            return Some(self.current);
        }
        if !area.is_positive() {
            return None;
        }
        let columns = ((area.width() / 224.).floor() as usize)
            .clamp(1, 7)
            .min(self.pages.len());
        let width = (area.width() - 9.) / columns as f32;
        let preview_width = (width - 21.).max(1.);
        let scale = (preview_width / d.width).min(204. / d.height);
        let size = vec2(d.width, d.height) * scale;
        let step = size.y + 52.;
        let scroll = columns * ((area.height() / step).floor() as usize).max(1);
        let last = self.pages.len() - 1;
        let next = if key(Key::Home) {
            0
        } else if key(Key::End) {
            last
        } else if key(Key::ArrowLeft) {
            self.focus.saturating_sub(1)
        } else if key(Key::ArrowRight) {
            self.focus + 1
        } else if key(Key::ArrowUp) {
            self.focus.saturating_sub(columns)
        } else if key(Key::ArrowDown) {
            self.focus + columns
        } else if key(Key::PageDown) {
            self.focus + scroll
        } else if key(Key::PageUp) {
            self.focus.saturating_sub(scroll)
        } else {
            self.focus
        }
        .min(last);
        if next != self.focus {
            self.focus = next;
            self.reveal = true;
        }
        if key(Key::Enter) || key(Key::Space) {
            return Some(if self.custom {
                self.focus
            } else {
                self.pages[self.focus]
            });
        }
        let rows = self.pages.len().div_ceil(columns);
        let mut panel = sub(ui, area, "show-overview");
        let mut selected = None;
        Scroller::vertical()
            .id_salt("overview-scroll")
            .show_viewport(&mut panel, |u, viewport| {
                let origin = u.max_rect().min;
                let row = |n: usize| {
                    Rect::from_min_size(
                        origin + vec2(0., step * n as f32),
                        vec2(columns as f32 * width, step),
                    )
                };
                u.set_min_size(vec2(columns as f32 * width, rows as f32 * step));
                if std::mem::take(&mut self.reveal) {
                    u.scroll_to_rect(row(self.focus / columns), None);
                }
                let first = (viewport.top() / step).floor() as usize;
                let end = (viewport.bottom() / step).ceil() as usize;
                for idx in
                    first.min(rows) * columns..(end.min(rows) * columns).min(self.pages.len())
                {
                    let page = self.pages[idx];
                    let slot = if self.custom { idx } else { page };
                    let tile = Rect::from_min_size(
                        row(idx / columns).min + vec2((idx % columns) as f32 * width, 0.),
                        vec2(width, step),
                    )
                    .shrink(4.);
                    let preview = Rect::from_center_size(tile.center() - vec2(0., 13.), size);
                    let tile_hit =
                        hit(u, tile, ("overview", slot)).on_hover_cursor(Cursor::PointingHand);
                    let focused = self.focus == idx;
                    let outline = if focused {
                        rgb(0x61d8b7)
                    } else if tile_hit.hovered() {
                        PAPER
                    } else {
                        rgb(0x647073)
                    };
                    if tile_hit.hovered() {
                        u.painter().rect_filled(tile, 6, PAPER.fade(0.07));
                    }
                    super::super::draw(u, preview, d.width, &d.slides[page], v, false);
                    u.painter().rect_stroke(
                        preview.expand(2.),
                        2,
                        Stroke::new(if focused { 2.5 } else { 1. }, outline),
                        StrokeKind::Middle,
                    );
                    label(
                        u.painter(),
                        tile.center_bottom() - vec2(0., 12.),
                        Align2::CENTER_CENTER,
                        if slot == self.current {
                            format!("第 {} 页 · 当前", slot + 1)
                        } else {
                            format!("第 {} 页", slot + 1)
                        },
                        font(13.),
                        if focused { outline } else { PAPER },
                    );
                    if tile_hit.clicked() {
                        selected = Some(slot);
                    }
                }
            });
        selected
    }
}
