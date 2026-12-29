use super::*;

#[derive(Clone, Copy)]
pub struct Interaction {
    click: bool,
    drag: bool,
}
impl Interaction {
    pub fn hover() -> Self {
        Self {
            click: false,
            drag: false,
        }
    }
    pub fn click() -> Self {
        Self {
            click: true,
            drag: false,
        }
    }
    pub fn drag() -> Self {
        Self {
            click: false,
            drag: true,
        }
    }
    pub fn click_and_drag() -> Self {
        Self {
            click: true,
            drag: true,
        }
    }
}
#[derive(Clone)]
pub struct Hit {
    pub ctx: CanvasContext,
    pub id: Id,
    pub rect: Rect,
    pub(super) enabled: bool,
    pub(super) changed: bool,
    hover: bool,
    owner: bool,
    sense: Interaction,
    p: Pointer,
}
impl Hit {
    pub fn enabled(&self) -> bool {
        self.enabled
    }
    pub fn hovered(&self) -> bool {
        self.hover
    }
    pub fn hover_pos(&self) -> Option<Location> {
        self.p.pos.filter(|_| self.hover)
    }
    pub fn interact_pointer_pos(&self) -> Option<Location> {
        self.p.pos.filter(|_| self.owner)
    }
    pub fn is_pointer_button_down_on(&self) -> bool {
        self.owner && self.p.button.is_some()
    }
    pub fn clicked(&self) -> bool {
        self.owner
            && self.hover
            && self.sense.click
            && !self.p.dragging
            && self.p.up == Some(PointerButton::Primary)
    }
    pub fn double_clicked(&self) -> bool {
        self.clicked() && self.primary_click_count() == 2
    }
    pub fn triple_clicked(&self) -> bool {
        self.clicked() && self.primary_click_count() == 3
    }
    pub fn primary_click_count(&self) -> u8 {
        if self.owner {
            self.p.primary_click_count()
        } else {
            0
        }
    }
    pub fn secondary_clicked(&self) -> bool {
        self.owner && self.hover && !self.p.dragging && self.p.up == Some(PointerButton::Secondary)
    }
    pub fn drag_started_by(&self, b: PointerButton) -> bool {
        self.dragged_by(b) && self.p.start_drag
    }
    /// Selection and resize gestures must observe a threshold crossing
    /// even when the pointer was released before the next display frame.
    pub fn primary_drag_began(&self) -> bool {
        self.sense.drag && self.p.start_drag && (self.dragged() || self.drag_stopped())
    }
    pub fn drag_origin(&self) -> Option<Location> {
        self.primary_drag_began().then_some(self.p.origin)
    }
    pub fn dragged_by(&self, b: PointerButton) -> bool {
        self.owner && self.sense.drag && self.p.dragging && self.p.button == Some(b)
    }
    pub fn dragged(&self) -> bool {
        self.dragged_by(PointerButton::Primary)
    }
    pub fn drag_stopped(&self) -> bool {
        self.owner && self.p.dragging && self.p.up == Some(PointerButton::Primary)
    }
    /// The released position may arrive after the last move, or in the same
    /// batch as the first one. Always measure from the original press.
    pub fn drag_rect(&self) -> Option<Rect> {
        if !self.sense.drag || !(self.dragged() || self.drag_stopped()) {
            return None;
        }
        let (a, b) = (self.p.origin, self.p.pos?);
        Some(Rect::from_min_max(
            pos2(a.x.min(b.x), a.y.min(b.y)),
            pos2(a.x.max(b.x), a.y.max(b.y)),
        ))
    }
    pub fn drag_delta(&self) -> Delta {
        if self.dragged() {
            self.p.delta
        } else {
            Delta::ZERO
        }
    }
    pub fn changed(&self) -> bool {
        self.changed
    }
    pub fn request_focus(&self) {
        if self.enabled {
            self.ctx.memory_mut(|m| m.request_focus(self.id))
        }
    }
    pub fn surrender_focus(&self) {
        self.ctx.memory_mut(|m| m.surrender_focus(self.id))
    }
    pub fn has_focus(&self) -> bool {
        self.ctx.memory(|m| m.has_focus(self.id))
    }
    pub fn gained_focus(&self) -> bool {
        self.has_focus() && !self.ctx.memory(|m| m.had_focus_last_frame(self.id))
    }
    pub fn lost_focus(&self) -> bool {
        !self.has_focus() && self.ctx.memory(|m| m.had_focus_last_frame(self.id))
    }
    pub fn on_hover_cursor(&self, cursor: Cursor) -> Self {
        if self.hover || self.dragged() {
            self.ctx.0.out.borrow_mut().cursor = cursor
        }
        self.clone()
    }
}
#[derive(Clone, Copy)]
pub struct Layout {
    pub(super) horizontal: bool,
    rtl: bool,
    align: Align,
    wrap: bool,
}
impl Layout {
    pub fn top_down(align: Align) -> Self {
        Self {
            horizontal: false,
            rtl: false,
            align,
            wrap: false,
        }
    }
    pub fn left_to_right(align: Align) -> Self {
        Self {
            horizontal: true,
            rtl: false,
            align,
            wrap: false,
        }
    }
    pub fn right_to_left(align: Align) -> Self {
        Self {
            rtl: true,
            ..Self::left_to_right(align)
        }
    }
}
#[derive(Clone, Copy)]
pub struct Spacing {
    pub item_spacing: Delta,
    pub button_padding: Delta,
    pub interact_size: Delta,
}
#[derive(Clone, Copy)]
pub struct Style {
    pub spacing: Spacing,
    pub override_font_id: Option<Typeface>,
    pub button_frame: bool,
    pub radius: f32,
    pub border: Stroke,
    pub fill: Ink,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            spacing: Spacing {
                item_spacing: vec2(6., 5.),
                button_padding: vec2(8., 4.),
                interact_size: vec2(24., 26.),
            },
            override_font_id: None,
            button_frame: true,
            radius: 5.,
            border: Stroke::new(1., Ink::pair(0xdce3e5, 0x3d474b)),
            fill: Ink::PANEL,
        }
    }
}
pub struct Group<T> {
    pub inner: T,
}
type ScrollRequest = Rc<Cell<Option<(Rect, Option<Align>)>>>;
pub struct Pane {
    pub(super) brush: Brush,
    pub(super) id: Id,
    count: u64,
    pub(super) bounds: Rect,
    used: Rect,
    cursor: Location,
    line_height: f32,
    pub(super) layout: Layout,
    pub(super) style: Style,
    pub(super) enabled: bool,
    pub(super) reveal: Option<ScrollRequest>,
    pub(super) menu_depth: usize,
}
impl Pane {
    pub fn root(ctx: &CanvasContext) -> Self {
        Self::layer(
            ctx,
            Id::new("document"),
            ctx.content_rect(),
            Order::Document,
        )
    }
    pub(super) fn layer(ctx: &CanvasContext, id: Id, bounds: Rect, order: Order) -> Self {
        Self {
            brush: ctx.brush(order),
            id,
            count: 0,
            bounds,
            used: Rect::from_min_size(bounds.min, Delta::ZERO),
            cursor: bounds.min,
            line_height: 0.,
            layout: Layout::top_down(Align::Min),
            style: Style::default(),
            enabled: true,
            reveal: None,
            menu_depth: 0,
        }
    }
    /// A non-modal suggestion list. The text field keeps keyboard focus.
    pub fn suggestions(ctx: &CanvasContext, id: Id, bounds: Rect) -> Self {
        let mut pane = Self::layer(ctx, id, bounds, Order::Foreground);
        pane.set_clip_rect(bounds.intersect(ctx.content_rect()));
        pane
    }
    pub fn child(&self, id: Id, bounds: Rect, layout: Layout) -> Self {
        let mut child = Self::layer(self.ctx(), id, bounds, self.brush.order);
        child.layout = layout;
        if layout.rtl {
            child.cursor = bounds.right_top()
        }
        child.brush.clip = self.brush.clip;
        child.style = self.style;
        child.enabled = self.enabled;
        child.reveal = self.reveal.clone();
        child.menu_depth = self.menu_depth;
        child
    }
    pub fn ctx(&self) -> &CanvasContext {
        &self.brush.ctx
    }
    pub fn painter(&self) -> &Brush {
        &self.brush
    }
    pub fn id(&self) -> Id {
        self.id
    }
    pub(super) fn next_id(&mut self) -> Id {
        self.count += 1;
        self.id.with(self.count)
    }
    pub fn clip_rect(&self) -> Rect {
        self.brush.clip
    }
    pub fn set_clip_rect(&mut self, r: Rect) {
        self.brush.clip = r
    }
    pub fn max_rect(&self) -> Rect {
        self.bounds
    }
    pub fn min_rect(&self) -> Rect {
        self.used
    }
    pub fn is_rect_visible(&self, r: Rect) -> bool {
        self.clip_rect().intersects(r)
    }
    pub fn spacing_mut(&mut self) -> &mut Spacing {
        &mut self.style.spacing
    }
    pub fn spacing(&self) -> &Spacing {
        &self.style.spacing
    }
    pub fn style_mut(&mut self) -> &mut Style {
        &mut self.style
    }
    pub fn text_system<T>(&self, f: impl FnOnce(&Typesetter) -> T) -> T {
        f(&self.ctx().0.typesetter)
    }
    pub fn input<T>(&self, f: impl FnOnce(&InputState) -> T) -> T {
        self.ctx().input(f)
    }
    pub fn input_mut<T>(&self, f: impl FnOnce(&mut InputState) -> T) -> T {
        self.ctx().input_mut(f)
    }
    pub fn memory<T>(&self, f: impl FnOnce(&Focus) -> T) -> T {
        self.ctx().memory(f)
    }
    pub fn memory_mut<T>(&self, f: impl FnOnce(&mut Focus) -> T) -> T {
        self.ctx().memory_mut(f)
    }
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }
    pub fn disable(&mut self) {
        self.enabled = false
    }
    pub fn add_enabled_ui<T>(&mut self, on: bool, f: impl FnOnce(&mut Self) -> T) -> Group<T> {
        let old = self.enabled;
        self.enabled &= on;
        let inner = f(self);
        self.enabled = old;
        Group { inner }
    }
    pub fn push_id<T>(&mut self, salt: impl Hash, f: impl FnOnce(&mut Self) -> T) -> Group<T> {
        let (base, count) = (self.id, self.count);
        self.id = base.with(salt);
        self.count = 0;
        let inner = f(self);
        self.id = base;
        self.count = count;
        Group { inner }
    }
    pub fn interact(&self, rect: Rect, id: Id, sense: Interaction) -> Hit {
        self.interact_region(rect, id, sense, None)
    }
    pub(crate) fn interact_region(
        &self,
        rect: Rect,
        id: Id,
        sense: Interaction,
        test: Option<HitTest>,
    ) -> Hit {
        let ctx = self.ctx();
        let p = ctx.input(|i| i.pointer);
        let area = rect.intersect(self.clip_rect());
        let order = self.brush.order;
        let mut route = ctx.0.route.borrow_mut();
        let allowed = self.enabled
            && (!route.prev_modal || order >= Order::Dialog)
            && (route.flyouts.is_empty() || order >= Order::Menu(0))
            && !route.blocked_press;
        let visible = area.is_positive();
        let responds = sense.click || sense.drag;
        let inside = visible
            && p.pos
                .is_some_and(|p| area.contains(p) && test.as_ref().is_none_or(|f| f(p)));
        if visible && self.enabled && responds {
            route.targets.push(Target {
                rect: area,
                id,
                order,
                test,
            });
        }
        let hover =
            allowed && inside && (!responds || route.hover.is_none() || route.hover == Some(id));
        if hover && responds && p.down.is_some() && route.capture.is_none() {
            route.capture = Some(id)
        }
        let owner = allowed && route.capture == Some(id);
        if ctx.memory(|m| m.has_focus(id)) {
            ctx.0.focus.borrow_mut().seen = true
        }
        Hit {
            ctx: ctx.clone(),
            id,
            rect,
            enabled: self.enabled,
            owner,
            hover,
            sense,
            p,
            changed: false,
        }
    }
    pub fn set_width(&mut self, w: f32) {
        self.bounds.max.x = self.bounds.min.x + w;
        self.set_min_width(w)
    }
    pub fn set_height(&mut self, h: f32) {
        self.bounds.max.y = self.bounds.min.y + h;
        self.set_min_height(h)
    }
    pub fn set_min_size(&mut self, size: Delta) {
        self.set_min_width(size.x);
        self.set_min_height(size.y)
    }
    pub fn set_min_width(&mut self, w: f32) {
        self.used.max.x = self.used.max.x.max(self.bounds.min.x + w)
    }
    pub fn set_min_height(&mut self, h: f32) {
        self.used.max.y = self.used.max.y.max(self.bounds.min.y + h)
    }
    pub(super) fn remaining(&self) -> Rect {
        if self.layout.rtl {
            Rect::from_min_max(
                pos2(self.bounds.left(), self.cursor.y),
                pos2(self.cursor.x, self.bounds.bottom()),
            )
        } else {
            Rect::from_min_max(self.cursor, self.bounds.max)
        }
    }
    pub fn available_width(&self) -> f32 {
        self.remaining().width().max(0.)
    }
    pub fn add_space(&mut self, len: f32) {
        if self.layout.horizontal {
            self.cursor.x += if self.layout.rtl { -len } else { len };
            self.used.max.x = self.used.max.x.max(self.cursor.x)
        } else {
            self.cursor.y += len;
            self.used.max.y = self.used.max.y.max(self.cursor.y)
        }
    }
    pub(super) fn reserve(&mut self, size: Delta) -> Rect {
        let size = size.max(Delta::ZERO);
        let spacing = self.spacing().item_spacing;
        let origin = if self.layout.horizontal {
            if self.layout.wrap
                && self.cursor.x > self.bounds.min.x
                && size.x > self.available_width()
            {
                self.cursor.x = self.bounds.min.x;
                self.cursor.y += self.line_height + spacing.y;
                self.line_height = 0.;
            }
            let x = if self.layout.rtl {
                self.cursor.x - size.x
            } else {
                self.cursor.x
            };
            let y = self.cursor.y
                + self
                    .layout
                    .align
                    .offset((self.bounds.height() - size.y).max(0.));
            self.cursor.x += if self.layout.rtl {
                -(size.x + spacing.x)
            } else {
                size.x + spacing.x
            };
            self.line_height = self.line_height.max(size.y);
            pos2(x, y)
        } else {
            let x = self.cursor.x
                + self
                    .layout
                    .align
                    .offset((self.bounds.width() - size.x).max(0.));
            let y = self.cursor.y;
            self.cursor.y += size.y + spacing.y;
            pos2(x, y)
        };
        let r = Rect::from_min_size(origin, size);
        self.used.max.x = self.used.max.x.max(r.right());
        self.used.max.y = self.used.max.y.max(r.bottom());
        r
    }
    pub fn allocate_exact_size(&mut self, size: Delta, sense: Interaction) -> (Rect, Hit) {
        let r = self.reserve(size);
        let id = self.next_id();
        (r, self.interact(r, id, sense))
    }
    pub fn with_layout<T>(&mut self, layout: Layout, f: impl FnOnce(&mut Self) -> T) -> Group<T> {
        let id = self.next_id();
        let mut rect = self.remaining();
        if layout.horizontal && !self.layout.horizontal {
            rect.max.y = rect.min.y + self.spacing().interact_size.y;
        }
        let mut u = self.child(id, rect, layout);
        let inner = f(&mut u);
        let mut size = u.used.size();
        if layout.rtl {
            size.x = rect.width()
        }
        if layout.horizontal {
            size.y = size.y.max(self.spacing().interact_size.y)
        }
        self.reserve(size);
        Group { inner }
    }
    pub fn horizontal<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> Group<T> {
        self.with_layout(Layout::left_to_right(Align::Center), f)
    }
    pub fn horizontal_centered<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> Group<T> {
        let id = self.next_id();
        let mut u = self.child(id, self.remaining(), Layout::left_to_right(Align::Center));
        let inner = f(&mut u);
        self.reserve(u.used.size());
        Group { inner }
    }
    #[cfg(feature = "mcp")]
    pub fn horizontal_wrapped<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> Group<T> {
        self.with_layout(
            Layout {
                wrap: true,
                ..Layout::left_to_right(Align::Center)
            },
            f,
        )
    }
    pub fn columns<T>(&mut self, n: usize, f: impl FnOnce(&mut [Self]) -> T) -> Group<T> {
        let rect = self.remaining();
        let id = self.next_id();
        let gap = self.spacing().item_spacing.x;
        let width = ((rect.width() + gap) / n as f32 - gap).max(0.);
        let mut cols: Vec<_> = (0..n)
            .map(|i| {
                self.child(
                    id.with(i),
                    Rect::from_min_size(
                        rect.min + vec2((width + gap) * i as f32, 0.),
                        vec2(width, rect.height()),
                    ),
                    Layout::top_down(Align::Min),
                )
            })
            .collect();
        let inner = f(&mut cols);
        self.reserve(vec2(
            rect.width(),
            cols.iter().map(|u| u.used.height()).fold(0., f32::max),
        ));
        Group { inner }
    }
    pub fn scroll_to_rect(&self, r: Rect, align: Option<Align>) {
        if let Some(pending) = &self.reveal {
            pending.set(Some((r, align)))
        }
    }
}
