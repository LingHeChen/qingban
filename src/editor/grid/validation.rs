//! Selection rules and strict input use the existing edit transaction. No
//! workbook writes happen while a user composes an incomplete list item.
use super::*;
use qingban::office::sheet::{Validation, ValidationKind as Kind};

#[derive(Default)]
pub(super) struct State {
    dialog: Option<Box<Dialog>>,
    draft: Option<Draft>,
    popup: Option<Options>,
}
struct Draft {
    sheet: usize,
    at: Coord,
    value: String,
}
struct Options {
    key: (usize, Coord, u64),
    values: Result<Vec<String>, String>,
    query: String,
}
impl State {
    pub(super) fn is_open(&self) -> bool {
        self.dialog.is_some()
    }
    pub(super) fn discard(&mut self) {
        self.draft = None
    }
}
impl GridState {
    pub(in crate::editor) fn has_validation_draft(&self) -> bool {
        self.validation.draft.is_some()
    }
    pub(in crate::editor) fn cancel_validation_draft(&mut self) -> bool {
        if self.validation.draft.take().is_none() {
            return false;
        }
        self.expanded = false;
        self.reset();
        true
    }
}
pub(in crate::editor) fn commit_validation(tab: &mut Tab) -> bool {
    if !tab.view.grid.has_validation_draft() {
        return true;
    }
    let Body::Sheet(book) = &mut tab.body else {
        return false;
    };
    if !before_switch(&mut tab.view, book) {
        return false;
    }
    tab.record();
    true
}
pub(super) fn before_switch(v: &mut View, book: &mut Book) -> bool {
    let Some(draft) = v.grid.validation.draft.as_ref() else {
        return true;
    };
    let Some(sheet) = book
        .sheets
        .get_mut(draft.sheet)
        .filter(|_| v.index == draft.sheet)
    else {
        v.message("工作表已变化，请按 Esc 取消当前输入");
        return false;
    };
    if let Err(e) = sheet.validate_input(draft.at, &draft.value) {
        v.message(format!("{e} · 请修正或按 Esc 取消"));
        v.grid.focus = true;
        return false;
    }
    if !finish(v, sheet) {
        return false;
    }
    v.grid.expanded = false;
    v.grid.reset();
    true
}
pub(super) fn stage(v: &mut View, sh: &Sheet, value: String) -> Option<String> {
    let at = v.grid.physical(v.grid.at);
    if sh.validation(at).is_some_and(|v| v.strict) {
        v.grid.validation.draft = Some(Draft {
            sheet: v.index,
            at,
            value,
        });
        return None;
    }
    Some(value)
}
pub(super) fn text(v: &View, sh: &Sheet, at: Coord) -> String {
    if let Some(d) = &v.grid.validation.draft
        && d.sheet == v.index
        && d.at == at
    {
        return d.value.clone();
    }
    sh.input(at).into_owned()
}
pub(super) fn finish(v: &mut View, sh: &mut Sheet) -> bool {
    let Some(draft) = v.grid.validation.draft.take() else {
        return true;
    };
    if draft.sheet != v.index {
        return false;
    }
    if let Err(e) = sh.validate_input(draft.at, &draft.value) {
        v.message(format!("{e} · 已保留原值"));
        return false;
    }
    if sh.input(draft.at) == draft.value {
        return true;
    }
    if sh.set(draft.at, draft.value) {
        v.edit()
    } else {
        v.message("此单元格已无法编辑，已保留原值");
        return false;
    }
    true
}
/// Preflight the whole selection. A blocked item at the bottom of a large
/// selection must not leave a half-cleared table above it.
pub(super) fn clear(v: &mut View, sh: &mut Sheet) {
    let areas = v.grid.areas();
    if areas.iter().map(|a| region_size(a.lo, a.hi)).sum::<usize>() > 100_000 {
        v.message("选区过大，请分批操作");
        return;
    }
    prepare::change(v, sh, move |v, sh| {
        let mut cells = vec![];
        for a in areas {
            for r in a.lo.0..=a.hi.0 {
                for c in a.lo.1..=a.hi.1 {
                    let at = v.grid.physical((r, c));
                    if sh.cell_hidden(at) || sh.locked(at) || sh.input(at).is_empty() {
                        continue;
                    }
                    if let Err(e) = sh.validate_input(at, "") {
                        v.message(format!("{e} · 已取消清空"));
                        return;
                    }
                    cells.push(at);
                }
            }
        }
        if sh.load_error().is_some() {
            v.message("选区读取失败，已取消清空");
            return;
        }
        let mut changed = false;
        for at in cells {
            changed |= sh.set(at, String::new());
        }
        if changed {
            v.edit();
        }
    });
}

pub(super) fn menu(ui: &mut Pane, v: &mut View, sh: &mut Sheet) {
    if sh.is_csv() || sh.chart_sheet() {
        return;
    }
    let valid = !v.grid.empty_projection()
        && !v.grid.projected()
        && !v.grid.preparing()
        && !v.grid.filter.busy();
    let hit = ui.add_enabled(valid, Button::new("数据验证与下拉列表…"));
    if !valid {
        hit.on_disabled_hover_text("请先恢复原表并完成当前编辑");
        return;
    }
    if hit.clicked() {
        ui.close();
        open(v, sh);
    }
}
pub(super) fn open(v: &mut View, sh: &mut Sheet) {
    let areas = v
        .grid
        .areas()
        .into_iter()
        .map(|a| (a.lo, a.hi))
        .collect::<Vec<_>>();
    let at = v.grid.physical(v.grid.at);
    if v.grid.projected() {
        v.message("请先恢复原表再修改验证规则");
        return;
    }
    prepare::change(v, sh, move |v, sh| {
        if let Err(e) = sh.check_validation_areas(&areas) {
            v.message(e.to_string());
            return;
        }
        let mut state = Dialog::new(v.index, areas);
        if let Some(existing) = sh.validation(at) {
            state.read(existing)
        }
        v.grid.validation.dialog = Some(Box::new(state));
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    List,
    Source,
    Whole,
    Decimal,
    Length,
}
struct Dialog {
    sheet: usize,
    areas: Vec<(Coord, Coord)>,
    mode: Mode,
    items: String,
    source: String,
    min: String,
    max: String,
    prompt: String,
    error: String,
    allow_blank: bool,
    strict: bool,
    dropdown: bool,
    issue: String,
    focus: bool,
}
impl Dialog {
    fn new(sheet: usize, areas: Vec<(Coord, Coord)>) -> Self {
        Self {
            sheet,
            areas,
            mode: Mode::List,
            items: String::new(),
            source: String::new(),
            min: String::new(),
            max: String::new(),
            prompt: String::new(),
            error: String::new(),
            allow_blank: true,
            strict: true,
            dropdown: true,
            issue: String::new(),
            focus: true,
        }
    }
    fn read(&mut self, v: &Validation) {
        self.allow_blank = v.allow_blank;
        self.strict = v.strict;
        self.dropdown = v.dropdown;
        self.prompt.clone_from(&v.prompt);
        self.error.clone_from(&v.error);
        match &v.kind {
            Kind::List(items) => self.items = items.join("\n"),
            Kind::Source(a, b) => {
                self.mode = Mode::Source;
                self.source = format!("{}:{}", address(*a), address(*b));
            }
            Kind::Whole(a, b) | Kind::Decimal(a, b) => {
                self.mode = if matches!(v.kind, Kind::Whole(..)) {
                    Mode::Whole
                } else {
                    Mode::Decimal
                };
                self.min = a.to_string();
                self.max = b.to_string();
            }
            Kind::Length(a, b) => {
                self.mode = Mode::Length;
                self.min = a.to_string();
                self.max = b.to_string();
            }
        }
    }
    fn rule(&self) -> Result<Validation> {
        let kind = match self.mode {
            Mode::List => {
                let mut seen = std::collections::HashSet::new();
                let values = self
                    .items
                    .split(['\r', '\n', ',', '，'])
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && seen.insert(s.to_lowercase()))
                    .map(str::to_owned)
                    .collect();
                Kind::List(values)
            }
            Mode::Source => Kind::source(&self.source)?,
            Mode::Whole | Mode::Decimal => {
                let a = self.min.trim().parse().context("请填写最小值")?;
                let b = self.max.trim().parse().context("请填写最大值")?;
                if self.mode == Mode::Whole {
                    Kind::Whole(a, b)
                } else {
                    Kind::Decimal(a, b)
                }
            }
            Mode::Length => Kind::Length(
                self.min.trim().parse().context("请填写最小长度")?,
                self.max.trim().parse().context("请填写最大长度")?,
            ),
        };
        Ok(Validation {
            kind,
            allow_blank: self.allow_blank,
            strict: self.strict,
            dropdown: self.dropdown,
            prompt: self.prompt.trim().into(),
            error: self.error.trim().into(),
        })
    }
    fn draw(&mut self, u: &mut Pane, submit: &mut Option<bool>, cancel: &mut bool) {
        let width = (u.ctx().content_rect().width() - 64.).clamp(320., 408.);
        u.set_width(width);
        u.spacing_mut().item_spacing = vec2(9., 7.);
        u.horizontal(|u| {
            u.label(Caption::new("数据验证").font(heavy(18.)));
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                *cancel = tool(u, Icon::Close, "取消   Esc");
            });
        });
        let selected = self
            .areas
            .iter()
            .map(|&(a, b)| {
                if a == b {
                    address(a)
                } else {
                    format!("{}:{}", address(a), address(b))
                }
            })
            .collect::<Vec<_>>()
            .join("、");
        u.label(
            Caption::new(format!("应用到  {}", truncate(&selected, 34)))
                .size(13.)
                .color(SUB),
        )
        .on_hover_text(selected);
        let modes = [
            (Mode::List, "下拉列表"),
            (Mode::Source, "引用本表区域"),
            (Mode::Whole, "整数范围"),
            (Mode::Decimal, "数值范围"),
            (Mode::Length, "文本长度"),
        ];
        let name = modes.iter().find(|(m, _)| *m == self.mode).unwrap().1;
        Choice::from_id_salt("validation-kind")
            .width(width)
            .selected_text(name)
            .show_ui(u, |u| {
                u.set_min_width(width - 20.);
                for (m, label) in modes {
                    if u.selectable_value(&mut self.mode, m, label).changed() {
                        self.issue.clear();
                        self.focus = true
                    }
                }
            });
        match self.mode {
            Mode::List => {
                let id = u.id().with("items");
                if self.focus {
                    edit::focus(u, id, 0, self.items.chars().count())
                }
                Scroller::vertical()
                    .id_salt("validation-list-editor")
                    .max_height(103.)
                    .show(u, |u| {
                        let out = TextField::multiline(&mut self.items)
                            .id(id)
                            .desired_width(width - 20.)
                            .desired_rows(3)
                            .char_limit(1024)
                            .hint_text("每行一个选项，也可用逗号分隔")
                            .font(font(14.))
                            .show(u);
                        self.focus &= !out.response.has_focus();
                        menus::text(&out, &self.items);
                    });
                note(u, "选项合计最多 255 个字符，更长的列表可以引用本表区域。");
            }
            Mode::Source => {
                input(u, &mut self.source, "来源区域，如 D2:D30", width);
                note(
                    u,
                    "本表单行或单列，最多 2048 格。内容随来源变化，忽略空白与重复项。",
                );
            }
            _ => {
                u.horizontal(|u| {
                    input(u, &mut self.min, "最小值", (width - 12.) / 2.);
                    input(u, &mut self.max, "最大值", (width - 12.) / 2.);
                });
                note(u, "包含上下限，已有单元格内容保持原样。");
            }
        }
        u.horizontal(|u| {
            u.checkbox(&mut self.allow_blank, "允许空白");
            u.checkbox(&mut self.strict, "拒绝无效输入");
            if matches!(self.mode, Mode::List | Mode::Source) {
                u.checkbox(&mut self.dropdown, "显示下拉箭头");
            }
        });
        input(u, &mut self.prompt, "选中单元格时的提示（可选）", width);
        if self.strict {
            input(u, &mut self.error, "输入无效时的提示（可选）", width);
        }
        if !self.issue.is_empty() {
            u.label(
                Caption::new(truncate(&self.issue, 34))
                    .size(12.5)
                    .color(RED),
            )
            .on_hover_text(&self.issue);
        }
        u.add_space(3.);
        u.horizontal(|u| {
            if u.button("清除验证")
                .on_hover_text("仅移除选区规则，保留已有内容")
                .clicked()
            {
                *submit = Some(false)
            }
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                if action(u, None, "应用验证", true) {
                    *submit = Some(true)
                }
                *cancel |= action(u, None, "取消", false);
            });
        });
    }
}
fn input(ui: &mut Pane, value: &mut String, hint: &str, width: f32) {
    let id = ui.id().with(hint);
    let t = TextField::singleline(value)
        .id(id)
        .desired_width((width - 10.).max(45.))
        .min_size(vec2(width - 10., 29.))
        .hint_text(hint)
        .font(font(13.5))
        .show(ui);
    menus::text(&t, value);
}
fn note(ui: &mut Pane, text: &str) {
    ui.add(crate::controls::Label::new(Caption::new(text).size(12.).color(SUB)).wrap());
}
pub(super) fn poll(ctx: &CanvasContext, tab: &mut Tab) {
    let v = &mut tab.view;
    let Some(mut dialog) = v.grid.validation.dialog.take() else {
        return;
    };
    let Body::Sheet(book) = &mut tab.body else {
        return;
    };
    if v.index != dialog.sheet {
        return;
    }
    let mut submit = None;
    let mut cancel = false;
    let result = Modal::new(Id::new("sheet-validation"))
        .backdrop_color(Ink::from_black_alpha(42))
        .frame(Frame::new().fill(WHITE).corner_radius(11).inner_margin(20))
        .show(ctx, |u| dialog.draw(u, &mut submit, &mut cancel));
    if cancel || result.should_close() {
        ctx.memory_mut(|m| m.stop_text_input());
    } else if let Some(set) = submit {
        let sh = &mut book.sheets[v.index];
        match set
            .then(|| dialog.rule())
            .transpose()
            .and_then(|rule| sh.set_validation(&dialog.areas, rule))
        {
            Ok(changed) => {
                ctx.memory_mut(|m| m.stop_text_input());
                v.grid.reset();
                if changed {
                    v.edit();
                    v.message(if set {
                        "已应用数据验证"
                    } else {
                        "已清除验证，原内容已保留"
                    });
                    tab.record();
                } else {
                    v.message("选区内没有可清除的验证规则")
                }
            }
            Err(e) => {
                dialog.issue = e.to_string();
                v.grid.validation.dialog = Some(dialog);
            }
        }
    } else {
        v.grid.validation.dialog = Some(dialog);
        return;
    }
    ctx.request_repaint();
}

pub(super) enum Pick {
    Value(Coord, String),
    Clear(Coord),
    Edit,
}
impl Pick {
    pub(super) fn apply(self, v: &mut View, sh: &mut Sheet) {
        let result = match self {
            Self::Edit => return open(v, sh),
            Self::Value(at, value) => sh.pick_validation(at, &value),
            Self::Clear(at) => sh.validate_input(at, "").map(|_| sh.set(at, String::new())),
        };
        match result {
            Ok(true) => {
                v.grid.reset();
                v.edit()
            }
            Err(e) => v.message(e.to_string()),
            _ => {}
        }
    }
}
pub(super) fn arrow(ui: &Pane, v: &mut View, sh: &Sheet, cell: Rect, clip: Rect) -> Option<Pick> {
    if v.grid.inline
        || v.grid.multiple()
        || v.grid.dragging
        || v.grid.brush.is_some()
        || v.grid.ref_pick.is_some()
        || v.grid.at != v.grid.anchor
        || v.grid.preparing()
        || !sh.complete()
    {
        return None;
    }
    let at = v.grid.physical(v.grid.at);
    let validation = sh.validation(at)?;
    if !validation.dropdown || !validation.kind.list() || sh.locked(at) {
        return None;
    }
    let w = cell.width().min(24.);
    let h = (cell.height() - 3.).min(23.);
    if w < 14. || h < 13. {
        return None;
    }
    let r = Rect::from_center_size(cell.right_center() - vec2(w / 2. + 1., 0.), vec2(w - 2., h));
    if !clip.contains(r.center()) {
        return None;
    }
    let key = (v.index, at, v.revision);
    let hit = ui
        .interact(
            r.intersect(clip),
            ui.id().with(("validation-arrow", key)),
            Interaction::click(),
        )
        .on_hover_cursor(Cursor::PointingHand);
    let p = ui.painter().with_clip_rect(clip);
    p.rect_filled(
        r,
        3,
        if hit.hovered() || hit.context_menu_opened() {
            MINT
        } else {
            PALE
        },
    );
    on_center(&p, Icon::Down, r.center(), 15., GREEN);
    let hit = hit.on_hover_text(if validation.prompt.is_empty() {
        "从列表中选择"
    } else {
        &validation.prompt
    });
    let mut choice = None;
    let content = |u: &mut Pane| {
        if v.grid
            .validation
            .popup
            .as_ref()
            .is_none_or(|s| s.key != key)
        {
            v.grid.validation.popup = Some(Options {
                key,
                values: sh.validation_options(at).map_err(|e| e.to_string()),
                query: String::new(),
            });
        }
        let state = v.grid.validation.popup.as_mut().unwrap();
        u.set_min_width(219.);
        match &state.values {
            Ok(values) => {
                if values.len() > 12 {
                    input(u, &mut state.query, "搜索选项", 212.);
                }
                let current = sh.literal_text(at);
                let query = state.query.to_lowercase();
                let visible = values
                    .iter()
                    .filter(|s| query.is_empty() || s.to_lowercase().contains(&query))
                    .collect::<Vec<_>>();
                if visible.is_empty() {
                    note(u, "没有可选项");
                }
                let selected = visible.iter().position(|s| s.as_str() == current);
                Scroller::vertical()
                    .id_salt(("validation-items", key, &query))
                    .max_height(223.)
                    .show_rows(u, 28., visible.len(), |u, range| {
                        for i in range {
                            let s = visible[i];
                            let (line, hit) = u.allocate_exact_size(
                                vec2((u.available_width() - 10.).max(60.), 28.),
                                Interaction::click(),
                            );
                            let on = Some(i) == selected;
                            if on || hit.hovered() {
                                u.painter()
                                    .rect_filled(line, 3, if on { MINT } else { HOVER });
                            }
                            label(
                                u.painter(),
                                line.left_center() + vec2(6., 0.),
                                Align2::LEFT_CENTER,
                                truncate(s, 18),
                                font(13.5),
                                if on { GREEN } else { TEXT },
                            );
                            if on {
                                on_center(
                                    u.painter(),
                                    Icon::Check,
                                    line.right_center() - vec2(12., 0.),
                                    14.,
                                    GREEN,
                                )
                            }
                            if hit
                                .on_hover_cursor(Cursor::PointingHand)
                                .on_hover_text(s)
                                .clicked()
                            {
                                choice = Some(Pick::Value(at, s.clone()));
                                u.close();
                            }
                        }
                    });
            }
            Err(e) => note(u, e),
        }
        u.separator();
        u.horizontal(|u| {
            if validation.allow_blank && u.button("清空值").clicked() {
                choice = Some(Pick::Clear(at));
                u.close()
            }
            if !v.grid.projected() && u.button("编辑下拉列表…").clicked() {
                choice = Some(Pick::Edit);
                u.close()
            }
        });
    };
    if hit.secondary_clicked() {
        hit.context_menu(content);
    } else {
        hit.dropdown_menu(content);
    }
    if !hit.context_menu_opened() {
        v.grid.validation.popup = None
    }
    choice
}
