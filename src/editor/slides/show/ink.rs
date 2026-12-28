//! Ephemeral presenter ink. Store normalized page coordinates so strokes stay
//! on top of the same slide content through window and projector resizes.
use super::*;

const COLORS: [u32; 3] = [0xe32d30, 0x196fe5, 0x008963];
const PAGE_LIMIT: usize = 12_000;
const TOTAL_LIMIT: usize = 100_000;
struct Mark {
    color: Ink,
    points: Vec<Delta>,
}
#[derive(Default)]
struct Layer {
    marks: Vec<Mark>,
    count: usize,
}
#[derive(Default)]
pub(in crate::editor::slides) struct Pen {
    pub(in crate::editor::slides) active: bool,
    writing: bool,
    pages: HashMap<usize, Layer>,
    total: usize,
    color: usize,
}
impl Pen {
    pub(super) fn stop(&mut self) {
        self.active = false;
        self.writing = false;
    }
    pub(super) fn toggle(&mut self) {
        self.active = !self.active;
        self.writing = false;
    }
    fn undo(&mut self, index: usize) {
        self.writing = false;
        if let Some(layer) = self.pages.get_mut(&index)
            && let Some(mark) = layer.marks.pop()
        {
            self.total -= mark.points.len();
            layer.count -= mark.points.len();
        }
    }
    fn clear(&mut self, index: usize) {
        self.writing = false;
        if let Some(layer) = self.pages.remove(&index) {
            self.total -= layer.count;
        }
    }
    fn point(&mut self, index: usize, page: Rect, pos: Location, start: bool) {
        if !start && !self.writing {
            return;
        }
        if !page.contains(pos) || !page.is_positive() {
            self.writing = false;
            return;
        }
        let layer = self.pages.entry(index).or_default();
        if layer.count >= PAGE_LIMIT || self.total >= TOTAL_LIMIT {
            self.writing = false;
            return;
        }
        if start {
            self.writing = true;
            layer.marks.push(Mark {
                color: rgb(COLORS[self.color]),
                points: vec![],
            });
        }
        let Some(mark) = layer.marks.last_mut() else {
            return;
        };
        let point = (pos - page.min) / page.size();
        if mark.points.last().is_some_and(|prev| {
            let d = (*prev - point) * page.size();
            d.x * d.x + d.y * d.y < 1.
        }) {
            return;
        }
        mark.points.push(point);
        layer.count += 1;
        self.total += 1;
    }
    fn bar(&mut self, ui: &mut Pane, index: usize, bar: Rect) {
        let p = ui.painter();
        frame(p, bar, 8, WHITE, LINE);
        let enabled = self.pages.get(&index).is_some_and(|layer| layer.count > 0);
        let mut u = strip(ui, bar.shrink2(vec2(8., 1.)), "ink-tools");
        u.spacing_mut().item_spacing.x = 4.;
        for (j, color) in COLORS.into_iter().enumerate() {
            let (r, response) = u.allocate_exact_size(vec2(23., 30.), Interaction::click());
            if response.on_hover_cursor(Cursor::PointingHand).clicked() {
                self.color = j;
            }
            u.painter().circle_filled(r.center(), 7., rgb(color));
            if self.color == j {
                u.painter()
                    .circle_stroke(r.center(), 9., Stroke::new(1., rgb(color)));
            }
        }
        if u.add_enabled(enabled, Button::new("撤销"))
            .on_hover_text("撤销本页上一笔   ⌘Z")
            .clicked()
        {
            self.undo(index);
        }
        if u.add_enabled(enabled, Button::new("清除"))
            .on_hover_text("清除本页画笔   E")
            .clicked()
        {
            self.clear(index);
        }
        if u.button("完成").on_hover_text("收起画笔   Esc").clicked() {
            self.stop();
        }
        if self.total >= TOTAL_LIMIT
            || self
                .pages
                .get(&index)
                .is_some_and(|l| l.count >= PAGE_LIMIT)
        {
            label(
                ui.painter(),
                bar.center_bottom() + vec2(0., 6.),
                Align2(Align::Center, Align::Min),
                "笔迹已满，请先清除部分笔迹",
                heavy(13.),
                RED,
            );
        }
    }
    pub(super) fn draw(&mut self, ui: &mut Pane, index: usize, page: Rect, enabled: bool) -> bool {
        let was_active = self.active;
        let bar =
            Rect::from_center_size(ui.max_rect().center_top() + vec2(0., 34.), vec2(268., 40.));
        if enabled {
            if ui.input(|i| i.key_pressed(Key::E) && i.modifiers == Modifiers::NONE) {
                self.clear(index);
            } else if ui
                .input(|i| i.key_pressed(Key::Z) && i.modifiers.command && !i.modifiers.shift)
            {
                self.undo(index);
            }
            if self.active {
                ui.input(|i| {
                    for event in &i.events {
                        match *event {
                            Event::PointerButton {
                                pos,
                                button: PointerButton::Primary,
                                pressed: true,
                                ..
                            } if !bar.contains(pos) => self.point(index, page, pos, true),
                            Event::PointerMoved(pos) => self.point(index, page, pos, false),
                            Event::PointerButton {
                                pos,
                                button: PointerButton::Primary,
                                pressed: false,
                                ..
                            } => {
                                self.point(index, page, pos, false);
                                self.writing = false;
                            }
                            _ => {}
                        }
                    }
                    self.writing &= i.pointer.primary_down();
                });
                if ui.input(|i| {
                    i.pointer
                        .interact_pos()
                        .is_some_and(|p| page.contains(p) && !bar.contains(p))
                }) {
                    ui.ctx().set_cursor_icon(Cursor::Crosshair);
                }
            }
        }
        self.paint(ui.painter(), index, page);
        if self.active && !self.writing {
            self.bar(ui, index, bar);
        }
        was_active
    }
    pub(in crate::editor::slides) fn paint(&self, p: &Brush, index: usize, page: Rect) {
        let Some(layer) = self.pages.get(&index) else {
            return;
        };
        let p = p.with_clip_rect(page);
        let width = (page.height() * 0.005).clamp(1.25, 6.);
        for mark in &layer.marks {
            if let [point] = mark.points.as_slice() {
                p.circle_filled(page.min + *point * page.size(), width * 0.5, mark.color);
            } else {
                p.add(Primitive::line(
                    mark.points
                        .iter()
                        .map(|point| page.min + *point * page.size())
                        .collect(),
                    Stroke::new(width, mark.color),
                ));
            }
        }
    }
}
