//! Reader-only selection. Pointer coordinates are converted to page points
//! before hit testing so a zoom or a viewport scroll cannot move a selection.
use super::*;
use native::Page;
use qingban::pdf_edit::{PageText, TextMark};
use std::{collections::BTreeMap, ops::Range};

#[derive(Clone, Copy)]
pub(super) enum Action {
    All,
    Copy,
    Bookmark,
    Clear,
    Mark(TextMark),
    Remove([f32; 2]),
}

const MARKS: [(TextMark, &str, &str); 3] = [
    (TextMark::Highlight, "高亮", "⇧⌘H"),
    (TextMark::Underline, "下划线", "⌘U"),
    (TextMark::Strike, "删除线", ""),
];

struct Piece {
    map: PageText,
    span: Range<usize>,
    rects: Vec<[f32; 4]>,
}

impl Piece {
    fn select(&mut self, span: Range<usize>) {
        if self.span != span {
            self.rects = self.map.rects(span.clone());
            self.span = span;
        }
    }

    fn contains(&self, [x, y]: [f32; 2]) -> bool {
        self.rects
            .iter()
            .any(|&[l, t, w, h]| x >= l - 1. && x <= l + w + 1. && y >= t - 1. && y <= t + h + 1.)
    }
}

#[derive(Clone, Copy)]
enum Unit {
    Character,
    Word,
    Line,
}

impl Unit {
    fn for_press(hit: &Hit) -> Self {
        match hit.primary_click_count() {
            2 => Self::Word,
            3 => Self::Line,
            _ => Self::Character,
        }
    }

    fn at(self, map: &PageText, pos: [f32; 2], margin: bool) -> Option<Range<usize>> {
        if !margin && matches!(self, Self::Word) {
            return map.word_at(pos);
        }
        let i = map.nearest(pos, margin)?;
        Some(match self {
            Self::Character => i..i + 1,
            Self::Word => map.word(i),
            Self::Line => map.line(i),
        })
    }
}

// Keep the entire original unit selected, including when a drag changes
// direction, the view scrolls, or the endpoint moves onto another page.
#[derive(Clone)]
struct Anchor {
    unit: Unit,
    span: Range<usize>,
}

impl Anchor {
    fn through(&self, map: &PageText, pos: [f32; 2]) -> Range<usize> {
        self.unit.at(map, pos, true).map_or(0..0, |b| {
            self.span.start.min(b.start)..self.span.end.max(b.end)
        })
    }
}

#[derive(Default)]
pub(super) struct Selection {
    pieces: BTreeMap<usize, Piece>,
    remove_at: Option<[f32; 2]>,
    anchor: Option<Anchor>,
    pub(super) drag_pos: Option<Location>,
    cancelled: bool,
}

impl Selection {
    pub(super) fn active(&self) -> bool {
        self.pieces.values().any(|p| !p.rects.is_empty())
    }

    pub(super) fn includes(&self, index: usize) -> bool {
        self.pieces.contains_key(&index)
    }

    fn load(&mut self, index: usize, page: &Page) -> Result<&mut Piece> {
        use std::collections::btree_map::Entry;
        match self.pieces.entry(index) {
            Entry::Occupied(p) => {
                ensure!(p.get().map.matches(page), "页面已变化，请重新选择文字");
                Ok(p.into_mut())
            }
            Entry::Vacant(v) => Ok(v.insert(Piece {
                map: page.selectable_text()?,
                span: 0..0,
                rects: Vec::new(),
            })),
        }
    }

    fn only(&mut self, index: usize) {
        self.pieces.retain(|&i, _| i == index);
    }

    /// Keep one page-local character map for each page in the drag. Only
    /// the two endpoints can need new geometry on a pointer move.
    pub(super) fn extend(&mut self, d: &Pdf, from: usize, to: usize, end: [f32; 2]) -> Result<()> {
        let Some(a) = self.anchor.clone() else {
            return Ok(());
        };
        let (first, last) = (from.min(to), from.max(to));
        ensure!(last - first < 256, "一次最多划选 256 页，请分段选择");
        self.pieces.retain(|&i, _| (first..=last).contains(&i));
        let mut count = 0;
        for i in first..=last {
            let p = self.load(i, &d.pages[i])?;
            let all = p.map.all();
            count += all.len();
            ensure!(count <= 1_000_000, "划选文字过多，请分段选择");
            let span = if i == from && from == to {
                a.through(&p.map, end)
            } else if i == from {
                if from < to {
                    a.span.start..all.end
                } else {
                    0..a.span.end
                }
            } else if i == to {
                let forwards = to > from;
                if end[1] < 0. {
                    if forwards { 0..0 } else { all }
                } else if end[1] > d.pages[i].size()[1] {
                    if forwards { all } else { 0..0 }
                } else {
                    a.unit
                        .at(&p.map, end, true)
                        .map_or(0..0, |b| if forwards { 0..b.end } else { b.start..all.end })
                }
            } else {
                all
            };
            p.select(span);
        }
        Ok(())
    }

    pub(super) fn cancel_drag(&mut self) {
        *self = Self {
            cancelled: true,
            ..Default::default()
        };
    }

    pub(super) fn hint(&self) -> String {
        let len: usize = self.pieces.values().map(|p| p.span.len()).sum();
        let pages = self.pieces.values().filter(|p| !p.rects.is_empty()).count();
        let range = if pages > 1 {
            format!("{pages} 页 · ")
        } else {
            String::new()
        };
        shortcut(&format!("已选 {range}{len} 个字符    ⌘C 复制 · Esc 取消")).into_owned()
    }
}

fn perform(ctx: &CanvasContext, d: &mut Pdf, v: &mut View, act: Action) -> Result<()> {
    let page = &d.pages[v.index];
    ensure!(page.copyable(), "此 PDF 不允许提取文字");
    if matches!(act, Action::Mark(_) | Action::Remove(_)) {
        check_editable(d)?;
    }
    let sel = &mut v.pdf.selection;
    match act {
        Action::All => {
            sel.only(v.index);
            let p = sel.load(v.index, page)?;
            p.select(p.map.all());
            ensure!(sel.active(), "本页没有可选文字");
            return Ok(());
        }
        Action::Clear => {
            sel.cancel_drag();
            return Ok(());
        }
        Action::Bookmark => {
            let (&index, p) = sel
                .pieces
                .iter()
                .find(|(_, p)| !p.rects.is_empty())
                .context("请先选择文字")?;
            ensure!(
                d.pages.get(index).is_some_and(|page| p.map.matches(page)),
                "页面已变化，请重新选择文字"
            );
            ensure!(
                d.complete_source(),
                "请将组页结果另存并重新打开，再编辑书签"
            );
            let [x, y, _, _] = p.rects[0];
            let title = p
                .map
                .text(p.span.clone())
                .lines()
                .map(str::trim)
                .find(|s| !s.is_empty())
                .unwrap_or_default()
                .chars()
                .filter(|ch| !ch.is_control())
                .take(64)
                .collect();
            let point = [(x - 10.).max(0.), (y - 18.).max(0.)];
            bookmarks::start(ctx, d, v, bookmarks::Edit::Quote(index, title, point));
            return Ok(());
        }
        Action::Copy | Action::Mark(_) => {
            let mut ranges = Vec::new();
            for (&i, p) in &sel.pieces {
                ensure!(
                    d.pages.get(i).is_some_and(|page| p.map.matches(page)),
                    "页面已变化，请重新选择文字"
                );
                if !p.rects.is_empty() {
                    ranges.push((i, &p.map, p.span.clone()));
                }
            }
            ensure!(!ranges.is_empty(), "请先选择文字");
            if let Action::Mark(kind) = act {
                d.mark_text_ranges(&ranges, kind)?;
                v.message("已添加文字标记");
            } else {
                let mut text = String::new();
                for (_, map, span) in ranges {
                    let part = map.text(span);
                    if !text.is_empty()
                        && !text.ends_with(['\n', '\r'])
                        && !part.starts_with(['\n', '\r'])
                    {
                        text.push('\n');
                    }
                    text.push_str(part);
                }
                let text = text.replace("\r\n", "\n");
                ensure!(!text.is_empty(), "本页没有可复制的文字");
                ctx.copy_text(text);
                v.message("已复制所选文字");
                return Ok(());
            }
        }
        Action::Remove(point) => {
            d.remove_text_mark(v.index, point)?;
            v.message("已移除文字标记");
        }
    }
    v.pdf.selection = Selection::default();
    v.edit();
    v.rendered.clear();
    Ok(())
}

pub(super) fn run(ctx: &CanvasContext, d: &mut Pdf, v: &mut View, act: Action) {
    if let Err(e) = perform(ctx, d, v, act) {
        v.message(format!("{e:#}"));
    }
    ctx.request_repaint();
}

pub(super) fn keys(ui: &Pane, d: &mut Pdf, v: &mut View) {
    if !ui.is_enabled()
        || v.pdf.adding
        || Popup::is_any_open(ui.ctx())
        || v.find.focused(ui.ctx())
        || ui.ctx().wants_keyboard_input()
    {
        return;
    }
    let key = |m, k| ui.input_mut(|i| i.consume_key(m, k));
    if key(Modifiers::COMMAND, Key::A) {
        run(ui.ctx(), d, v, Action::All);
    } else if v.pdf.selection.active() {
        let act = if key(Modifiers::NONE, Key::Escape) {
            Action::Clear
        } else if ui.input(|i| i.events.iter().any(|e| matches!(e, Event::Copy))) {
            Action::Copy
        } else if key(Modifiers::COMMAND, Key::U) {
            Action::Mark(TextMark::Underline)
        } else if key(Modifiers::COMMAND, Key::D) {
            Action::Bookmark
        } else if key(Modifiers::COMMAND | Modifiers::SHIFT, Key::H) {
            Action::Mark(TextMark::Highlight)
        } else {
            return;
        };
        run(ui.ctx(), d, v, act);
    }
}

pub(super) fn toolbar(ui: &mut Pane, d: &mut Pdf, v: &mut View) {
    let mut next = None;
    if action(ui, Some(Icon::Copy), "复制", false) {
        next = Some(Action::Copy);
    }
    if d.edit_available() {
        if ui.clip_rect().width() < 660. {
            edit::dropdown_width(ui, "标记", 166., |ui| {
                for (kind, label, hint) in MARKS {
                    if menus::item(ui, label, hint, true) {
                        next = Some(Action::Mark(kind));
                    }
                }
            });
        } else {
            for (kind, label, _) in MARKS {
                if action(ui, None, label, false) {
                    next = Some(Action::Mark(kind));
                }
            }
        }
    }
    if tool(ui, Icon::Close, "取消选择   Esc") {
        next = Some(Action::Clear);
    }
    if let Some(act) = next {
        run(ui.ctx(), d, v, act);
    }
}

pub(super) fn menu(ui: &mut Pane, sel: &Selection, editable: bool) -> Option<PageAction> {
    let mut next = None;
    if sel.active() {
        if menus::item(ui, "复制所选文字", "⌘C", true) {
            next = Some(Action::Copy);
        }
        for (kind, label, hint) in MARKS {
            if menus::item(ui, label, hint, editable) {
                next = Some(Action::Mark(kind));
            }
        }
        if menus::item(ui, "添加为书签", "⌘D", editable) {
            next = Some(Action::Bookmark);
        }
        if menus::item(ui, "取消选择", "Esc", true) {
            next = Some(Action::Clear);
        }
        ui.separator();
    }
    if let Some(point) = sel.remove_at
        && menus::item(ui, "移除文字标记", "", editable)
    {
        next = Some(Action::Remove(point));
    }
    if menus::item(ui, "全选本页文字", "⌘A", true) {
        next = Some(Action::All);
    }
    next.map(PageAction::Selection)
}

fn pointer(hit: &Hit, paper: Rect, p: &Page, v: &mut View) -> Result<()> {
    let zoom = v.zoom;
    let point = |pos: Location| {
        let pt = (pos - paper.min) / zoom;
        [pt.x, pt.y]
    };
    let sel = &mut v.pdf.selection;
    sel.drag_pos = None;
    if !hit.dragged() && !hit.drag_stopped() {
        sel.cancelled = false;
        sel.anchor = None;
    }
    if let Some(pos) = hit.hover_pos()
        && sel
            .pieces
            .get(&v.index)
            .is_none_or(|piece| piece.map.nearest(point(pos), false).is_some())
    {
        hit.on_hover_cursor(Cursor::Text);
    }
    let Some(pos) = hit.interact_pointer_pos() else {
        return Ok(());
    };
    let end = point(pos);
    if hit.secondary_clicked() {
        if !sel.pieces.get(&v.index).is_some_and(|p| p.contains(end)) {
            sel.pieces.clear();
        }
        sel.remove_at = p.has_text_mark(end).then_some(end);
    } else if hit.double_clicked() || hit.triple_clicked() {
        sel.only(v.index);
        let piece = sel.load(v.index, p)?;
        piece.select(
            Unit::for_press(hit)
                .at(&piece.map, end, false)
                .unwrap_or_default(),
        );
    } else if hit.clicked() {
        sel.pieces.clear();
    } else if let Some(delta) = hit.drag_rect()
        && !sel.cancelled
    {
        let press = point(delta.min + (delta.max - pos));
        if sel.anchor.is_none() {
            sel.only(v.index);
            let piece = sel.load(v.index, p)?;
            piece.select(0..0);
            let unit = Unit::for_press(hit);
            sel.anchor = unit
                .at(&piece.map, press, false)
                .map(|span| Anchor { unit, span });
        }
        if let Some(a) = sel.anchor.clone() {
            if v.pdf.flow.visible() {
                sel.drag_pos = Some(pos);
            } else {
                let piece = sel.load(v.index, p)?;
                piece.select(a.through(&piece.map, end));
            }
        } else {
            sel.cancel_drag();
        }
        hit.on_hover_cursor(Cursor::Text);
    } else {
        return Ok(());
    }
    if !hit.dragged() || hit.primary_drag_began() {
        hit.ctx.request_repaint();
    }
    Ok(())
}

pub(super) fn show(ui: &mut Pane, paper: Rect, page: &Page, v: &mut View) -> Hit {
    let hit = ui.interact(
        paper,
        ui.id().with("pdf-page"),
        Interaction::click_and_drag(),
    );
    if let Err(e) = pointer(&hit, paper, page, v) {
        v.pdf.selection.cancel_drag();
        v.message(format!("{e:#}"));
    }
    if !v.pdf.flow.visible() {
        if hit.dragged()
            && v.pdf.selection.anchor.is_some()
            && let Some(pos) = hit.interact_pointer_pos()
        {
            reveal_drag(ui, pos, Delta::ZERO);
        }
        paint(ui, paper, v, v.index);
    }
    hit
}

pub(super) fn paint(ui: &mut Pane, paper: Rect, v: &View, index: usize) {
    let Some(piece) = v.pdf.selection.pieces.get(&index) else {
        return;
    };
    for &[x, y, w, h] in &piece.rects {
        let r = Rect::from_min_size(paper.min + vec2(x, y) * v.zoom, vec2(w, h) * v.zoom)
            .intersect(paper);
        if r.intersects(ui.clip_rect()) {
            ui.painter().rect_filled(r, 1, rgb(0x3689e9).fade(0.30));
        }
    }
}
