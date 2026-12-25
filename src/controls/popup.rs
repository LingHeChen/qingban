use super::*;

#[derive(Clone, Copy, Default)]
pub struct Margin(pub Delta);
impl Margin {
    pub fn symmetric(x: i32, y: i32) -> Self {
        Self(vec2(x as f32, y as f32))
    }
}
impl From<i32> for Margin {
    fn from(v: i32) -> Self {
        Self(Delta::splat(v as f32))
    }
}
#[derive(Default)]
pub struct Frame {
    margin: Delta,
    radius: f32,
    fill: Ink,
    border: Stroke,
}
impl Frame {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn inner_margin(mut self, m: impl Into<Margin>) -> Self {
        self.margin = m.into().0;
        self
    }
    pub fn corner_radius(mut self, r: u8) -> Self {
        self.radius = r as f32;
        self
    }
    pub fn fill(mut self, c: Ink) -> Self {
        self.fill = c;
        self
    }
    pub fn stroke(mut self, b: Stroke) -> Self {
        self.border = b;
        self
    }
    pub fn show<T>(self, u: &mut Pane, f: impl FnOnce(&mut Pane) -> T) -> T {
        let area = u.remaining().shrink2(self.margin);
        let id = u.next_id();
        let mut content = u.child(id, area, Layout::top_down(Align::Min));
        let start = u.ctx().0.out.borrow().shapes.len();
        let inner = f(&mut content);
        let r = u.reserve(content.min_rect().size() + self.margin * 2.);
        if self.fill.visible() || self.border.width > 0. {
            let mut frame = u.ctx().0.out.borrow_mut();
            frame.shapes.insert(
                start,
                Draw {
                    clip_rect: u.clip_rect(),
                    opacity: 1.,
                    mask: None,
                    order: u.brush.order,
                    shape: Primitive::Quad {
                        rect: r,
                        radius: self.radius,
                        fill: self.fill,
                        border: self.border,
                    },
                },
            );
        }
        inner
    }
}

// Measure an overlay once, using its last bounds as the initial proposal.
// Its contents may trigger actions, so never rerun the closure just to size it.
fn overlay(
    ctx: &CanvasContext,
    id: Id,
    order: Order,
    initial: Delta,
    anchor: impl Fn(Delta) -> Location,
    draw: impl FnOnce(&mut Pane),
) -> Rect {
    let screen = ctx.content_rect().shrink(6.);
    let propose = |s: Delta| {
        let p = anchor(s);
        pos2(
            p.x.clamp(screen.left(), (screen.right() - s.x).max(screen.left())),
            p.y.clamp(screen.top(), (screen.bottom() - s.y).max(screen.top())),
        )
    };
    let old = ctx.data(|d| d.get_temp::<Delta>(id)).unwrap_or(initial);
    let origin = propose(old);
    let mut u = Pane::layer(ctx, id, Rect::from_min_size(origin, initial), order);
    let begin = ctx.0.out.borrow().shapes.len();
    let first = ctx.0.route.borrow().targets.len();
    draw(&mut u);
    let measured = u.min_rect().size();
    let size = vec2(
        measured.x.min(screen.width()),
        measured.y.min(screen.height()),
    )
    .max(Delta::ZERO);
    ctx.data_mut(|d| d.insert_temp(id, size));
    let actual = propose(size);
    let delta = actual - origin;
    let rect = Rect::from_min_size(actual, size);
    if old != size {
        ctx.request_repaint()
    }
    for item in &mut ctx.0.out.borrow_mut().shapes[begin..] {
        if item.order != order {
            continue;
        }
        if item.clip_rect != ctx.content_rect() {
            item.clip_rect = item.clip_rect.translate(delta)
        }
        item.clip_rect = item.clip_rect.intersect(rect);
        match &mut item.shape {
            Primitive::Quad { rect, .. } | Primitive::Picture(rect, _) => {
                *rect = rect.translate(delta)
            }
            Primitive::Rule(points, _) => points.iter_mut().for_each(|p| *p += delta),
            Primitive::Path { points, .. } => points.iter_mut().for_each(|p| *p += delta),
            Primitive::Text(text) => text.origin += delta,
        }
    }
    for target in &mut ctx.0.route.borrow_mut().targets[first..] {
        if target.order == order {
            target.rect = target.rect.translate(delta).intersect(rect)
        }
    }
    rect
}

pub struct Modal {
    id: Id,
    frame: Frame,
    backdrop: Ink,
}
pub struct DialogResult(bool);
impl DialogResult {
    pub fn should_close(&self) -> bool {
        self.0
    }
}
impl Modal {
    pub fn new(id: Id) -> Self {
        Self {
            id,
            frame: Frame::new(),
            backdrop: Ink::from_black_alpha(54),
        }
    }
    pub fn backdrop_color(mut self, c: Ink) -> Self {
        self.backdrop = c;
        self
    }
    pub fn frame(mut self, fr: Frame) -> Self {
        self.frame = fr;
        self
    }
    pub fn show(self, ctx: &CanvasContext, draw: impl FnOnce(&mut Pane)) -> DialogResult {
        ctx.0.route.borrow_mut().modal = true;
        let screen = ctx.content_rect();
        ctx.brush(Order::Dialog)
            .rect_filled(screen, 0, self.backdrop);
        let has_menu = Popup::is_any_open(ctx);
        let rect = overlay(
            ctx,
            self.id,
            Order::Dialog,
            vec2(380., (screen.height() - 22.).max(50.)),
            |size| screen.center() - size * 0.5,
            |u| self.frame.show(u, draw),
        );
        let dismiss = !has_menu
            && ctx.0.route.borrow().prev_modal
            && ctx.input(|i| {
                let p = i.pointer;
                i.key_pressed(Key::Escape)
                    || (p.up == Some(PointerButton::Primary)
                        && !p.dragging
                        && !rect.contains(p.origin))
            });
        DialogResult(dismiss)
    }
}
pub fn floating_status(ctx: &CanvasContext, draw: impl FnOnce(&mut Pane)) {
    let anchor = ctx.content_rect().center_bottom() - vec2(0., 48.);
    overlay(
        ctx,
        Id::new("loading-workbook"),
        Order::Foreground,
        vec2(414., 104.),
        |size| Align2::CENTER_BOTTOM.origin(anchor, size),
        draw,
    );
}
pub(super) struct Flyout {
    pub id: Id,
    pub bounds: Rect,
    pub seen: bool,
    pub block: bool,
    anchor: Location,
}
pub struct Popup;
impl Popup {
    pub fn is_any_open(ctx: &CanvasContext) -> bool {
        !ctx.0.route.borrow().flyouts.is_empty()
    }
    pub fn is_open(ctx: &CanvasContext, id: Id) -> bool {
        ctx.0.route.borrow().flyouts.iter().any(|f| f.id == id)
    }
    pub fn close_all(ctx: &CanvasContext) {
        ctx.0.route.borrow_mut().flyouts.clear();
        ctx.request_repaint()
    }
    /// Close flyouts deeper than `keep`, leaving outer panels open.
    pub fn close_depth(ctx: &CanvasContext, keep: usize) {
        let mut route = ctx.0.route.borrow_mut();
        if route.flyouts.len() > keep {
            route.flyouts.truncate(keep);
        }
        drop(route);
        ctx.request_repaint()
    }
    fn show(
        hit: &Hit,
        depth: usize,
        open: bool,
        position: Location,
        extent: Delta,
        content: impl FnOnce(&mut Pane),
    ) {
        Self::show_inner(
            hit,
            hit.id,
            depth,
            open,
            position,
            extent,
            true,
            true,
            content,
        )
    }
    fn show_inner(
        hit: &Hit,
        id: Id,
        depth: usize,
        open: bool,
        position: Location,
        extent: Delta,
        scroll: bool,
        block: bool,
        content: impl FnOnce(&mut Pane),
    ) {
        let ctx = &hit.ctx;
        let anchor = {
            let mut route = ctx.0.route.borrow_mut();
            if open {
                route.flyouts.truncate(depth);
                route.flyouts.push(Flyout {
                    id,
                    bounds: Rect::default(),
                    seen: true,
                    block,
                    anchor: position,
                });
                ctx.request_repaint();
            }
            let Some(f) = route.flyouts.get_mut(depth).filter(|f| f.id == id) else {
                return;
            };
            f.seen = true;
            f.anchor
        };
        let size = ctx.content_rect().size() - Delta::splat(12.);
        let proposal = vec2(extent.x.min(size.x), extent.y.min(size.y)).max(Delta::splat(30.));
        let r = overlay(
            ctx,
            id.with("menu-size"),
            Order::Menu(depth),
            proposal,
            |s| {
                if depth > 0 && anchor.x + s.x > size.x {
                    pos2(hit.rect.left() - s.x - 2., anchor.y)
                } else {
                    anchor
                }
            },
            |u| {
                u.menu_depth = depth + 1;
                u.style.button_frame = false;
                u.style.spacing.item_spacing.y = 2.;
                Frame::new()
                    .inner_margin(5)
                    .corner_radius(8)
                    .fill(Ink::WHITE)
                    .stroke(Stroke::new(1., Ink(0xd5dee0ff)))
                    .show(u, |u| {
                        if scroll {
                            Scroller::vertical()
                                .max_height((proposal.y - 10.).max(20.))
                                .show(u, content);
                        } else {
                            content(u);
                        }
                    });
            },
        );
        if let Some(f) = ctx
            .0
            .route
            .borrow_mut()
            .flyouts
            .get_mut(depth)
            .filter(|f| f.id == id)
        {
            f.bounds = r
        }
    }
}
impl Hit {
    /// Attach a top-level menu to a custom button without adding a second
    /// interactive rectangle over the original control.
    pub fn dropdown_menu(&self, content: impl FnOnce(&mut Pane)) {
        Popup::show(
            self,
            0,
            self.clicked(),
            self.rect.left_bottom() + vec2(0., 4.),
            vec2(280., 540.),
            content,
        )
    }
    /// A floating panel anchored at an explicit position. Unlike the menu
    /// helper it does not wrap the content in an outer scroll area, so the
    /// panel can own a virtualized list.
    pub fn flyout_panel(
        &self,
        open: bool,
        position: Location,
        extent: Delta,
        content: impl FnOnce(&mut Pane),
    ) {
        Popup::show_inner(
            self,
            self.id.with("value-panel"),
            0,
            open,
            position,
            extent,
            false,
            false,
            content,
        )
    }

    pub fn context_menu_opened(&self) -> bool {
        self.ctx
            .0
            .route
            .borrow()
            .flyouts
            .first()
            .is_some_and(|f| f.id == self.id)
    }
    pub fn context_menu(&self, content: impl FnOnce(&mut Pane)) {
        let p = self
            .interact_pointer_pos()
            .unwrap_or(self.rect.left_bottom());
        Popup::show(
            self,
            0,
            self.secondary_clicked(),
            p,
            vec2(218., 640.),
            content,
        )
    }
    pub fn on_hover_text(&self, text: impl ToString) -> Self {
        if self.hovered() {
            self.on_hover_ui(|u| {
                u.label(Caption::new(text.to_string()).size(12.5));
            });
        }
        self.clone()
    }
    pub fn on_disabled_hover_text(&self, text: impl ToString) -> Self {
        if !self.enabled
            && self
                .ctx
                .input(|i| i.pointer.pos.is_some_and(|p| self.rect.contains(p)))
        {
            self.tip(|u| {
                u.label(Caption::new(text.to_string()).size(12.5));
            });
        }
        self.clone()
    }
    pub fn on_hover_ui(&self, f: impl FnOnce(&mut Pane)) {
        if self.hovered() {
            self.tip(f)
        }
    }
    fn tip(&self, f: impl FnOnce(&mut Pane)) {
        if self.is_pointer_button_down_on() || Popup::is_any_open(&self.ctx) {
            return;
        }
        let Some((time, at)) = self.ctx.input(|i| i.time.zip(i.pointer.pos)) else {
            return;
        };
        let elapsed = time - self.ctx.0.route.borrow().hover_since;
        if elapsed < 0.55 {
            self.ctx
                .request_repaint_after(Duration::from_secs_f64(0.56 - elapsed));
            return;
        }
        overlay(
            &self.ctx,
            self.id.with("tip"),
            Order::Tooltip,
            vec2(330., 400.),
            |_| at + vec2(8., 20.),
            |u| {
                Frame::new()
                    .inner_margin(Margin::symmetric(10, 6))
                    .corner_radius(6)
                    .fill(Ink(0xfaffffff))
                    .stroke(Stroke::new(1., Ink(0xd7e0e3ff)))
                    .show(u, f);
            },
        );
    }
}
pub struct MenuButton {
    pub response: Hit,
}
impl Pane {
    pub fn menu_button(
        &mut self,
        s: impl Into<Caption>,
        content: impl FnOnce(&mut Pane),
    ) -> MenuButton {
        self.menu_with_width(s, 280., content)
    }
    pub fn menu_with_width(
        &mut self,
        s: impl Into<Caption>,
        width: f32,
        content: impl FnOnce(&mut Pane),
    ) -> MenuButton {
        let hit = self.add(Button::new(s).frame(false));
        let nested = self.menu_depth > 0;
        let anchor = if nested {
            self.painter().text(
                hit.rect.right_center() - vec2(10., 0.),
                Align2::RIGHT_CENTER,
                "›",
                Typeface::proportional(15.),
                Ink(0x778582ff),
            );
            hit.rect.right_top() + vec2(2., 0.)
        } else {
            hit.rect.left_bottom() + vec2(0., 4.)
        };
        Popup::show(
            &hit,
            self.menu_depth,
            hit.clicked(),
            anchor,
            vec2(if nested { 192. } else { width }, 540.),
            content,
        );
        MenuButton { response: hit }
    }
    pub fn close(&self) {
        Popup::close_all(self.ctx())
    }
}

pub struct Choice {
    id: Id,
    caption: Caption,
    width: Option<f32>,
    height: f32,
}
impl Choice {
    pub fn from_id_salt(key: impl Hash) -> Self {
        Self {
            id: Id::new(key),
            caption: Caption::new(""),
            width: None,
            height: 320.,
        }
    }
    pub fn selected_text(mut self, s: impl Into<Caption>) -> Self {
        self.caption = s.into();
        self
    }
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }
    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }
    pub fn show_ui(self, u: &mut Pane, f: impl FnOnce(&mut Pane)) {
        let text = self.caption.layout(u, Ink(0x364447ff), f32::INFINITY);
        let w = self
            .width
            .unwrap_or_else(|| (text.size().x + 38.).max(90.))
            .max(24.);
        let r = u.reserve(vec2(w, u.spacing().interact_size.y.max(26.)));
        let hit = u
            .interact(r, u.id.with(self.id), Interaction::click())
            .on_hover_cursor(Cursor::PointingHand);
        let b = u.painter();
        b.rect(
            r,
            u.style.radius,
            u.style.fill,
            if hit.hovered() {
                Stroke::new(1., Ink(0x75b6a9ff))
            } else {
                u.style.border
            },
            StrokeKind::Inside,
        );
        let at = Align2::LEFT_CENTER.origin(r.left_center() + vec2(9., 0.), text.size());
        b.with_clip_rect(Rect::from_min_max(r.min, r.max - vec2(23., 0.)))
            .paragraph(at, text);
        let pt = r.right_center() - vec2(13., 1.);
        b.add(Primitive::line(
            vec![pt - vec2(4., 1.), pt + vec2(0., 3.), pt + vec2(4., -1.)],
            Stroke::new(1.3, Ink(0x637377ff)),
        ));
        Popup::show(
            &hit,
            u.menu_depth,
            hit.clicked(),
            r.left_bottom() + vec2(0., 3.),
            vec2(w.max(142.), self.height),
            f,
        )
    }
}
