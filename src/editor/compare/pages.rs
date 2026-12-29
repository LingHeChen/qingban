use super::*;
use job::Preview;
use visual::Summary;

pub(super) struct Pages {
    pub stats: Arc<[Summary]>,
    pub changed: Vec<usize>,
    pub printable: bool,
    pub index: usize,
    pub loading: bool,
    pub image: Option<Preview>,
    pub error: Option<String>,
    marks: bool,
    only_changes: bool,
    zoom: f32,
    pan: Delta,
}
impl Default for Pages {
    fn default() -> Self {
        Self {
            stats: Arc::default(),
            changed: Vec::new(),
            printable: false,
            index: 0,
            loading: false,
            image: None,
            error: None,
            marks: true,
            only_changes: false,
            zoom: 1.,
            pan: Delta::ZERO,
        }
    }
}
impl Pages {
    pub fn load(&mut self, stats: Arc<[Summary]>, printable: bool) {
        self.changed = stats
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.changed().then_some(i))
            .collect();
        self.index = self.changed.first().copied().unwrap_or(0);
        self.stats = stats;
        self.printable = printable;
        self.loading = true;
    }
    pub fn go(&mut self, i: usize) -> bool {
        if i >= self.stats.len() || i == self.index && self.error.is_none() {
            return false;
        }
        if !self.stats[i].changed() {
            self.only_changes = false;
        }
        self.loading = true;
        self.error = None;
        self.image = None;
        self.index = i;
        self.fit();
        true
    }
    pub fn fit(&mut self) {
        self.pan = Delta::ZERO;
        self.zoom = 1.;
    }
    pub fn zoomed(&self) -> bool {
        self.zoom > 1.001
    }

    fn controls(&mut self, ui: &mut Pane, r: Rect, action: &mut Action, step: i32) {
        let p = ui.painter().clone();
        p.rect_filled(r, 0, WHITE);
        line(&p, r.left_bottom(), r.right_bottom(), LINE);
        let y = r.center().y;
        let x = r.left() + 19.;
        let status = if self.changed.is_empty() {
            format!("共 {} 组 · 页面一致", self.stats.len())
        } else {
            format!(
                "{} 组变化  /  共 {} 组",
                self.changed.len(),
                self.stats.len()
            )
        };
        let count_w = if r.width() < 880. { 164. } else { 194. };
        let bounds = Rect::from_min_size(pos2(x, r.top()), vec2(count_w - 8., r.height()));
        label(
            &p.with_clip_rect(bounds),
            pos2(x, y),
            Align2::LEFT_CENTER,
            status,
            heavy(13.5),
            INK,
        );
        let right = r.right() - 14.;
        let mut flags = strip(
            ui,
            Rect::from_min_max(pos2(x + count_w, r.top()), pos2(right - 338., r.bottom())),
            "page-flags",
        );
        flags.spacing_mut().item_spacing.x = 16.;
        flags.horizontal_centered(|u| {
            if !self.changed.is_empty()
                && u.checkbox(&mut self.only_changes, Caption::new("仅看变化").size(13.))
                    .changed()
                && self.only_changes
                && !self.stats[self.index].changed()
            {
                let next = self.changed.partition_point(|&n| n < self.index);
                *action = Action::Preview(self.changed[next.min(self.changed.len() - 1)]);
            }
            u.checkbox(&mut self.marks, Caption::new("标记差异").size(13.))
                .on_hover_text("隐藏标记可查看原始配色");
        });
        let (at, len) = if self.only_changes && !self.changed.is_empty() {
            (
                self.changed
                    .partition_point(|&v| v < self.index)
                    .min(self.changed.len() - 1),
                self.changed.len(),
            )
        } else {
            (self.index, self.stats.len())
        };
        let button = |ui: &mut Pane, cx: f32, icon: Icon, tip: &str, enabled: bool| {
            let rect = Rect::from_center_size(pos2(cx, y), vec2(30., 29.));
            let resp = hit(ui, rect, ("cmp-button", icon));
            if enabled && resp.hovered() {
                p.rect_filled(rect, 5, HOVER);
            }
            on_center(
                &p,
                icon,
                rect.center(),
                16.,
                if enabled { TEXT } else { LIGHT },
            );
            enabled && resp.on_hover_text(tip).clicked()
        };
        let key = |k| ui.is_enabled() && ui.input(|i| i.key_pressed(k));
        let previous = step < 0 || key(Key::ArrowLeft) || key(Key::PageUp);
        let next = step > 0 || key(Key::ArrowRight) || key(Key::PageDown);
        let start = key(Key::Home);
        let end = key(Key::End);
        let mid = right - 259.;
        label(
            &p,
            pos2(mid, y),
            Align2::CENTER_CENTER,
            format!("{} / {}", at + 1, len),
            font(13.),
            INK,
        );
        let prev = button(ui, mid - 65., Icon::Left, "上一组    ←", at > 0);
        let more = button(ui, mid + 65., Icon::Right, "下一组    →", at + 1 < len);
        let new = if prev || previous {
            at.saturating_sub(1)
        } else if more || next {
            (at + 1).min(len - 1)
        } else if start {
            0
        } else if end {
            len - 1
        } else {
            at
        };
        if at != new {
            *action = Action::Preview(if self.only_changes {
                self.changed[new]
            } else {
                new
            });
        }
        line(
            &p,
            pos2(right - 162., y - 10.),
            pos2(right - 162., y + 10.),
            LINE,
        );
        let zoom = self.zoom;
        if button(ui, right - 134., Icon::Minus, "缩小", self.zoomed()) {
            self.zoom = (self.zoom / 1.25).max(1.);
        }
        if button(ui, right - 53., Icon::Plus, "放大", self.zoom < 5.) {
            self.zoom = (self.zoom * 1.25).min(5.);
        }
        if button(ui, right - 16., Icon::Fit, "适合窗口", self.zoomed()) {
            self.fit();
        }
        if self.zoom != zoom {
            self.pan = self.pan * (self.zoom / zoom);
            ui.ctx().request_repaint();
        }
        label(
            &p,
            pos2(right - 94., y),
            Align2::CENTER_CENTER,
            format!("{:.0}%", 100. * self.zoom),
            font(13.),
            TEXT,
        );
    }

    pub fn show(&mut self, ui: &mut Pane, r: Rect, action: &mut Action) {
        let top = Rect::from_min_size(r.min, vec2(r.width(), 44.));
        let body = Rect::from_min_max(top.left_bottom(), r.max);
        let step = if self.zoomed() {
            0
        } else {
            ui.page_turn("compare-pages", body, true)
        };
        self.controls(ui, top, action, step);
        let p = ui.painter().with_clip_rect(body);
        p.rect_filled(body, 0, WORK);
        let summary = &self.stats[self.index];
        let [cw, ch] = summary.canvas;
        let half = body.width() / 2.;
        let slot = vec2(half, (body.height() - 32.).max(1.));
        if let Some(zoom) = ui.gesture_zoom(body, self.zoom, 1., 5.)
            && let Some(pt) = ui.input(|i| i.pointer.interact_pos())
        {
            let center_x = body.left()
                + if pt.x < body.center().x {
                    half * 0.5
                } else {
                    half * 1.5
                };
            let relative = pt - pos2(center_x, body.top() + 32. + slot.y * 0.5);
            self.pan = relative - (relative - self.pan) * (zoom / self.zoom);
            self.zoom = zoom;
            ui.ctx().request_repaint();
        }
        let fit = ((slot.x - 32.) / cw).min((slot.y - 21.) / ch).max(0.001);
        let scale = fit * self.zoom;
        let canvas = vec2(cw, ch) * scale;
        let limit = ((canvas - slot) * 0.5 + vec2(16., 10.)).max(Delta::ZERO);
        self.pan.x = self.pan.x.clamp(-limit.x, limit.x);
        self.pan.y = self.pan.y.clamp(-limit.y, limit.y);
        let mut change = None;
        let mut shift = Delta::ZERO;
        let whole = summary.pair.pages.contains(&None) || summary.resized() || summary.pair.moved;
        for side in 0..2 {
            let x = body.left() + half * side as f32;
            let viewport = Rect::from_min_size(pos2(x, body.top() + 32.), slot);
            let q = p.with_clip_rect(viewport.intersect(body));
            let accent = [RED, GREEN][side];
            let tag = ["原稿", "修订稿"][side];
            let (Some(index), Some([w, h])) = (summary.pair.pages[side], summary.sizes[side])
            else {
                label(
                    &p,
                    viewport.center(),
                    Align2::CENTER_CENTER,
                    format!("{tag}无此页"),
                    heavy(15.),
                    SUB,
                );
                continue;
            };
            let y = body.top() + 19.;
            let button = Rect::from_center_size(pos2(x + 81., y), vec2(144., 26.));
            let jump = hit(ui, button, ("original", side));
            if jump.hovered() {
                p.rect_filled(button, 4, WHITE);
            }
            p.rect_filled(
                Rect::from_center_size(pos2(x + 22., y), vec2(4., 13.)),
                1,
                accent,
            );
            label(
                &p,
                pos2(x + 33., y),
                Align2::LEFT_CENTER,
                format!("{tag} · 第 {} 页", index + 1),
                heavy(13.),
                TEXT,
            );
            on_center(&p, Icon::Right, pos2(button.right() - 11., y), 13., SUB);
            if jump.on_hover_text("在源文件中定位").clicked() {
                *action = Action::Locate(side, index, summary.parts[side]);
            }
            label(
                &p,
                pos2(x + half - 19., y),
                Align2::RIGHT_CENTER,
                format!("{:.1} × {:.1} mm", w * 25.4 / 72., h * 25.4 / 72.),
                font(12.),
                SUB,
            );
            if let Some(e) = &self.error {
                label(
                    &q,
                    viewport.center(),
                    Align2::CENTER_CENTER,
                    truncate(e, 25),
                    font(14.),
                    RED,
                );
                continue;
            }
            let Some(img) = &self.image else {
                label(
                    &q,
                    viewport.center(),
                    Align2::CENTER_CENTER,
                    "正在载入页面…",
                    font(14.),
                    SUB,
                );
                continue;
            };
            let mark = self
                .marks
                .then_some(&img.marked[side])
                .and_then(Option::as_ref);
            let Some(texture) = mark.or(img.raw[side].as_ref()) else {
                continue;
            };
            let start = viewport.center() - canvas * 0.5 + self.pan;
            let paper = Rect::from_min_size(start, vec2(w, h) * scale);
            q.rect_filled(
                paper.translate(vec2(0., 1.)).expand(1.),
                0,
                pair(0xdce3e4, 0x363e41),
            );
            q.rect_filled(paper, 0, PAPER);
            q.image(texture, paper);
            if whole && self.marks {
                q.rect_stroke(paper, 0, Stroke::new(1.7_f32, accent), StrokeKind::Inside);
            }
            if self.marks {
                for region in summary.regions.iter().filter(|r| r.visible[side]) {
                    let [rx, ry, rw, rh] = region.rect;
                    let rect =
                        Rect::from_min_size(start + vec2(rx, ry) * scale, vec2(rw, rh) * scale)
                            .expand(2.)
                            .intersect(paper);
                    if rect.is_positive() && rect.intersects(viewport) {
                        q.rect_stroke(rect, 1, Stroke::new(1.05_f32, accent), StrokeKind::Inside);
                    }
                }
            }
            let h = ui.interact(
                viewport,
                ui.id().with(("page-drag", side)),
                Interaction::click_and_drag(),
            );
            if h.hovered() || h.dragged() {
                h.on_hover_cursor(if h.dragged() {
                    Cursor::Grabbing
                } else if self.zoomed() {
                    Cursor::Grab
                } else {
                    Cursor::PointingHand
                });
                if self.zoomed() {
                    shift += h.drag_delta() + ui.input(|i| i.scroll);
                }
                if h.clicked()
                    && let Some(pos) = h.interact_pointer_pos()
                {
                    change = Some(if self.zoomed() {
                        (1., Delta::ZERO)
                    } else {
                        (2.5, (viewport.center() - pos) * 2.5)
                    });
                }
            }
        }
        line(
            &p,
            body.center_top(),
            body.center_bottom(),
            pair(0xdce3e4, 0x363e41),
        );
        if let Some((zoom, pan)) = change {
            self.zoom = zoom;
            self.pan = pan;
            ui.ctx().request_repaint();
        }
        if shift != Delta::ZERO {
            self.pan += shift;
            ui.ctx().request_repaint();
        }
    }
}
