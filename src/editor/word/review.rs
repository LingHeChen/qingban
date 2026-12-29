//! Transient per-tab review controls. Opening a link never follows the target
//! until the user can see its actual parsed host and explicitly chooses Open.
use super::*;
use qingban::office::word::{MarkKind, Review, ReviewChange, RevisionKind, TextSpan};
use url::Url;

mod dialog;
mod statistics;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Mode {
    Link,
    Comment,
    Bookmark,
    Revision,
}

pub(in crate::editor) struct ReviewPanel {
    source: Review,
    mode: Mode,
    selection: TextSpan,
    current: Option<usize>,
    text: String,
    label: String,
    author: String,
    error: Option<String>,
    focus: bool,
    deleting: bool,
    batch: Option<bool>,
}

impl Mode {
    pub(super) fn open(self, d: &Word, v: &mut View, span: TextSpan) {
        if v.word_tracking && self != Self::Revision {
            v.message("请先结束文字修订");
            return;
        }
        if v.word_selection.cells.is_some() && self != Self::Revision {
            v.message("请先单击一个单元格或选中一段文字");
            return;
        }
        let source = match d.review() {
            Ok(r) => r,
            Err(e) => {
                v.message(e.to_string());
                return;
            }
        };
        let covers = |item: TextSpan| item.start <= span.start && span.end <= item.end;
        let current = match self {
            Self::Link => source.links.iter().position(|l| covers(l.span)),
            Self::Comment => source
                .comments
                .iter()
                .position(|n| n.span.is_some_and(covers)),
            Self::Bookmark => source.bookmarks.iter().position(|b| b.at == span.start),
            Self::Revision => source
                .revisions
                .iter()
                .position(|r| r.span == span)
                .or_else(|| source.revisions.iter().position(|r| covers(r.span)))
                .or_else(|| {
                    source
                        .revisions
                        .iter()
                        .position(|r| r.span.start.0 >= span.start.0)
                })
                .or_else(|| (!source.revisions.is_empty()).then_some(0)),
        };
        let mut state = ReviewPanel {
            source,
            mode: self,
            selection: span,
            current: None,
            text: String::new(),
            label: String::new(),
            author: "轻办".into(),
            error: None,
            focus: true,
            deleting: false,
            batch: None,
        };
        state.pick(current);
        v.graphic.close();
        v.word_brush = None;
        v.word_review = Some(state);
    }
}

pub(super) fn author(ctx: &CanvasContext) -> String {
    ctx.data(|m| m.get_temp::<String>(Id::new("word-review-author")))
        .unwrap_or_else(|| "轻办".into())
}

fn author_menu(u: &mut Pane) {
    u.menu_button("修订作者", |u| {
        let id = u.id().with("author-draft");
        let frame = u.ctx().frame_id();
        let mut name = u
            .ctx()
            .data(|m| m.get_temp::<(u64, String)>(id))
            .filter(|(prev, _)| *prev + 1 >= frame)
            .map(|(_, s)| s)
            .unwrap_or_else(|| author(u.ctx()));
        u.label(
            Caption::new("应用于本次使用中新修订的段落")
                .size(12.)
                .color(SUB),
        );
        let field = TextField::singleline(&mut name)
            .hint_text("默认轻办")
            .char_limit(48)
            .font(font(13.))
            .min_size(vec2(0., u.spacing().interact_size.y))
            .show(u);
        menus::text(&field, &name);
        u.horizontal(|u| {
            let size = [
                (u.available_width() - u.spacing().item_spacing.x) * 0.5,
                u.spacing().interact_size.y,
            ];
            if u.add_sized(size, Button::new(Caption::new("应用").color(GREEN)))
                .clicked()
            {
                let name = if name.trim().is_empty() {
                    "轻办"
                } else {
                    name.trim()
                };
                u.ctx()
                    .data_mut(|m| m.insert_temp(Id::new("word-review-author"), name.to_owned()));
                u.close();
            }
            if u.add_sized(size, Button::new("取消")).clicked() {
                u.close();
            }
        });
        u.ctx().data_mut(|m| m.insert_temp(id, (frame, name)));
    });
}

pub(super) fn toggle(v: &mut View) {
    v.word_tracking = !v.word_tracking;
    v.graphic.close();
    v.word_brush = None;
    if v.word_selection.cells.is_some() {
        v.word_selection = Default::default();
    }
    selection::restore_focus(v);
    v.message(if v.word_tracking {
        "此文档已开启文字修订，可在「审阅」中设置作者"
    } else {
        "已停止文字修订，已有记录保留在「审阅 → 修订记录」"
    });
}

pub(super) fn toolbar(ui: &mut Pane, d: &Word, v: &mut View) {
    let mut action = None;
    let plain = !v.word_tracking && !d.lines[v.index].is_toc();
    if plain
        && ui.is_enabled()
        && !Popup::is_any_open(ui.ctx())
        && !v.find.focused(ui.ctx())
        && !outline::focused(ui.ctx())
        && ui.input(|i| i.preedit.is_none())
    {
        if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::K)) {
            action = Some(Mode::Link);
        }
        if ui.input_mut(|i| {
            i.consume_key(
                Modifiers {
                    alt: true,
                    ..Modifiers::COMMAND
                },
                Key::M,
            )
        }) {
            action = Some(Mode::Comment);
        }
    }
    bar::menu(ui, "审阅", 228., |u| {
        for (label, mode, key) in [
            ("超链接", Mode::Link, "⌘K"),
            (
                "批注",
                Mode::Comment,
                if cfg!(windows) {
                    "Ctrl+Alt+M"
                } else {
                    "⌘⌥M"
                },
            ),
            ("书签", Mode::Bookmark, ""),
            ("修订记录", Mode::Revision, ""),
        ] {
            if mode == Mode::Revision {
                if plain {
                    u.separator();
                }
                let label = if v.word_tracking {
                    "停止文字修订"
                } else {
                    "开启文字修订"
                };
                if menus::item(u, label, "", true) {
                    toggle(v);
                }
            }
            if (plain || mode == Mode::Revision) && menus::item(u, label, key, true) {
                action = Some(mode);
            }
        }
        author_menu(u);
        u.separator();
        statistics::menu(u, d, v);
    });
    if let Some(action) = action {
        action.open(d, v, selection::selected(v));
    }
}

pub(super) fn marks(
    ui: &Pane,
    j: usize,
    p: &Paragraph,
    out: &FieldResult,
) -> Option<(Mode, TextSpan)> {
    let row_set = &out.paragraph.rows;
    let origin = out.paragraph_pos;
    let hit = &out.response;
    let mut selected = None;
    for mark in p.review_marks() {
        let (mode, col, hint) = match mark.kind {
            MarkKind::Link => (Mode::Link, rgb(0x2266bb), "单击查看超链接"),
            MarkKind::Comment => (Mode::Comment, rgb(0xcc8b23), "单击查看批注"),
            MarkKind::Revision(RevisionKind::Insert) => (Mode::Revision, GREEN, "单击查看插入修订"),
            MarkKind::Revision(RevisionKind::Delete) => {
                (Mode::Revision, rgb(0xc54442), "单击查看删除修订")
            }
            MarkKind::Revision(_) => (Mode::Revision, rgb(0x8563c8), "单击查看修订"),
        };
        let range = mark.range.clone();
        let first = row_set.partition_point(|r| r.end() < range.start);
        for row in row_set[first..]
            .iter()
            .take_while(|r| r.start() <= range.end)
        {
            let start = range.start.max(row.start());
            let end = range.end.min(row.end());
            if start > end || (start == end && !range.is_empty()) {
                continue;
            }
            let x = row.x_for(start);
            let deleted = mark.kind == MarkKind::Revision(RevisionKind::Delete);
            let w = (row.x_for(end) - x).max(if deleted { 7. } else { 3. });
            let rect = Rect::from_min_size(origin + vec2(x, row.y), vec2(w, row.height));
            if !ui.is_rect_visible(rect) {
                continue;
            }
            let mut underline = rect;
            underline.min.y = rect.bottom() - if mode == Mode::Link { 1. } else { 2. };
            ui.painter().rect_filled(underline, 0, col);
            if deleted {
                let mut stem = rect;
                stem.max.x = stem.min.x + 2.;
                stem.min.y = stem.center().y;
                ui.painter().rect_filled(stem, 0, col);
            }
            if hit.hovered()
                && ui.input(|i| i.pointer.interact_pos().is_some_and(|p| rect.contains(p)))
            {
                hit.on_hover_text(if cfg!(windows) {
                    format!("Ctrl + {hint}")
                } else {
                    format!("⌘ + {hint}")
                });
                if ui.input(|i| i.modifiers.command) {
                    ui.ctx().set_cursor_icon(Cursor::PointingHand);
                    if hit.clicked() {
                        let span = TextSpan::new((j, range.start), (j, range.end));
                        selected = Some((mode, span));
                    }
                }
            }
        }
    }
    selected
}

// A revision paragraph stays read-only until its pending changes are resolved.
// Deletions have no visible glyph; expose them through a margin indicator too.
pub(super) fn tracked(ui: &Pane, j: usize, p: &Paragraph, out: &FieldResult) -> Option<TextSpan> {
    let mut r = out.response.rect;
    r.min.x -= 7.;
    let hit = ui
        .interact(r, out.response.id.with("revisions"), Interaction::click())
        .on_hover_cursor(Cursor::PointingHand)
        .on_hover_text("单击查看修订，处理后可继续编辑本段");
    let mut bar = r;
    bar.max.x = bar.min.x + 2.;
    ui.painter()
        .rect_filled(bar, 1, if hit.hovered() { GREEN } else { rgb(0xb67054) });
    if !hit.clicked() {
        return None;
    }
    let point = hit.interact_pointer_pos()?;
    let at = out
        .paragraph
        .cursor_from_pos(point - out.paragraph_pos)
        .index;
    let target = p
        .review_marks()
        .iter()
        .filter(|m| matches!(m.kind, MarkKind::Revision(_)))
        .min_by_key(|m| at.abs_diff(at.clamp(m.range.start, m.range.end)))?;
    Some(TextSpan::new(
        (j, target.range.start),
        (j, target.range.end),
    ))
}
