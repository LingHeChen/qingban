use super::*;
use qingban::pdf_edit::{Bookmark, Outline};
use std::{
    collections::HashSet,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
};

#[derive(Default)]
pub(super) struct Navigation {
    bookmarks: bool,
    writable: Option<bool>,
    query: Option<String>,
    outline: Option<Result<Outline>>,
    loading: Option<Loading>,
    rows: Rows,
    reveal: Option<(String, usize)>,
}

#[derive(Default)]
struct Rows {
    folded: HashSet<usize>,
    filter: String,
    visible: Option<Vec<usize>>,
}

impl Rows {
    fn search(&mut self, u: &mut Pane) -> bool {
        let mut changed = false;
        let width = u.available_width();
        u.horizontal(|u| {
            let w = if self.filter.is_empty() {
                width
            } else {
                width - 34.
            };
            let out = TextField::singleline(&mut self.filter)
                .id(u.id().with("pdf-outline-filter"))
                .font(font(13.))
                .hint_text("搜索书签")
                .char_limit(128)
                .margin(Margin::symmetric(6, 4))
                .desired_width(w - 12.)
                .min_size(vec2(w, 29.))
                .show(u);
            menus::text(&out, &self.filter);
            changed = out.response.changed();
            if !self.filter.is_empty()
                && (tool(u, Icon::Close, "清空搜索")
                    || out.response.has_focus()
                        && u.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)))
            {
                self.filter.clear();
                changed = true;
            }
        });
        if changed {
            self.visible = None;
        }
        changed
    }

    // Allocate the row map only when the outline, filter, or expansion state
    // changes. Searching also finds children of currently folded sections.
    fn refresh(&mut self, marks: &[Bookmark]) {
        if self.visible.is_some() {
            return;
        }
        let filter = self.filter.trim().to_lowercase();
        let mut hidden = u8::MAX;
        let mut list = Vec::new();
        for (i, mark) in marks.iter().enumerate() {
            if filter.is_empty() {
                if mark.level > hidden {
                    continue;
                }
                hidden = if self.folded.contains(&i) {
                    mark.level
                } else {
                    u8::MAX
                };
            } else if !mark.title.to_lowercase().contains(&filter) {
                continue;
            }
            list.push(i);
        }
        self.visible = Some(list);
    }
}
struct Loading {
    cancel: Arc<AtomicBool>,
    worker: Option<JoinHandle<Result<Outline>>>,
}
impl Drop for Loading {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
impl Navigation {
    pub(super) fn invalidate(&mut self) {
        self.outline = None;
        self.rows = Rows::default();
        self.writable = None;
        self.loading = None;
    }
    pub(super) fn reset_jump(&mut self) {
        self.query = None;
    }
    pub(super) fn reveal(&mut self, title: String, page: usize) {
        self.bookmarks = true;
        self.reveal = Some((title, page));
    }
    fn poll(&mut self, ctx: &CanvasContext, doc: &Pdf) {
        if let Some(load) = &mut self.loading {
            if load.worker.as_ref().is_some_and(|w| w.is_finished()) {
                self.outline = Some(
                    load.worker
                        .take()
                        .unwrap()
                        .join()
                        .unwrap_or_else(|_| Err(anyhow::anyhow!("书签读取中断"))),
                );
                self.loading = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(80));
            }
        } else if self.outline.is_none() {
            let cancel = Arc::new(AtomicBool::new(false));
            let flag = cancel.clone();
            let wake = ctx.waker();
            match doc.search_source().and_then(|source| {
                Ok(std::thread::Builder::new()
                    .name("pdf-bookmarks".into())
                    .spawn(move || {
                        let result = source.outline(&flag);
                        wake.request_repaint();
                        result
                    })?)
            }) {
                Ok(worker) => {
                    self.loading = Some(Loading {
                        cancel,
                        worker: Some(worker),
                    })
                }
                Err(e) => self.outline = Some(Err(e)),
            }
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }
}

pub(super) fn number(ui: &mut Pane, d: &mut Pdf, v: &mut View) {
    let id = ui.id().with("pdf-page-number");
    let pages = d.pages.len();
    let w = if pages < 1000 { 64. } else { 92. };
    let toggle = ui.is_enabled()
        && page_keys_allowed(ui)
        && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::G));
    let close = toggle && v.pdf.navigation.query.is_some();
    if close {
        // Toggling the entry off discards its unconfirmed page number.
        v.pdf.navigation.reset_jump();
        ui.memory_mut(|m| m.surrender_focus(id));
    }
    if v.pdf.navigation.query.is_none() {
        let (r, hit) = ui.allocate_exact_size(vec2(w, 29.), Interaction::click());
        hit.on_hover_cursor(Cursor::Text)
            .on_hover_text(shortcut("跳转至指定页   ⌘G"));
        if hit.hovered() {
            ui.painter().rect_filled(r, 4, HOVER);
        }
        label(
            ui.painter(),
            r.center(),
            Align2::CENTER_CENTER,
            format!("{} / {pages}", v.index + 1),
            font(13.),
            INK,
        );
        if hit.clicked() || toggle && !close {
            let value = (v.index + 1).to_string();
            edit::focus(ui, id, 0, value.len());
            v.pdf.navigation.query = Some(value);
            ui.ctx().request_repaint();
        }
        return;
    }
    let query = v.pdf.navigation.query.as_mut().unwrap();
    let field = TextField::singleline(query)
        .id(id)
        .min_size(vec2(w, 29.))
        .desired_width(w)
        .font(font(13.))
        .horizontal_align(Align::Center)
        .vertical_align(Align::Center)
        .show(ui);
    menus::text(&field, query);
    let resp = field.response;
    if ui.input(|i| i.key_pressed(Key::Escape)) {
        v.pdf.navigation.query = None;
        ui.memory_mut(|m| m.stop_text_input());
    } else if resp.lost_focus() && !resp.context_menu_opened() && !resp.has_focus() {
        let value = v.pdf.navigation.query.take().unwrap_or_default();
        if ui.input(|i| i.key_pressed(Key::Enter)) {
            if let Some(p) = value
                .trim()
                .parse::<usize>()
                .ok()
                .filter(|p| (1..=pages).contains(p))
            {
                if p != v.index + 1 && content::flush(d, v) {
                    links::visit(d, v, links::Destination::Page(p - 1, None));
                }
            } else {
                v.message(format!("页码范围为 1 至 {pages}，请输入整数"));
                edit::focus(ui, id, 0, value.chars().count());
                v.pdf.navigation.query = Some(value);
            }
        }
    }
}

pub(super) fn rail(ui: &mut Pane, d: &mut Pdf, v: &mut View, area: &mut Rect) -> bool {
    let nav = &mut v.pdf.navigation;
    let head = Rect::from_min_size(area.min, vec2(area.width(), 35.));
    area.min.y = head.bottom() + 4.;
    for (i, name) in ["缩略图", "书签"].iter().enumerate() {
        let w = head.width() / 2.;
        let r = Rect::from_min_size(head.min + vec2(w * i as f32, 0.), vec2(w, head.height()));
        let resp = hit(ui, r, ("pdf-side", i)).on_hover_cursor(Cursor::PointingHand);
        if resp.clicked() {
            nav.bookmarks = i == 1;
            ui.ctx().request_repaint();
        }
        let active = nav.bookmarks == (i == 1);
        if resp.hovered() {
            ui.painter().rect_filled(r.shrink(3.), 4, HOVER);
        }
        label(
            ui.painter(),
            r.center(),
            Align2::CENTER_CENTER,
            name,
            font(13.),
            if active { GREEN } else { SUB },
        );
        if active {
            ui.painter().line_segment(
                [
                    r.left_bottom() + vec2(9., 0.),
                    r.right_bottom() - vec2(9., 0.),
                ],
                Stroke::new(2., GREEN),
            );
        }
    }
    if !nav.bookmarks {
        return false;
    }
    nav.poll(ui.ctx(), d);
    let mut list = sub(ui, area.shrink2(vec2(6., 3.)), "pdf-outline");
    let available = d.edit_available();
    let writable = available
        && *nav.writable.get_or_insert_with(|| {
            d.complete_source() && d.pages.iter().all(native::Page::copyable)
        });
    if writable && action(&mut list, Some(Icon::Plus), "添加书签", false) {
        bookmarks::start(ui.ctx(), d, v, bookmarks::Edit::Add(v.index));
        return true;
    }
    if !writable && available {
        list.label(Caption::new("组页后请另存再编辑书签").size(12.).color(SUB));
    }
    let outline = match &nav.outline {
        None => {
            list.label(Caption::new("正在读取书签…").size(13.).color(SUB));
            return true;
        }
        Some(Err(e)) => {
            list.label(Caption::new(e.to_string()).size(13.).color(SUB));
            return true;
        }
        Some(Ok(outline)) => outline,
    };
    if outline.partial {
        list.label(Caption::new("部分书签无法读取").size(12.).color(SUB));
    }
    if outline.bookmarks.is_empty() {
        list.label(Caption::new("此文件没有书签").size(13.).color(SUB));
        return true;
    }
    let mut jump = None;
    let mut edit = None;
    let mut toggle = None;
    let searched = outline.bookmarks.len() >= 8 && nav.rows.search(&mut list);
    nav.rows.refresh(&outline.bookmarks);
    let visible = nav.rows.visible.as_ref().unwrap();
    if visible.is_empty() {
        list.label(Caption::new("没有匹配的书签").size(12.).color(SUB));
        return true;
    }
    let mut scroll = Scroller::vertical().id_salt("pdf-bookmark-list");
    let reveal = nav.reveal.take().and_then(|(title, page)| {
        visible.iter().rposition(|&i| {
            let b = &outline.bookmarks[i];
            b.title == title && b.page == Some(page)
        })
    });
    let at = reveal.or_else(|| {
        if v.jump || v.pdf.flow.sync_sidebar {
            visible
                .iter()
                .position(|&i| outline.bookmarks[i].page == Some(v.index))
        } else {
            None
        }
    });
    if searched {
        scroll = scroll.vertical_scroll_offset(0.);
    } else if let Some(i) = at {
        scroll = scroll.vertical_scroll_offset(
            ((32. + list.spacing().item_spacing.y) * i as f32 - area.height() * 0.3).max(0.),
        );
    }
    scroll.show_rows(&mut list, 32., visible.len(), |u, range| {
        for &i in &visible[range] {
            let mark = &outline.bookmarks[i];
            let (r, _) =
                u.allocate_exact_size(vec2(u.available_width(), 32.), Interaction::hover());
            let active = mark.page == Some(v.index);
            let children = outline
                .bookmarks
                .get(i + 1)
                .is_some_and(|next| next.level > mark.level);
            let fold = children && nav.rows.filter.trim().is_empty();
            let gutter = mark
                .page
                .map_or(4., |p| 14. + (p + 1).to_string().len() as f32 * 7.);
            // Leave space for at least three CJK characters even in a
            // deeply nested outline with a five-digit destination.
            let available = r.width() - gutter - 45. - if fold { 17. } else { 0. };
            let indent = (available / 4.).clamp(0., 13.);
            let depth = f32::from(mark.level.saturating_sub(1).min(4));
            let mut left = r.left_center() + vec2(6. + depth * indent, 0.);
            let mut row = r;
            if fold {
                row.min.x = left.x + 17.;
            }
            let resp = u.interact(row, u.id().with(("pdf-bookmark", i)), Interaction::click());
            if writable
                && !outline.partial
                && let Some(change) = bookmarks::context(&resp, mark, children, v.index)
            {
                edit = Some(change);
            }
            if active || resp.hovered() {
                u.painter()
                    .rect_filled(r, 4, if active { MINT } else { HOVER });
            }
            let caption = if mark.title.trim().is_empty() {
                "未命名书签"
            } else {
                mark.title.trim()
            };
            if fold {
                let collapsed = nav.rows.folded.contains(&i);
                let knob = Rect::from_min_max(r.min, pos2(row.left(), r.bottom()));
                let arrow = hit(u, knob, ("pdf-fold", i)).on_hover_cursor(Cursor::PointingHand);
                if arrow.clicked() {
                    toggle = Some(i);
                }
                on_center(
                    u.painter(),
                    if collapsed { Icon::Right } else { Icon::Down },
                    left + vec2(6., 0.),
                    14.,
                    if arrow.hovered() { GREEN } else { SUB },
                );
                left.x += 17.;
            }
            if let Some(p) = mark.page {
                resp.on_hover_cursor(Cursor::PointingHand)
                    .on_hover_text(format!("{} · 第 {} 页", truncate(caption, 140), p + 1));
                if resp.clicked() {
                    jump = Some((p, mark.point));
                }
                label(
                    u.painter(),
                    r.right_center() - vec2(5., 0.),
                    Align2::RIGHT_CENTER,
                    p + 1,
                    font(12.),
                    SUB,
                );
            } else {
                resp.on_hover_text(format!("{} · 没有可跳转的本地页面", truncate(caption, 140)));
            }
            let clip = Rect::from_min_max(r.min, r.max - vec2(gutter, 0.));
            label(
                &u.painter().with_clip_rect(clip),
                left,
                Align2::LEFT_CENTER,
                truncate(caption, 80),
                font(13.),
                if active {
                    GREEN
                } else if mark.page.is_some() {
                    INK
                } else {
                    SUB
                },
            );
        }
    });
    if let Some(i) = toggle {
        if !nav.rows.folded.remove(&i) {
            nav.rows.folded.insert(i);
        }
        nav.rows.visible = None;
        ui.ctx().request_repaint();
    } else if let Some(change) = edit {
        bookmarks::start(ui.ctx(), d, v, change);
    } else if let Some((i, point)) = jump
        && i < d.pages.len()
        && content::flush(d, v)
    {
        links::visit(d, v, links::Destination::Page(i, point));
    }
    true
}

#[test]
fn pdf_page_number_shortcut_toggles_without_navigating() -> Result<()> {
    let ctx = CanvasContext::default();
    let mut d = Pdf::read(Kind::Pdf.example().1)?;
    let mut v = View::new(Kind::Pdf);
    let mut toggle = |v: &mut View| {
        for pressed in [true, false] {
            let input = FrameInput {
                screen_rect: Some(Rect::from_min_size(Location::ZERO, vec2(320., 80.))),
                modifiers: Modifiers::COMMAND,
                events: vec![Event::Key {
                    key: Key::G,
                    pressed,
                    modifiers: Modifiers::COMMAND,
                }],
                ..Default::default()
            };
            ctx.run(input, |ctx| number(&mut Pane::root(ctx), &mut d, v));
        }
    };
    toggle(&mut v);
    assert_eq!(v.pdf.navigation.query.as_deref(), Some("1"));
    assert!(ctx.wants_keyboard_input());
    v.pdf.navigation.query = Some("2".to_owned());
    toggle(&mut v);
    assert!(v.pdf.navigation.query.is_none());
    assert!(!ctx.wants_keyboard_input());
    assert_eq!(v.index, 0);
    Ok(())
}
