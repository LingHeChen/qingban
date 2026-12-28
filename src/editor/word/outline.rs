//! Word headings follow the pagination cache. The view keeps only search and
//! expansion state; scrolling never walks the document or reshapes all titles.
use super::*;
use std::collections::HashSet;

const HEIGHT: f32 = 31.;
const SEARCH: &str = "word-outline-search";

#[derive(Default)]
pub(in crate::editor) struct Outline {
    search: String,
    folded: HashSet<usize>,
    followed: Option<usize>,
    offset: f32,
}

struct Heading {
    line: usize,
    level: u8,
}

pub(super) struct Index {
    entries: Vec<Heading>,
    visible: Option<Vec<usize>>,
    depth: u8,
}

impl Index {
    fn new(d: &Word) -> Self {
        let mut entries = Vec::new();
        let mut depth = 0;
        for (line, p) in d.lines.iter().enumerate() {
            if let Some(level) = p.heading_level()
                && !p.is_toc()
                && p.cell.is_none()
                && !p.text.trim().is_empty()
            {
                entries.push(Heading { line, level });
                depth = depth.max(level);
            }
        }
        Self {
            entries,
            visible: None,
            depth,
        }
    }
    fn children(&self, i: usize) -> bool {
        self.entries
            .get(i + 1)
            .is_some_and(|next| next.level > self.entries[i].level)
    }
    fn refresh(&mut self, d: &Word, state: &Outline) {
        if self.visible.is_some() {
            return;
        }
        let needle = state.search.trim().to_lowercase();
        let mut hidden = u8::MAX;
        let mut visible = Vec::new();
        for (i, h) in self.entries.iter().enumerate() {
            if needle.is_empty() {
                if h.level > hidden {
                    continue;
                }
                hidden = if state.folded.contains(&h.line) {
                    h.level
                } else {
                    u8::MAX
                };
            } else if !d.lines[h.line].text.to_lowercase().contains(&needle) {
                continue;
            }
            visible.push(i);
        }
        self.visible = Some(visible);
    }
}

pub(in crate::editor) fn focused(ctx: &CanvasContext) -> bool {
    ctx.memory(|m| m.has_focus(Id::new(SEARCH)))
}

pub(super) fn reserve(ui: &mut Pane, area: &mut Rect) -> Pane {
    let width = (area.width() * 0.22).clamp(208., 270.);
    let sidebar = Rect::from_min_size(area.min, vec2(width, area.height()));
    area.min.x += width;
    ui.painter().rect_filled(sidebar, 0, WHITE);
    line(
        ui.painter(),
        sidebar.right_top(),
        sidebar.right_bottom(),
        LINE,
    );
    let mut list = sub(ui, sidebar.shrink2(vec2(10., 12.)), "outline");
    list.spacing_mut().item_spacing = vec2(4., 4.);
    list
}

enum Action {
    Go(usize),
    Toggle(usize),
    Level(usize, u8),
}

impl Outline {
    fn header(&mut self, u: &mut Pane, index: &mut Index) {
        u.horizontal(|u| {
            u.label(Caption::new("文档大纲").font(heavy(14.)));
            if index.depth < 2 || !self.search.trim().is_empty() {
                return;
            }
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                u.menu_with_width("显示层级", 134., |u| {
                    let mut depth = None;
                    if menus::item(u, "全部展开", "", true) {
                        depth = Some(9);
                    }
                    if menus::item(u, "全部折叠", "", true) {
                        depth = Some(1);
                    }
                    for n in 2..index.depth {
                        if menus::item(u, &format!("显示到 {n} 级"), "", true) {
                            depth = Some(n);
                        }
                    }
                    if let Some(limit) = depth {
                        self.folded.clear();
                        for pair in index.entries.windows(2) {
                            if pair[1].level > pair[0].level && pair[1].level > limit {
                                self.folded.insert(pair[0].line);
                            }
                        }
                        index.visible = None;
                        self.followed = None;
                    }
                });
            });
        });
    }

    fn search(&mut self, u: &mut Pane) -> (bool, bool) {
        let mut jump = false;
        let mut changed = false;
        let width = u.available_width();
        u.horizontal(|u| {
            let clear = !self.search.is_empty();
            let escape = clear
                && u.is_enabled()
                && focused(u.ctx())
                && !Popup::is_any_open(u.ctx())
                && u.input_mut(|i| {
                    i.preedit.is_none() && i.consume_key(Modifiers::NONE, Key::Escape)
                });
            let w = if clear { width - 34. } else { width };
            let out = TextField::singleline(&mut self.search)
                .id(Id::new(SEARCH))
                .font(font(13.))
                .hint_text("搜索标题")
                .char_limit(128)
                .margin(Margin::symmetric(7, 5))
                .desired_width(w - 14.)
                .min_size(vec2(w, 30.))
                .show(u);
            menus::text(&out, &self.search);
            changed = out.response.changed();
            let typed = u.input(|i| i.preedit.is_none());
            if clear && (tool(u, Icon::Close, "清空搜索") || escape) {
                self.search.clear();
                changed = true;
            }
            jump = typed
                && !self.search.trim().is_empty()
                && out.response.lost_focus()
                && u.input(|i| i.key_pressed(Key::Enter));
        });
        (jump, changed)
    }

    fn draw(
        &mut self,
        u: &mut Pane,
        d: &Word,
        paper: &mut Paper,
        at: usize,
        tracking: bool,
    ) -> Option<Action> {
        let index = paper.outline.get_or_insert_with(|| Index::new(d));
        self.header(u, index);
        if index.entries.is_empty() {
            u.label(
                Caption::new("将正文段落设为标题后，会在这里列出。")
                    .size(13.)
                    .color(SUB),
            );
            return None;
        }
        let (jump, changed) = self.search(u);
        if changed {
            index.visible = None;
            self.followed = None;
            self.offset = 0.;
        }
        let searching = !self.search.trim().is_empty();
        index.refresh(d, self);
        let visible = index.visible.as_deref()?;
        let Some(&first) = visible.first() else {
            u.label(Caption::new("没有匹配的标题").size(13.).color(SUB));
            return None;
        };
        if jump {
            return Some(Action::Go(index.entries[first].line));
        }
        // Highlight the enclosing title for body paragraphs, or its visible
        // ancestor when the branch is folded. Search results are exact.
        let active = index
            .entries
            .partition_point(|h| h.line <= at)
            .checked_sub(1);
        let selected = active.and_then(|slot| {
            if searching {
                visible.binary_search(&slot).ok()
            } else {
                visible.partition_point(|&i| i <= slot).checked_sub(1)
            }
        });
        let target = selected.map(|j| index.entries[visible[j]].line);
        let mut scroll = Scroller::vertical().id_salt("word-headings");
        if changed || !searching && target.is_none() && self.followed.is_some() {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        if let Some(j) = selected
            && !(changed && searching)
            && target != self.followed
        {
            let step = HEIGHT + u.spacing().item_spacing.y;
            let y = j as f32 * step;
            let h = (u.max_rect().bottom() - u.min_rect().bottom() - u.spacing().item_spacing.y)
                .max(HEIGHT);
            if y < self.offset || y + HEIGHT > self.offset + h {
                scroll = scroll.vertical_scroll_offset((y - h * 0.3).max(0.));
            }
        }
        self.followed = target;
        let mut action = None;
        self.offset = scroll
            .show_rows(u, HEIGHT, visible.len(), |u, range| {
                for slot in range {
                    let i = visible[slot];
                    let h = &index.entries[i];
                    let row = &paper.rows[h.line];
                    let (r, _) = u.allocate_exact_size(
                        vec2(u.available_width(), HEIGHT),
                        Interaction::hover(),
                    );
                    let mut start =
                        r.left_center() + vec2(4. + f32::from((h.level - 1).min(6)) * 10., 0.);
                    let fold = !searching && index.children(i);
                    let mut title = r;
                    if fold {
                        title.min.x = start.x + 20.;
                    }
                    let resp =
                        hit(u, title, ("heading", h.line)).on_hover_cursor(Cursor::PointingHand);
                    let active = selected == Some(slot);
                    if active || resp.hovered() {
                        u.painter()
                            .rect_filled(r, 4, if active { MINT } else { HOVER });
                    }
                    if fold {
                        let knob = Rect::from_min_max(r.min, pos2(title.left(), r.bottom()));
                        let toggle =
                            hit(u, knob, ("fold", h.line)).on_hover_cursor(Cursor::PointingHand);
                        let closed = self.folded.contains(&h.line);
                        on_center(
                            u.painter(),
                            if closed { Icon::Right } else { Icon::Down },
                            start + vec2(8., 0.),
                            15.,
                            if toggle.hovered() { GREEN } else { SUB },
                        );
                        if toggle
                            .on_hover_text(if closed {
                                "展开下级"
                            } else {
                                "折叠下级"
                            })
                            .clicked()
                        {
                            action = Some(Action::Toggle(h.line));
                        }
                    }
                    start.x += 20.;
                    let p = &d.lines[h.line];
                    let page = row.page + 1;
                    let text = p
                        .text
                        .trim()
                        .chars()
                        .take(120)
                        .collect::<String>()
                        .replace(['\r', '\n', '\t'], " ");
                    let caption = if row.marker.is_empty() {
                        text
                    } else {
                        format!("{} {text}", row.marker.trim())
                    };
                    let reserve = 16. + page.to_string().len() as f32 * 7.;
                    let clip = Rect::from_min_max(r.min, r.max - vec2(reserve, 0.));
                    label(
                        &u.painter().with_clip_rect(clip),
                        start,
                        Align2::LEFT_CENTER,
                        &caption,
                        font(13.),
                        if active { GREEN } else { TEXT },
                    );
                    label(
                        u.painter(),
                        r.right_center() - vec2(7., 0.),
                        Align2::RIGHT_CENTER,
                        page,
                        font(12.),
                        SUB,
                    );
                    if resp.hovered() {
                        resp.on_hover_text(format!(
                            "{caption} · {} 级标题 · 第 {page} 页",
                            h.level
                        ));
                    }
                    if resp.clicked() {
                        action = Some(Action::Go(h.line));
                    }
                    menus::show(&resp, |u| {
                        if menus::item(u, "跳转到标题", "", true) {
                            action = Some(Action::Go(h.line));
                        }
                        let can_edit = !tracking && d.can_adjust_heading(h.line);
                        if menus::item(u, "提升一级", "", can_edit && h.level > 1) {
                            action = Some(Action::Level(h.line, h.level - 1));
                        }
                        if menus::item(u, "降低一级", "", can_edit && h.level < 9) {
                            action = Some(Action::Level(h.line, h.level + 1));
                        }
                    });
                }
            })
            .state
            .offset
            .y;
        action
    }
}

pub(super) fn show(mut u: Pane, d: &mut Word, v: &mut View, paper: &mut Paper, at: usize) {
    if d.lines.len() != paper.rows.len() {
        return;
    }
    if v.word_review.is_some() {
        u.disable();
    }
    let outline = v.word_outline.get_or_insert_with(Default::default);
    let Some(action) = outline.draw(&mut u, d, paper, at, v.word_tracking) else {
        return;
    };
    u.ctx().request_repaint();
    let line = match action {
        Action::Toggle(line) => {
            if !outline.folded.remove(&line) {
                outline.folded.insert(line);
            }
            paper.outline.as_mut().unwrap().visible = None;
            return;
        }
        Action::Go(line) => line,
        Action::Level(line, level) => {
            if v.word_tracking || !d.can_adjust_heading(line) {
                return;
            }
            d.lines[line].set_heading_level(Some(level));
            v.edit();
            line
        }
    };
    u.memory_mut(|m| m.stop_text_input());
    v.goto(line);
    if !d.lines[line].has_revisions() && (!v.word_tracking || d.lines[line].can_record()) {
        v.focus = Some(0);
    }
}
