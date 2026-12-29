//! GPUI document canvas. Layout is in document units to permit virtual pages,
//! frozen rows and independent scroll regions. Only the wake handle crosses
//! threads, the native text system and all transient state stay on the UI thread.
mod field;
mod geometry;
mod input;
mod pane;
mod popup;
mod scene;
mod scroll;
pub mod text;
mod widgets;
pub use field::*;
pub use geometry::*;
pub use input::*;
pub use pane::*;
pub use popup::*;
pub use scene::*;
pub use scroll::*;
use std::{
    any::{Any, TypeId},
    cell::{Cell, RefCell},
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
    sync::Arc,
    time::Duration,
};
pub use text::*;
pub use widgets::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Id(u64);
impl Id {
    pub fn new(value: impl Hash) -> Self {
        let mut h = DefaultHasher::new();
        value.hash(&mut h);
        Self(h.finish())
    }
    pub fn with(self, key: impl Hash) -> Self {
        Self::new((self, key))
    }
}

#[derive(Clone)]
pub struct Wake(Arc<dyn Fn(Duration) + Send + Sync>);
impl Wake {
    pub fn request_repaint(&self) {
        (self.0)(Duration::ZERO)
    }
}

#[derive(Default)]
pub struct Focus {
    now: Option<Id>,
    previous: Option<Id>,
    seen: bool,
}
impl Focus {
    pub fn has_focus(&self, id: Id) -> bool {
        self.now == Some(id)
    }
    pub fn had_focus_last_frame(&self, id: Id) -> bool {
        self.previous == Some(id)
    }
    pub fn focused(&self) -> Option<Id> {
        self.now
    }
    pub fn request_focus(&mut self, id: Id) {
        self.now = Some(id);
        self.seen = true
    }
    pub fn surrender_focus(&mut self, id: Id) {
        if self.has_focus(id) {
            self.stop_text_input()
        }
    }
    pub fn stop_text_input(&mut self) {
        self.now = None
    }
}

struct Local {
    value: Box<dyn Any>,
    last: Cell<u64>,
}
#[derive(Default)]
pub struct Storage {
    generation: u64,
    entries: HashMap<(Id, TypeId), Local>,
}
impl Storage {
    pub fn get_temp<T: Clone + 'static>(&self, key: Id) -> Option<T> {
        let e = self.entries.get(&(key, TypeId::of::<T>()))?;
        e.last.set(self.generation);
        e.value.downcast_ref::<T>().cloned()
    }
    pub fn insert_temp<T: 'static>(&mut self, key: Id, value: T) {
        let slot = (key, TypeId::of::<T>());
        if let Some(e) = self.entries.get_mut(&slot) {
            *e.value.downcast_mut::<T>().unwrap() = value;
            e.last.set(self.generation)
        } else {
            self.entries.insert(
                slot,
                Local {
                    value: Box::new(value),
                    last: Cell::new(self.generation),
                },
            );
        }
    }
    pub fn remove<T: 'static>(&mut self, key: Id) {
        self.entries.remove(&(key, TypeId::of::<T>()));
    }
}
type HitTest = std::rc::Rc<dyn Fn(Location) -> bool>;
struct Target {
    rect: Rect,
    id: Id,
    order: Order,
    test: Option<HitTest>,
}
#[derive(Default)]
struct Routing {
    targets: Vec<Target>,
    hover: Option<Id>,
    hover_since: f64,
    capture: Option<Id>,
    modal: bool,
    prev_modal: bool,
    blocked_press: bool,
    flyouts: Vec<Flyout>,
}
impl Routing {
    fn begin(&mut self, i: &mut InputState) {
        self.prev_modal = std::mem::take(&mut self.modal);
        let p = i.pointer;
        if p.button.is_none() && p.up.is_none() {
            self.capture = None;
            self.blocked_press = false
        }
        if !self.flyouts.is_empty() && i.consume_key(Modifiers::NONE, Key::Escape) {
            self.flyouts.clear()
        }
        for f in &mut self.flyouts {
            f.seen = false
        }
        let order = if !self.flyouts.is_empty() {
            Order::Menu(0)
        } else if self.prev_modal {
            Order::Dialog
        } else {
            Order::Document
        };
        let top = p.pos.and_then(|pos| {
            self.targets
                .iter()
                .filter(|t| {
                    t.order >= order
                        && t.rect.contains(pos)
                        && t.test.as_ref().is_none_or(|f| f(pos))
                })
                .max_by_key(|t| t.order)
                .map(|t| t.id)
        });
        self.targets.clear();
        if top != self.hover {
            self.hover = top;
            self.hover_since = i.time.unwrap_or_default();
        }
        if p.down.is_some() {
            self.blocked_press = false;
            if !self.flyouts.is_empty() {
                if let Some(index) = self
                    .flyouts
                    .iter()
                    .rposition(|f| f.bounds.contains(p.origin))
                {
                    self.flyouts.truncate(index + 1);
                } else {
                    self.flyouts.clear();
                    self.blocked_press = true;
                }
            }
            self.capture = top;
        }
    }
}
struct Canvas {
    clipboard: RefCell<Option<(String, Rc<dyn Any>)>>,
    typesetter: Typesetter,
    wake: Wake,
    input: RefCell<InputState>,
    focus: RefCell<Focus>,
    storage: RefCell<Storage>,
    route: RefCell<Routing>,
    out: RefCell<DocumentFrame>,
    next_wake: Cell<Option<Duration>>,
    sequence: Cell<u64>,
    drawing: Cell<bool>,
}
#[derive(Clone)]
pub struct CanvasContext(Rc<Canvas>);
#[cfg(test)]
impl Default for CanvasContext {
    fn default() -> Self {
        Self::new(Typesetter::default(), Wake(Arc::new(|_| {})))
    }
}
impl CanvasContext {
    #[cfg(all(test, feature = "media-ffmpeg"))]
    pub fn with_wake(notify: impl Fn(Duration) + Send + Sync + 'static) -> Self {
        Self::new(Typesetter::default(), Wake(Arc::new(notify)))
    }
    pub fn native(
        ts: Arc<gpui::WindowTextSystem>,
        notify: impl Fn(Duration) + Send + Sync + 'static,
    ) -> Self {
        Self::new(Typesetter(Some(ts)), Wake(Arc::new(notify)))
    }
    fn new(typesetter: Typesetter, wake: Wake) -> Self {
        Self(Rc::new(Canvas {
            clipboard: Default::default(),
            typesetter,
            wake,
            input: Default::default(),
            focus: Default::default(),
            storage: Default::default(),
            route: Default::default(),
            out: Default::default(),
            next_wake: Cell::new(None),
            sequence: Cell::new(0),
            drawing: Cell::new(false),
        }))
    }
    pub fn waker(&self) -> Wake {
        self.0.wake.clone()
    }
    pub fn request_repaint(&self) {
        self.request_repaint_after(Duration::ZERO)
    }
    pub fn request_repaint_after(&self, delay: Duration) {
        if self.0.drawing.get() {
            let next = &self.0.next_wake;
            next.set(Some(next.get().map_or(delay, |d| delay.min(d))));
        } else {
            (self.0.wake.0)(delay)
        }
    }
    pub fn content_rect(&self) -> Rect {
        self.input(|i| i.screen_rect.unwrap_or_default())
    }
    pub fn pixels_per_point(&self) -> f32 {
        self.input(|i| i.scale.max(1.))
    }
    pub fn frame_id(&self) -> u64 {
        self.0.sequence.get()
    }
    pub fn input<T>(&self, f: impl FnOnce(&InputState) -> T) -> T {
        f(&self.0.input.borrow())
    }
    pub fn input_mut<T>(&self, f: impl FnOnce(&mut InputState) -> T) -> T {
        f(&mut self.0.input.borrow_mut())
    }
    pub fn memory<T>(&self, f: impl FnOnce(&Focus) -> T) -> T {
        f(&self.0.focus.borrow())
    }
    pub fn memory_mut<T>(&self, f: impl FnOnce(&mut Focus) -> T) -> T {
        let mut focus = self.0.focus.borrow_mut();
        let old = focus.now;
        let value = f(&mut focus);
        if old != focus.now {
            self.request_repaint()
        }
        value
    }
    pub fn data<T>(&self, f: impl FnOnce(&Storage) -> T) -> T {
        f(&self.0.storage.borrow())
    }
    pub fn data_mut<T>(&self, f: impl FnOnce(&mut Storage) -> T) -> T {
        f(&mut self.0.storage.borrow_mut())
    }
    pub fn send(&self, cmd: HostCommand) {
        self.0.out.borrow_mut().commands.push(cmd)
    }
    pub fn set_cursor_icon(&self, c: Cursor) {
        self.0.out.borrow_mut().cursor = c
    }
    pub fn set_caption_drag(&self, rect: Rect) {
        // A narrow comparison has a separate title above its action row.
        self.0.out.borrow_mut().caption_drag.get_or_insert(rect);
    }
    /// Anchor direct typing (before a text field has opened). A search field,
    /// formula bar or inline editor with a live caret always takes priority.
    pub fn set_ime_fallback(&self, rect: Rect) {
        self.0.out.borrow_mut().ime.get_or_insert(rect);
    }
    pub fn copy_text(&self, text: String) {
        self.clear_local_copy();
        self.send(HostCommand::CopyText(text))
    }
    pub fn copy_png(&self, data: Vec<u8>) {
        self.clear_local_copy();
        self.send(HostCommand::CopyPng(data))
    }
    pub fn copy_local<T: 'static>(&self, text: String, data: T) {
        use std::hash::{BuildHasher, RandomState};
        let marker = format!(
            "qingban-{:016x}",
            RandomState::new().hash_one(self.frame_id())
        );
        *self.0.clipboard.borrow_mut() = Some((marker.clone(), Rc::new(data)));
        self.send(HostCommand::CopyLocal(text, marker));
    }
    pub fn local_copy<T: 'static>(&self) -> Option<Rc<T>> {
        self.0
            .clipboard
            .borrow()
            .as_ref()?
            .1
            .clone()
            .downcast()
            .ok()
    }
    pub fn local_paste<T: 'static>(&self) -> Option<Rc<T>> {
        let copy = self.0.clipboard.borrow();
        let (marker, data) = copy.as_ref()?;
        if !self.input(|i| i.paste_marker.as_ref() == Some(marker)) {
            return None;
        }
        data.clone().downcast().ok()
    }
    pub fn clear_local_copy(&self) {
        self.0.clipboard.borrow_mut().take();
    }
    pub fn wants_keyboard_input(&self) -> bool {
        self.memory(|m| m.focused().is_some())
    }
    pub fn brush(&self, order: Order) -> Brush {
        Brush {
            ctx: self.clone(),
            order,
            clip: self.content_rect(),
        }
    }
    pub fn run(&self, frame: FrameInput, render: impl FnOnce(&Self)) -> DocumentFrame {
        let id = self.frame_id() + 1;
        self.0.sequence.set(id);
        self.0.drawing.set(true);
        let mut route = self.0.route.borrow_mut();
        let mut i = self.0.input.borrow_mut();
        i.begin(frame);
        route.begin(&mut i);
        let p = i.pointer;
        let mut focus = self.0.focus.borrow_mut();
        focus.previous = focus.now;
        focus.seen = false;
        if p.down.is_some()
            && !route.blocked_press
            && route.flyouts.is_empty()
            && route.capture != focus.now
        {
            focus.stop_text_input();
        }
        drop(focus);
        drop(i);
        drop(route);
        self.data_mut(|s| {
            s.generation = id;
            if id.is_multiple_of(256) {
                s.entries.retain(|_, v| id - v.last.get() < 1024)
            }
        });
        render(self);
        self.memory_mut(|m| {
            if !m.seen {
                m.stop_text_input()
            }
        });
        let mut route = self.0.route.borrow_mut();
        route.flyouts.retain(|f| f.seen);
        if p.up.is_some() {
            route.capture = None
        }
        if route.modal != route.prev_modal {
            self.request_repaint()
        }
        drop(route);
        let mut out = self.0.out.take();
        if !out.shapes.is_sorted_by_key(|d| d.order) {
            out.shapes.sort_by_key(|d| d.order)
        }
        self.0.drawing.set(false);
        if let Some(delay) = self.0.next_wake.take() {
            (self.0.wake.0)(delay)
        }
        out
    }
}
