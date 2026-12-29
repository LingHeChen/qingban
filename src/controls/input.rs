//! GPUI delivers physical mouse and key events separately from committed text.
//! Only the latter mutates documents. Store key state between document frames
//! so shortcuts, composition and printing continue to work with batched events.
use super::*;
use std::{collections::HashSet, ops::BitOr, path::PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
    P,
    Q,
    R,
    S,
    U,
    V,
    W,
    X,
    Y,
    Z,
    Enter,
    Escape,
    Tab,
    Backspace,
    Delete,
    Space,
    Home,
    End,
    PageUp,
    PageDown,
    ArrowUp,
    ArrowRight,
    ArrowLeft,
    ArrowDown,
    F2,
    F3,
    F4,
    F5,
    #[cfg(test)]
    F16,
    Minus,
    Plus,
    Equals,
    Comma,
    Num0,
    Num1,
    Num2,
    Num3,
    Num4,
    Num5,
    Num6,
    Num7,
    Num8,
    Num9,
}
impl Key {
    pub fn digit(self) -> Option<char> {
        use Key::*;
        [Num0, Num1, Num2, Num3, Num4, Num5, Num6, Num7, Num8, Num9]
            .iter()
            .position(|k| *k == self)
            .map(|n| (b'0' + n as u8) as char)
    }
    pub fn from_name(s: &str) -> Option<Self> {
        use Key::*;
        Some(match s {
            "A" => A,
            "B" => B,
            "C" => C,
            "D" => D,
            "E" => E,
            "F" => F,
            "G" => G,
            "H" => H,
            "I" => I,
            "J" => J,
            "K" => K,
            "L" => L,
            "M" => M,
            "N" => N,
            "O" => O,
            "P" => P,
            "Q" => Q,
            "R" => R,
            "S" => S,
            "U" => U,
            "V" => V,
            "W" => W,
            "X" => X,
            "Y" => Y,
            "Z" => Z,
            "0" => Num0,
            "1" => Num1,
            "2" => Num2,
            "3" => Num3,
            "4" => Num4,
            "5" => Num5,
            "6" => Num6,
            "7" => Num7,
            "8" => Num8,
            "9" => Num9,
            "F2" => F2,
            "F3" => F3,
            "F4" => F4,
            "F5" => F5,
            "-" | "MINUS" => Minus,
            "+" | "PLUS" => Plus,
            "=" | "EQUALS" => Equals,
            "," | "COMMA" => Comma,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modifiers {
    pub command: bool,
    pub ctrl: bool,
    pub mac_cmd: bool,
    pub alt: bool,
    pub shift: bool,
}
impl Modifiers {
    pub const NONE: Self = Self {
        command: false,
        ctrl: false,
        mac_cmd: false,
        alt: false,
        shift: false,
    };
    pub const COMMAND: Self = Self {
        command: true,
        ..Self::NONE
    };
    pub const SHIFT: Self = Self {
        shift: true,
        ..Self::NONE
    };
    fn matches(self, actual: Self) -> bool {
        self.shift == actual.shift
            && self.alt == actual.alt
            && self.command == actual.command
            && (!self.mac_cmd || actual.mac_cmd)
            && (self.ctrl == actual.ctrl || (self.command && !cfg!(target_os = "macos")))
    }
}
impl BitOr for Modifiers {
    type Output = Self;
    fn bitor(self, other: Self) -> Self {
        Self {
            command: self.command || other.command,
            ctrl: self.ctrl || other.ctrl,
            mac_cmd: self.mac_cmd || other.mac_cmd,
            alt: self.alt || other.alt,
            shift: self.shift || other.shift,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerButton {
    Primary,
    Secondary,
    Middle,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MouseWheelUnit {
    Point,
    #[cfg(target_os = "macos")]
    PixelWheel,
    #[cfg(target_os = "macos")]
    Momentum,
    Line,
    // GPUI delivers both wheel detents and precision gestures as lines
    // without a begin/end phase on Windows.
    #[cfg(any(windows, test))]
    Windows {
        sent: u32,
        fine: bool,
    },
}
impl MouseWheelUnit {
    pub(super) fn points(self, delta: Delta, screen: Option<Rect>) -> Delta {
        #[cfg(target_os = "macos")]
        if matches!(self, Self::Momentum | Self::PixelWheel) {
            return delta;
        }
        if self == Self::Point {
            return delta;
        }
        // GPUI multiplies by the native scrolling preference before dispatch.
        // "One screen at a time" is UINT_MAX, not four billion lines. Keep
        // fractional wheel ticks, and leave some overlap for reading.
        let screen = screen.map_or(vec2(960., 720.), |r| r.size());
        let axis = |lines: f32, size: f32| {
            const PAGE: f32 = u32::MAX as f32;
            if lines.abs() >= PAGE / 121. {
                (lines / PAGE).clamp(-8., 8.) * size * 0.7
            } else {
                lines * 28.
            }
        };
        vec2(axis(delta.x, screen.x), axis(delta.y, screen.y))
    }
}
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Key {
        key: Key,
        pressed: bool,
        modifiers: Modifiers,
    },
    PointerMoved(Location),
    /// Native sequence number for the primary press that precedes it.
    /// Synthetic pointer events may omit it and use the timed fallback.
    ClickCount(u8),
    PointerButton {
        pos: Location,
        button: PointerButton,
        pressed: bool,
        modifiers: Modifiers,
    },
    PointerGone,
    ScrollBegan,
    ScrollEnded,
    #[cfg(any(target_os = "macos", windows))]
    Magnify {
        delta: f32,
        smart: bool,
    },
    MouseWheel {
        unit: MouseWheelUnit,
        delta: Delta,
        modifiers: Modifiers,
    },
    Copy,
    Cut,
    Paste(String),
    PasteImage(std::sync::Arc<Vec<u8>>),
    PasteWithOptions {
        text: String,
        marker: Option<String>,
        values_only: bool,
    },
    Text(String),
}
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cursor {
    #[default]
    Default,
    Text,
    PointingHand,
    Cell,
    Crosshair,
    Grab,
    Grabbing,
    ResizeHorizontal,
    ResizeVertical,
    ResizeNeSw,
    ResizeNwSe,
}
pub enum HostCommand {
    Close,
    CancelClose,
    StartDrag,
    Maximized(bool),
    Fullscreen(bool),
    RequestPaste,
    RequestPasteValues,
    RequestCut,
    CopyText(String),
    CopyPng(Vec<u8>),
    CopyLocal(String, String),
    OpenLink(String),
    #[cfg(feature = "mcp")]
    Focus,
}
#[derive(Default)]
pub struct FrameInput {
    pub screen_rect: Option<Rect>,
    pub modifiers: Modifiers,
    pub time: Option<f64>,
    pub events: Vec<Event>,
    pub scale: f32,
    pub focused: bool,
    pub preedit: Option<Preedit>,
    pub fullscreen: bool,
    pub maximized: bool,
    pub close_requested: bool,
    pub dropped_files: Vec<PathBuf>,
    pub hovering_file: bool,
}
impl FrameInput {
    pub fn take(&mut self) -> Self {
        Self {
            screen_rect: self.screen_rect,
            modifiers: self.modifiers,
            time: self.time,
            scale: self.scale,
            focused: self.focused,
            preedit: self.preedit.clone(),
            maximized: self.maximized,
            fullscreen: self.fullscreen,
            hovering_file: self.hovering_file,
            close_requested: std::mem::take(&mut self.close_requested),
            dropped_files: std::mem::take(&mut self.dropped_files),
            events: std::mem::take(&mut self.events),
        }
    }
}

/// Only precision-device page turns use this preference. Panning and
/// continuous reading remain available in every mode.
#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PageSwipes {
    #[default]
    Both,
    Horizontal,
    Off,
}

#[derive(Default)]
pub struct InputState {
    pub pointer: Pointer,
    pub paste_marker: Option<String>,
    pub paste_values_only: bool,
    pub frame: FrameInput,
    pub scroll: Delta,
    pub page_swipes: PageSwipes,
    pub(super) wheel: super::scroll::Wheel,
    pub(super) magnification: f32,
    pub(super) smart_zoom: bool,
    held: HashSet<Key>,
}
impl std::ops::Deref for InputState {
    type Target = FrameInput;
    fn deref(&self) -> &Self::Target {
        &self.frame
    }
}
impl std::ops::DerefMut for InputState {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.frame
    }
}
impl InputState {
    /// Keep the document laid out in the same window while the active
    /// dialog owns all events, including held keys, gestures and IME input.
    pub fn suspend(&mut self) -> Self {
        let input = std::mem::take(self);
        self.screen_rect = input.screen_rect;
        self.scale = input.scale;
        self.time = input.time;
        self.focused = input.focused;
        self.fullscreen = input.fullscreen;
        self.maximized = input.maximized;
        self.page_swipes = input.page_swipes;
        input
    }

    pub fn key_pressed(&self, key: Key) -> bool {
        self.events
            .iter()
            .any(|e| matches!(e,Event::Key{key:k,pressed:true,..} if *k==key))
    }
    pub fn key_down(&self, key: Key) -> bool {
        self.held.contains(&key)
    }
    pub fn consume_key(&mut self, mods: Modifiers, key: Key) -> bool {
        let old = self.events.len();
        self.events.retain(|e|!matches!(e,Event::Key{key:k,modifiers,pressed:true} if *k==key && mods.matches(*modifiers)));
        old != self.events.len()
    }
    pub(super) fn begin(&mut self, mut frame: FrameInput) {
        self.paste_marker = None;
        self.paste_values_only = false;
        // Native input batches isolate paste events. Other text editors keep
        // receiving an ordinary paste even for a tagged spreadsheet copy.
        for event in &mut frame.events {
            if let Event::PasteWithOptions {
                text,
                marker,
                values_only,
            } = event
            {
                self.paste_marker = marker.take();
                self.paste_values_only = *values_only;
                *event = Event::Paste(std::mem::take(text));
            }
        }
        // Candidate navigation must never move the underlying selection or
        // delete a cell. Keep commits and key releases from the same frame.
        if frame.preedit.is_some() {
            frame.events.retain(|e| {
                !matches!(
                    e,
                    Event::Key {
                        pressed: true,
                        key: Key::ArrowLeft
                            | Key::ArrowRight
                            | Key::ArrowUp
                            | Key::ArrowDown
                            | Key::PageUp
                            | Key::PageDown
                            | Key::Backspace
                            | Key::Delete
                            | Key::Escape
                            | Key::Enter
                            | Key::Space
                            | Key::Tab
                            | Key::Home
                            | Key::End,
                        ..
                    }
                )
            });
        }
        let p = &mut self.pointer;
        if self.frame.focused && !frame.focused {
            self.held.clear();
            self.wheel = Default::default();
            p.button = None;
            p.last_click = None;
            p.pos = None;
        }
        p.down = None;
        p.up = None;
        p.delta = Delta::ZERO;
        p.start_drag = false;
        if p.button.is_none() {
            p.dragging = false;
            p.clicks = 0;
        }
        self.scroll = Delta::ZERO;
        self.magnification = 1.;
        self.smart_zoom = false;
        for e in &frame.events {
            match *e {
                Event::Key { key, pressed, .. } => {
                    if pressed {
                        self.held.insert(key);
                    } else {
                        self.held.remove(&key);
                    }
                }
                Event::PointerGone => {
                    p.pos = None;
                    p.button = None;
                    p.last_click = None;
                    p.dragging = false
                }
                Event::ScrollBegan => self.wheel.begin(),
                Event::ScrollEnded => self.wheel.end(),
                #[cfg(any(target_os = "macos", windows))]
                Event::Magnify { delta, smart } => {
                    self.smart_zoom |= smart;
                    if delta.is_finite() {
                        self.magnification *= (1. + delta).clamp(0.4, 2.5);
                    }
                }
                Event::MouseWheel {
                    delta,
                    unit,
                    modifiers,
                } => {
                    let d = unit.points(delta, frame.screen_rect);
                    if !d.x.is_finite() || !d.y.is_finite() {
                        continue;
                    }
                    if d == Delta::ZERO || !self.wheel.receive(frame.time, d, unit) {
                        continue;
                    }
                    let (zoom, shift) = self.wheel.mode(modifiers);
                    if zoom {
                        self.magnification *= (d.y * 0.0025).clamp(-0.65, 0.65).exp();
                        continue;
                    }
                    self.scroll += if shift && d.x == 0. { vec2(d.y, 0.) } else { d };
                }
                Event::PointerMoved(pos) => p.move_to(pos),
                Event::ClickCount(n) if p.down == Some(PointerButton::Primary) && n != 0 => {
                    p.clicks = n;
                }
                Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    ..
                } => {
                    p.move_to(pos);
                    if pressed {
                        p.clicks = 1;
                        if button == PointerButton::Primary
                            && let Some((prev, pt, n)) = p.last_click
                            && frame
                                .time
                                .is_some_and(|t| (0.0..0.45).contains(&(t - prev)))
                            && (pt.x - pos.x).abs() < 4.
                            && (pt.y - pos.y).abs() < 4.
                        {
                            p.clicks = n % 3 + 1;
                        }
                        p.last_click = None;
                        p.down = Some(button);
                        p.button = Some(button);
                        p.origin = pos;
                        p.delta = Delta::ZERO;
                        p.dragging = false;
                    } else if p.button == Some(button) {
                        p.up = Some(button);
                        p.button = None;
                        if !p.dragging
                            && button == PointerButton::Primary
                            && let Some(t) = frame.time
                        {
                            p.last_click = Some((t, pos, p.clicks));
                        }
                    }
                }
                _ => {}
            }
        }
        if self.scroll != Delta::ZERO && (p.primary_down() || p.any_released()) {
            self.wheel.during_drag();
        }
        self.frame = frame;
    }
}
#[derive(Default, Clone, Copy)]
pub struct Pointer {
    pub(super) pos: Option<Location>,
    pub(super) button: Option<PointerButton>,
    pub(super) origin: Location,
    pub(super) down: Option<PointerButton>,
    pub(super) up: Option<PointerButton>,
    pub(super) delta: Delta,
    pub(super) dragging: bool,
    pub(super) start_drag: bool,
    last_click: Option<(f64, Location, u8)>,
    clicks: u8,
}
impl Pointer {
    pub fn primary_click_count(&self) -> u8 {
        if self.primary_down() || self.up == Some(PointerButton::Primary) {
            self.clicks
        } else {
            0
        }
    }

    fn move_to(&mut self, pos: Location) {
        if let Some(prev) = self.pos {
            self.delta += pos - prev;
            if self.button.is_some() && !self.dragging {
                let d = pos - self.origin;
                if d.x * d.x + d.y * d.y >= 9. {
                    self.start_drag = true;
                    self.dragging = true;
                    self.delta = d
                }
            }
        }
        self.pos = Some(pos)
    }
    pub fn any_released(&self) -> bool {
        self.up.is_some()
    }
    pub fn primary_down(&self) -> bool {
        self.button_down(PointerButton::Primary)
    }
    pub fn button_down(&self, b: PointerButton) -> bool {
        self.button == Some(b)
    }
    pub fn interact_pos(&self) -> Option<Location> {
        self.pos
    }
}
