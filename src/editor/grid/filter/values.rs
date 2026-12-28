//! A picker works on a private query until Apply. Other criteria remain in
//! effect when counting choices. Long columns are scanned off the UI thread.
use super::*;
use qingban::office::sheet::query::ValueList;
use std::{collections::BTreeSet, time::Instant};

struct Scan {
    progress: Arc<Progress>,
    handle: JoinHandle<Result<ValueList>>,
}
impl Drop for Picker {
    fn drop(&mut self) {
        self.stop();
    }
}
pub(super) struct Picker {
    sheet: usize,
    slot: usize,
    col: usize,
    base: Query,
    version: Option<(u64, usize)>,
    row: usize,
    previous: bool,
    selected: BTreeSet<String>,
    bytes: usize,
    exclude: bool,
    focus: bool,
    search: String,
    scan: Option<Scan>,
    due: Option<Instant>,
    list: Option<ValueList>,
    // An untruncated first scan also answers subsequent searches locally.
    all: bool,
    visible: Vec<usize>,
    reset: bool,
    error: Option<String>,
}

pub(in crate::editor::grid) fn for_column(
    v: &mut View,
    book: &Book,
    col: usize,
    ctx: &CanvasContext,
) {
    let f = &v.grid.filter;
    let mut q = if f.open {
        f.query.clone()
    } else {
        f.applied.clone().unwrap_or_else(|| Query {
            header: Some(suggest_header(&book.sheets[v.index])),
            ..Default::default()
        })
    };
    let slot = q
        .rules
        .iter()
        .position(|r| r.col == col)
        .or_else(|| {
            q.rules
                .iter()
                .position(|r| r.op == Op::Contains && r.value.is_empty())
        })
        .unwrap_or(q.rules.len());
    if slot >= 4 {
        v.message("已有四个筛选条件，请先移除一个");
        v.grid.filter.open = true;
        return;
    }
    if slot == q.rules.len() {
        q.rules.push(Rule::default());
    }
    q.rules[slot].col = col;
    open(v, q, slot, ctx);
}

pub(super) fn from_panel(v: &mut View, slot: usize, ctx: &CanvasContext) {
    open(v, v.grid.filter.query.clone(), slot, ctx);
}

pub(super) fn open(v: &mut View, mut base: Query, slot: usize, ctx: &CanvasContext) {
    if v.grid.preparing() || slot >= base.rules.len() {
        return;
    }
    let rule = base.rules.remove(slot);
    let selected: BTreeSet<_> = match rule.op {
        Op::OneOf | Op::Except => match rule.picks() {
            Ok(values) => values.into_iter().collect(),
            Err(e) => {
                v.message(e.to_string());
                return;
            }
        },
        _ => BTreeSet::new(),
    };
    let previous = rule.op != Op::Contains || !rule.value.is_empty();
    let row = v.grid.physical(v.grid.at).0;
    v.grid.filter.job = None;
    v.grid.filter.picker = Some(Box::new(Picker {
        sheet: v.index,
        col: rule.col,
        slot,
        base,
        row,
        previous,
        version: None,
        bytes: selected.iter().map(String::len).sum(),
        selected,
        exclude: rule.op == Op::Except,
        focus: true,
        search: String::new(),
        scan: None,
        due: Some(Instant::now()),
        list: None,
        all: false,
        visible: Vec::new(),
        reset: true,
        error: None,
    }));
    ctx.memory_mut(|m| m.stop_text_input());
    ctx.request_repaint();
}

pub(super) fn display(s: &str, limit: usize) -> String {
    if s.is_empty() {
        return "（空白）".to_owned();
    }
    // Keep significant whitespace, line breaks and an actual "（空白）"
    // string distinguishable from a blank cell.
    let short: String = s.chars().take(limit + 1).collect();
    let short = truncate(&short, limit)
        .replace("\r\n", "↵")
        .replace(['\r', '\n'], "↵")
        .replace('\t', "⇥");
    if s.starts_with(char::is_whitespace) || s.ends_with(char::is_whitespace) || s == "（空白）"
    {
        format!("「{short}」")
    } else {
        short
    }
}

impl Picker {
    fn stop(&mut self) {
        if let Some(s) = self.scan.take() {
            s.progress.stop.store(true, Relaxed);
        }
    }

    fn refresh(&mut self, ctx: &CanvasContext, force: bool) {
        self.reset = true;
        self.error = None;
        if !force && self.all {
            self.filter_local();
        } else {
            self.stop();
            self.list = None;
            self.all = false;
            self.visible.clear();
            self.due = Some(
                Instant::now()
                    + if force || self.search.is_empty() {
                        Duration::ZERO
                    } else {
                        Duration::from_millis(220)
                    },
            );
        }
        ctx.request_repaint();
    }

    fn filter_local(&mut self) {
        let Some(list) = &self.list else { return };
        let needle = self.search.to_lowercase();
        self.visible = (0..list.items.len())
            .filter(|&i| {
                !self.all || needle.is_empty() || list.items[i].0.to_lowercase().contains(&needle)
            })
            .collect();
    }

    fn update(&mut self, ctx: &CanvasContext, book: &Book) {
        if let Some(when) = self.due {
            if when > Instant::now() {
                ctx.request_repaint_after(when.saturating_duration_since(Instant::now()));
                return;
            }
            self.due = None;
            let source = book.clone();
            let (sheet, col) = (self.sheet, self.col);
            let base = self.base.clone();
            let needle = self.search.clone();
            let wake = ctx.waker();
            let progress = Arc::new(Progress::default());
            let stop = progress.clone();
            match std::thread::Builder::new()
                .name("sheet-filter-choices".into())
                .spawn(move || {
                    let result = source.filter_values(sheet, col, &base, &needle, &stop);
                    wake.request_repaint();
                    result
                }) {
                Ok(handle) => self.scan = Some(Scan { progress, handle }),
                Err(e) => self.error = Some(format!("无法读取此列 · {e}")),
            }
        }
        let Some(scan) = &self.scan else { return };
        if !scan.handle.is_finished() {
            ctx.request_repaint_after(Duration::from_millis(70));
            return;
        }
        let scan = self.scan.take().unwrap();
        match scan
            .handle
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("读取此列时出现异常")))
        {
            Ok(list) => {
                self.all = self.search.is_empty() && !list.truncated;
                self.list = Some(list);
                self.filter_local();
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn set(&mut self, i: usize, on: bool) -> bool {
        let Some(list) = &self.list else { return false };
        let key = &list.items[i].0;
        if !on {
            if self.selected.remove(key) {
                self.bytes -= key.len();
            }
        } else if !self.selected.contains(key) {
            if self.selected.len() >= 10_000 || self.bytes + key.len() > 8 * 1024 * 1024 {
                self.error = Some("所选值过多，已停止勾选。可改用排除模式".into());
                return false;
            }
            self.selected.insert(key.clone());
            self.bytes += key.len();
        }
        true
    }

    fn rows(&mut self, u: &mut Pane) {
        let height = (u.ctx().content_rect().height() - 324.).clamp(84., 272.);
        let Some(list) = &self.list else {
            // Keep the modal at its final height while the reader works.
            // Otherwise its buttons jump under the cursor on every search.
            u.allocate_exact_size(vec2(u.available_width(), height), Interaction::hover());
            return;
        };
        let mut toggle = None;
        let mut scroller = Scroller::vertical()
            .id_salt("value-list")
            .auto_shrink([false, false])
            .max_height(height);
        if std::mem::take(&mut self.reset) {
            scroller = scroller.vertical_scroll_offset(0.);
        }
        u.spacing_mut().item_spacing.y = 2.;
        if self.visible.is_empty() {
            scroller.show(u, |u| {
                u.label(Caption::new("没有匹配项").color(SUB));
            });
        } else {
            scroller.show_rows(u, 30., self.visible.len(), |u, rows| {
                for &i in &self.visible[rows] {
                    let (s, count) = &list.items[i];
                    let selected = self.selected.contains(s);
                    let (r, hit) = u.allocate_exact_size(
                        vec2(u.available_width() - 12., 30.),
                        Interaction::click(),
                    );
                    let p = u.painter();
                    if hit.hovered() || selected {
                        p.rect_filled(r, 4, if selected { MINT } else { HOVER });
                    }
                    let origin = r.left_center() + vec2(14., 0.);
                    let check = Rect::from_center_size(origin, Delta::splat(15.));
                    if selected {
                        p.rect_filled(check, 3, GREEN);
                        on_center(p, Icon::Check, origin, 13., WHITE);
                    } else {
                        p.rect_stroke(check, 3, Stroke::new(1., rgb(0x9fb1b4)), StrokeKind::Inside);
                    }
                    let right = r.right_center() - vec2(7., 0.);
                    let text = display(s, 43);
                    let clip = Rect::from_min_max(r.min, r.max - vec2(78., 0.));
                    label(
                        &p.with_clip_rect(clip),
                        origin + vec2(16., 0.),
                        Align2::LEFT_CENTER,
                        text,
                        font(13.5),
                        if selected { GREEN } else { TEXT },
                    );
                    label(
                        p,
                        right,
                        Align2::RIGHT_CENTER,
                        count.to_string(),
                        font(12.5),
                        SUB,
                    );
                    if hit.hovered() && s.chars().take(25).count() > 23 {
                        hit.on_hover_text(s.chars().take(220).collect::<String>());
                    }
                    if hit.on_hover_cursor(Cursor::PointingHand).clicked() {
                        toggle = Some((i, !selected));
                    }
                }
            });
        }
        u.spacing_mut().item_spacing.y = 7.;
        if let Some((i, on)) = toggle {
            self.error = None;
            self.set(i, on);
            u.ctx().request_repaint();
        }
    }

    fn status(&self) -> (String, Ink) {
        if let Some(e) = &self.error {
            return (truncate(e, 29), RED);
        }
        if let Some(list) = &self.list {
            if list.unavailable > 0 || list.cached {
                let issue = if list.unavailable > 0 {
                    "部分公式未算出"
                } else {
                    "含未重算的缓存值"
                };
                let hint = if list.truncated {
                    " · 列表已截断，请搜索"
                } else {
                    ""
                };
                return (format!("{issue}{hint}"), RED);
            }
            if list.truncated {
                return (
                    format!("已列出 {} 项，可搜索更多值", self.visible.len()),
                    SUB,
                );
            }
            return (
                format!(
                    "{} 项可选   ·   已扫描 {} 行",
                    self.visible.len(),
                    list.scanned
                ),
                SUB,
            );
        }
        let n = self
            .scan
            .as_ref()
            .map_or(0, |s| s.progress.rows.load(Relaxed));
        (format!("正在读取候选值…   {n} 行"), SUB)
    }

    fn draw(&mut self, u: &mut Pane, book: &Book) -> Outcome {
        let mut outcome = Outcome::Pending;
        let width = (u.ctx().content_rect().width() - 64.).clamp(320., 394.);
        u.set_width(width);
        u.spacing_mut().item_spacing = vec2(7., 7.);
        u.horizontal(|u| {
            u.label(
                Caption::new(format!("勾选筛选值  ·  {} 列", column(self.col)))
                    .font(heavy(17.))
                    .color(INK),
            );
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                if tool(u, Icon::Close, "取消   Esc") {
                    outcome = Outcome::Cancel;
                }
            });
        });
        let old = self.base.header;
        select_header(u, &book.sheets[self.sheet], self.row, &mut self.base.header);
        let mut clear = false;
        let search = u
            .horizontal(|u| {
                let w = if self.search.is_empty() {
                    width
                } else {
                    width - 84.
                };
                let field = TextField::singleline(&mut self.search)
                    .hint_text("搜索本列，保留已勾选的值")
                    .margin(Margin::symmetric(10, 6))
                    .desired_width(w - 20.)
                    .min_size(vec2(w, 32.))
                    .vertical_align(Align::Center)
                    .show(u);
                if w < width {
                    clear = compact(u, None, "清除搜索", false);
                }
                field
            })
            .inner;
        if std::mem::take(&mut self.focus) {
            search.response.request_focus();
        }
        menus::text(&search, &self.search);
        if clear {
            self.search.clear();
            search.response.request_focus();
        }
        if old != self.base.header || search.response.changed() || clear {
            self.refresh(u.ctx(), old != self.base.header);
        }
        if self.due.is_some() && u.input(|i| i.key_pressed(Key::Enter)) {
            self.due = Some(Instant::now());
        }
        self.update(u.ctx(), book);
        u.horizontal(|u| {
            u.radio_value(&mut self.exclude, false, "只保留所选");
            u.radio_value(&mut self.exclude, true, "排除所选");
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                u.label(
                    Caption::new(format!("已选 {} 项", self.selected.len()))
                        .size(13.)
                        .color(GREEN),
                );
            });
        });
        u.horizontal(|u| {
            let title = if self.search.is_empty() {
                "全选列表"
            } else {
                "全选搜索结果"
            };
            if u.add_enabled(!self.visible.is_empty(), Button::new(title).frame(false))
                .clicked()
            {
                self.error = None;
                for j in 0..self.visible.len() {
                    if !self.set(self.visible[j], true) {
                        break;
                    }
                }
                u.ctx().request_repaint();
            }
            if u.add_enabled(
                !self.selected.is_empty(),
                Button::new("清空勾选").frame(false),
            )
            .clicked()
            {
                self.error = None;
                self.selected.clear();
                self.bytes = 0;
                u.ctx().request_repaint();
            }
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                u.label(Caption::new("行数").color(SUB).size(12.5));
            });
        });
        self.rows(u);
        let (message, tint) = self.status();
        u.label(Caption::new(message).color(tint).size(12.5));
        u.horizontal(|u| {
            if self.previous && compact(u, None, "移除此条件", false) {
                outcome = Outcome::Remove;
            }
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                if !self.selected.is_empty() && self.list.is_some() && self.error.is_none() {
                    if action(u, None, "应用筛选", true) {
                        outcome = Outcome::Apply;
                    }
                } else {
                    u.add_enabled(false, Button::new("应用筛选"));
                }
                if action(u, None, "取消", false) {
                    outcome = Outcome::Cancel;
                }
            });
        });
        outcome
    }
}

#[derive(PartialEq)]
enum Outcome {
    Pending,
    Cancel,
    Apply,
    Remove,
}
pub(in crate::editor::grid) fn poll(ctx: &CanvasContext, tab: &mut Tab) {
    let Some(mut d) = tab.view.grid.filter.picker.take() else {
        return;
    };
    let Body::Sheet(book) = &tab.body else { return };
    let v = &mut tab.view;
    let version = (tab.serial, tab.at);
    if *d.version.get_or_insert(version) != version || v.index != d.sheet {
        v.message("工作表已变化，请重新选择筛选值");
        ctx.memory_mut(|m| m.stop_text_input());
        ctx.request_repaint();
        return;
    }
    let mut outcome = Outcome::Pending;
    let modal = Modal::new(Id::new(("filter-picks", tab.id, v.index)))
        .backdrop_color(Ink::from_black_alpha(42))
        .frame(Frame::new().fill(WHITE).corner_radius(12).inner_margin(20))
        .show(ctx, |u| outcome = d.draw(u, book));
    if modal.should_close() {
        outcome = Outcome::Cancel;
    }
    if outcome == Outcome::Pending {
        v.grid.filter.picker = Some(d);
        return;
    }
    ctx.request_repaint();
    ctx.memory_mut(|m| m.stop_text_input());
    if outcome == Outcome::Cancel {
        return;
    }
    let mut q = std::mem::take(&mut d.base);
    if outcome == Outcome::Apply {
        let inputs = d.selected.iter().cloned().collect::<Vec<_>>();
        match Rule::picked(d.col, inputs, d.exclude) {
            Ok(rule) => q.rules.insert(d.slot, rule),
            Err(e) => {
                d.error = Some(e.to_string());
                d.base = q;
                v.grid.filter.picker = Some(d);
                return;
            }
        }
    }
    if q.rules.is_empty() {
        q.rules.push(Rule {
            col: d.col,
            ..Default::default()
        });
    }
    v.grid.filter.query = q;
    apply(v, book, ctx);
}
