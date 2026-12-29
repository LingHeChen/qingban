use super::*;
use std::ops::{Range, RangeInclusive};
pub(super) const INK: Ink = Ink::pair(0x2b383c, 0xdce5e7);
pub(super) const GREEN: Ink = Ink::pair(0x087a68, 0x66d9bc);
const MUTED: Ink = Ink::pair(0x707e85, 0xa6b6bb);
const LINE: Ink = Ink::pair(0xdce3e5, 0x3d474b);
const HOVER: Ink = Ink::pair(0xeff3f4, 0x30383c);
const MINT: Ink = Ink::pair(0xe3f4ef, 0x183f38);

pub trait Widget {
    fn show_in(self, u: &mut Pane, size: Option<Delta>) -> Hit;
}
pub struct Caption {
    text: String,
    face: Option<Typeface>,
    color: Option<Ink>,
    layout: Option<Arc<ParagraphLayout>>,
}
impl Caption {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            face: None,
            color: None,
            layout: None,
        }
    }
    pub fn color(mut self, color: Ink) -> Self {
        self.color = Some(color);
        self
    }
    pub fn font(mut self, font: Typeface) -> Self {
        self.face = Some(font);
        self
    }
    pub fn size(self, size: f32) -> Self {
        self.font(Typeface::proportional(size))
    }
    pub(super) fn layout(self, u: &Pane, fg: Ink, max_width: f32) -> Arc<ParagraphLayout> {
        if let Some(layout) = self.layout {
            return layout;
        }
        let mut ink = self.color.unwrap_or(fg);
        if !u.enabled {
            ink = ink.fade(0.47)
        }
        u.painter().layout(
            self.text,
            self.face.or(u.style.override_font_id).unwrap_or_default(),
            ink,
            max_width,
        )
    }
}
impl From<&str> for Caption {
    fn from(s: &str) -> Self {
        Self::new(s)
    }
}
impl From<String> for Caption {
    fn from(s: String) -> Self {
        Self::new(s)
    }
}
impl From<&String> for Caption {
    fn from(s: &String) -> Self {
        Self::new(s)
    }
}
impl From<Arc<ParagraphLayout>> for Caption {
    fn from(layout: Arc<ParagraphLayout>) -> Self {
        Self {
            layout: Some(layout),
            ..Self::new("")
        }
    }
}

pub struct Label {
    caption: Caption,
    wrap: Option<bool>,
    sense: Interaction,
    selectable: bool,
}
impl Label {
    pub fn new(s: impl Into<Caption>) -> Self {
        Self {
            caption: s.into(),
            wrap: None,
            sense: Interaction::hover(),
            selectable: false,
        }
    }
    pub fn wrap(mut self) -> Self {
        self.wrap = Some(true);
        self
    }
    pub fn truncate(mut self) -> Self {
        self.wrap = Some(false);
        self
    }
    pub fn selectable(mut self, on: bool) -> Self {
        self.selectable = on;
        self
    }
    pub fn sense(mut self, sense: Interaction) -> Self {
        self.sense = sense;
        self
    }
}
impl Widget for Label {
    fn show_in(self, u: &mut Pane, size: Option<Delta>) -> Hit {
        let wrap = self.wrap.unwrap_or(!u.layout.horizontal);
        let width = u.available_width();
        let block = self
            .caption
            .layout(u, INK, if wrap { width.max(1.) } else { f32::INFINITY });
        let mut extent = block.size();
        if self.wrap == Some(false) {
            extent.x = extent.x.min(width)
        }
        let (r, hit) = u.allocate_exact_size(size.unwrap_or(extent), self.sense);
        let brush = u.painter().with_clip_rect(r.expand(0.5));
        if self.selectable {
            let key = hit.id.with("mark");
            let pointer = u.input(|i| i.pointer);
            let mut range = u
                .ctx()
                .data(|d| d.get_temp::<TextRange>(key))
                .unwrap_or_default();
            if pointer.down == Some(PointerButton::Primary) {
                range = TextRange::default();
                if let Some(p) = hit.interact_pointer_pos() {
                    range = TextRange::one(block.cursor_from_pos(p - r.min))
                }
            }
            if hit.dragged()
                && let Some(p) = hit.interact_pointer_pos()
            {
                range.primary = block.cursor_from_pos(p - r.min);
            }
            let selected = range.as_sorted_char_range();
            if !selected.is_empty() {
                selection(&brush, r.min, &block, selected.clone());
                if u.input(|i| i.events.iter().any(|e| matches!(e, Event::Copy))) {
                    u.ctx().copy_text(
                        block
                            .text()
                            .chars()
                            .skip(selected.start)
                            .take(selected.len())
                            .collect(),
                    );
                }
            }
            u.ctx().data_mut(|d| d.insert_temp(key, range));
        }
        brush.paragraph(r.min, block);
        hit
    }
}
pub(super) fn selection(
    brush: &Brush,
    origin: Location,
    layout: &ParagraphLayout,
    range: Range<usize>,
) {
    if range.is_empty() {
        return;
    }
    for row in layout.visible_rows(brush.clip.top() - origin.y, brush.clip.bottom() - origin.y) {
        if row.start() >= range.end {
            break;
        }
        if row.end() < range.start {
            continue;
        }
        let x = row.x_for(range.start);
        let right = row.x_for(range.end) + if row.end() < range.end { 3. } else { 0. };
        brush.rect_filled(
            Rect::from_min_size(origin + vec2(x, row.y), vec2(right - x, row.height)),
            1,
            Ink::pair_rgba(0xa6dcd487, 0x36af986b),
        )
    }
}
pub struct Button {
    caption: Caption,
    shortcut: Option<Caption>,
    frame: bool,
    selected: bool,
    menu_item: bool,
}
impl Button {
    pub fn new(s: impl Into<Caption>) -> Self {
        Self {
            caption: s.into(),
            shortcut: None,
            frame: true,
            selected: false,
            menu_item: false,
        }
    }
    pub fn selectable(selected: bool, s: impl Into<Caption>) -> Self {
        Self {
            selected,
            ..Self::new(s)
        }
    }
    pub fn frame(mut self, on: bool) -> Self {
        self.frame = on;
        self
    }
    pub fn frame_when_inactive(mut self, on: bool) -> Self {
        self.menu_item = !on;
        self.frame = on;
        self
    }
    pub fn shortcut_text(mut self, s: Caption) -> Self {
        self.shortcut = Some(s);
        self
    }
}
impl Widget for Button {
    fn show_in(self, u: &mut Pane, size: Option<Delta>) -> Hit {
        let padding = u.spacing().button_padding;
        let text = self
            .caption
            .layout(u, if self.selected { GREEN } else { INK }, f32::INFINITY);
        let key = self.shortcut.map(|k| k.layout(u, MUTED, f32::INFINITY));
        let mut natural = (text.size() + padding * 2.).max(u.spacing().interact_size);
        if let Some(k) = &key {
            natural.x += k.size().x + 22.
        }
        let row = self.menu_item || (!u.layout.horizontal && u.menu_depth > 0 && size.is_none());
        if row {
            natural.x = natural.x.max(u.available_width())
        }
        let (r, hit) = u.allocate_exact_size(size.unwrap_or(natural), Interaction::click());
        let frame = self.frame && u.style.button_frame;
        let fill = if hit.is_pointer_button_down_on() || self.selected {
            MINT
        } else if hit.hovered() {
            HOVER
        } else if frame {
            u.style.fill
        } else {
            Ink::TRANSPARENT
        };
        u.painter().rect(
            r,
            u.style.radius,
            fill,
            if frame { u.style.border } else { Stroke::NONE },
            StrokeKind::Inside,
        );
        let x = if row {
            r.left() + padding.x
        } else {
            r.center().x - text.size().x * 0.5
        };
        let mut right = r.right();
        if let Some(k) = key {
            let p = Align2::RIGHT_CENTER.origin(r.right_center() - vec2(padding.x, 0.), k.size());
            right = p.x - 6.;
            u.painter().paragraph(p, k)
        }
        u.painter()
            .with_clip_rect(Rect::from_min_max(r.min, pos2(right, r.bottom())))
            .paragraph(pos2(x, r.center().y - text.size().y * 0.5), text);
        hit.on_hover_cursor(Cursor::PointingHand)
    }
}

impl Pane {
    pub fn add(&mut self, w: impl Widget) -> Hit {
        w.show_in(self, None)
    }
    pub fn add_enabled(&mut self, enabled: bool, w: impl Widget) -> Hit {
        self.add_enabled_ui(enabled, |u| u.add(w)).inner
    }
    pub fn add_sized(&mut self, [x, y]: [f32; 2], w: impl Widget) -> Hit {
        w.show_in(self, Some(vec2(x, y)))
    }
    pub fn button(&mut self, s: impl Into<Caption>) -> Hit {
        self.add(Button::new(s))
    }
    pub fn label(&mut self, s: impl Into<Caption>) -> Hit {
        self.add(Label::new(s))
    }
    pub fn colored_label(&mut self, color: Ink, text: impl Into<String>) -> Hit {
        self.label(Caption::new(text).color(color))
    }
    pub fn separator(&mut self) {
        let size = if self.layout.horizontal {
            vec2(1., 20.)
        } else {
            vec2(self.available_width(), 1.)
        };
        let r = self.reserve(size);
        self.painter()
            .rect_filled(r, 0, Ink::pair(0xe7eced, 0x343e42));
    }
    fn toggle(&mut self, selected: bool, radio: bool, s: impl Into<Caption>) -> Hit {
        let width = if self.layout.horizontal {
            f32::INFINITY
        } else {
            (self.available_width() - 24.).max(10.)
        };
        let layout = s.into().layout(self, INK, width);
        let size = vec2(layout.size().x + 24., layout.size().y.max(22.));
        let (rect, response) = self.allocate_exact_size(size, Interaction::click());
        let mark = Rect::from_center_size(rect.left_center() + vec2(8., 0.), Delta::splat(15.));
        let tint = if self.enabled {
            GREEN
        } else {
            GREEN.fade(0.55)
        };
        let brush = self.painter();
        brush.rect(
            mark,
            if radio { 8 } else { 4 },
            if selected { tint } else { Ink::PANEL },
            Stroke::new(
                1.,
                if response.hovered() || selected {
                    tint
                } else {
                    Ink::pair(0xb7c4c8, 0x63757a)
                },
            ),
            StrokeKind::Inside,
        );
        if selected {
            if radio {
                brush.circle_filled(mark.center(), 3., Ink::PANEL)
            } else {
                brush.add(Primitive::line(
                    vec![
                        mark.min + vec2(3.5, 7.5),
                        mark.min + vec2(6.5, 10.5),
                        mark.min + vec2(12., 4.5),
                    ],
                    Stroke::new(1.7, Ink::PANEL),
                ))
            }
        }
        brush.paragraph(
            rect.left_center() + vec2(23., -layout.size().y * 0.5),
            layout,
        );
        response.on_hover_cursor(Cursor::PointingHand)
    }
    pub fn checkbox(&mut self, value: &mut bool, s: impl Into<Caption>) -> Hit {
        let mut hit = self.toggle(*value, false, s);
        if hit.clicked() {
            *value = !*value;
            hit.changed = true;
            self.ctx().request_repaint()
        }
        hit
    }
    pub fn radio_value<T: PartialEq>(
        &mut self,
        value: &mut T,
        key: T,
        s: impl Into<Caption>,
    ) -> Hit {
        let mut hit = self.toggle(*value == key, true, s);
        if hit.clicked() && *value != key {
            *value = key;
            hit.changed = true;
            self.ctx().request_repaint()
        }
        hit
    }
    pub fn selectable_label(&mut self, selected: bool, s: impl Into<Caption>) -> Hit {
        self.add(Button::selectable(selected, s).frame(false))
    }
    pub fn selectable_value<T: PartialEq>(
        &mut self,
        value: &mut T,
        key: T,
        s: impl Into<Caption>,
    ) -> Hit {
        let mut hit = self.selectable_label(*value == key, s);
        if hit.clicked() {
            hit.changed = *value != key;
            *value = key;
            if self.menu_depth > 0 {
                self.close()
            }
            self.ctx().request_repaint()
        }
        hit
    }
}
pub struct ProgressMeter {
    fraction: f32,
    height: f32,
    color: Ink,
}
impl ProgressMeter {
    pub fn new(fraction: f32) -> Self {
        Self {
            fraction: fraction.clamp(0., 1.),
            height: 4.,
            color: GREEN,
        }
    }
    pub fn fill(mut self, fill: Ink) -> Self {
        self.color = fill;
        self
    }
    pub fn desired_height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }
}
impl Widget for ProgressMeter {
    fn show_in(self, u: &mut Pane, size: Option<Delta>) -> Hit {
        let (r, h) = u.allocate_exact_size(
            size.unwrap_or(vec2(u.available_width(), self.height)),
            Interaction::hover(),
        );
        u.painter().rect_filled(r, self.height / 2., HOVER);
        u.painter().rect_filled(
            Rect::from_min_size(r.min, vec2(r.width() * self.fraction, r.height())),
            self.height / 2.,
            self.color,
        );
        h
    }
}
pub trait Number: Copy + PartialEq + std::str::FromStr {
    fn number(self) -> f64;
    fn from_number(n: f64) -> Self;
}
macro_rules! numeric{
    ($($t:ty),*)=>{$(impl Number for $t{
        fn number(self)->f64{self as f64}
        fn from_number(n:f64)->Self{n as $t}
    })*}
}
numeric!(usize, u32, u16, u8, i32, f32, f64);
pub struct Slider<'a, T> {
    value: &'a mut T,
    range: RangeInclusive<T>,
    track: Ink,
    accent: Ink,
}
impl<'a, T: Number> Slider<'a, T> {
    pub fn new(value: &'a mut T, range: RangeInclusive<T>) -> Self {
        Self {
            value,
            range,
            track: LINE,
            accent: GREEN,
        }
    }
    pub fn colors(mut self, track: Ink, accent: Ink) -> Self {
        self.track = track;
        self.accent = accent;
        self
    }
}
impl<T: Number> Widget for Slider<'_, T> {
    fn show_in(self, u: &mut Pane, size: Option<Delta>) -> Hit {
        let (r, mut hit) = u.allocate_exact_size(
            size.unwrap_or(vec2(106., 24.)),
            Interaction::click_and_drag(),
        );
        let (min, max) = (self.range.start().number(), self.range.end().number());
        let width = (r.width() - 12.).max(1.);
        let left = r.left() + 6.;
        if let Some(at) = hit
            .interact_pointer_pos()
            .filter(|_| hit.clicked() || hit.dragged() || hit.drag_stopped())
        {
            let ratio = ((at.x - left) / width).clamp(0., 1.);
            let new = T::from_number(min + (max - min) * ratio as f64);
            hit.changed = *self.value != new;
            *self.value = new;
        }
        let frac =
            ((self.value.number() - min) / (max - min).max(f64::EPSILON)).clamp(0., 1.) as f32;
        let line = Rect::from_min_size(pos2(left, r.center().y - 2.), vec2(width, 4.));
        u.painter().rect_filled(line, 2, self.track);
        let filled = Rect::from_min_size(line.min, vec2(width * frac, 4.));
        u.painter().rect_filled(filled, 2, self.accent);
        let radius = if hit.hovered() || hit.dragged() {
            6.
        } else {
            4.
        };
        u.painter()
            .circle_filled(filled.right_center(), radius, self.accent);
        hit.on_hover_cursor(Cursor::PointingHand)
    }
}
pub struct DragValue<'a, T> {
    value: &'a mut T,
    range: RangeInclusive<f64>,
    speed: f64,
    precision: usize,
    prefix: &'a str,
    suffix: &'a str,
}
impl<'a, T: Number> DragValue<'a, T> {
    pub fn new(value: &'a mut T) -> Self {
        Self {
            value,
            range: f64::MIN..=f64::MAX,
            speed: 1.,
            precision: 2,
            prefix: "",
            suffix: "",
        }
    }
    pub fn range(mut self, r: RangeInclusive<T>) -> Self {
        self.range = r.start().number()..=r.end().number();
        self
    }
    pub fn prefix(mut self, v: &'a str) -> Self {
        self.prefix = v;
        self
    }
    pub fn suffix(mut self, v: &'a str) -> Self {
        self.suffix = v;
        self
    }
    pub fn speed(mut self, v: f64) -> Self {
        self.speed = v;
        self
    }
    pub fn max_decimals(mut self, v: usize) -> Self {
        self.precision = v;
        self
    }
}
impl<T: Number> Widget for DragValue<'_, T> {
    fn show_in(self, u: &mut Pane, size: Option<Delta>) -> Hit {
        let id = u.next_id();
        let key = id.with("value");
        let prev = self.value.number();
        let rounded = format!("{:.*}", self.precision, prev);
        let trimmed = if self.precision == 0 {
            rounded.as_str()
        } else {
            rounded.trim_end_matches('0').trim_end_matches('.')
        };
        let extent = size.unwrap_or_else(|| vec2(69., u.spacing().interact_size.y));
        let mut next = prev;
        let mut hit = if let Some(mut value) = u.ctx().data(|d| d.get_temp::<String>(key)) {
            let response = TextField::singleline(&mut value)
                .id(id)
                .desired_width(extent.x - 10.)
                .min_size(extent)
                .show(u)
                .response;
            // Opening and leaving a rounded number field must not truncate
            // the source value (for example a high-precision slide offset).
            if value != trimmed
                && !u.input(|i| i.key_pressed(Key::Escape))
                && let Ok(n) = value.parse::<f64>()
                && n.is_finite()
            {
                next = n
            }
            if response.has_focus() {
                u.ctx().data_mut(|d| d.insert_temp(key, value))
            } else {
                u.ctx().data_mut(|d| d.remove::<String>(key))
            }
            response
        } else {
            let r = u.reserve(extent);
            let h = u.interact(r, id, Interaction::click_and_drag());
            if h.dragged() {
                next += self.speed * f64::from(h.drag_delta().x - h.drag_delta().y)
            }
            if h.clicked() {
                u.ctx().data_mut(|d| d.insert_temp(key, trimmed.to_owned()));
                h.request_focus();
                set_selection(u.ctx(), id, 0, trimmed.len());
            }
            u.painter().rect(
                r,
                5,
                if h.hovered() { HOVER } else { Ink::PANEL },
                Stroke::new(1., LINE),
                StrokeKind::Inside,
            );
            u.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                format!("{}{}{}", self.prefix, trimmed, self.suffix),
                Typeface::proportional(13.),
                INK,
            );
            h.on_hover_cursor(Cursor::ResizeHorizontal)
        };
        // Inspecting an imported object outside the usual editing range must
        // not silently change its original coordinates.
        let n = if prev == next {
            *self.value
        } else {
            T::from_number(next.clamp(*self.range.start(), *self.range.end()))
        };
        hit.changed = *self.value != n;
        *self.value = n;
        if hit.changed {
            u.ctx().request_repaint()
        }
        hit
    }
}

impl From<std::borrow::Cow<'_, str>> for Caption {
    fn from(s: std::borrow::Cow<'_, str>) -> Self {
        Self::new(s)
    }
}
