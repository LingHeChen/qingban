use super::*;
mod assistant;
mod borders;
mod clean;
mod context;
mod fill;
mod filter;
mod graphics;
mod layout;
mod prepare;
mod recalc;
mod selection;
mod smart_fill;
use fill::fill;
pub(super) use selection::Area;
mod viewport;
pub(super) use prepare::poll as poll_edit;
pub(super) fn prepare_drawing(
    v: &mut View,
    sheet: &mut Sheet,
    change: impl FnOnce(&mut View, &mut Sheet) + 'static,
) {
    prepare::change(v, sheet, change)
}
use qingban::office::{
    formula::{Calc, CalcError, decimal, display_decimal},
    sheet::{Book, Border, BorderLines, COLS, Coord, ROWS, Sheet, address, column, parse_address},
};
#[derive(Default)]
struct SelectionTotals {
    bounds: (Coord, Coord),
    rows: Option<std::sync::Arc<Vec<usize>>>,
    next: usize,
    count: u32,
    sum: f64,
    error: f64,
    pending: bool,
}

#[derive(Default)]
pub struct GridState {
    pub(super) at: Coord,
    anchor: Coord,
    previous: Vec<Area>,
    border_pen: Border,
    slot: usize,
    viewport: viewport::Viewport,
    measured: layout::Measured,
    pending: Option<prepare::Pending>,
    structure: Option<prepare::Structure>,
    cleanup: Option<Box<clean::Dialog>>,
    highlights: Option<Box<clean::Highlight>>,
    inline: bool,
    expanded: bool,
    focus: bool,
    original: Option<String>,
    old_ext: Option<Coord>,
    totals: SelectionTotals,
    visible_at: Option<(usize, Coord, Delta)>,
    dragging: bool,
    fill_cancelled: bool,
    assistant: assistant::Assistant,
    editor: Option<Id>,
    pub(super) metrics: Vec<workspace::Metric>,
    location: Option<String>,
    filter: filter::Filter,
    frozen: Option<bool>,
    recalc: recalc::Recalc,
    formula_history: recalc::History,
    #[cfg(test)]
    pub(super) recalc_requests: usize,
    copy_task: Option<fill::CopyTask>,
    replacing: Option<fill::Replacement>,
}
impl GridState {
    pub(super) fn layout_key(&self) -> impl Eq + use<> {
        (
            self.at,
            self.active_area(),
            self.multiple(),
            self.inline,
            self.expanded,
            self.filter.enabled,
            self.projected(),
            self.frozen,
            self.cleanup.is_some(),
            self.highlights.is_some(),
        )
    }

    pub(super) fn print_view(&self, index: usize) -> qingban::printing::SheetView {
        qingban::printing::SheetView {
            index,
            selection: (!self.empty_projection() && !self.multiple()).then(|| self.region()),
            filtered: self.rows(),
        }
    }
    pub(super) fn print_header(&self, sh: &Sheet) -> usize {
        if self.projected() {
            return usize::from(self.projected_header());
        }
        if sh.initialized() && (sh.frozen_header() || self.frozen == Some(true)) {
            return 1;
        }
        0
    }
    pub(super) fn print_stale(&self) -> bool {
        self.filter.stale && self.projected()
    }
    pub fn pause(&mut self) {
        self.copy_task = None;
        self.viewport.cancel();
        self.recalc.cancel();
        if let Some(h) = &mut self.highlights {
            h.pause();
        }
    }
    pub fn invalidate_formulas(&mut self) {
        self.invalidate_after(None);
    }
    pub(super) fn has_recalc(&self) -> bool {
        self.recalc.active()
    }
    pub(super) fn invalidate_after(&mut self, edit: Option<Coord>) {
        self.totals = Default::default();
        self.old_ext = None;
        self.copy_task = None;
        if let Some(at) = edit {
            self.recalc.edited(at);
        } else {
            self.recalc = Default::default();
        }
        self.replacing = None;
        if let Some(h) = &mut self.highlights {
            h.invalidate();
        }
    }
    pub fn reset(&mut self) {
        if self.viewport.edge.take().is_some() {
            self.viewport.cancel();
        }
        self.location = None;
        self.assistant = Default::default();
        self.editor = None;
        self.inline = false;
        self.focus = false;
        self.original = None;
        self.old_ext = None
    }
    #[cfg(feature = "mcp")]
    pub(super) fn editing_cell(&self) -> bool {
        self.original.is_some()
    }
    pub fn select(&mut self, at: Coord) {
        self.clear_others();
        self.at = at;
        self.anchor = at;
        self.reset()
    }
    pub(super) fn region(&self) -> (Coord, Coord) {
        Area::bounds(self.at, self.anchor)
    }
    fn merged(&self, sh: &Sheet, at: Coord) -> (Coord, Coord) {
        layout::bounds(
            sh,
            at,
            self.filter.result.as_ref().map(|p| p.rows.as_slice()),
        )
    }
    fn move_by(&mut self, sh: &Sheet, x: isize, y: isize, extend: bool) {
        let (a, b) = self.merged(sh, self.at);
        let r = if y > 0 { b.0 } else { a.0 };
        let c = if x > 0 { b.1 } else { a.1 };
        let to = (
            r.saturating_add_signed(y).min(self.last(ROWS - 1)),
            c.saturating_add_signed(x).min(COLS - 1),
        );
        self.at = self.merged(sh, to).0;
        if !extend {
            self.clear_others();
            self.anchor = self.at
        }
        self.reset();
    }
    fn edit(&mut self, sh: &Sheet) {
        let old = sh.input(self.physical(self.at));
        self.expanded = old.contains(['\r', '\n']) || sh.style(self.physical(self.at)).wrap;
        self.original = Some(old.into());
        self.inline = !self.expanded;
        self.focus = true;
    }
}
fn each(v: &mut View, sh: &mut Sheet, mut op: impl FnMut(&mut Sheet, Coord) -> bool + 'static) {
    let areas = v.grid.areas();
    if areas.iter().map(|a| region_size(a.lo, a.hi)).sum::<usize>() > 100_000 {
        v.message("选区过大，请分批操作");
        return;
    }
    prepare::change(v, sh, move |v, sh| {
        let mut any = false;
        let mut seen = std::collections::HashSet::new();
        for a in &areas {
            for r in a.lo.0..=a.hi.0 {
                for c in a.lo.1..=a.hi.1 {
                    let at = v.grid.physical((r, c));
                    if areas.len() == 1 || seen.insert(at) {
                        any |= op(sh, at);
                    }
                }
            }
        }
        if any {
            v.edit()
        }
    })
}
fn region_size(lo: Coord, hi: Coord) -> usize {
    (hi.0 + 1 - lo.0) * (hi.1 + 1 - lo.1)
}
fn set_wrap(v: &mut View, sheet: &mut Sheet, wrap: bool) {
    each(v, sheet, move |sh, at| {
        let mut fmt = sh.style(at);
        fmt.wrap = wrap;
        sh.set_style(at, fmt)
    });
}
pub fn toolbar(ui: &mut Pane, d: &mut Book, v: &mut View, cmd: &mut Command) {
    if !d.sheets[v.index].initialized() {
        return;
    }
    ui.style_mut().button_frame = false;
    ui.style_mut().border = Stroke::NONE;
    if d.sheets[v.index].chart_sheet() {
        if !d.sheets[v.index].drawings().is_empty() && action(ui, None, "编辑图表", false) {
            v.graphic
                .open(graphic::Target::Sheet(v.index, 0), v.revision);
        }
        return;
    }
    filter::toolbar(ui, v, d, cmd);
    if v.grid.empty_projection() {
        return;
    }
    let (before, rest) = d.sheets.split_at_mut(v.index);
    let (sheet, after) = rest.split_first_mut().unwrap();
    let pos = v.grid.physical(v.grid.at);
    if !sheet.ready(pos.0) {
        ui.label(Caption::new("正在读取单元格…").color(SUB));
        return;
    }
    if sheet.is_csv() {
        ui.label(
            Caption::new(format!("CSV   ·   {}", sheet.encoding()))
                .color(SUB)
                .size(13.),
        )
        .on_hover_text("保留原始字段与分隔符，列宽只用于当前视图");
        if sheet.encoding() != "UTF-8 BOM" && action(ui, None, "转为 UTF-8 BOM", false) {
            sheet.set_utf8();
            v.edit()
        }
        sep(ui);
    } else {
        if let Some(choice) = graphic::insert_menu(ui, false) {
            prepare::change(v, sheet, move |v, sheet| {
                if let Err(err) = graphics::insert(sheet, v, choice) {
                    v.message(err.to_string());
                }
            });
        }
        let fmt = sheet.style(pos);
        let writable = !sheet.locked(pos);
        if button(ui, Icon::Bold, "加粗   ⌘B", fmt.bold, writable)
            || ui.is_enabled()
                && writable
                && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::B))
        {
            each(v, sheet, move |s, at| {
                let mut f = s.style(at);
                f.bold = !fmt.bold;
                s.set_style(at, f)
            })
        }
        let mut color = fmt.color;
        edit::color_picker(ui, &mut color, "文字颜色");
        if color != fmt.color {
            each(v, sheet, move |s, at| {
                let mut f = s.style(at);
                f.color = color;
                s.set_style(at, f)
            })
        }
        ui.add_space(3.);
        edit::dropdown(ui, "填充", |u| {
            for (name, fill) in [
                ("无填充", None),
                ("浅绿", Some(0xcdeee2)),
                ("浅蓝", Some(0xe2edff)),
                ("杏黄", Some(0xffedb9)),
                ("浅红", Some(0xffdfdd)),
                ("浅灰", Some(0xedf0f2)),
            ] {
                if u.selectable_label(fill == fmt.fill, name).clicked() {
                    each(v, sheet, move |s, at| {
                        let mut f = s.style(at);
                        f.fill = fill;
                        s.set_style(at, f)
                    });
                    u.close()
                }
            }
        });
        ui.add_enabled_ui(writable, |ui| {
            edit::dropdown_width(ui, "边框", 192., |u| {
                if let Some(choice) = borders::menu(u, &mut v.grid.border_pen) {
                    borders::apply(v, sheet, choice);
                }
            });
        });
        sep(ui);
        for (ic, a, name) in [
            (Icon::AlignL, Justify::Left, "左对齐"),
            (Icon::AlignC, Justify::Center, "居中"),
            (Icon::AlignR, Justify::Right, "右对齐"),
        ] {
            if button(ui, ic, name, fmt.align == Some(a) && !fmt.justify, writable) {
                each(v, sheet, move |s, at| {
                    let mut f = s.style(at);
                    f.align = Some(a);
                    f.justify = false;
                    s.set_style(at, f)
                })
            }
        }
        if button(ui, Icon::Wrap, "自动换行", fmt.wrap, writable) {
            set_wrap(v, sheet, !fmt.wrap);
        }
        sep(ui);
        if !v.grid.projected() && !v.grid.multiple() && filter::compact(ui, None, "自动求和", false)
        {
            prepare::change(v, sheet, move |v, sheet| {
                let (mut lo, mut hi) = v.grid.region();
                let target = if lo == hi {
                    if pos.0 == 0 || sheet.input((pos.0 - 1, pos.1)).is_empty() {
                        v.message("请选中数字区域，或选择其下方的空白单元格");
                        return;
                    }
                    hi.0 -= 1;
                    lo = hi;
                    while lo.0 > 0 && sheet.input((lo.0 - 1, lo.1)).parse::<f64>().is_ok() {
                        lo.0 -= 1
                    }
                    pos
                } else {
                    (hi.0 + 1, lo.1)
                };
                if !sheet.input(target).is_empty() {
                    v.message("求和结果下方的单元格已有内容");
                    return;
                }
                if sheet.set(target, format!("=SUM({}:{})", address(lo), address(hi))) {
                    v.grid.select(target);
                    v.edit();
                    v.jump = true
                }
            });
        }
    }
    if tool(ui, Icon::Copy, "复制选区   ⌘C") {
        clipboard(ui, v, sheet, before, after, false)
    }
    if tool(ui, Icon::Trash, "清空选区   Delete") {
        each(v, sheet, |s, at| s.set(at, String::new()))
    }
}
fn clipboard(
    ui: &Pane,
    v: &mut View,
    sh: &mut Sheet,
    before: &[Sheet],
    after: &[Sheet],
    cut: bool,
) {
    let areas = v.grid.areas();
    if areas.iter().map(|a| region_size(a.lo, a.hi)).sum::<usize>() > 100_000 {
        v.message("选区过大，请分批复制");
        return;
    }
    if cut && v.grid.multiple() {
        v.message("剪切前请先选中一个连续区域");
        return;
    }
    let Some(text) = fill::copy_text(v, sh, before, after, &areas, cut) else {
        ui.ctx().request_repaint();
        return;
    };
    ui.ctx().copy_text(text);
    if cut {
        let (lo, hi) = v.grid.region();
        prepare::change(v, sh, move |v, sh| {
            let locked =
                (lo.0..=hi.0).any(|r| (lo.1..=hi.1).any(|c| sh.locked(v.grid.physical((r, c)))));
            if locked {
                v.message("选区包含受保护的单元格，只复制了内容");
                return;
            }
            each(v, sh, |s, at| s.set(at, String::new()));
        });
    } else {
        v.message("选区已复制");
    }
}
fn key_input(ui: &Pane, sh: &mut Sheet, before: &[Sheet], after: &[Sheet], v: &mut View) {
    if v.graphic.target.is_some()
        || !ui.is_enabled()
        || Popup::is_any_open(ui.ctx())
        || v.find.focused(ui.ctx())
        || ui.ctx().wants_keyboard_input()
        || v.grid.inline
    {
        return;
    }
    if v.grid.viewport.edge == Some((Key::ArrowDown, true)) {
        return;
    }
    for (key, right) in [(Key::D, false), (Key::R, true)] {
        if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, key)) {
            fill(v, sh, right);
            return;
        }
    }
    let shift = ui.input(|i| i.modifiers.shift);
    if ui.input(|i| {
        i.modifiers.command
            && [
                Key::ArrowDown,
                Key::ArrowUp,
                Key::ArrowLeft,
                Key::ArrowRight,
                Key::Home,
                Key::End,
            ]
            .into_iter()
            .any(|k| i.key_pressed(k))
    }) {
        let (row, col) = v.grid.at;
        if sh.paged()
            && !sh.complete()
            && !v.grid.projected()
            && let Some(k) = ui.input(|i| {
                [Key::End, Key::ArrowDown, Key::ArrowRight]
                    .into_iter()
                    .find(|&k| i.key_pressed(k))
            })
            && (k != Key::ArrowRight || !sh.has_dimension())
        {
            v.grid.viewport.edge = Some((k, shift));
            ui.ctx().request_repaint();
            return;
        }
        let extent = sh.view_extent();
        let (last_row, last_col) = (v.grid.last(extent.0), extent.1);
        let target = ui.input(|i| {
            if i.key_pressed(Key::ArrowDown) {
                Some((last_row, col))
            } else if i.key_pressed(Key::ArrowUp) {
                Some((0, col))
            } else if i.key_pressed(Key::ArrowLeft) {
                Some((row, 0))
            } else if i.key_pressed(Key::ArrowRight) {
                Some((row, last_col))
            } else if i.key_pressed(Key::Home) {
                Some((0, 0))
            } else if i.key_pressed(Key::End) {
                Some((last_row, last_col))
            } else {
                None
            }
        });
        if let Some(at) = target {
            v.grid.extend_to(v.grid.merged(sh, at).0, shift);
            if sh.complete() {
                v.grid.old_ext = Some(extent);
            }
            v.jump = true;
            return;
        }
    }
    for (k, x, y) in [
        (Key::ArrowLeft, -1, 0),
        (Key::ArrowRight, 1, 0),
        (Key::ArrowUp, 0, -1),
        (Key::ArrowDown, 0, 1),
        (Key::Enter, 0, if shift { -1 } else { 1 }),
        (Key::Tab, if shift { -1 } else { 1 }, 0),
    ] {
        if ui.input(|i| i.key_pressed(k)) {
            let extend = shift && !matches!(k, Key::Tab | Key::Enter);
            v.grid.move_by(sh, x, y, extend);
            v.jump = true;
            return;
        }
    }
    if !sh.ready(v.grid.physical(v.grid.at).0) {
        return;
    }
    if ui.input(|i| i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace)) {
        each(v, sh, |s, at| s.set(at, String::new()));
        return;
    }
    let at = v.grid.physical(v.grid.at);
    if ui.input(|i| i.key_pressed(Key::F2)) && !sh.locked(at) {
        v.grid.edit(sh);
        return;
    }
    let events = ui.input(|i| i.events.clone());
    for event in events {
        match event {
            Event::Copy | Event::Cut => {
                clipboard(ui, v, sh, before, after, matches!(event, Event::Cut));
            }
            Event::Paste(_) if v.grid.multiple() => v.message("粘贴前请先选中一个连续区域"),
            Event::Paste(text) => prepare::change(v, sh, move |v, sh| {
                match sh.paste_mapped(
                    v.grid.at,
                    &text,
                    v.grid.rows().as_deref().map(Vec::as_slice),
                ) {
                    Ok(true) => {
                        v.edit();
                        v.grid.old_ext = None
                    }
                    Err(e) => v.message(e.to_string()),
                    _ => (),
                }
            }),
            Event::Text(text)
                if !text.is_empty() && !sh.locked(at) && !ui.input(|i| i.modifiers.command) =>
            {
                v.grid.edit(sh);
                prepare::text(v, sh, text);
                ui.input_mut(|i| i.events.retain(|ev| !matches!(ev, Event::Text(_))));
                return;
            }
            _ => (),
        }
    }
}
fn fitted_width(header: &Brush, sh: &Sheet, calc: &mut Calc<'_>, used: Coord, c: usize) -> f32 {
    let mut width = 46.0_f32;
    for at in (0..=used.0.min(4095))
        .map(|row| (row, c))
        .filter(|&at| sh.ready(at.0) && !sh.input(at).is_empty() && sh.visible_span(at).1 == c)
        .take(1024)
    {
        let f = sh.style(at);
        let size = f.size * 1.23;
        let face = if f.bold { heavy(size) } else { font(size) };
        let s = truncate(&calc.display(at), 170);
        width = width.max(header.layout_no_wrap(s, face, TEXT).size().x + 19.);
        if width >= 640. {
            break;
        }
    }
    width
}
fn resize_column(v: &mut View, sh: &mut Sheet, col: usize, width: f32) {
    prepare::change(v, sh, move |v, sh| {
        if sh.set_width(col, width) && !sh.is_csv() {
            v.typing((1 << 60) + col as u64);
        }
    });
}
fn group(at: Coord) -> u64 {
    (at.0 * COLS + at.1) as u64
}
fn field_id(ui: &Pane, v: &View, inline: bool) -> Id {
    let at = v.grid.physical(v.grid.at);
    let expanded = v.grid.expanded && !inline;
    ui.id()
        .with(("cell", at, v.index, inline, expanded, v.revision))
}
fn input(ui: &mut Pane, r: Rect, sh: &mut Sheet, v: &mut View, inline: bool) {
    let at = v.grid.physical(v.grid.at);
    let expanded = v.grid.expanded && !inline;
    let id = field_id(ui, v, inline);
    let mut val = sh.input(at).into_owned();
    let mut u = sub(ui, r, "edit-field");
    if (inline || expanded && !v.grid.inline) && v.grid.focus {
        let end = val.chars().count();
        edit::focus(&mut u, id, end, end);
        v.grid.focus = false
    }
    let active = ui.memory(|m| m.has_focus(id));
    let assist = !sh.is_csv() && !sh.locked(at) && ui.is_enabled();
    let mut assisted = assist && v.grid.assistant.before(ui, id, &mut val);
    let tab = active && ui.input(|i| i.key_pressed(Key::Tab));
    let esc = (active || ui.memory(|m| m.had_focus_last_frame(id)))
        && ui.input(|i| i.key_pressed(Key::Escape));
    let finish =
        expanded && active && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter));
    let edit = if expanded {
        TextField::multiline(&mut val).desired_rows(4)
    } else {
        TextField::singleline(&mut val)
    };
    let face = font(if inline { (14. * v.zoom).max(9.) } else { 14. });
    let mut layout = |u: &Pane, s: &str, w: f32| {
        assistant::layout(u, s, if expanded { w } else { f32::INFINITY }, face)
    };
    let edit = if assist && (active || v.grid.assistant.editing()) && sh.input(at).starts_with('=')
    {
        edit.layouter(&mut layout)
    } else {
        edit
    };
    let field = edit
        .frame(false)
        .margin(0)
        .font(face)
        .id(id)
        .min_size(if expanded {
            vec2(r.width() - 12., r.height() - 5.)
        } else {
            r.size()
        })
        .desired_width(if expanded { r.width() - 12. } else { r.width() })
        .vertical_align(if expanded { Align::Min } else { Align::Center })
        .interactive(!sh.locked(at));
    let out = if expanded {
        Scroller::vertical()
            .id_salt(("multi-cell", at))
            .show(&mut u, |u| field.show(u))
            .inner
    } else {
        field.show(&mut u)
    };
    if !sh.locked(at) {
        menus::text(&out, &val);
    }
    if assist {
        assisted |= v.grid.assistant.after(ui, &out, &mut val, r, inline);
    }
    let resp = out.response;
    if finish {
        v.grid.expanded = false;
        resp.surrender_focus();
        v.grid.reset();
        return;
    }
    if resp.gained_focus() && !inline {
        if v.grid.editor.is_none() {
            v.grid.original = Some(sh.input(at).into());
        }
        v.grid.inline = false
    }
    if resp.has_focus() && assist {
        v.grid.editor = Some(id);
    }
    if esc {
        resp.surrender_focus();
        assistant::bar::end_edit(ui, v, sh, true);
        return;
    }
    if resp.changed() || assisted {
        prepare::text(v, sh, val);
        if v.grid.preparing() {
            ui.input_mut(|i| {
                i.events
                    .retain(|e| !matches!(e, Event::Text(_) | Event::Paste(_)))
            });
        }
    }
    if (resp.lost_focus() && !resp.context_menu_opened() && !resp.has_focus()) || tab {
        let enter = ui.input(|i| i.key_pressed(Key::Enter));
        if enter || tab {
            let delta = if ui.input(|i| i.modifiers.shift) {
                -1
            } else {
                1
            };
            v.grid.move_by(
                sh,
                if tab { delta } else { 0 },
                if tab { 0 } else { delta },
                false,
            );
            v.jump = true;
        } else if inline {
            v.grid.inline = false
        }
    }
}
fn location_box(ui: &mut Pane, v: &mut View, r: Rect) {
    let id = ui.id().with("go-to-cell");
    if v.grid.location.is_none() {
        let resp = hit(ui, r, "address")
            .on_hover_cursor(Cursor::Text)
            .on_hover_text(
                "输入地址并按回车跳转，多选用逗号分隔，如 A2:A20,D2:D20。按住 ⌘ / Ctrl 可追加选区",
            );
        if resp.hovered() {
            ui.painter().rect_filled(r, 4, PALE);
        }
        let name = address(v.grid.physical(v.grid.at));
        label(
            ui.painter(),
            r.center(),
            Align2::CENTER_CENTER,
            &name,
            heavy(13.5),
            v.grid.active_area().color(),
        );
        if resp.clicked()
            || ui.is_enabled() && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::G))
        {
            v.grid.reset();
            edit::focus(ui, id, 0, name.len());
            v.grid.location = Some(name);
            ui.ctx().request_repaint();
        }
        return;
    }
    let mut u = sub(ui, r, "address-field");
    let query = v.grid.location.as_mut().unwrap();
    let field = TextField::singleline(query)
        .id(id)
        .min_size(r.size())
        .margin(0)
        .font(font(13.))
        .horizontal_align(Align::Center)
        .vertical_align(Align::Center)
        .show(&mut u);
    menus::text(&field, query);
    let resp = field.response;
    if resp.lost_focus() && !resp.context_menu_opened() && !resp.has_focus() {
        let value = v.grid.location.take().unwrap_or_default();
        if ui.input(|i| i.key_pressed(Key::Enter)) {
            match v.grid.select_addresses(&value) {
                Ok(()) => {
                    v.find.pause();
                    v.find.stale = true;
                    v.jump = true;
                }
                Err(e) => v.message(e.to_string()),
            }
        }
    }
}
fn formula_indicator(p: &Brush, r: Rect, sh: &Sheet, grid: &GridState) {
    let center = r.left_center() + vec2(121., 0.);
    let at = grid.physical(grid.at);
    let (bg, fg) = if grid.assistant.editing() {
        (GREEN, WHITE)
    } else if !sh.is_csv() && sh.ready(at.0) && sh.is_formula(at) {
        (MINT, GREEN)
    } else {
        label(p, center, Align2::CENTER_CENTER, "ƒx", font(16.), SUB);
        return;
    };
    p.rect_filled(Rect::from_center_size(center, vec2(34., 25.)), 5, bg);
    label(p, center, Align2::CENTER_CENTER, "ƒx", heavy(16.), fg);
}

fn formula_bar(ui: &mut Pane, sh: &mut Sheet, v: &mut View, r: Rect) {
    ui.painter().rect_filled(r, 0, WHITE);
    location_box(
        ui,
        v,
        Rect::from_min_max(r.min + vec2(5., 4.), r.left_bottom() + vec2(93., -4.)),
    );
    if v.grid.at == v.grid.anchor {
        let anchor = v.grid.merged(sh, v.grid.at).0;
        v.grid.at = anchor;
        v.grid.anchor = anchor;
    }
    let p = ui.painter();
    line(p, r.left_bottom(), r.right_bottom(), LINE);
    line(
        p,
        r.min + vec2(98., 6.),
        r.left_bottom() + vec2(98., -6.),
        LINE,
    );
    if !sh.ready(v.grid.physical(v.grid.at).0) {
        label(
            p,
            r.left_center() + vec2(147., 0.),
            Align2::LEFT_CENTER,
            "正在按需读取…",
            font(13.),
            SUB,
        );
        return;
    }
    let at = v.grid.physical(v.grid.at);
    let left = if !sh.is_csv() && !sh.locked(at) && !v.grid.preparing() {
        assistant::visible::warning(ui, r, sh, v);
        assistant::bar::controls(ui, r, sh, v)
    } else {
        147.
    };
    let toggle = Rect::from_min_size(r.right_top() - vec2(36., -3.), vec2(32., 30.));
    let mut right = strip(ui, toggle, "expand-cell");
    if ui.input(|i| {
        i.pointer.primary_down() && i.pointer.interact_pos().is_some_and(|p| toggle.contains(p))
    }) && let Some(id) = v.grid.editor
    {
        ui.memory_mut(|m| m.request_focus(id));
    }
    let (icon, hint) = if v.grid.expanded {
        (Icon::Up, "收起编辑栏   ⌘ Enter")
    } else {
        (Icon::Down, "展开编辑栏，输入多行内容")
    };
    if tool(&mut right, icon, hint) {
        v.grid.expanded = !v.grid.expanded;
        v.grid.inline = false;
        v.grid.focus = v.grid.expanded && !sh.locked(v.grid.physical(v.grid.at));
        if v.grid.focus || v.grid.editor.is_some() {
            if v.grid.editor.is_none() {
                v.grid.original = Some(sh.input(at).into_owned());
            }
            let id = field_id(ui, v, false);
            let end = sh.input(at).chars().count();
            edit::focus(ui, id, end, end);
            v.grid.editor = Some(id);
        }
        ui.ctx().request_repaint();
        return;
    }
    let preview = assistant::bar::preview_width(r);
    let extra = if v.grid.assistant.editing() && preview >= 110. {
        preview
    } else {
        0.
    };
    let extra = extra.max(v.grid.assistant.warning_width());
    let field = Rect::from_min_max(r.min + vec2(left, 5.), r.max - vec2(45. + extra, 5.));
    input(ui, field, sh, v, false);
    if v.grid.editor.is_some() {
        ui.painter().rect_stroke(
            field.expand2(vec2(5., 2.)),
            5,
            Stroke::new(1.3, GREEN.fade(0.62)),
            StrokeKind::Inside,
        );
    }
}
fn sheet_tabs(ui: &mut Pane, book: &mut Book, v: &mut View, r: Rect, cmd: &mut Command) {
    ui.painter().rect_filled(r, 0, PALE);
    line(ui.painter(), r.left_top(), r.right_top(), LINE);

    let mut btn = strip(
        ui,
        Rect::from_min_max(r.min + vec2(10., 0.), r.left_bottom() + vec2(47., 0.)),
        "addsheet",
    );
    let mut add = tool(&mut btn, Icon::Plus, "新建工作表");
    let mut tabs = sub(
        ui,
        Rect::from_min_max(r.min + vec2(51., 0.), r.max),
        "sheets",
    );
    Scroller::horizontal().hide_bars().show(&mut tabs, |u| {
        u.horizontal(|u| {
            for (i, sh) in book.sheets.iter().enumerate().filter(|(_, s)| !s.hidden) {
                let current = i == v.index;
                let w = u
                    .painter()
                    .layout_no_wrap(sh.name.clone(), font(13.5), TEXT)
                    .size()
                    .x;
                let (rect, resp) =
                    u.allocate_exact_size(vec2(w + 38., r.height()), Interaction::click());
                if current || resp.hovered() {
                    u.painter().rect_filled(rect, 0, WHITE);
                }
                if current {
                    u.painter().rect_filled(
                        Rect::from_min_size(
                            rect.left_bottom() - vec2(0., 2.),
                            vec2(rect.width(), 2.),
                        ),
                        0,
                        GREEN,
                    );
                    if v.jump {
                        u.scroll_to_rect(rect, None)
                    }
                }
                label(
                    u.painter(),
                    rect.center(),
                    Align2::CENTER_CENTER,
                    &sh.name,
                    if current { heavy(13.5) } else { font(13.5) },
                    if current { GREEN } else { SUB },
                );
                let mut switch = false;
                menus::show(&resp, |u| {
                    if menus::item(u, "新建工作表", "", true) {
                        add = true;
                    }
                    if menus::item(u, "复制工作表名称", "", true) {
                        u.ctx().copy_text(sh.name.clone());
                    }
                    if menus::item(
                        u,
                        if current && v.grid.projected() {
                            "导出筛选结果 CSV…"
                        } else {
                            "导出此表 CSV…"
                        },
                        "",
                        true,
                    ) {
                        switch = true;
                        *cmd = Command::ExportCsv;
                    }
                });
                if (resp.on_hover_cursor(Cursor::PointingHand).clicked() || switch) && !current {
                    v.index = i;
                    v.find.pause();
                    v.find.stale = true;
                    v.grid = Default::default();
                    v.jump = true
                }
            }
        });
    });
    if add {
        v.index = book.add_sheet();
        v.grid = Default::default();
        v.find.pause();
        v.find.stale = true;
        v.jump = true;
        v.edit();
    }
}
pub fn show(ui: &mut Pane, b: &mut Book, v: &mut View, cmd: &mut Command) -> String {
    v.grid.metrics.clear();
    clean::refresh(ui.ctx(), b, v);
    let mut area = ui.max_rect();
    let tab_height = if b.kind() == Kind::Csv { 0. } else { 37. };
    let tabs = Rect::from_min_size(
        area.left_bottom() - vec2(0., tab_height),
        vec2(area.width(), tab_height),
    );
    if tab_height > 0. {
        sheet_tabs(ui, b, v, tabs, cmd);
    }
    fill::poll(ui, v, &mut b.sheets[v.index]);
    if b.sheets[v.index].initialized() {
        filter::refresh(ui, b, v);
    }
    if v.grid.empty_projection() {
        label(
            ui.painter(),
            area.center(),
            Align2::CENTER_CENTER,
            "没有匹配的记录，请调整筛选条件",
            font(15.),
            SUB,
        );
        return "当前筛选结果为空".into();
    }
    if v.grid.recalc.poll(ui.ctx()) && v.grid.totals.pending {
        v.grid.totals = Default::default();
    }
    let can_shift = filter::can_shift(v, b);
    let (before, rest) = b.sheets.split_at_mut(v.index);
    let (sh, after) = rest.split_first_mut().unwrap();
    v.grid.viewport.poll(ui.ctx(), v.index);
    if let Some(err) = v.grid.viewport.error.as_deref().or_else(|| sh.load_error()) {
        label(
            ui.painter(),
            area.center(),
            Align2::CENTER_CENTER,
            truncate(err, 64),
            font(14.),
            RED,
        );
        return format!("{}      无法读取工作表", sh.name);
    }
    if !sh.initialized() {
        let row = v.grid.at.0;
        v.grid
            .viewport
            .request(ui.ctx(), sh, row.saturating_sub(20)..row + 20, row);
        label(
            ui.painter(),
            area.center(),
            Align2::CENTER_CENTER,
            "正在读取工作表…",
            font(14.),
            SUB,
        );
        return sh.name.clone();
    }
    if sh.chart_sheet() {
        area.max.y = tabs.top();
        return graphics::standalone(ui, area, sh, &sh.linked_drawings(before, after), v);
    }
    let height = if v.grid.expanded {
        (area.height() * 0.32).clamp(68., 126.)
    } else {
        36.
    };
    let formula = Rect::from_min_size(area.min, vec2(area.width(), height));
    if sh.complete()
        && let Some((key, shift)) = v.grid.viewport.edge.take()
    {
        let (mut r, mut c) = sh.view_extent();
        if key == Key::ArrowRight {
            r = v.grid.at.0;
        }
        if key == Key::ArrowDown {
            c = v.grid.at.1;
        }
        v.grid.extend_to(v.grid.merged(sh, (r, c)).0, shift);
        v.jump = true;
    }
    if ui.is_enabled()
        && !Popup::is_any_open(ui.ctx())
        && ui.input(|i| i.key_pressed(Key::Escape))
        && !v.grid.inline
        && v.grid.location.is_none()
    {
        v.grid.viewport.cancel();
        v.grid.viewport.edge = None;
        v.grid.clear_others();
        if !sh.ready(v.grid.physical(v.grid.at).0) {
            v.grid.select((0, 0));
            v.jump = true;
        }
    }
    key_input(ui, sh, before, after, v);
    if !v.changed {
        fill::poll_copy(ui, v, sh, before, after);
    }
    formula_bar(ui, sh, v, formula);
    let grid = Rect::from_min_max(formula.left_bottom(), pos2(area.right(), tabs.top()));
    ui.painter().rect_filled(grid, 0, WHITE);
    let z = v.zoom;
    let mut u = sub(ui, grid, ("grid", v.index));
    // A backwards selection can extend beyond both the active cell and used range.
    let mut areas = v.grid.areas();
    let used = if sh.paged() && !sh.complete() {
        sh.view_extent()
    } else {
        *v.grid.old_ext.get_or_insert_with(|| sh.view_extent())
    };
    // Paint the extension immediately, but do not expose an unverified XLSX
    // dimension to copy, delete or edit commands while the index is growing.
    if v.grid.viewport.edge == Some((Key::ArrowDown, true))
        && let Some(active) = areas.last_mut()
    {
        (active.lo, active.hi) = Area::bounds(v.grid.anchor, (used.0, v.grid.at.1));
    }
    let extent = areas
        .iter()
        .fold(used, |end, a| (end.0.max(a.hi.0), end.1.max(a.hi.1)));
    let snapshot = (!v.grid.projected() && !sh.is_csv()).then(|| sh.linked_drawings(before, after));
    let drawings = snapshot.as_deref().map(Vec::as_slice).unwrap_or_default();
    let extent = graphics::extent(extent, drawings);
    let heads = vec2(if extent.0 >= 99_999 { 68. } else { 50. }, 27.);
    let rows = v.grid.rows();
    let real = |at| filter::mapped(rows.as_deref().map(Vec::as_slice), at);
    let frozen = v
        .grid
        .frozen
        .unwrap_or_else(|| sh.frozen_header() || v.grid.projected_header());
    let mut measured = std::mem::take(&mut v.grid.measured);
    measured.prepare(sh, v, &rows);
    let axis = layout::Axis::new(sh, &measured, z);
    let mut adjustments = Vec::new();
    let pinned = if frozen { axis.height(0) } else { 0. };
    // Leave room for new data, without a viewport full of blank rows at
    // the end of the scrollbar on long sheets.
    let mut col_count = if sh.paged() && sh.has_dimension() {
        (extent.1 + 3).min(COLS)
    } else {
        (extent.1 + 64).clamp(128, COLS)
    };
    let row_count = if let Some(rows) = &rows {
        rows.len()
    } else if sh.paged() && sh.has_dimension() && (sh.complete() || sh.indexed_through() <= used.0)
    {
        (extent.0 + 3).min(ROWS)
    } else {
        (extent.0 + 250).clamp(2000, ROWS)
    };
    let mut menu = context::Menu::new(ui.ctx(), v, used, can_shift, frozen);
    let mut resize = None;
    let mut xs = Vec::with_capacity(col_count + 1);
    xs.push(0.);
    for c in 0..col_count {
        xs.push(xs[c] + sh.column_width(c) * z)
    }
    // A long, narrow sheet may have only a few columns. The remainder of
    // the viewport must still accept clicks, including at reduced zoom.
    while col_count < COLS && xs[col_count] < grid.width() - heads.x {
        xs.push(xs[col_count] + sh.column_width(col_count) * z);
        col_count += 1;
    }
    let mut edit_rect = None;
    let mut reference_to = None;
    let computed = std::mem::take(&mut v.grid.recalc.values);
    let mut pending_cells = vec![];
    let mut calc = Calc::grid(sh, before, after, &computed);
    let mut selection = None;
    let mut fill_request = None;
    let mut missing = false;
    // Keep a visible selection in view as a search bar opens or the window
    // shrinks. A manual scroll away from the selection must stay put.
    if let Some((sheet, at, size)) = v.grid.visible_at
        && sheet == v.index
        && at == v.grid.at
        && (grid.width() < size.x || grid.height() < size.y)
    {
        v.jump = true;
    }
    let moving = v.jump;
    let mut filter_open_visible = false;
    Scroller::both()
        .auto_shrink([false, false])
        .show_viewport(&mut u, |u, vp| {
            let origin = u.min_rect().min;
            u.set_min_size(vec2(
                xs[col_count] + heads.x,
                axis.top(row_count) as f32 + heads.y,
            ));
            let start = origin + heads;
            let cells = Rect::from_min_max(grid.min + heads, grid.max);
            let scrolling = Rect::from_min_max(cells.min + vec2(0., pinned), cells.max);
            let row_y = |r: usize| {
                if frozen && r == 0 {
                    cells.top()
                } else {
                    (start.y as f64 + axis.top(r)) as f32
                }
            };
            let bounds = |at| layout::bounds(sh, at, rows.as_deref().map(Vec::as_slice));
            let area_rect = |a: Coord, b: Coord| {
                Rect::from_min_size(
                    pos2(start.x + xs[a.1], row_y(a.0)),
                    vec2(
                        xs[b.1 + 1] - xs[a.1],
                        (axis.top(b.0 + 1) - axis.top(a.0)) as f32,
                    ),
                )
            };
            let cell = |at: Coord| {
                let (a, b) = bounds(at);
                area_rect(a, b)
            };
            let selected = cell(v.grid.at);
            let visible_area = if v.grid.at.0 == 0 { cells } else { scrolling };
            v.grid.visible_at = visible_area.contains(selected.center()).then_some((
                v.index,
                v.grid.at,
                grid.size(),
            ));
            if v.jump {
                let mut r = selected;
                // A jump to A1 also returns the scrolled body to the top.
                if v.grid.at.0 == 0 {
                    r = r.translate(vec2(0., start.y - r.top()));
                }
                r.min -= heads + vec2(0., if v.grid.at.0 == 0 { 0. } else { pinned });
                r.max += Delta::splat(9.);
                u.scroll_to_rect(r, None);
                v.jump = false
            }
            let first = axis
                .row(f64::from(vp.top()), row_count)
                .max(usize::from(frozen))
                .min(row_count);
            let last = (axis.row(f64::from(vp.bottom()), row_count) + 2).min(row_count);
            let left = xs.partition_point(|x| *x < vp.left()).saturating_sub(1);
            let right = xs.partition_point(|x| *x < vp.right()).min(col_count);
            let visible = (first..last).chain(frozen.then_some(0));
            sh.prioritize_rows(
                frozen
                    .then_some(0)
                    .into_iter()
                    .chain(first..last)
                    .map(|r| real((r, 0)).0),
            );
            if let Some(rows) = &rows {
                v.grid
                    .viewport
                    .projected(u.ctx(), sh, rows, first..last, v.grid.at.0, frozen);
            } else {
                v.grid
                    .viewport
                    .update(u.ctx(), sh, first..last, v.grid.at.0, moving, frozen);
            }
            let show_grid = sh.show_grid_lines();
            let mut rules = BorderLines::default();
            let mut pinned_rules = BorderLines::default();
            for view_row in visible.clone() {
                let physical = real((view_row, 0)).0;
                let mut needed = 0_f32;
                if !sh.ready(physical) {
                    missing = true;
                    continue;
                }
                let clip = if view_row == 0 { cells } else { scrolling };
                let p = u.painter().with_clip_rect(clip);
                let mut next = left;
                while next < right {
                    let ((r, c), end) = bounds((view_row, next));
                    next = end.1 + 1;
                    // Paint one complete, clipped rectangle, even when its
                    // anchor has scrolled out of view.
                    if r != view_row && (view_row != first || frozen && r == 0) {
                        continue;
                    }
                    let at = real((r, c));
                    if r != view_row && !sh.ready(at.0) {
                        v.grid.viewport.request(u.ctx(), sh, at.0..at.0 + 1, at.0);
                        missing = true;
                        continue;
                    }
                    let rect = area_rect((r, c), end);
                    let clipped = rect.intersect(clip);
                    if !clipped.is_positive() {
                        continue;
                    }
                    let f = sh.display_style(at);
                    if f.borders != Default::default() {
                        let edges = if frozen && r == 0 {
                            &mut pinned_rules
                        } else {
                            &mut rules
                        };
                        edges.add(borders::bounds(rect), f.borders);
                    }
                    if let Some(col) = f.fill {
                        p.rect_filled(rect, 0, rgb(col));
                    }
                    let duplicate = v.grid.highlights.as_ref().is_some_and(|h| h.contains(at));
                    if duplicate {
                        p.rect_filled(rect, 0, rgb(0xffded8));
                    }
                    if let Some(a) = areas.iter().rev().find(|a| a.contains((r, c)))
                        && (a.lo != a.hi || a.slot != 0)
                    {
                        p.rect_filled(rect, 0, a.tint());
                    }
                    if show_grid && f.borders.bottom.is_none() {
                        line(&p, rect.left_bottom(), rect.right_bottom(), LINE);
                    }
                    if show_grid && f.borders.right.is_none() {
                        line(&p, rect.right_top(), rect.right_bottom(), LINE);
                    }
                    v.grid.assistant.paint(&p, rect, at);
                    let s = calc.display(at);
                    let warning = if sh.is_formula(at) {
                        match calc.value(at) {
                            Err(CalcError::Pending) => {
                                pending_cells.push(at);
                                Some("后台重算中，当前值可能已过期")
                            }
                            Err(CalcError::Unsupported | CalcError::Limit) => {
                                Some("未重算，可能显示文件中的旧缓存")
                            }
                            _ => None,
                        }
                    } else {
                        None
                    };
                    if warning.is_some() {
                        p.circle_filled(rect.right_top() + vec2(-5., 5.), 2.6, rgb(0xd89628));
                    }
                    let mut overflow = false;
                    let direct = (r, c) == v.grid.at
                        && !v.grid.inline
                        && u.is_enabled()
                        && !sh.locked(at)
                        && !u.ctx().wants_keyboard_input()
                        && !Popup::is_any_open(u.ctx());
                    let mark = if direct {
                        u.input(|i| i.preedit.clone())
                    } else {
                        None
                    };
                    if let Some(mark) = mark {
                        // Direct input will replace this cell. Draw only the
                        // provisional text here and leave the formula bar intact.
                        let inset = (6. * z).min(clipped.width() * 0.4);
                        let box_ = clipped.shrink2(vec2(inset, 0.));
                        let brush = p.with_clip_rect(box_);
                        let block = brush.layout_no_wrap(
                            mark.text.to_string(),
                            font((14. * z).max(9.)),
                            INK,
                        );
                        let cursor = mark.cursor(&block, 0);
                        let scroll = (cursor.right() - box_.width()).max(0.);
                        let origin = box_.left_center() - vec2(scroll, block.size().y * 0.5);
                        mark.paint(&brush, origin, &block, 0);
                        brush.paragraph(origin, block);
                        u.ctx().set_ime_fallback(cursor.translate(origin.to_vec2()));
                    } else if !s.is_empty() {
                        let color = if duplicate {
                            rgb(0x9e2e25)
                        } else if s.starts_with('#') {
                            RED
                        } else {
                            rgb(f.color)
                        };
                        let numeric = !sh.is_literal(at)
                            && (s.parse::<f64>().is_ok() || sh.input(at).parse::<f64>().is_ok());
                        let (cropped, height) = layout::CellText {
                            value: &s,
                            format: f,
                            numeric,
                            color,
                            zoom: z,
                        }
                        .paint(u, &p, rect);
                        overflow = cropped;
                        if r == end.0 {
                            needed = needed.max(height);
                        }
                    }
                    if direct {
                        // A cell selected by the keyboard can be far from the
                        // mouse. Keep the first IME candidate at the selection.
                        let inset = (6. * z).min(clipped.width() * 0.5);
                        let height = (20. * z).min(clipped.height());
                        u.ctx().set_ime_fallback(Rect::from_min_size(
                            pos2(clipped.left() + inset, clipped.center().y - height * 0.5),
                            vec2(1., height),
                        ));
                    }
                    if (r, c) == v.grid.at && v.grid.inline {
                        edit_rect = Some(clipped);
                    } else {
                        let resp = u
                            .interact(clipped, u.id().with(at), Interaction::click_and_drag())
                            .on_hover_cursor(Cursor::Cell);
                        menu.show(&resp, (r, c), context::Target::Cell, sh, at);
                        let drag = resp.drag_started_by(PointerButton::Primary);
                        if v.grid.assistant.capture(u, &resp, (r, c)) {
                            reference_to = Some((r, c));
                        } else if resp.clicked() || drag {
                            selection = Some((
                                (r, c),
                                resp.double_clicked(),
                                drag,
                                u.input(|i| i.modifiers),
                            ));
                        }
                        if let Some(note) = warning {
                            resp.on_hover_text(format!("{}\n{note}", truncate(&s, 1500)));
                        } else if overflow && resp.hovered() {
                            resp.on_hover_text(truncate(&s, 1500));
                        } else if areas.len() > 1
                            && resp.hovered()
                            && areas.iter().any(|a| a.contains((r, c)))
                        {
                            resp.on_hover_ui(|ui| {
                                for &a in areas.iter().filter(|a| a.contains((r, c))) {
                                    let caption = a.caption(rows.as_deref().map(Vec::as_slice));
                                    ui.label(
                                        Caption::new(format!(
                                            "{caption}   #{:06X}",
                                            a.swatch().rgb
                                        ))
                                        .color(a.color()),
                                    );
                                }
                            });
                        }
                    }
                }
                if let Some(delta) = axis.adjustment(view_row, physical, needed) {
                    adjustments.push((view_row, delta));
                }
            }
            borders::paint(u.painter(), &rules, scrolling, z);
            if frozen {
                borders::paint(u.painter(), &pinned_rules, cells, z);
            }
            if let Some((at, dbl, drag, mods)) = selection {
                v.graphic.close();
                let append = mods.command && !mods.shift;
                let ok = if mods.shift {
                    v.grid.extend_to(at, true);
                    true
                } else {
                    v.grid.pick(at, at, append, !drag)
                };
                v.grid.dragging = ok && drag;
                if !ok {
                    v.message(format!("最多同时选择 {} 个区域", selection::MAX_AREAS));
                } else if dbl && !append && !mods.shift && !sh.locked(real(at)) {
                    v.grid.edit(sh)
                }
                u.ctx().request_repaint();
            }
            if v.grid.dragging || v.grid.assistant.dragging() {
                if let Some(pos) = u.input(|i| i.pointer.interact_pos())
                    && cells.contains(pos)
                {
                    let to = (
                        if frozen && pos.y < scrolling.top() {
                            0
                        } else {
                            axis.row(pos.y as f64 - start.y as f64, row_count)
                                .min(row_count - 1)
                        },
                        xs.partition_point(|x| *x <= pos.x - start.x)
                            .saturating_sub(1)
                            .min(col_count - 1),
                    );
                    let to = bounds(to).0;
                    if v.grid.assistant.dragging() {
                        reference_to = Some(to);
                    } else if to != v.grid.at {
                        v.grid.at = to;
                        v.grid.inline = false;
                        u.ctx().request_repaint();
                    }
                }
                if !u.input(|i| i.pointer.primary_down()) {
                    v.grid.dragging = false
                }
            }
            for (i, &a) in areas.iter().enumerate() {
                let active = i + 1 == areas.len();
                let p = u
                    .painter()
                    .with_clip_rect(if a.lo.0 == 0 { cells } else { scrolling });
                let mut rr = cell(a.lo).union(cell(a.hi));
                if frozen && a.lo.0 == 0 {
                    rr.min.y = cells.top();
                }
                let color = a.color();
                p.rect_stroke(
                    rr,
                    0,
                    Stroke::new(if active { 2.4_f32 } else { 2. }, color),
                    StrokeKind::Inside,
                );
                if active
                    && v.grid.viewport.edge.is_none()
                    && areas.len() == 1
                    && !v.grid.inline
                    && !v.grid.assistant.editing()
                    && !v.grid.dragging
                    && !v.grid.filter.busy()
                    && !v.grid.preparing()
                    && v.graphic.target.is_none()
                {
                    let clip = if a.hi.0 == 0 { cells } else { scrolling };
                    let handle = Rect::from_center_size(rr.max, Delta::splat(10.)).intersect(clip);
                    let hit = u
                        .interact(
                            handle,
                            u.id().with("fill-handle"),
                            Interaction::click_and_drag(),
                        )
                        .on_hover_cursor(Cursor::Crosshair);
                    if handle.is_positive() {
                        p.rect_filled(Rect::from_center_size(rr.max, Delta::splat(8.)), 0, WHITE);
                        p.rect_filled(Rect::from_center_size(rr.max, Delta::splat(6.)), 0, GREEN);
                    }
                    if hit.double_clicked() {
                        fill_request = Some(smart_fill::Request::Down);
                    }
                    if (hit.is_pointer_button_down_on() || hit.drag_stopped())
                        && u.input(|i| i.key_pressed(Key::Escape))
                    {
                        v.grid.fill_cancelled = true;
                    }
                    if !v.grid.fill_cancelled
                        && (hit.dragged() || hit.drag_stopped())
                        && let Some(pos) = hit.interact_pointer_pos()
                    {
                        u.ctx().set_cursor_icon(Cursor::Crosshair);
                        let to = (
                            if frozen && pos.y < scrolling.top() {
                                0
                            } else {
                                axis.row(f64::from(pos.y - start.y), row_count)
                                    .min(row_count - 1)
                            },
                            xs.partition_point(|x| *x <= pos.x - start.x)
                                .saturating_sub(1)
                                .min(col_count - 1),
                        );
                        if hit.dragged() {
                            smart_fill::scroll(u, pos, scrolling, heads + vec2(0., pinned));
                        }
                        if let Some(range) = smart_fill::extend(a.lo, a.hi, to, pos, rr) {
                            let rect = area_rect(range.lo, range.hi);
                            p.rect_stroke(rect, 0, Stroke::new(2., GREEN), StrokeKind::Inside);
                            if hit.drag_stopped() {
                                fill_request = Some(smart_fill::Request::Drag(range));
                            } else {
                                smart_fill::preview(u, v, sh, range, pos);
                            }
                        }
                    }
                    if !u.input(|i| i.pointer.primary_down()) {
                        v.grid.fill_cancelled = false;
                    }
                }
            }
            graphics::Canvas {
                start,
                xs: &xs,
                axis: &axis,
                scale: z / 0.75,
                clip: scrolling,
            }
            .draw(u, v, drawings);
            let header = u.painter().with_clip_rect(grid);
            for c in left..right {
                let r = Rect::from_min_size(
                    pos2(start.x + xs[c], grid.top()),
                    vec2(xs[c + 1] - xs[c], heads.y),
                );
                let mut hitbox = r.shrink2(vec2(4.5, 0.)).intersect(grid);
                hitbox.min.x = hitbox.left().max(cells.left());
                let populated = v
                    .grid
                    .filter
                    .columns
                    .as_ref()
                    .is_some_and(|cols| cols.get(c) == Some(&true));
                let arrow = (r.width() >= 48. && populated).then(|| {
                    Rect::from_center_size(pos2(r.right() - 20., r.center().y), vec2(20., heads.y))
                });
                if arrow.is_some() {
                    hitbox.max.x = hitbox.max.x.min(r.right() - 32.);
                }
                if hitbox.is_positive() {
                    let resp = u
                        .interact(hitbox, u.id().with(("col-menu", c)), Interaction::click())
                        .on_hover_cursor(Cursor::PointingHand);
                    menu.show(&resp, (0, c), context::Target::Column, sh, real((0, c)));
                }
                selection::paint_header(&header, r, column(c), &areas, c, false);
                if let Some(arrow) = arrow {
                    let filtered = v.grid.filter.column_filtered(c);
                    let opened = v.grid.filter.header.open == Some(c);
                    let drafting = opened && v.grid.filter.header_draft_active();
                    let resp = u
                        .interact(arrow, u.id().with(("col-filter", c)), Interaction::click())
                        .on_hover_cursor(Cursor::PointingHand);
                    let highlight = filtered || drafting;
                    let bg = if highlight || opened {
                        MINT
                    } else if resp.hovered() {
                        HOVER
                    } else {
                        PALE
                    };
                    let col_ink = if highlight || opened || resp.hovered() {
                        GREEN
                    } else {
                        rgb(0x637377)
                    };
                    header.rect_filled(arrow, 3, bg);
                    let mid = arrow.center();
                    if highlight {
                        on_center(&header, Icon::Filter, mid, 15., GREEN);
                    } else {
                        header.add(Primitive::convex_polygon(
                            vec![
                                mid + vec2(-4., -2.),
                                mid + vec2(4., -2.),
                                mid + vec2(0., 3.),
                            ],
                            col_ink,
                            Stroke::NONE,
                        ));
                    }
                    if resp.clicked() {
                        if opened {
                            v.grid.filter.close_header();
                        } else {
                            v.grid.filter.open_header(c, sh);
                        }
                        u.ctx().request_repaint();
                    }
                    if v.grid.filter.header.open == Some(c) {
                        filter_open_visible = true;
                        filter::header_panel(&resp, r, v, sh);
                    }
                }
                if (!sh.complete() || !sh.readonly()) && r.right() > grid.left() + heads.x + 2. {
                    let handle = Rect::from_center_size(r.right_center(), vec2(9., heads.y));
                    let resp = u
                        .interact(
                            handle,
                            u.id().with(("resize", c)),
                            Interaction::click_and_drag(),
                        )
                        .on_hover_cursor(Cursor::ResizeHorizontal);
                    if resp.hovered() || resp.dragged() {
                        line(&header, r.right_top(), r.max, GREEN);
                    }
                    if resp.double_clicked() {
                        let width = fitted_width(&header, sh, &mut calc, used, c);
                        resize = Some((c, width));
                    } else if resp.dragged()
                        && let Some(pos) = resp.interact_pointer_pos()
                    {
                        resize = Some((c, (pos.x - r.left()) / z));
                    }
                }
            }
            for r in visible {
                let mut bounds = grid;
                bounds.min.y = if r == 0 { cells.top() } else { scrolling.top() };
                let header = header.with_clip_rect(bounds);
                let rect =
                    Rect::from_min_size(pos2(grid.left(), row_y(r)), vec2(heads.x, axis.height(r)));
                let hitbox = rect.intersect(bounds);
                if hitbox.is_positive() {
                    let resp = u
                        .interact(hitbox, u.id().with(("row-menu", r)), Interaction::click())
                        .on_hover_cursor(Cursor::PointingHand);
                    menu.show(&resp, (r, 0), context::Target::Row, sh, real((r, 0)));
                }
                selection::paint_header(&header, rect, real((r, 0)).0 + 1, &areas, r, true);
            }
            frame(&header, Rect::from_min_size(grid.min, heads), 0, PALE, LINE)
        });
    if v.grid.filter.header.open.is_some() && !filter_open_visible {
        v.grid.filter.close_header();
    }
    if !adjustments.is_empty() {
        for (r, delta) in adjustments {
            measured.add(r, delta);
        }
        v.jump |= moving;
        ui.ctx().request_repaint();
    }
    v.grid.measured = measured;
    if let Some(to) = reference_to {
        let mut value = sh.input(real(v.grid.at)).into_owned();
        if v.grid
            .assistant
            .insert(ui, &mut value, to, rows.as_deref().map(Vec::as_slice))
        {
            prepare::text(v, sh, value);
        }
    }
    if let Some(request) = fill_request {
        smart_fill::apply(v, sh, request, ui.input(|i| i.modifiers.alt));
        ui.ctx().request_repaint();
    }
    if let Some((col, width)) = resize {
        resize_column(v, sh, col, width);
        ui.ctx().request_repaint()
    }
    if let Some(ok) = menu.select(&mut v.grid) {
        if !ok {
            v.message(format!("最多同时选择 {} 个区域", selection::MAX_AREAS));
        }
        ui.ctx().request_repaint();
    } else if selection.is_none()
        && let Some(r) = edit_rect
    {
        let rect = Rect::from_min_max(
            r.min,
            pos2(
                if sh.input(real(v.grid.at)).starts_with('=') {
                    r.right()
                } else {
                    (r.left() + 165.).max(r.right()).min(grid.right())
                },
                r.bottom(),
            ),
        );
        frame(ui.painter(), rect, 0, WHITE, GREEN);
        input(ui, rect.shrink2(vec2(6., 1.)), sh, v, true);
    }
    v.grid.assistant.finish(ui);
    if v.grid
        .editor
        .is_some_and(|id| !v.grid.focus && !ui.memory(|m| m.has_focus(id)))
    {
        v.grid.editor = None;
    }
    // Both the formula bar and inline editor have now handled this frame's input.
    formula_indicator(ui.painter(), formula, sh, &v.grid);
    let (lo, hi) = v.grid.region();
    let mut calc = Calc::grid(sh, before, after, &computed);
    v.grid.assistant.preview(
        ui,
        formula,
        real(v.grid.at),
        &mut calc,
        &mut pending_cells,
        v.changed,
    );
    let summary = if missing || v.grid.viewport.edge.is_some() {
        let n = sh.indexed_through();
        let note = if v.grid.viewport.edge == Some((Key::ArrowDown, true)) {
            format!("选区预览 · 正在确认末行，已索引至第 {n} 行 · Esc 取消")
        } else {
            format!("按需读取中 · 已索引至第 {n} 行")
        };
        if missing {
            label(
                ui.painter(),
                grid.center(),
                Align2::CENTER_CENTER,
                &note,
                font(14.),
                SUB,
            );
        }
        note
    } else if !sh.ready(v.grid.physical(v.grid.at).0) {
        "正在读取选中单元格…".into()
    } else if v.grid.multiple() {
        format!("{} 个选区", areas.len())
    } else if lo == hi {
        let lo = real(lo);
        if sh.locked(lo) {
            "此单元格只读".into()
        } else if sh.is_formula(lo)
            && let Err(e @ (CalcError::Pending | CalcError::Unsupported | CalcError::Limit)) =
                calc.value(lo)
        {
            let reason = match e {
                CalcError::Pending => "正在后台重算",
                CalcError::Limit => "公式超过计算上限",
                _ => "未支持的公式",
            };
            if sh.cached(lo).is_some_and(|s| !s.is_empty()) {
                format!("{reason}，显示文件中的缓存值")
            } else {
                format!("{reason}，原式保留")
            }
        } else {
            "双击或直接输入以编辑".into()
        }
    } else if region_size(lo, hi) <= 10000 {
        let size = region_size(lo, hi);
        let totals = &mut v.grid.totals;
        let same_rows = match (&totals.rows, &rows) {
            (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if totals.bounds != (lo, hi) || !same_rows || v.changed {
            *totals = SelectionTotals {
                bounds: (lo, hi),
                rows: rows.clone(),
                ..Default::default()
            };
        }
        let start = Instant::now();
        let width = hi.1 + 1 - lo.1;
        let mut cold = false;
        for i in totals.next..size.min(totals.next + 1024) {
            let at = real((lo.0 + i / width, lo.1 + i % width));
            if sh.paged() && !sh.ready(at.0) {
                cold = true;
                break;
            }
            if !sh.is_literal(at) {
                match calc.number(at) {
                    Ok(x) => {
                        let y = x - totals.error;
                        let next = totals.sum + y;
                        totals.error = (next - totals.sum) - y;
                        totals.sum = next;
                        totals.count += 1;
                    }
                    Err(CalcError::Pending | CalcError::Unsupported | CalcError::Limit) => {
                        totals.pending = true
                    }
                    _ => (),
                }
            }
            totals.next += 1;
            if start.elapsed() >= Duration::from_millis(2) {
                break;
            }
        }
        let (n, sum) = (totals.count, totals.sum);
        use workspace::Metric;
        v.grid.metrics.push(Metric {
            key: "selected",
            value: region_size(lo, hi).to_string(),
        });
        if cold {
            String::new()
        } else if totals.next < size {
            ui.ctx().request_repaint();
            "正在统计选区…".into()
        } else if totals.pending {
            "有公式未重算，暂不合计".into()
        } else {
            v.grid.metrics.extend([
                Metric {
                    key: "count",
                    value: n.to_string(),
                },
                Metric {
                    key: "sum",
                    value: if sum.is_finite() {
                        display_decimal(sum)
                    } else {
                        String::new()
                    },
                },
                Metric {
                    key: "avg",
                    value: if n > 0 && sum.is_finite() {
                        display_decimal(sum / f64::from(n))
                    } else {
                        String::new()
                    },
                },
            ]);
            String::new()
        }
    } else {
        v.grid.metrics.push(workspace::Metric {
            key: "selected",
            value: region_size(lo, hi).to_string(),
        });
        String::new()
    };
    let summary = if let Some(h) = &v.grid.highlights {
        format!("{}      {summary}", h.summary())
    } else {
        summary
    };
    let filtered = v.grid.filter.summary();
    let paged = sh.paged();
    let csv = sh.is_csv();
    let name = sh.name.clone();
    v.grid.recalc.values = computed;
    if !v.changed {
        if let Some(fill::CopyTask::Waiting(at)) = &v.grid.copy_task
            && !pending_cells.contains(at)
        {
            pending_cells.insert(0, *at);
        }
        #[cfg(test)]
        if !pending_cells.is_empty() {
            v.grid.recalc_requests += 1;
        }
        v.grid.recalc.schedule(ui.ctx(), b, v.index, pending_cells);
    }
    menu.apply(ui, b, v);
    if let Some(result) = filtered {
        if lo == hi {
            result
        } else {
            format!("{result}      {summary}")
        }
    } else if csv {
        format!("{} 行 × {} 列      {summary}", used.0 + 1, used.1 + 1)
    } else if paged {
        format!(
            "{}      {} 行 × {} 列      {summary}",
            name,
            used.0 + 1,
            used.1 + 1
        )
    } else {
        format!("{name}      {summary}")
    }
}
