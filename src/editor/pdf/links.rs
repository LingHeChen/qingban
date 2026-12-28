//! Navigation is view state. It never adds an undo step, follows a file path,
//! or opens a web address without a second, explicit pointer action.
use super::*;
use qingban::pdf_edit::LinkTarget;
use url::Url;

struct Position {
    page: usize,
    offset: Delta,
    zoom: f32,
    fit: bool,
    width_mode: bool,
    continuous: bool,
}

impl Position {
    fn at(v: &View) -> Self {
        Self {
            page: v.index,
            offset: v.pdf.reading.offset,
            zoom: v.zoom,
            fit: v.fit,
            width_mode: v.pdf.width_mode,
            continuous: v.pdf.flow.enabled,
        }
    }
    fn push(v: &mut Vec<Self>, pos: Self) {
        if v.len() >= 64 {
            v.remove(0);
        }
        v.push(pos);
    }
}

#[derive(Clone)]
pub(super) enum Destination {
    Page(usize, Option<[f32; 2]>),
    Web(Url),
}

fn web(address: &str) -> Option<Url> {
    if address.len() > 4096
        || address
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return None;
    }
    let (scheme, body) = address.split_once("://")?;
    if !(scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        || body.starts_with('/')
        || body.split(['/', '?', '#']).next()?.contains('@')
    {
        return None;
    }
    let url = Url::parse(address).ok()?;
    if !matches!(url.scheme(), "https" | "http")
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    Some(url)
}

pub(super) enum Landing {
    Boundary { horizontal: f32, bottom: bool },
    Point([f32; 2]),
    Previous(Delta),
}

#[derive(Default)]
pub(super) struct Reading {
    history: Vec<Position>,
    forward: Vec<Position>,
    links: Option<Vec<([f32; 4], Destination)>>,
    links_page: Option<usize>,
    // Page-local PDF points survive a resize while visiting a link or
    // opening an editor sidebar. The scroller itself always uses pixels.
    pub(super) offset: Delta,
    pub(super) landing: Option<Landing>,
    external: Option<Url>,
}

impl Reading {
    pub(super) fn reset_jump(&mut self) {
        self.links = None;
        self.offset = Delta::ZERO;
        self.landing = None;
        self.external = None;
    }

    pub(super) fn start(&mut self, size: Delta, viewport: Delta, zoom: f32) -> Delta {
        let limit = (size + Delta::splat(36.) - viewport).max(Delta::ZERO);
        let offset = match self.landing.take() {
            None => Delta::ZERO,
            Some(Landing::Boundary { horizontal, bottom }) => {
                vec2(horizontal, if bottom { limit.y } else { 0. })
            }
            Some(Landing::Point([x, y])) => vec2(x * zoom, y * zoom),
            Some(Landing::Previous(p)) => p * zoom,
        };
        vec2(offset.x.clamp(0., limit.x), offset.y.clamp(0., limit.y))
    }

    pub(super) fn has_history(&self) -> bool {
        !self.history.is_empty() || !self.forward.is_empty()
    }

    pub(super) fn dialog(&mut self, ctx: &CanvasContext) -> bool {
        let Some(url) = &self.external else {
            return false;
        };
        let mut close = false;
        let dialog = Modal::new(Id::new("pdf-external-link"))
            .frame(Frame::new().corner_radius(10).inner_margin(20).fill(WHITE))
            .show(ctx, |u| {
                u.set_width(352.);
                u.label(Caption::new("在浏览器中打开链接？").font(heavy(16.)));
                u.add_space(9.);
                // Show the parsed ASCII origin, never the document's link text.
                u.label(Caption::new(url.origin().ascii_serialization()).font(heavy(14.)));
                u.add_space(3.);
                Scroller::vertical().max_height(90.).show(u, |u| {
                    u.label(Caption::new(url.as_str()).size(12.5).color(SUB));
                });
                u.add_space(13.);
                u.horizontal(|u| {
                    if action(u, None, "打开网页", true) {
                        ctx.send(HostCommand::OpenLink(url.to_string()));
                        close = true;
                    }
                    if action(u, None, "取消", false) {
                        close = true;
                    }
                });
            });
        if close || dialog.should_close() {
            self.external = None;
            ctx.request_repaint();
        }
        true
    }
}

pub(super) fn history(ui: &mut Pane, d: &mut Pdf, v: &mut View) {
    if !v.pdf.reading.has_history() {
        return;
    }
    let keyboard = page_keys_allowed(ui)
        && !ui.ctx().wants_keyboard_input()
        && !Popup::is_any_open(ui.ctx())
        && v.pdf.reading.external.is_none()
        && ui.is_enabled();
    let mut target = None;
    for (forward, key, label, available) in [
        (
            false,
            Key::ArrowLeft,
            "返回",
            !v.pdf.reading.history.is_empty(),
        ),
        (
            true,
            Key::ArrowRight,
            "前进",
            !v.pdf.reading.forward.is_empty(),
        ),
    ] {
        let shortcut = keyboard
            && ui.input_mut(|i| {
                i.consume_key(
                    Modifiers {
                        alt: true,
                        ..Modifiers::NONE
                    },
                    key,
                )
            });
        if available && (action(ui, None, label, false) || shortcut) {
            target = Some(forward);
        }
    }
    let Some(forward) = target else { return };
    if !content::flush(d, v) {
        return;
    }
    let current = Position::at(v);
    let reading = &mut v.pdf.reading;
    let (from, to) = if forward {
        (&mut reading.forward, &mut reading.history)
    } else {
        (&mut reading.history, &mut reading.forward)
    };
    if let Some(saved) = from.pop()
        && saved.page < d.pages.len()
    {
        Position::push(to, current);
        v.goto(saved.page);
        v.zoom = saved.zoom;
        v.fit = saved.fit;
        v.pdf.width_mode = saved.width_mode;
        v.pdf.flow.enabled = saved.continuous;
        v.pdf.reading.landing = Some(Landing::Previous(saved.offset));
        ui.ctx().request_repaint();
    }
}

pub(super) fn endpoints(ui: &Pane, d: &Pdf, v: &mut View) {
    if !ui.is_enabled()
        || ui.ctx().wants_keyboard_input()
        || Popup::is_any_open(ui.ctx())
        || v.find.focused(ui.ctx())
    {
        return;
    }
    let at = if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Home)) {
        0
    } else if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::End)) {
        d.pages.len() - 1
    } else {
        return;
    };
    visit(d, v, Destination::Page(at, None));
}

pub(super) fn visit(d: &Pdf, v: &mut View, to: Destination) {
    match to {
        Destination::Web(url) => v.pdf.reading.external = Some(url),
        Destination::Page(index, point) if index < d.pages.len() => {
            let old = Position::at(v);
            Position::push(&mut v.pdf.reading.history, old);
            v.pdf.reading.forward.clear();
            v.goto(index);
            v.pdf.reading.landing = point
                .and_then(|p| d.pages[index].destination_point(p))
                .map(Landing::Point);
        }
        _ => {}
    }
}

pub(super) fn hover(
    ui: &Pane,
    hit: &Hit,
    paper: Rect,
    d: &Pdf,
    v: &mut View,
    index: usize,
) -> Option<Destination> {
    let pos = hit.hover_pos()?;
    if !hit.enabled()
        || v.pdf.flow.quick() && !hit.clicked()
        || hit.dragged()
        || hit.drag_stopped()
        || v.pdf.adding
        || v.pdf.selection.active()
    {
        return None;
    }
    if v.pdf.reading.links_page != Some(index) {
        v.pdf.reading.links = None;
        v.pdf.reading.links_page = Some(index);
    }
    let links = v.pdf.reading.links.get_or_insert_with(|| {
        d.page_links(index)
            .into_iter()
            .filter_map(|(rect, target)| {
                let dest = match target {
                    LinkTarget::Page(index, point) => Destination::Page(index, point),
                    LinkTarget::Web(address) => Destination::Web(web(&address)?),
                };
                Some((rect, dest))
            })
            .collect()
    });
    for &([x, y, w, h], ref dest) in links.iter().rev() {
        let rect = Rect::from_min_size(paper.min + vec2(x, y) * v.zoom, vec2(w, h) * v.zoom)
            .intersect(paper);
        if !rect.contains(pos) {
            continue;
        }
        let hint = match dest {
            Destination::Page(i, _) => format!("跳转至第 {} 页", i + 1),
            Destination::Web(url) => format!("外部网页  {}", url.origin().ascii_serialization()),
        };
        hit.on_hover_cursor(Cursor::PointingHand)
            .on_hover_text(hint);
        ui.painter().rect_filled(rect, 2, GREEN.fade(0.12));
        return hit.clicked().then(|| dest.clone());
    }
    None
}
