//! Contextual editor shared by slides, inline document objects and drawing
//! anchors. Only committed object changes enter the document undo history.
use super::*;
use form::{choose, field, note, rule, segments};
use qingban::office::{
    sheet::{self, Coord},
    slides::{
        Anchor, Chart, ChartGrouping, ChartKind, Graphic, Legend, Shape, SlideTable, SmartArt,
        SmartLayout, TableSpan,
    },
};
mod table;
pub(super) use table::selection as table_selection;
mod chart;
mod diagram;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Target {
    Slide(usize, usize),
    Word(usize, usize),
    Sheet(usize, usize),
}
#[derive(Default)]
pub(super) struct State {
    pub target: Option<Target>,
    pub cell: Coord,
    pub end: Coord,
    pub node: usize,
    series: usize,
    panel: usize,
    revision: u64,
    draft: Option<String>,
    datum: Option<(Coord, String)>,
    invalid: Option<String>,
    focus: bool,
    pending_picture: bool,
    cursor: Coord,
}
impl State {
    #[cfg(feature = "mcp")]
    pub(super) fn editing_value(&self) -> bool {
        self.draft.is_some() || self.datum.is_some() || self.pending_picture
    }
    pub fn close(&mut self) {
        *self = Self::default();
    }
    pub fn open(&mut self, target: Target, revision: u64) {
        if self.target != Some(target) || self.revision != revision {
            *self = Self {
                target: Some(target),
                revision,
                ..Default::default()
            };
        }
    }
    pub fn invalid_reset(&mut self) {
        self.invalid = None;
    }
    pub fn focus(&mut self) {
        self.focus = true;
    }
    pub fn pick(&mut self, cell: Coord, extend: bool) {
        if !extend {
            self.cell = cell;
        }
        self.end = cell;
        self.invalid = None;
    }
}
enum Change {
    Replace(Graphic, Option<u64>),
    Size([f32; 2]),
    Move(Coord),
    Delete,
}
type Edits = Result<Option<Change>>;
fn change(graphic: Graphic) -> Edits {
    Ok(Some(Change::Replace(graphic, None)))
}
fn typing(graphic: Graphic, key: u64) -> Edits {
    Ok(Some(Change::Replace(graphic, Some(key))))
}
const PALETTES: [[u32; 8]; 6] = [
    [
        0x176d85, 0x16857c, 0x3966b0, 0x6853a7, 0xa35472, 0x99611e, 0x078b9e, 0x80b48e,
    ],
    [
        0x4472c4, 0xed7d31, 0xa5a5a5, 0xffc000, 0x5b9bd5, 0x70ad47, 0x264478, 0x9e480e,
    ],
    [
        0x235789, 0x2c719e, 0x378bb0, 0x42a1ba, 0x64bcc4, 0xa0d5d9, 0xb9dfe3, 0x337da8,
    ],
    [
        0x16483c, 0x286b56, 0x439461, 0x7bad5d, 0xaabd62, 0xd6c079, 0x5ba07c, 0x849761,
    ],
    [
        0x6a4c93, 0xa54f85, 0xd95c73, 0xe3844d, 0xe2ac4e, 0x84a767, 0x479fb1, 0x32647f,
    ],
    [
        0x253746, 0x405b69, 0x617e8b, 0x91a5ad, 0x9daeba, 0xb6c4cc, 0x526a79, 0x728996,
    ],
];
fn palette(ui: &mut Pane, current: u32) -> Option<[u32; 8]> {
    let mut result = None;
    ui.horizontal(|u| {
        u.spacing_mut().item_spacing.x = 5.;
        let width = ((u.available_width() - 25.) / 6.).max(20.);
        for (i, colors) in PALETTES.into_iter().enumerate() {
            let (r, resp) = u.allocate_exact_size(vec2(width, 27.), Interaction::click());
            let selected = current == colors[0];
            frame(
                u.painter(),
                r,
                4,
                WHITE,
                if selected || resp.hovered() {
                    GREEN
                } else {
                    LINE
                },
            );
            let inner = r.shrink(4.);
            let step = inner.width() / 4.;
            for (j, &color) in colors[..4].iter().enumerate() {
                u.painter().rect_filled(
                    Rect::from_min_size(
                        inner.min + vec2(j as f32 * step, 0.),
                        vec2(step, inner.height()),
                    ),
                    0,
                    rgb(color),
                );
            }
            if resp
                .on_hover_text(["青蓝", "经典", "海洋", "草木", "暖色", "灰阶"][i])
                .clicked()
            {
                result = Some(colors);
            }
        }
    });
    result
}
fn heading(u: &mut Pane, s: &str) {
    u.label(Caption::new(s).font(heavy(13.)).color(TEXT));
}
fn text(
    u: &mut Pane,
    key: impl std::hash::Hash,
    value: &mut String,
    hint: &str,
    lines: usize,
    focus: bool,
) -> bool {
    let w = u.available_width().max(30.);
    let field = if lines == 1 {
        TextField::singleline(value)
    } else {
        TextField::multiline(value)
    };
    let f = field
        .id(u.id().with(key))
        .desired_width((w - 14.).max(18.))
        .min_size(vec2(
            w,
            if lines == 1 {
                28.
            } else {
                lines as f32 * 19. + 12.
            },
        ))
        .font(font(13.))
        .desired_rows(lines)
        .margin(Margin::symmetric(7, 5))
        .hint_text(hint)
        .show(u);
    if focus {
        f.response.request_focus();
    }
    menus::text(&f, value);
    f.response.changed()
}
fn color(ui: &mut Pane, current: Option<u32>, name: &str) -> Option<Option<u32>> {
    let mut result = None;
    let caption = Caption::new(format!("  {name}")).size(13.);
    let r = ui
        .menu_button(caption, |u| {
            if let Some(c) = edit::palette(u, current) {
                result = Some(Some(c));
            }
            if menus::item(u, "无颜色", "", true) {
                result = Some(None);
            }
        })
        .response
        .rect;
    ui.painter().rect_filled(
        Rect::from_min_size(r.left_center() + vec2(4., -5.), vec2(8., 10.)),
        1,
        current.map_or(LINE, rgb),
    );
    result
}
fn size_control(ui: &mut Pane, x: &mut f32, lo: f32, hi: f32, suffix: &str) -> bool {
    ui.add_sized(
        [90., 28.],
        DragValue::new(x)
            .range(lo..=hi)
            .max_decimals(1)
            .speed(0.5)
            .suffix(suffix),
    )
    .changed()
}

#[derive(Clone, Copy)]
pub(super) enum Create {
    Table(usize, usize),
    Chart(ChartKind),
    Diagram(SmartLayout),
}
impl Create {
    pub fn build(self) -> Result<Graphic> {
        Ok(match self {
            Self::Table(rows, cols) => Graphic::Table(SlideTable::new(rows, cols)?),
            Self::Diagram(layout) => Graphic::SmartArt(SmartArt::new(layout)),
            Self::Chart(kind) => Graphic::chart(Chart::new(kind)),
        })
    }
}
pub(super) fn insert_menu(ui: &mut Pane, table: bool) -> Option<Create> {
    let mut choice = None;
    edit::dropdown_width(ui, "插入", 220., |u| {
        if table {
            let (rect, hit) = u.allocate_exact_size(vec2(192., 114.), Interaction::click());
            let at = hit.hover_pos().filter(|p| rect.contains(*p)).map(|p| {
                (
                    (((p.y - rect.top()) / 19.) as usize + 1).min(6),
                    (((p.x - rect.left()) / 19.2) as usize + 1).min(10),
                )
            });
            for r in 0..6 {
                for c in 0..10 {
                    let yes = at.is_some_and(|(y, x)| r < y && c < x);
                    frame(
                        u.painter(),
                        Rect::from_min_size(
                            rect.min + vec2(c as f32 * 19.2, r as f32 * 19.),
                            vec2(16., 16.),
                        ),
                        2,
                        if yes { MINT } else { WHITE },
                        if yes { GREEN } else { LINE },
                    );
                }
            }
            if hit.clicked()
                && let Some((r, c)) = at
            {
                choice = Some(Create::Table(r, c));
                u.close();
            }
            let size = at.unwrap_or((4, 4));
            if menus::item(u, "表格", &format!("{} 行 × {} 列", size.0, size.1), true) {
                choice = Some(Create::Table(size.0, size.1));
            }
            u.separator();
        }
        if menus::item(u, "图表", "柱形图", true) {
            choice = Some(Create::Chart(ChartKind::Column));
        }
        if menus::item(u, "SmartArt", "水平流程", true) {
            choice = Some(Create::Diagram(SmartLayout::Process));
        }
        u.separator();
        for (name, options) in [
            ("常用图表", ChartKind::INSERT.as_slice()),
            ("统计与层次图", ChartKind::EXTENDED.as_slice()),
        ] {
            u.menu_button(Caption::new(name).size(13.5), |u| {
                for &kind in options {
                    if menus::item(u, kind.label(), "", true) {
                        choice = Some(Create::Chart(kind));
                    }
                }
            });
        }
        u.separator();
        for (family, name) in ["列表与图片", "流程与循环", "层次与关系"]
            .into_iter()
            .enumerate()
        {
            u.menu_button(Caption::new(name).size(13.5), |u| {
                for layout in SmartLayout::ALL {
                    use SmartLayout::*;
                    let group = match layout {
                        List | Blocks | BlockList | Columns | Cards | TableList | BoxList
                        | PictureStrip | PictureBlocks | PictureCaption => 0,
                        Process | Chevron | VerticalProcess | Continuous | Increasing
                        | AccentProcess | Cycle | Bidirectional | Inward | CycleMatrix => 1,
                        Hierarchy | HorizontalTree | Matrix | Pyramid | Venn | Radial
                        | BlockHierarchy | LevelHierarchy => 2,
                    };
                    if group == family && menus::item(u, layout.label(), "", true) {
                        choice = Some(Create::Diagram(layout));
                    }
                }
            });
        }
    });
    choice
}

fn shape(body: &Body, t: Target) -> Option<Shape> {
    match (body, t) {
        (Body::Slides(d), Target::Slide(p, j)) => d.slides.get(p)?.shapes.get(j).cloned(),
        (Body::Word(d), Target::Word(p, j)) => {
            Some(d.lines.get(p)?.drawings.get(j)?.object()?.shape().clone())
        }
        (Body::Sheet(b), Target::Sheet(p, j)) => Some(b.drawings(p).get(j)?.object.shape().clone()),
        _ => None,
    }
}
fn apply(body: &mut Body, v: &mut View, t: Target, op: Change) -> Result<()> {
    let group = match &op {
        Change::Replace(_, key) => *key,
        _ => None,
    };
    let deleted = matches!(op, Change::Delete);
    match (body, t) {
        (Body::Slides(d), Target::Slide(p, j)) => {
            let s = &mut d.slides[p].shapes[j];
            if let Change::Replace(data, _) = op {
                s.set_graphic(data)?;
            }
        }
        (Body::Word(d), Target::Word(p, j)) => {
            match op {
                Change::Replace(data, _) => d.lines[p].drawings[j].update_object(data)?,
                Change::Size(size) => d.lines[p].drawings[j].resize_object(size)?,
                Change::Delete => {
                    d.remove_graphic(p, j)?;
                    v.index = v.index.min(d.lines.len() - 1);
                }
                _ => {}
            }
            v.paper = None;
        }
        (Body::Sheet(b), Target::Sheet(p, j)) => {
            let sheet = &mut b.sheets[p];
            let item = &sheet.drawings()[j];
            match op {
                Change::Replace(data, _) => sheet.update_graphic(j, data)?,
                Change::Move(cell) => sheet.move_graphic(j, cell, [0.; 2], item.object.size())?,
                Change::Size(size) => sheet.move_graphic(j, item.from, item.offset, size)?,
                Change::Delete => sheet.remove_graphic(j)?,
            }
        }
        _ => return Ok(()),
    }
    v.graphic.invalid = None;
    if deleted {
        v.graphic.close();
    }
    if let Some(key) = group {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        use std::hash::{Hash, Hasher};
        ("drawing", t, key).hash(&mut hasher);
        v.typing(hasher.finish());
    } else {
        v.edit();
    }
    Ok(())
}
pub(super) fn show(ui: &mut Pane, area: &mut Rect, body: &mut Body, v: &mut View) {
    let Some(target) = v.graphic.target else {
        return;
    };
    if match target {
        Target::Slide(i, j) => {
            v.index != i || v.selection != Some(j) || v.inspector.visible() || v.objects.multiple()
        }
        Target::Sheet(i, _) => v.index != i,
        Target::Word(_, _) => false,
    } {
        v.graphic.close();
        return;
    }
    if let (Body::Sheet(book), Target::Sheet(i, _)) = (&mut *body, target) {
        if v.grid.projected() {
            v.graphic.close();
            return;
        }
        if let Some(sheet) = book.sheets.get_mut(i)
            && !sheet.complete()
        {
            // The sheet's protection flags may follow a million XML rows.
            // Reuse the cancellable first-edit worker before opening controls.
            let state = std::mem::take(&mut v.graphic);
            grid::prepare_drawing(v, sheet, move |v, _| v.graphic = state);
            return;
        }
    }
    let Some(s) = shape(body, target).filter(|s| s.graphic().is_some() && !s.design.locked) else {
        v.graphic.close();
        return;
    };
    v.graphic.open(target, v.revision);
    let value = s.graphic().unwrap();
    let width = (area.width() * 0.36)
        .clamp(274., 324.)
        .min(area.width() * 0.62);
    let pane = Rect::from_min_size(
        area.right_top() - vec2(width, 0.),
        vec2(width, area.height()),
    );
    area.max.x = pane.left();
    ui.painter().rect_filled(pane, 0, WHITE);
    line(ui.painter(), pane.left_top(), pane.left_bottom(), LINE);
    let mut inner = pane.shrink2(vec2(14., 10.));
    let bar = Rect::from_min_size(inner.min, vec2(inner.width(), 32.));
    label(
        ui.painter(),
        bar.left_center(),
        Align2::LEFT_CENTER,
        value.label(),
        heavy(16.),
        TEXT,
    );
    let mut buttons = strip(
        ui,
        Rect::from_min_size(bar.right_top() - vec2(30., 0.), vec2(30., 30.)),
        "graphic-close",
    );
    if tool(&mut buttons, Icon::Close, "关闭图形编辑")
        || !ui.ctx().wants_keyboard_input()
            && !Popup::is_any_open(ui.ctx())
            && ui.input(|i| i.key_pressed(Key::Escape))
    {
        v.graphic.close();
        return;
    }
    inner.min.y += 40.;
    let mut panel = sub(ui, inner, ("drawing-panel", target, v.revision));
    let state = &mut v.graphic;
    let mut result = Ok(None);
    Scroller::vertical()
        .id_salt(("drawing-controls", target))
        .show(&mut panel, |u| {
            u.set_width((width - 35.).max(100.));
            u.spacing_mut().item_spacing.y = 7.;
            u.spacing_mut().item_spacing.x = 5.;
            u.spacing_mut().interact_size.y = 28.;
            result = match value {
                Graphic::Table(t) => table::controls(u, t, state),
                Graphic::Chart(c) => chart::controls(u, c, state),
                Graphic::SmartArt(d) => diagram::controls(u, d, state),
            };
            if let Some(err) = &state.invalid {
                u.add(crate::controls::Label::new(Caption::new(err).color(RED).size(12.)).wrap());
            }
            if !matches!(target, Target::Slide(..)) && matches!(result, Ok(None)) {
                rule(u);
                let mut w = s.w;
                let mut h = s.h;
                let mut resize = false;
                u.horizontal(|u| {
                    u.label(Caption::new("宽").size(13.).color(SUB));
                    resize |= size_control(u, &mut w, 24., 4096., " pt");
                    u.label(Caption::new("高").size(13.).color(SUB));
                    resize |= size_control(u, &mut h, 24., 4096., " pt");
                });
                if resize {
                    result = Ok(Some(Change::Size([w, h])));
                }
                let mut can_delete = true;
                if let (Body::Sheet(b), Target::Sheet(p, j)) = (&*body, target) {
                    let sheet = &b.sheets[p];
                    can_delete = !sheet.chart_sheet();
                    if can_delete {
                        let mut at = sheet.drawings()[j].from;
                        let mut row = at.0 + 1;
                        let mut col = at.1 + 1;
                        field(u, "位置", |u| {
                            u.add_sized(
                                [86., 28.],
                                DragValue::new(&mut row)
                                    .range(1..=sheet::ROWS)
                                    .suffix(" 行"),
                            );
                            u.add_sized(
                                [86., 28.],
                                DragValue::new(&mut col)
                                    .range(1..=sheet::COLS)
                                    .suffix(" 列"),
                            );
                        });
                        if (row - 1, col - 1) != at {
                            at = (row - 1, col - 1);
                            result = Ok(Some(Change::Move(at)));
                        }
                    }
                }
                if can_delete && action(u, Some(Icon::Trash), "删除图形", false) {
                    result = Ok(Some(Change::Delete));
                }
            }
            u.add_space(12.);
        });
    if std::mem::take(&mut state.pending_picture) {
        v.pick(panel::IMAGES, diagram::select_picture);
        return;
    }
    let result = result.and_then(|change| {
        if let Some(op) = change {
            apply(body, v, target, op)
        } else {
            Ok(())
        }
    });
    if let Err(e) = result {
        v.graphic.invalid = Some(e.to_string());
    }
}

/// Embedded graphics use their native frame as a single hit target. A node
/// hit is resolved only on a click, keeping large sheets cheap to scroll.
pub(super) fn embedded(
    ui: &mut Pane,
    v: &mut View,
    rect: Rect,
    target: Target,
    obj: &qingban::office::DrawingObject,
) {
    if !rect.is_positive() || !ui.is_rect_visible(rect) {
        return;
    }
    super::slides::paint_embedded(ui, rect, obj, v);
    let active = v.graphic.target == Some(target);
    let hit = ui.interact(
        rect,
        ui.id().with(("graphic", target)),
        Interaction::click(),
    );
    if hit.hovered() || active {
        ui.painter().rect_stroke(
            rect,
            0,
            Stroke::new(
                if active { 2. } else { 1. },
                if active { GREEN } else { rgb(0x61ad9d) },
            ),
            StrokeKind::Inside,
        );
    }
    let mut edit = hit.clicked();
    menus::show(&hit, |u| {
        edit |= menus::item(
            u,
            &format!("编辑{}", obj.graphic().label()),
            "",
            !obj.shape().design.locked,
        );
        if let Graphic::SmartArt(m) = obj.graphic()
            && menus::item(u, "复制大纲", "", true)
        {
            u.ctx().copy_text(m.outline());
        }
    });
    if edit && !obj.shape().design.locked {
        v.focus = None;
        v.editing = false;
        match target {
            Target::Word(i, _) => {
                v.index = i;
                v.word_range = None;
                v.word_selection = Default::default();
                v.word_brush = None;
                v.word_review = None;
            }
            Target::Sheet(..) => v.grid.reset(),
            _ => {}
        }
        v.graphic.open(target, v.revision);
        if let Some(pos) = hit.interact_pointer_pos() {
            let p = (pos - rect.min) / rect.size();
            if let Some(i) = obj.shape().smart_node_at(p.x, p.y) {
                v.graphic.node = i;
                v.graphic.invalid_reset();
            }
        }
        if hit.double_clicked() {
            v.graphic.focus();
        }
        ui.ctx().request_repaint();
    }
}
