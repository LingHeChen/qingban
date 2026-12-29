//! Viewport-only continuous reading. Estimate unvisited pages using the
//! initial size, so opening a long PDF never queries every native page.
//! Manual zoom keeps its index in PDF points. In automatic mode each page
//! fits the viewport independently, so a new landscape page cannot rescale
//! the portrait pages around it.
use super::*;
use std::ops::Range;

const GAP: f64 = 16.;
const EDGE: f32 = 18.;
pub(super) const PREVIEW_WIDTH: usize = 480;

#[derive(Default)]
pub(super) struct Flow {
    visible: bool,
    quick: bool,
    settle_at: f64,
    rasterized: bool,
    index: Option<Index>,
    offset: Delta,
    pub(super) sync_sidebar: bool,
}

impl Flow {
    pub(super) fn visible(&self) -> bool {
        self.visible
    }
    pub(super) fn quick(&self) -> bool {
        self.quick
    }
    pub(super) fn motion(&mut self, ui: &Pane, pinch: bool, scroll: bool) {
        // Gesture events can be separated by idle repaints. Do not re-raster
        // the entire sheet on each such frame. A short scroll grace period
        // also covers individual point deltas during trackpad momentum.
        let now = ui
            .input(|i| i.time)
            .unwrap_or_else(|| ui.ctx().frame_id() as f64 / 60.);
        if pinch {
            self.settle_at = now + 0.1;
        } else if scroll {
            self.settle_at = self.settle_at.max(now + 0.028);
        }
        self.quick = self.settle_at > now;
        self.rasterized = false;
        if self.quick {
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64((self.settle_at - now).min(0.1)));
        }
    }
    pub(super) fn take_preview(&mut self) -> bool {
        !std::mem::replace(&mut self.rasterized, true)
    }
    pub(super) fn settle(&mut self) {
        self.quick = false;
        self.settle_at = 0.;
    }
    pub(super) fn invalidate(&mut self) {
        self.settle();
        self.index = None;
    }
}

pub(super) fn active(v: &mut View) -> bool {
    let tools = &mut v.pdf;
    tools.flow.sync_sidebar = false;
    let active = !tools.editor.active
        && !(tools.notes && tools.review.needs_canvas())
        && tools.form.is_none()
        && tools.signature.is_none();
    if tools.flow.visible != active {
        tools.flow.visible = active;
        tools.flow.settle();
        if !v.jump {
            v.jump = true;
            tools.reading.landing = Some(links::Landing::Previous(tools.reading.offset));
        }
        v.rendered
            .retain(|&(_, width), _| width == thumbnails::SLOT);
    }
    active
}

struct Index {
    sizes: Vec<Option<Delta>>,
    estimate: Delta,
    fit: Option<AutoFit>,
    viewport: Delta,
    zoom: f32,
    top: Vec<f64>,
    width: f32,
    anchor_shift: f32,
}

impl Index {
    fn new(d: &Pdf, at: usize) -> Self {
        let [w, h] = d.pages[at].size();
        let count = d.pages.len();
        let mut sizes = vec![None; count];
        sizes[at] = Some(vec2(w, h));
        Self {
            sizes,
            estimate: vec2(w, h),
            fit: None,
            viewport: Delta::ZERO,
            zoom: 1.,
            top: (0..=count).map(|i| i as f64 * (h as f64 + GAP)).collect(),
            width: w,
            anchor_shift: 0.,
        }
    }

    // Whole-page fit leaves 40 px of vertical padding. With an 18 px
    // inset, a 16 px gap would rasterize the entire next page for 6 px.
    fn gap(&self) -> f64 {
        if self.fit.is_some_and(|fit| fit.height.is_some()) {
            24.
        } else {
            GAP
        }
    }

    fn projected(&self, page: Delta) -> Delta {
        page * self.fit.map_or(1., |fit| fit.scale(page))
    }

    // The visited sizes are retained across resizes. Recalculate only the
    // numeric prefix sums, never open PDF pages to fit an entire document.
    fn reflow(&mut self, fit: Option<AutoFit>) {
        self.fit = fit;
        self.width = 0.;
        self.anchor_shift = 0.;
        for (i, size) in self.sizes.iter().enumerate() {
            let projected = self.projected(size.unwrap_or(self.estimate));
            self.width = self.width.max(projected.x);
            self.top[i + 1] = self.top[i] + f64::from(projected.y) + self.gap();
        }
    }

    fn scale(&self, i: usize) -> f32 {
        self.fit.map_or(self.zoom, |fit| {
            fit.scale(self.sizes[i].unwrap_or(self.estimate))
        })
    }

    fn origin(&self, i: usize) -> Delta {
        let size = self.sizes[i].unwrap_or(self.estimate) * self.scale(i);
        let width = self.extent(self.viewport, self.zoom).x;
        vec2((width - size.x) * 0.5, EDGE + self.position(i, self.zoom))
    }

    // Changing between fitted, mixed-size pages and a uniform zoom changes
    // the accumulated height above the viewport. Carry a point on the page
    // through that change instead of scaling the document's total offset.
    fn layout(
        &mut self,
        ui: &Pane,
        area: Rect,
        v: &mut View,
        jumping: bool,
    ) -> (bool, Option<Delta>) {
        let bounds = AutoFit::new(area, v.pdf.width_mode);
        let offset = v.pdf.flow.offset;
        let pointer = ui
            .input(|i| i.pointer.interact_pos())
            .filter(|p| area.contains(*p))
            .map_or(area.size() * 0.5, |p| p - area.min);
        let under = self.page(offset.y + pointer.y, self.zoom);
        let at = if !jumping && self.sizes[under].is_some() {
            under
        } else {
            v.index
        };
        let auto = v.fit;
        if auto {
            v.zoom = bounds.scale(self.sizes[at].unwrap());
        }
        let before = v.zoom;
        v.gesture(ui, area);
        let pinch = before != v.zoom || auto != v.fit;
        let next = v.fit.then_some(bounds);
        let changed = self.fit != next;
        let anchor = (changed && !jumping).then(|| {
            if pinch {
                let local = (offset + pointer - self.origin(at)) / self.scale(at);
                (at, local, pointer)
            } else if v.fit {
                // Keep the current page's top line on resize. Fitting a
                // whole page deliberately reveals its top as well.
                let resize = self
                    .fit
                    .is_some_and(|old| old.height.is_none() == v.pdf.width_mode);
                let dy = if v.pdf.width_mode || resize {
                    offset.y - self.position(v.index, self.zoom)
                } else {
                    0.
                };
                let line = dy.max(0.) / self.scale(v.index);
                let top = if resize { EDGE - dy.min(0.) } else { EDGE };
                (v.index, vec2(0., line), vec2(0., top))
            } else {
                let local =
                    (offset + self.viewport * 0.5 - self.origin(v.index)) / self.scale(v.index);
                (v.index, local, area.size() * 0.5)
            }
        });
        if changed {
            self.reflow(next);
        }
        self.viewport = area.size();
        self.zoom = if v.fit { 1. } else { v.zoom };
        v.zoom = self.scale(v.index);
        let scroll = anchor.map(|(i, local, screen)| {
            (self.origin(i) + local * self.scale(i) - screen)
                .max(Delta::ZERO)
                .min(self.extent(self.viewport, self.zoom) - self.viewport)
        });
        (pinch, scroll)
    }

    fn measure(&mut self, d: &Pdf, range: Range<usize>) {
        let mut changes = Vec::new();
        for i in range {
            if self.sizes[i].is_some() {
                continue;
            }
            let [w, h] = d.pages[i].size();
            self.sizes[i] = Some(vec2(w, h));
            let projected = self.projected(vec2(w, h));
            self.width = self.width.max(projected.x);
            let change = f64::from(projected.y) + self.gap() - (self.top[i + 1] - self.top[i]);
            if change.abs() > 0.001 {
                changes.push((i + 1, change));
            }
        }
        // Only mixed-size pages need corrections. A whole frame updates
        // the tail once, even when zoomed out over many small pages.
        if let Some(&(start, _)) = changes.first() {
            let mut total = 0.;
            let mut deltas = changes.into_iter().peekable();
            for i in start..self.top.len() {
                if let Some(&(n, change)) = deltas.peek()
                    && n == i
                {
                    total += change;
                    deltas.next();
                }
                self.top[i] += total;
            }
        }
    }
    fn position(&self, index: usize, zoom: f32) -> f32 {
        (self.top[index] * f64::from(zoom)) as f32
    }
    fn page(&self, y: f32, zoom: f32) -> usize {
        let y = f64::from(y - EDGE) / f64::from(zoom);
        self.top
            .partition_point(|&p| p <= y)
            .saturating_sub(1)
            .min(self.sizes.len() - 1)
    }
    fn range(&self, vp: Rect, zoom: f32) -> Range<usize> {
        // Gaps belong to the preceding page in the prefix sums. Exclude
        // that page if only its trailing whitespace is in view.
        let gap = (self.gap() as f32 * zoom).min(vp.height());
        let start = self.page(vp.top() + gap, zoom);
        let end = self.page(vp.bottom(), zoom) + 1;
        start..end.min(start + 128)
    }

    /// Learn only pages needed for this frame. When scrolling back onto
    /// unknown paper sizes, hold an already visible page still. Otherwise a
    /// landscape page just above the viewport shifts every page below it.
    fn resolve(&mut self, d: &Pdf, mut vp: Rect, zoom: f32) -> (Rect, Range<usize>) {
        loop {
            let range = self.range(vp, zoom);
            let anchor = range.clone().find(|&i| self.sizes[i].is_some());
            let before = anchor.map_or(0., |i| self.top[i]);
            let width = self.extent(vp.size(), zoom).x;
            self.measure(d, range.clone());
            let extent = self.extent(vp.size(), zoom);
            let dy = anchor.map_or(0., |i| ((self.top[i] - before) * f64::from(zoom)) as f32);
            let offset = (vp.min.to_vec2() + vec2((extent.x - width) * 0.5, dy))
                .max(Delta::ZERO)
                .min(extent - vp.size());
            vp = Rect::from_min_size(Location::ZERO + offset, vp.size());
            let measured = self.range(vp, zoom);
            if measured.start >= range.start && measured.end <= range.end {
                return (vp, measured);
            }
        }
    }
    fn extent(&self, size: Delta, zoom: f32) -> Delta {
        let height = (self.top[self.sizes.len()] - self.gap()) * f64::from(zoom);
        (vec2(self.width * zoom, height as f32) + Delta::splat(2. * EDGE)).max(size)
    }
    // Store history and editor transitions relative to this page. A wider
    // landscape page moves every portrait sheet inside the document canvas.
    fn page_offset(&self, v: &View, area: Rect) -> Delta {
        let page = self.sizes[v.index].unwrap().x * v.zoom + 2. * EDGE;
        let width = self.extent(area.size(), self.zoom).x;
        vec2(
            (width - page.max(area.width())) * 0.5,
            self.position(v.index, self.zoom),
        )
    }
    fn landing(&self, v: &mut View, area: Rect) -> Delta {
        let zoom = v.zoom;
        let size = self.extent(area.size(), self.zoom);
        let base = self.page_offset(v, area);
        let offset = match v.pdf.reading.landing.take() {
            Some(links::Landing::Previous(p)) => p * zoom + base,
            Some(links::Landing::Point([x, y])) => vec2(
                (size.x - self.sizes[v.index].unwrap().x * zoom) * 0.5 + x * zoom - EDGE,
                base.y + y * zoom,
            ),
            _ => vec2((size.x - area.width()) * 0.5, base.y),
        };
        offset.max(Delta::ZERO).min(size - area.size())
    }
}

fn activate(v: &mut View, at: usize, ui: &Pane) {
    if at == v.index {
        return;
    }
    v.index = at;
    v.pdf.pages.reset();
    if !v.pdf.selection.includes(at) {
        v.pdf.selection = Default::default();
    }
    v.pdf.mark_comparison(Vec::new());
    v.pdf.replacement_issue = None;
    v.pdf.flow.sync_sidebar = true;
    ui.ctx().request_repaint();
}

pub(super) fn show(ui: &mut Pane, area: Rect, d: &mut Pdf, v: &mut View, cmd: &mut Command) {
    // A toolbar or sidebar action may already have changed the page list
    // in this same frame, before Tab::record invalidates the caches.
    if v.changed
        || v.pdf
            .flow
            .index
            .as_ref()
            .is_some_and(|old| old.sizes.len() != d.pages.len())
    {
        v.pdf.flow.invalidate();
    }
    let new = v.pdf.flow.index.is_none();
    let mut index = v
        .pdf
        .flow
        .index
        .take()
        .unwrap_or_else(|| Index::new(d, v.index));
    if new || v.jump {
        index.measure(
            d,
            v.index.saturating_sub(1)..(v.index + 2).min(d.pages.len()),
        );
    }
    let (pinch, reflow) = index.layout(ui, area, v, new || v.jump);
    let zoom = index.zoom;
    let mut paper = sub(ui, area, "pdf-continuous");
    let center = index.extent(area.size(), zoom).x * 0.5;
    let origin = vec2(center - index.anchor_shift * zoom, EDGE);
    let mut scroll = Scroller::both()
        .id_salt("pdf-continuous-scroll")
        .zoom_anchor(zoom, origin)
        .auto_shrink([false, false]);
    let jump = std::mem::take(&mut v.jump);
    if jump || new {
        if !jump {
            v.pdf.reading.landing = Some(links::Landing::Previous(v.pdf.reading.offset));
        }
        scroll = scroll.scroll_offset(index.landing(v, area));
    } else if let Some(offset) = reflow {
        scroll = scroll.scroll_offset(offset);
    }
    let mut action = None;
    let mut target = None;
    let scrolled = scroll.show_viewport(&mut paper, |ui, requested| {
        let (vp, range) = index.resolve(d, requested, zoom);
        let correction = vp.min - requested.min;
        if correction != Delta::ZERO {
            // Apply the correction both to this frame's hit geometry and
            // to the scroller's next stored offset. Reveal requests from a
            // later search/selection still have priority.
            ui.scroll_to_rect(area.translate(correction), Some(Align::Min));
        }
        let extent = index.extent(area.size(), zoom);
        // The scroller saved its zoom origin before we discovered any new
        // widths. Keep that same anchor in PDF points so an immediate pinch
        // doesn't also apply the centering adjustment a second time.
        index.anchor_shift += (extent.x * 0.5 - center) / zoom;
        ui.set_min_size(extent);
        let base = ui.min_rect().min - correction;
        let rect = |i: usize| {
            let size = index.sizes[i].unwrap() * index.scale(i);
            Rect::from_min_size(
                base + vec2((extent.x - size.x) * 0.5, EDGE + index.position(i, zoom)),
                size,
            )
        };
        // Keep existing full-resolution pages, but don't rasterize every
        // passing sheet at print resolution during a fast two-finger flick.
        let dy = (requested.top() - v.pdf.flow.offset.y).abs();
        if jump || new || reflow.is_some() && !pinch {
            v.pdf.flow.settle();
        }
        let resizing = v.fit && super::super::sidebar::dragging(v);
        v.pdf.flow.motion(
            ui,
            pinch || resizing,
            !jump && !new && reflow.is_none() && dy > 0.25,
        );
        let quick = v.pdf.flow.quick();
        v.rendered.retain(|&(i, w), _| {
            w == thumbnails::SLOT || range.contains(&i) && (quick || w == raster_width(ui, rect(i)))
        });
        let pressed = ui.input(|i| {
            i.events.iter().find_map(|e| match e {
                Event::PointerButton {
                    pos, pressed: true, ..
                } if area.contains(*pos) => Some(*pos),
                _ => None,
            })
        });
        let click = pressed
            .filter(|_| {
                ui.interact(area, ui.id().with("pdf-flow-pointer"), Interaction::hover())
                    .hovered()
            })
            .and_then(|p| range.clone().find(|&i| rect(i).contains(p)));
        let moved = reflow.is_none() && dy > 0.01;
        if let Some(at) = click {
            activate(v, at, ui);
        } else if v.pdf.selection.drag_pos.is_none()
            && (!range.contains(&v.index)
                || (!jump && moved && !ui.input(|i| i.pointer.primary_down())))
        {
            let at = index
                .page(vp.center().y, zoom)
                .clamp(range.start, range.end - 1);
            activate(v, at, ui);
        }
        let active = v.index;
        v.zoom = index.scale(active);
        // Only the current page consumes selection, context menus and
        // search reveal requests. A press on an adjacent sheet promotes it
        // before dispatching that same gesture.
        let anchor = rect(active);
        if range.contains(&active) {
            (action, target) = ui.push_id(active, |u| paint_page(u, anchor, d, v)).inner;
        } else {
            // Keep capture on the page where the selection started without
            // keeping its bitmap alive as the drag scrolls across pages.
            ui.push_id(active, |u| selection::show(u, anchor, &d.pages[active], v));
        }
        if let Some(pos) = v.pdf.selection.drag_pos {
            let to = index
                .page(pos.y - base.y, zoom)
                .clamp(range.start, range.end - 1);
            let end = (pos - rect(to).min) / index.scale(to);
            if let Err(err) = v.pdf.selection.extend(d, active, to, [end.x, end.y]) {
                v.pdf.selection.cancel_drag();
                v.message(format!("{err:#}"));
            } else if ui.input(|i| i.pointer.primary_down()) {
                reveal_drag(ui, pos, correction);
            }
        }
        if range.contains(&active) {
            selection::paint(ui, anchor, v, active);
        }
        for i in range {
            if i == active {
                continue;
            }
            // Text, links and notes use the scale of their own sheet.
            v.zoom = index.scale(i);
            ui.push_id(i, |u| {
                let r = rect(i);
                render(u, d, v, i, r);
                search_marks::matches(u, r, v, i);
                selection::paint(u, r, v, i);
                u.painter()
                    .rect_stroke(r, 1, Stroke::new(1., LINE), StrokeKind::Outside);
                let hit = u.interact(r, u.id().with("pdf-page"), Interaction::click_and_drag());
                if d.pages[i].copyable() {
                    hit.on_hover_cursor(Cursor::Text);
                }
                links::hover(u, &hit, r, d, v, i);
                note_icons(u, d, v, r, i);
            });
        }
        v.zoom = index.scale(active);
    });
    let offset = scrolled.state.offset;
    v.pdf.flow.offset = offset;
    v.pdf.reading.offset = (offset - index.page_offset(v, area)) / v.zoom;
    v.pdf.flow.index = Some(index);
    if let Some(which) = action {
        page_action(ui.ctx(), d, v, cmd, which);
    } else if let Some(to) = target {
        links::visit(d, v, to);
        ui.ctx().request_repaint();
    }
}
