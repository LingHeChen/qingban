use super::*;
mod borders;
pub(super) mod catalog;
mod clean;
mod clipboard;
mod combine;
mod conditional;
use clipboard::copy as clipboard;
pub(super) use clipboard::{copied_extent, paste_special};
mod context;
mod fill;
mod filter;
mod formatting;
mod functions;
mod graphics;
mod layout;
mod merge;
mod numbers;
mod panes;
mod pivot;
mod prepare;
mod recalc;
mod reconcile;
mod relocate;
mod selection;
mod sizing;
mod snapshot;
mod statistics;
mod tabs;
use fill::fill;
pub(super) use selection::Area;
mod validation;
pub(super) use validation::commit_validation;
mod viewport;
pub(super) struct NewWorkbook {
    pub book: Book,
    pub name: &'static str,
    pub notice: &'static str,
}
pub(super) fn poll_edit(ctx: &CanvasContext, app: &mut App, index: usize) -> Option<NewWorkbook> {
    if app.tabs[index].view.grid.snapshot.is_some() {
        snapshot::poll(ctx, app, index);
        return None;
    }
    if app.tabs[index].view.grid.reconcile.is_some() {
        return reconcile::poll(ctx, app, index);
    }
    let tab = &mut app.tabs[index];
    if tab.view.grid.combine.is_some() {
        combine::poll(ctx, tab)
    } else if tab.view.grid.details.is_some() {
        pivot::detail::poll(ctx, tab).map(|book| NewWorkbook {
            book,
            name: "汇总明细.xlsx",
            notice: "已打开独立的明细工作簿，第一列为原始行号",
        })
    } else if tab.view.grid.pivot.is_some() {
        pivot::poll(ctx, tab).map(|book| NewWorkbook {
            book,
            name: "透视汇总.xlsx",
            notice: "已生成独立汇总表，原 CSV 保持不变",
        })
    } else {
        prepare::poll(ctx, tab);
        None
    }
}
pub(super) fn prepare_drawing(
    v: &mut View,
    sheet: &mut Sheet,
    change: impl FnOnce(&mut View, &mut Sheet) + 'static,
) {
    prepare::change(v, sheet, change)
}
use qingban::office::{
    formula::{Calc, CalcError, decimal},
    sheet::{Book, Border, BorderLines, COLS, Coord, ROWS, Sheet, address, column, parse_address},
};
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
    paste_special: Option<Box<clipboard::Dialog>>,
    pivot: Option<Box<pivot::Dialog>>,
    details: Option<Box<pivot::detail::Dialog>>,
    reconcile: Option<Box<reconcile::Dialog>>,
    combine: Option<Box<combine::Dialog>>,
    snapshot: Option<Box<snapshot::Job>>,
    validation: validation::State,
    sheet_dialog: Option<tabs::Dialog>,
    completion: functions::Completion,
    functions: Option<Box<functions::picker::Picker>>,
    ref_pick: Option<Box<functions::range::Pick>>,
    fill_handle: fill::Handle,
    brush: Option<Box<qingban::office::sheet::StyleBrush>>,
    highlights: Option<Box<clean::Highlight>>,
    inline: bool,
    expanded: bool,
    focus: bool,
    original: Option<String>,
    old_ext: Option<Coord>,
    visible_at: Option<(usize, Coord, Delta)>,
    dragging: bool,
    header_drag: Option<context::Target>,
    header_selection: Option<context::Target>,
    resizing: Option<sizing::Drag>,
    relocation: Option<relocate::Drag>,
    overwrite: Option<relocate::Candidate>,
    drag_time: Option<f64>,
    location: Option<String>,
    filter: filter::Filter,
    frozen: Option<Coord>,
    grid_lines: Option<bool>,
    recalc: recalc::Recalc,
    statistics: statistics::Statistics,
    conditional: conditional::State,
    replacing: Option<fill::Replacement>,
}
impl GridState {
    #[cfg(test)]
    pub(super) fn pivot_finished(&self) -> bool {
        self.pivot.as_deref().is_some_and(pivot::Dialog::finished)
            || self
                .details
                .as_deref()
                .is_some_and(pivot::detail::Dialog::finished)
    }
    pub(super) fn layout_key(&self) -> impl Eq + use<> {
        (
            self.at,
            self.active_area(),
            self.multiple(),
            self.inline,
            self.expanded,
            self.filter.open,
            self.projected(),
            (self.frozen, self.filter.frozen, self.grid_lines),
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
        if sh.initialized() && self.panes(sh).0 > 0 {
            return 1;
        }
        0
    }
    pub(super) fn print_stale(&self) -> bool {
        self.filter.stale && self.projected()
    }
    pub fn pause(&mut self) {
        self.resizing = None;
        self.relocation = None;
        self.statistics = Default::default();
        self.conditional = Default::default();
        self.viewport.cancel();
        self.recalc.cancel();
        if let Some(h) = &mut self.highlights {
            h.pause();
        }
    }
    pub fn invalidate_formulas(&mut self) {
        self.statistics = Default::default();
        self.recalc = Default::default();
        self.replacing = None;
        if let Some(h) = &mut self.highlights {
            h.invalidate();
        }
    }
    pub fn reset(&mut self) {
        self.header_drag = None;
        self.header_selection = None;
        self.resizing = None;
        self.relocation = None;
        if self.viewport.edge.take().is_some() {
            self.viewport.cancel();
        }
        self.location = None;
        self.inline = false;
        self.focus = false;
        self.original = None;
        self.completion = Default::default();
        self.ref_pick = None;
        self.old_ext = None
    }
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
        let r = if self.projected() {
            to.0
        } else {
            sh.visible_row(to.0, y < 0).unwrap_or(self.at.0)
        };
        let c = sh.visible_column(to.1, x < 0).unwrap_or(self.at.1);
        self.at = self.merged(sh, (r, c)).0;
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
                    if !sh.cell_hidden(at) && (areas.len() == 1 || seen.insert(at)) {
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
        ui.add_enabled_ui(writable, |ui| {
            edit::dropdown_width(ui, "数字格式", 192., |u| {
                if let Some(choice) = numbers::menu(u, fmt) {
                    numbers::apply(v, sheet, choice);
                }
            });
        });
        formatting::tools(ui, v, sheet, fmt, writable);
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
        ui.add_enabled_ui(writable && !v.grid.multiple() && !v.grid.projected(), |u| {
            edit::dropdown_width(u, "合并", 175., |u| {
                if let Some(mode) = merge::choices(u, v.grid.region(), sheet) {
                    merge::apply(v, sheet, mode);
                }
            });
        });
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
                let formula = format!("=SUM({}:{})", address(lo), address(hi));
                if let Err(e) = sheet.validate_input(target, &formula) {
                    v.message(e.to_string());
                    return;
                }
                if sheet.set(target, formula) {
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
        validation::clear(v, sheet)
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
    for (key, right) in [(Key::D, false), (Key::R, true)] {
        if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, key)) {
            fill(v, sh, right);
            return;
        }
    }
    let shift = ui.input(|i| i.modifiers.shift);
    if ui.input(|i| i.modifiers.command) {
        let (row, col) = v.grid.at;
        let (last_row, last_col) = sh.view_extent();
        let last_row = v.grid.last(last_row);
        if sh.paged()
            && !sh.complete()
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
        validation::clear(v, sh);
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
            Event::Paste(text) => {
                clipboard::paste(ui, v, sh, before, after, text);
                return;
            }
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
fn fitted_width(
    header: &Brush,
    sh: &Sheet,
    calc: &mut Calc<'_>,
    used: Coord,
    c: usize,
    samples: usize,
) -> f32 {
    let mut width = 46.0_f32;
    for at in (0..=used.0.min(4095))
        .map(|row| (row, c))
        .filter(|&at| sh.ready(at.0) && !sh.input(at).is_empty() && sh.visible_span(at).1 == c)
        .take(samples)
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
// In a dark sheet the canvas is also the background of unfilled cells.
// Adapt low-contrast ink only there. Explicit fills always keep the original
// foreground/background pair, including conditional formatting.
fn sheet_ink(color: u32, filled: bool) -> Ink {
    let ink = rgb(color);
    if filled || !dark() {
        return ink;
    }
    let [_, r, g, b] = color.to_be_bytes();
    let luma = (u32::from(r) * 54 + u32::from(g) * 183 + u32::from(b) * 19) / 256;
    if luma >= 154 {
        return ink;
    }
    if r.abs_diff(g) < 23 && g.abs_diff(b) < 23 {
        return INK;
    }
    ink.mix(PAPER, (154 - luma) as f32 / (255 - luma) as f32)
}

fn group(at: Coord) -> u64 {
    (at.0 * COLS + at.1) as u64
}
fn field_id(ui: &Pane, v: &View, inline: bool) -> Id {
    ui.id().with((
        "cell",
        v.grid.physical(v.grid.at),
        v.index,
        inline,
        v.grid.expanded && !inline,
        v.revision,
    ))
}
fn input(ui: &mut Pane, r: Rect, sh: &mut Sheet, v: &mut View, inline: bool) {
    let at = v.grid.physical(v.grid.at);
    let expanded = v.grid.expanded && !inline;
    let id = field_id(ui, v, inline);
    let mut val = validation::text(v, sh, at);
    let mut u = sub(ui, r, "edit-field");
    if (inline || expanded && !v.grid.inline) && v.grid.focus {
        let end = val.chars().count();
        edit::focus(&mut u, id, end, end);
        v.grid.focus = false
    }
    let completed =
        !sh.is_csv() && !sh.locked(at) && v.grid.completion.before(&mut u, id, &mut val);
    let active = ui.memory(|m| m.has_focus(id));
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
    let field = edit
        .frame(false)
        .margin(0)
        .font(font(if inline { (14. * v.zoom).max(9.) } else { 14. }))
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
        if !sh.is_csv() {
            v.grid.completion.draw(ui, r, id, &val, &out);
        }
    }
    let resp = out.response;
    if finish {
        if resp.changed() || completed {
            prepare::text(v, sh, val);
        }
        validation::finish(v, sh);
        v.grid.expanded = false;
        resp.surrender_focus();
        v.grid.reset();
        return;
    }
    if resp.gained_focus() && !inline {
        v.grid.original = Some(sh.input(at).into());
        v.grid.inline = false
    }
    if esc {
        v.grid.validation.discard();
        if let Some(old) = v.grid.original.take()
            && sh.complete()
            && sh.set(at, old)
        {
            v.typing(group(at))
        }
        v.grid.expanded = false;
        v.grid.reset();
        resp.surrender_focus();
        return;
    }
    if resp.changed() || completed {
        prepare::text(v, sh, val);
        if v.grid.preparing() {
            ui.input_mut(|i| {
                i.events
                    .retain(|e| !matches!(e, Event::Text(_) | Event::Paste(_)))
            });
        }
    }
    if (resp.lost_focus() && !resp.context_menu_opened() && !resp.has_focus()) || tab {
        if !validation::finish(v, sh) {
            v.grid.reset();
            resp.surrender_focus();
            return;
        }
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
    let toggle = ui.is_enabled() && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::G));
    let close = toggle && v.grid.location.is_some();
    if close {
        v.grid.location = None;
        ui.memory_mut(|m| m.surrender_focus(id));
        ui.ctx().request_repaint();
    }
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
        if resp.clicked() || toggle && !close {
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
    let fx = Rect::from_min_size(r.min + vec2(103., 3.), vec2(36., 30.));
    let cell = v.grid.physical(v.grid.at);
    let mut active = false;
    if ui.is_enabled()
        && !sh.is_csv()
        && sh.ready(cell.0)
        && !sh.locked(cell)
        && !v.grid.multiple()
        && !v.grid.preparing()
        && !Popup::is_any_open(ui.ctx())
    {
        let btn = ui
            .interact(fx, ui.id().with("functions"), Interaction::click())
            .on_hover_cursor(Cursor::PointingHand)
            .on_hover_text("插入函数 · 搜索与试算   Shift F3");
        active = btn.hovered();
        if active {
            p.rect_filled(fx, 4, PALE);
        }
        if btn.clicked() || ui.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::F3)) {
            functions::picker::open(ui.ctx(), v, sh);
        }
    }
    label(
        p,
        fx.center(),
        Align2::CENTER_CENTER,
        "ƒx",
        font(16.),
        if active { GREEN } else { SUB },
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
    let toggle = Rect::from_min_size(r.right_top() - vec2(36., -3.), vec2(32., 30.));
    let mut right = strip(ui, toggle, "expand-cell");
    let (icon, hint) = if v.grid.expanded {
        (Icon::Up, "收起编辑栏   ⌘ Enter")
    } else {
        (Icon::Down, "展开编辑栏，输入多行内容")
    };
    if tool(&mut right, icon, hint) {
        v.grid.expanded = !v.grid.expanded;
        v.grid.inline = false;
        v.grid.focus = v.grid.expanded && !sh.locked(v.grid.physical(v.grid.at));
        ui.ctx().request_repaint();
        return;
    }
    input(
        ui,
        Rect::from_min_max(r.min + vec2(147., 4.), r.max - vec2(41., 4.)),
        sh,
        v,
        false,
    )
}
pub fn show(ui: &mut Pane, b: &mut Book, v: &mut View, cmd: &mut Command) -> String {
    clean::refresh(ui.ctx(), b, v);
    let mut area = ui.max_rect();
    let tab_height = if b.kind() == Kind::Csv { 0. } else { 37. };
    let tabs = Rect::from_min_size(
        area.left_bottom() - vec2(0., tab_height),
        vec2(area.width(), tab_height),
    );
    if tab_height > 0. {
        tabs::show(ui, b, v, tabs, cmd);
    }
    if b.sheets[v.index].initialized() {
        filter::panel(ui, &mut area, b, v, cmd);
    }
    if v.grid.empty_projection() {
        v.grid.statistics = Default::default();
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
    v.grid.recalc.poll(ui.ctx());
    conditional::update(ui.ctx(), b, v);
    let can_shift = filter::can_shift(v);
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
        clipboard::cancel(ui.ctx(), v);
        v.grid.brush = None;
        v.grid.viewport.cancel();
        v.grid.viewport.edge = None;
        v.grid.clear_others();
        v.grid.header_drag = None;
        v.grid.relocation = None;
        if !sh.ready(v.grid.physical(v.grid.at).0) {
            v.grid.select((0, 0));
            v.jump = true;
        }
    }
    if sh.cell_hidden(v.grid.physical(v.grid.at)) && v.grid.original.is_none() {
        let (r, c) = v.grid.at;
        let row = if v.grid.projected() {
            Some(r)
        } else {
            sh.visible_row(r, false).or_else(|| sh.visible_row(r, true))
        };
        let col = sh
            .visible_column(c, false)
            .or_else(|| sh.visible_column(c, true));
        if let (Some(row), Some(col)) = (row, col) {
            v.grid.select((row, col));
        }
    }
    let grid = Rect::from_min_max(formula.left_bottom(), pos2(area.right(), tabs.top()));
    if v.grid.resizing.is_some() {
        ui.input_mut(|i| i.scroll = Delta::ZERO);
    }
    functions::range::begin(ui, grid, sh, v);
    if v.grid.ref_pick.is_none() && v.grid.resizing.is_none() && v.grid.relocation.is_none() {
        key_input(ui, sh, before, after, v);
    }
    formula_bar(ui, sh, v, formula);
    v.gesture(ui, grid);
    ui.painter().rect_filled(grid, 0, WHITE);
    let z = v.zoom;
    let mut u = sub(ui, grid, ("grid", v.index));
    // A backwards selection can extend beyond both the active cell and used range.
    let areas = v.grid.areas();
    let used = if sh.paged() && !sh.complete() {
        sh.view_extent()
    } else {
        *v.grid.old_ext.get_or_insert_with(|| sh.view_extent())
    };
    let extent = areas
        .iter()
        .fold(used, |end, a| (end.0.max(a.hi.0), end.1.max(a.hi.1)));
    let snapshot = (!v.grid.projected() && !sh.is_csv()).then(|| sh.linked_drawings(before, after));
    let drawings = snapshot.as_deref().map(Vec::as_slice).unwrap_or_default();
    let extent = graphics::extent(extent, drawings);
    let heads = vec2(if extent.0 >= 99_999 { 68. } else { 50. }, 27.);
    let rows = v.grid.rows();
    let real = |at| filter::mapped(rows.as_deref().map(Vec::as_slice), at);
    let frozen = v.grid.panes(sh);
    let mut measured = std::mem::take(&mut v.grid.measured);
    measured.prepare(sh, v, &rows);
    let axis = layout::Axis::new(sh, &measured, z);
    let mut adjustments = Vec::new();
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
    let mut auto_fit = None;
    let mut drop_intent = None;
    let mut filter_col = None;
    let can_drag = can_shift
        && areas.len() == 1
        && v.grid.header_selection.is_none()
        && v.grid.brush.is_none()
        && v.grid.ref_pick.is_none()
        && v.grid.original.is_none()
        && v.graphic.target.is_none()
        && !ui.ctx().wants_keyboard_input()
        && (!sh.complete() || !sh.readonly())
        && region_size(areas[0].lo, areas[0].hi) <= 100_000;
    let mut xs = Vec::with_capacity(col_count + 1);
    xs.push(0.);
    let column_width = |c| {
        if sh.column_hidden(c) {
            0.
        } else {
            sh.column_width(c) * z
        }
    };
    for c in 0..col_count {
        xs.push(xs[c] + column_width(c))
    }
    // A long, narrow sheet may have only a few columns. The remainder of
    // the viewport must still accept clicks, including at reduced zoom.
    while col_count < COLS && xs[col_count] < grid.width() - heads.x {
        xs.push(xs[col_count] + column_width(col_count));
        col_count += 1;
    }
    let mut edit_rect = None;
    let mut validation_pick = None;
    let computed = std::mem::take(&mut v.grid.recalc.values);
    let mut pending_cells = vec![];
    let mut calc = Calc::grid(sh, before, after, &computed);
    let mut selection = None;
    let mut filling = None;
    let mut brush_gesture = v.grid.dragging;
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
    Scroller::both()
        .zoom_anchor(z, heads)
        .auto_shrink([false, false])
        .show_viewport(&mut u, |u, vp| {
            let origin = u.min_rect().min;
            u.set_min_size(vec2(
                xs[col_count] + heads.x,
                axis.top(row_count) as f32 + heads.y,
            ));
            let start = origin + heads;
            let cells = Rect::from_min_max(grid.min + heads, grid.max);
            let panes = panes::Panes::new(cells, start, frozen, &xs, &axis, row_count);
            let (pin_rows, pin_cols) = panes.fixed;
            let coordinate = |pos: Location| {
                let origin = panes.at(pos);
                (
                    axis.row(pos.y as f64 - origin.y as f64, row_count)
                        .min(row_count - 1),
                    xs.partition_point(|x| *x <= pos.x - origin.x)
                        .saturating_sub(1)
                        .min(col_count - 1),
                )
            };
            let row_y = |r| (panes.origin(panes.part((r, 0))).y as f64 + axis.top(r)) as f32;
            let bounds = |at| layout::bounds(sh, at, rows.as_deref().map(Vec::as_slice));
            let area_rect = |part, a: Coord, b: Coord| {
                let origin = panes.origin(part);
                Rect::from_min_size(
                    pos2(origin.x + xs[a.1], (origin.y as f64 + axis.top(a.0)) as f32),
                    vec2(
                        xs[b.1 + 1] - xs[a.1],
                        (axis.top(b.0 + 1) - axis.top(a.0)) as f32,
                    ),
                )
            };
            let cell = |part, at: Coord| {
                let (a, b) = bounds(at);
                area_rect(part, a, b)
            };
            let part = panes.part(v.grid.at);
            let selected = cell(part, v.grid.at);
            let visible_area = panes.clip(part);
            v.grid.visible_at = visible_area.contains(selected.center()).then_some((
                v.index,
                v.grid.at,
                grid.size(),
            ));
            if v.jump {
                u.scroll_to_rect(panes.reveal(selected, v.grid.at, heads), None);
                v.jump = false;
            }
            let first = axis
                .row(f64::from(vp.top()) + f64::from(panes.size.y), row_count)
                .max(pin_rows)
                .min(row_count);
            let last = (axis.row(f64::from(vp.bottom()), row_count) + 2).min(row_count);
            let left = xs
                .partition_point(|x| *x <= vp.left() + panes.size.x)
                .saturating_sub(1)
                .max(pin_cols);
            let right = xs.partition_point(|x| *x < vp.right()).min(col_count);
            let visible = |range: std::ops::Range<usize>| {
                if rows.is_none() && sh.has_hidden_rows() {
                    sh.visible_rows(range).collect::<Vec<_>>()
                } else {
                    range.collect::<Vec<_>>()
                }
            };
            let body = visible(first..last);
            let fixed = visible(0..pin_rows);
            let visible = body.iter().chain(&fixed).copied();
            if let Some(rows) = &rows {
                v.grid
                    .viewport
                    .projected(u.ctx(), sh, rows, first..last, v.grid.at.0, pin_rows);
            } else {
                v.grid
                    .viewport
                    .update(u.ctx(), sh, first..last, v.grid.at.0, moving, pin_rows);
            }
            let show_grid = v.grid.grid_lines.unwrap_or_else(|| sh.show_grid_lines());
            let mut rules: [BorderLines; 4] = std::array::from_fn(|_| BorderLines::default());
            for view_row in visible.clone() {
                let physical = real((view_row, 0)).0;
                let mut needed = 0_f32;
                if !sh.ready(physical) {
                    missing = true;
                    continue;
                }
                let first_visible = if view_row < pin_rows {
                    fixed.first()
                } else {
                    body.first()
                };
                for (mut next, right) in [(left, right), (0, pin_cols)] {
                    if next >= right {
                        continue;
                    }
                    let part = panes.part((view_row, next));
                    let clip = panes.clip(part);
                    let p = u.painter().with_clip_rect(clip);
                    while next < right {
                        if sh.column_hidden(next) {
                            next += 1;
                            continue;
                        }
                        let ((r, c), end) = bounds((view_row, next));
                        next = end.1 + 1;
                        // Paint one complete, clipped rectangle, even when its
                        // anchor has scrolled out of view.
                        if r != view_row
                            && Some(&view_row) != first_visible
                            && !(sh.row_hidden(r) && sh.visible_row(r, false) == Some(view_row))
                        {
                            continue;
                        }
                        let at = real((r, c));
                        if r != view_row && !sh.ready(at.0) {
                            v.grid.viewport.request(u.ctx(), sh, at.0..at.0 + 1, at.0);
                            missing = true;
                            continue;
                        }
                        let rect = area_rect(part, (r, c), end);
                        let clipped = rect.intersect(clip);
                        if !clipped.is_positive() {
                            continue;
                        }
                        let mut f = sh.display_style(at);
                        let bar = v.grid.conditional.apply(sh, at, &mut calc, &mut f);
                        if f.borders != Default::default() {
                            rules[part].add(borders::bounds(rect), f.borders);
                        }
                        if let Some(col) = f.fill {
                            p.rect_filled(rect, 0, rgb(col));
                        }
                        if let Some(bar) = bar {
                            conditional::bar(&p, rect, bar);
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
                        if v.find.cell_hit(v.index, r, c) {
                            p.rect_filled(rect.shrink(1.), 0, rgb(0xffc441).fade(0.22));
                        }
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
                                sheet_ink(f.color, f.fill.is_some() || duplicate),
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
                                if f.fill.is_some() { rgb(0xc7423b) } else { RED }
                            } else {
                                sheet_ink(f.color, f.fill.is_some())
                            };
                            let numeric = !sh.is_literal(at)
                                && (s.parse::<f64>().is_ok()
                                    || sh.input(at).parse::<f64>().is_ok());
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
                        if (r, c) == v.grid.at && v.grid.inline && panes.part((r, c)) == part {
                            edit_rect = Some(clipped);
                        } else {
                            let resp = u
                                .interact(
                                    clipped,
                                    u.id().with((part, at)),
                                    Interaction::click_and_drag(),
                                )
                                .on_hover_cursor(Cursor::Cell);
                            menu.show(&resp, (r, c), context::Target::Cell, sh, at);
                            let drag = resp.primary_drag_began();
                            let grip = can_drag
                                && resp.drag_origin().or_else(|| resp.hover_pos()).is_some_and(
                                    |pos| {
                                        relocate::Drag::near(
                                            area_rect(part, areas[0].lo, areas[0].hi),
                                            pos,
                                        )
                                    },
                                );
                            if grip && let Some(press) = resp.drag_origin() {
                                v.grid.relocation = Some(relocate::Drag::start(
                                    areas[0],
                                    press,
                                    coordinate(press),
                                    |at| cell(panes.part(at), at),
                                    u.input(|i| i.modifiers.command),
                                ));
                                v.grid.drag_time = None;
                            } else if resp.clicked() || drag {
                                selection = Some((
                                    (r, c),
                                    resp.double_clicked(),
                                    drag,
                                    u.input(|i| i.modifiers),
                                ));
                            }
                            if grip {
                                resp.on_hover_cursor(Cursor::Grab)
                                    .on_hover_text(shortcut("拖动选区边框移动，按住 ⌘ 拖动复制"));
                            } else if let Some(note) = warning {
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
                }
                if let Some(delta) = axis.adjustment(view_row, physical, needed) {
                    adjustments.push((view_row, delta));
                }
            }
            let cut = clipboard::source(u.ctx(), sh, v)
                .filter(|(_, hi)| hi.1 < col_count && hi.0 < row_count);
            for (part, edges) in rules.iter().enumerate() {
                let clip = panes.clip(part);
                if !clip.is_positive() {
                    continue;
                }
                borders::paint(u.painter(), edges, clip, z);
                if let Some((lo, hi)) = cut {
                    u.painter().with_clip_rect(clip).rect_stroke(
                        area_rect(part, lo, hi).shrink(2.),
                        0,
                        Stroke::new(1.5, rgb(0xc35a14)),
                        StrokeKind::Inside,
                    );
                }
            }
            if let Some(pick) = v.grid.ref_pick.as_mut()
                && let Some((at, _, _, _)) = selection.take()
            {
                pick.start = Some(at);
                pick.end = at;
                v.grid.inline = false;
                edit_rect = None;
                u.ctx().request_repaint();
            }
            if let Some((at, dbl, drag, mods)) = selection {
                brush_gesture = true;
                v.graphic.close();
                let append = mods.command && !mods.shift;
                let ok = if mods.shift {
                    v.grid.extend_to(at, true);
                    true
                } else {
                    v.grid.pick(at, at, append, !drag)
                };
                v.grid.dragging = ok && drag;
                v.grid.drag_time = None;
                if !ok {
                    v.message(format!("最多同时选择 {} 个区域", selection::MAX_AREAS));
                } else if dbl
                    && v.grid.brush.is_none()
                    && !append
                    && !mods.shift
                    && !sh.locked(real(at))
                {
                    v.grid.edit(sh)
                }
                u.ctx().request_repaint();
            }
            let handle = if v.grid.brush.is_none()
                && areas.len() == 1
                && selection.is_none()
                && v.grid.ref_pick.is_none()
                && !v.grid.dragging
                && v.grid.header_drag.is_none()
                && !v.grid.preparing()
                && !v.grid.inline
                && !v.grid.expanded
                && v.graphic.target.is_none()
                // Protection may follow a million rows. Just drawing the fill
                // handle must not complete that index on the UI thread. Its
                // command uses the same cancellable edit check as typing.
                && (!sh.complete() || !sh.readonly())
                && !u.ctx().wants_keyboard_input()
            {
                let a = areas[0];
                let part = panes.part(a.hi);
                v.grid
                    .fill_handle
                    .interact(u, cell(part, a.hi).max, panes.clip(part))
            } else {
                None
            };
            if handle.as_ref().is_some_and(Hit::primary_drag_began) {
                v.grid.drag_time = None;
            }
            if handle.is_some()
                || v.grid.dragging
                || v.grid.ref_pick.as_ref().is_some_and(|r| r.start.is_some())
            {
                if let Some(pos) = u.input(|i| i.pointer.interact_pos())
                    && cells.is_positive()
                {
                    let pos = panes.drag_point(u, grid, pos, &mut v.grid.drag_time);
                    let to = bounds(coordinate(pos)).0;
                    if let Some(hit) = &handle {
                        let a = areas[0];
                        let part = panes.part(a.hi);
                        filling = fill::Gesture::new(
                            hit,
                            u,
                            a,
                            to,
                            pos,
                            cell(part, a.lo).union(cell(part, a.hi)),
                        );
                    } else if let Some(pick) = v.grid.ref_pick.as_mut() {
                        pick.end = to;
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
            let mut preview = None;
            if let Some(mut drag) = v.grid.relocation.take()
                && can_drag
                && selection.is_none()
                && u.is_enabled()
                && cells.is_positive()
                && let Some(pos) = u.input(|i| i.pointer.interact_pos())
                && !u.input(|i| i.key_pressed(Key::Escape))
            {
                let held = u.input(|i| i.pointer.primary_down());
                let cursor = panes.drag_point(u, grid, pos, &mut v.grid.drag_time);
                let intent = drag.update(u, cursor, coordinate);
                if held {
                    v.grid.relocation = Some(drag);
                    u.ctx().set_cursor_icon(Cursor::Grabbing);
                    preview = intent.map(|item| (item, cursor));
                } else if u.input(|i| i.pointer.any_released()) && cells.contains(pos) {
                    drop_intent = intent;
                }
            }
            for part in 0..4 {
                let clip = panes.clip(part);
                if !clip.is_positive() {
                    continue;
                }
                let p = u.painter().with_clip_rect(clip);
                if let Some((intent, _)) = preview {
                    let a = intent.to;
                    let hi = (a.hi.0.min(row_count - 1), a.hi.1.min(col_count - 1));
                    intent.outline(&p, area_rect(part, a.lo, hi));
                }
                if let Some(gesture) = filling {
                    let a = gesture.range();
                    let rr = cell(part, a.lo).union(cell(part, a.hi));
                    p.rect_filled(rr, 0, GREEN.fade(0.06));
                    p.rect_stroke(rr, 0, Stroke::new(1.5, GREEN), StrokeKind::Inside);
                }
                if let Some(pick) = v.grid.ref_pick.as_ref()
                    && let Some(a) = pick.start
                {
                    let rr = cell(part, a).union(cell(part, pick.end));
                    p.rect_filled(rr, 0, rgb(0x1764d9).fade(0.09));
                    p.rect_stroke(rr, 0, Stroke::new(2., rgb(0x1764d9)), StrokeKind::Inside);
                }
                for (i, &a) in areas.iter().enumerate() {
                    let active = i + 1 == areas.len();
                    let rr = cell(part, a.lo).union(cell(part, a.hi));
                    let color = a.color();
                    p.rect_stroke(
                        rr,
                        0,
                        Stroke::new(if active { 2.4_f32 } else { 2. }, color),
                        StrokeKind::Inside,
                    );
                    if active {
                        p.rect_filled(Rect::from_center_size(rr.max, Delta::splat(6.)), 0, color);
                    }
                }
                graphics::Canvas {
                    start: panes.origin(part),
                    xs: &xs,
                    axis: &axis,
                    scale: z / 0.75,
                    clip,
                }
                .draw(u, v, drawings, part);
            }
            if let Some((intent, pos)) = preview {
                intent.hint(u, cells, pos);
            }
            let header = u.painter().with_clip_rect(grid);
            for c in (left..right).chain(0..pin_cols) {
                if sh.column_hidden(c) {
                    continue;
                }
                let part = panes.part((0, c));
                let mut strip = panes.clip(part);
                strip.min.y = grid.top();
                strip.max.y = cells.top();
                let header = header.with_clip_rect(strip);
                let r = Rect::from_min_size(
                    pos2(panes.origin(part).x + xs[c], grid.top()),
                    vec2(xs[c + 1] - xs[c], heads.y),
                );
                let hitbox = r.shrink2(vec2(4.5, 0.)).intersect(strip);
                if hitbox.is_positive() {
                    let resp = u
                        .interact(
                            hitbox,
                            u.id().with(("col-menu", c)),
                            Interaction::click_and_drag(),
                        )
                        .on_hover_cursor(Cursor::PointingHand);
                    menu.show(&resp, (0, c), context::Target::Column, sh, real((0, c)));
                }
                selection::paint_header(&header, r, column(c), &areas, c, false);
                if v.grid
                    .filter
                    .header(u, &header, r, strip, c, areas.len() > 1)
                {
                    filter_col = Some(c);
                }
                if (!sh.complete() || !sh.readonly()) && r.right() > strip.left() + 2. {
                    let handle = Rect::from_center_size(r.right_center(), vec2(9., heads.y))
                        .intersect(strip.expand(3.));
                    if !handle.is_positive() {
                        continue;
                    }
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
                    sizing::Divider::Column(c).interact(&resp, r, v, &mut auto_fit);
                }
            }
            for r in visible {
                let mut bounds = panes.clip(panes.part((r, 0)));
                bounds.min.x = grid.left();
                bounds.max.x = cells.left();
                let header = header.with_clip_rect(bounds);
                let rect =
                    Rect::from_min_size(pos2(grid.left(), row_y(r)), vec2(heads.x, axis.height(r)));
                let can_resize = !v.grid.projected() && (!sh.complete() || !sh.readonly());
                let grip = (rect.height() * 0.24).min(4.5);
                let hitbox = if can_resize {
                    rect.shrink2(vec2(0., grip)).intersect(bounds)
                } else {
                    rect.intersect(bounds)
                };
                if hitbox.is_positive() {
                    let resp = u
                        .interact(
                            hitbox,
                            u.id().with(("row-menu", r)),
                            Interaction::click_and_drag(),
                        )
                        .on_hover_cursor(Cursor::PointingHand);
                    menu.show(&resp, (r, 0), context::Target::Row, sh, real((r, 0)));
                }
                selection::paint_header(&header, rect, real((r, 0)).0 + 1, &areas, r, true);
                if can_resize && rect.bottom() > bounds.top() + 1. {
                    let handle =
                        Rect::from_center_size(rect.center_bottom(), vec2(heads.x, grip * 2.))
                            .intersect(bounds.expand(2.));
                    if !handle.is_positive() {
                        continue;
                    }
                    let response = u
                        .interact(
                            handle,
                            u.id().with(("resize-row", r)),
                            Interaction::click_and_drag(),
                        )
                        .on_hover_cursor(Cursor::ResizeVertical);
                    if response.hovered() || response.dragged() {
                        line(&header, rect.left_bottom(), rect.right_bottom(), GREEN);
                    }
                    sizing::Divider::Row(r).interact(&response, rect, v, &mut auto_fit);
                }
            }
            frame(&header, Rect::from_min_size(grid.min, heads), 0, PALE, LINE);
            panes.separators(&header, grid);
            if cells.is_positive() {
                menu.drag_header(u, v, grid, &panes, coordinate);
            }
            if selection.is_none() {
                validation_pick = validation::arrow(u, v, sh, selected, visible_area);
            }
        });
    if v.grid.original.is_none() {
        validation::finish(v, sh);
    }
    if let Some(choice) = validation_pick {
        choice.apply(v, sh);
    }
    if !adjustments.is_empty() {
        for (r, delta) in adjustments {
            measured.add(r, delta);
        }
        v.jump |= moving;
        ui.ctx().request_repaint();
    }
    v.grid.measured = measured;
    functions::range::release(ui, v, sh);
    if brush_gesture
        && v.grid.brush.is_some()
        && !v.grid.dragging
        && ui.input(|i| i.pointer.any_released())
    {
        formatting::paint(v, sh);
    }
    if let Some(gesture) = filling {
        gesture.stop(v, sh);
    }
    if let Some(divider) = auto_fit {
        divider.fit(ui, v, sh, before, after, used);
    }
    sizing::drag(ui, grid, v, sh);
    if let Some(col) = filter_col {
        filter::edit_header(v, col, ui.ctx());
    }
    if let Some(intent) = drop_intent {
        let sheets = before
            .iter()
            .chain(std::iter::once(&*sh))
            .chain(after.iter())
            .cloned()
            .collect();
        if let Err(error) = prepare::drag_cells(v, sheets, intent) {
            v.message(error.to_string());
        }
        ui.ctx().request_repaint();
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
                (r.left() + 165.).max(r.right()).min(grid.right()),
                r.bottom(),
            ),
        );
        frame(ui.painter(), rect, 0, WHITE, GREEN);
        input(ui, rect.shrink2(vec2(6., 1.)), sh, v, true);
    }
    let (lo, hi) = v.grid.region();
    let mut calc = Calc::grid(sh, before, after, &computed);
    let multiple = v.grid.multiple();
    if !multiple && lo == hi || missing || v.grid.viewport.edge.is_some() {
        v.grid.statistics = Default::default();
    }
    let summary = if missing || v.grid.viewport.edge.is_some() {
        let n = sh.indexed_through();
        let note = format!("按需读取中 · 已索引至第 {n} 行");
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
    } else if multiple || lo != hi {
        let selected = v.grid.areas();
        v.grid
            .statistics
            .update(ui.ctx(), selected, rows.clone(), sh, &mut calc)
    } else if !sh.ready(v.grid.physical(v.grid.at).0) {
        "正在读取选中单元格…".into()
    } else {
        let lo = real(lo);
        if sh.locked(lo) {
            "此单元格只读".into()
        } else if let Some(rule) = sh.validation(lo) {
            if rule.prompt.is_empty() {
                rule.kind.description()
            } else {
                truncate(&rule.prompt, 48)
            }
        } else if sh.is_formula(lo)
            && let Err(e @ (CalcError::Pending | CalcError::Unsupported | CalcError::Limit)) =
                calc.value(lo)
        {
            let reason = match e {
                CalcError::Pending => "正在后台重算",
                CalcError::Limit => "公式超过计算上限",
                _ => "未支持的公式",
            };
            if calc.fallback(lo).is_some() {
                format!("{reason}，显示文件中的缓存值")
            } else {
                format!("{reason}，原式保留")
            }
        } else {
            "双击或直接输入以编辑".into()
        }
    };
    let cut = clipboard::source(ui.ctx(), sh, v);
    let summary = if v.grid.brush.is_some() {
        "格式刷  ·  点按或拖选目标区域，Esc 取消".to_owned()
    } else if let Some(gesture) = filling {
        gesture.status(rows.as_deref().map(Vec::as_slice))
    } else if let Some((from, to)) = cut {
        let a = address(real(from));
        let origin = if from == to {
            a
        } else {
            format!("{a}:{}", address(real(to)))
        };
        format!("待移动 {origin} · 选择目标后粘贴，Esc 取消")
    } else if sh.has_hidden_rows() || sh.has_hidden_columns() {
        format!("含隐藏行列  ·  {summary}")
    } else {
        summary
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
        v.grid.recalc.schedule(ui.ctx(), b, v.index, pending_cells);
    }
    menu.apply(ui, b, v);
    if let Some(result) = filtered {
        if lo == hi && !multiple && cut.is_none() {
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
