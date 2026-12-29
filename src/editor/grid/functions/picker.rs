use super::*;
use qingban::office::formula::Scalar;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread::JoinHandle,
};

struct Job {
    expr: String,
    cancelled: Arc<AtomicBool>,
    task: Option<JoinHandle<Result<String, String>>>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancelled.store(true, Relaxed);
    }
}

pub(in crate::editor::grid) struct Picker {
    sheet: usize,
    cell: Coord,
    version: Option<(u64, usize)>,
    source: Option<Arc<Book>>,
    search: String,
    focus: bool,
    selected: usize,
    expr: String,
    original: String,
    due: Instant,
    job: Option<Job>,
    result: Option<Result<String, String>>,
    completion: Completion,
}
pub(in crate::editor::grid) fn open(ctx: &CanvasContext, v: &mut View, sh: &Sheet) {
    let cell = v.grid.physical(v.grid.at);
    if sh.is_csv()
        || sh.locked(cell)
        || v.grid.preparing()
        || v.grid.multiple()
        || !sh.ready(cell.0)
    {
        return;
    }
    let original = sh.input(cell).into_owned();
    let expr = if sh.is_formula(cell) {
        original.clone()
    } else {
        "=".to_owned()
    };
    let selected = CATALOG
        .iter()
        .position(|f| {
            expr.get(1..)
                .and_then(|s| s.split_once('('))
                .is_some_and(|(n, _)| n.eq_ignore_ascii_case(f.name))
        })
        .unwrap_or(0);
    v.grid.functions = Some(Box::new(Picker {
        sheet: v.index,
        cell,
        version: None,
        source: None,
        original,
        expr,
        search: String::new(),
        selected,
        focus: true,
        due: Instant::now(),
        job: None,
        result: None,
        completion: Default::default(),
    }));
    ctx.memory_mut(|m| m.stop_text_input());
    ctx.request_repaint();
}
impl Picker {
    fn changed(&mut self) {
        self.due = Instant::now() + Duration::from_millis(160);
        self.result = None;
        if let Some(job) = &self.job {
            job.cancelled.store(true, Relaxed);
        }
    }
    fn preview(&mut self, ctx: &CanvasContext, book: &Book) {
        if let Some(mut job) = self.job.take() {
            if job.task.as_ref().is_some_and(|j| j.is_finished()) {
                let result = job
                    .task
                    .take()
                    .unwrap()
                    .join()
                    .unwrap_or_else(|_| Err("计算中断".into()));
                if self.expr == job.expr && !job.cancelled.load(Relaxed) {
                    self.result = Some(result);
                }
            } else {
                self.job = Some(job);
                ctx.request_repaint_after(Duration::from_millis(45));
                return;
            }
        }
        if self.result.is_some() || self.expr.len() <= 1 || !self.expr.starts_with('=') {
            return;
        }
        let wait = self.due.saturating_duration_since(Instant::now());
        if !wait.is_zero() {
            ctx.request_repaint_after(wait);
            return;
        }
        let source = self
            .source
            .get_or_insert_with(|| Arc::new(book.clone()))
            .clone();
        let flag = Arc::new(AtomicBool::new(false));
        let cancel = flag.clone();
        let (i, at) = (self.sheet, self.cell);
        let s = self.expr.clone();
        match std::thread::Builder::new()
            .name("sheet-preview-formula".into())
            .spawn(move || {
                let mut calc = Calc::workbook(&source, i).cancellable(&cancel);
                match calc.preview(at, &s) {
                    Ok(Scalar::Number(n)) => Ok(source.sheets[i].format(at, n, &decimal(n))),
                    Ok(Scalar::Text(s)) => Ok(format!("“{}”", truncate(&s, 52))),
                    Ok(Scalar::Bool(b)) => Ok(if b { "TRUE" } else { "FALSE" }.into()),
                    Ok(Scalar::Blank) => Ok("空值".into()),
                    Err(CalcError::Unsupported) => Err("请检查函数名、括号和参数".into()),
                    Err(CalcError::Cycle) => Err("存在循环引用，请排除目标单元格".into()),
                    Err(err) => Err(err.label().to_owned()),
                }
            }) {
            Ok(handle) => {
                self.job = Some(Job {
                    expr: self.expr.clone(),
                    cancelled: flag,
                    task: Some(handle),
                })
            }
            Err(e) => self.result = Some(Err(e.to_string())),
        }
        ctx.request_repaint_after(Duration::from_millis(38));
    }

    fn draw(&mut self, u: &mut Pane, book: &Book, cancel: &mut bool, apply: &mut bool) {
        let screen = u.ctx().content_rect();
        let width = (screen.width() - 64.).clamp(350., 520.);
        u.set_width(width);
        u.spacing_mut().item_spacing = vec2(8., 7.);
        u.horizontal(|u| {
            u.label(Caption::new("插入函数").font(heavy(18.)));
            u.label(
                Caption::new(format!(
                    "{}  ·  {}",
                    truncate(&book.sheets[self.sheet].name, 21),
                    address(self.cell)
                ))
                .size(13.)
                .color(SUB),
            );
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                *cancel = tool(u, Icon::Close, "取消   Esc")
            });
        });
        let search_id = u.id().with("query");
        if self.focus {
            edit::focus(u, search_id, 0, 0);
        }
        let search = TextField::singleline(&mut self.search)
            .id(search_id)
            .desired_width(width)
            .hint_text("搜索函数名称或用途，例如 SUM、求和、查找")
            .show(u);
        menus::text(&search, &self.search);
        self.focus &= !search.response.has_focus();
        let query = self.search.trim().to_ascii_uppercase();
        let list: Vec<_> = CATALOG
            .iter()
            .enumerate()
            .filter_map(|(n, f)| f.matches(&query).then_some(n))
            .collect();
        let mut pos = list.iter().position(|&i| i == self.selected).unwrap_or(0);
        let mut reveal = false;
        let mut insert = false;
        if search.response.has_focus() && !list.is_empty() {
            for (key, step) in [(Key::ArrowUp, -1isize), (Key::ArrowDown, 1)] {
                if u.input_mut(|i| i.consume_key(Modifiers::NONE, key)) {
                    pos = pos.saturating_add_signed(step).min(list.len() - 1);
                    reveal = true;
                }
            }
        }
        if search.response.lost_focus() && u.input(|i| i.key_pressed(Key::Enter)) {
            insert = true;
        }
        if let Some(&n) = list.get(pos) {
            self.selected = n;
        }
        let list_height = (screen.height() - 322.).clamp(72., 204.);
        let mut scroll = Scroller::vertical()
            .id_salt("matches")
            .max_height(list_height)
            .auto_shrink([false, false]);
        if search.response.changed() {
            scroll = scroll.vertical_scroll_offset(0.)
        }
        scroll.show(u, |u| {
            u.spacing_mut().item_spacing.y = 0.;
            u.set_min_height(list_height);
            if list.is_empty() {
                u.label(Caption::new("没有匹配的本地函数").color(SUB));
            }
            for i in list.iter().copied() {
                let f = CATALOG[i];
                let (rect, hit) =
                    u.allocate_exact_size(vec2(width - 10., 27.), Interaction::click());
                if !u.clip_rect().intersects(rect) && !(reveal && self.selected == i) {
                    continue;
                }
                if hit.clicked() {
                    self.selected = i;
                    insert |= hit.double_clicked();
                }
                if reveal && self.selected == i {
                    u.scroll_to_rect(rect, None)
                }
                let current = self.selected == i;
                if current || hit.hovered() {
                    u.painter().rect_filled(
                        rect,
                        4,
                        if current {
                            pair(0xe0f4ee, 0x183f38)
                        } else {
                            PALE
                        },
                    );
                }
                hit.on_hover_cursor(Cursor::PointingHand);
                label(
                    u.painter(),
                    rect.left_center() + vec2(10., 0.),
                    Align2::LEFT_CENTER,
                    f.name,
                    heavy(13.),
                    if current { GREEN } else { TEXT },
                );
                label(
                    u.painter(),
                    rect.left_center() + vec2(160., 0.),
                    Align2::LEFT_CENTER,
                    f.summary,
                    font(13.),
                    SUB,
                );
            }
        });
        let f = CATALOG[self.selected];
        u.separator();
        let mut sample = false;
        u.add_enabled_ui(!list.is_empty(), |u| {
            u.horizontal(|u| {
                u.label(
                    Caption::new(if list.is_empty() {
                        String::new()
                    } else {
                        f.signature()
                    })
                    .size(13.)
                    .color(GREEN),
                );
                u.with_layout(Layout::right_to_left(Align::Center), |u| {
                    insert |= u
                        .button("插入")
                        .on_hover_text("将函数插入下方公式")
                        .clicked();
                });
            });
            u.horizontal(|u| {
                u.label(
                    Caption::new(if list.is_empty() { "" } else { f.sample })
                        .size(12.)
                        .color(SUB),
                );
                u.with_layout(Layout::right_to_left(Align::Center), |u| {
                    sample = u
                        .button("使用示例")
                        .on_hover_text("在草稿中试算示例，暂不写入工作表")
                        .clicked();
                });
            });
        });
        let id = u.id().with("expression");
        if (insert || sample) && !list.is_empty() {
            let end = if sample {
                self.expr = f.sample.into();
                self.expr.chars().count()
            } else {
                if !self.expr.starts_with('=') {
                    self.expr = "=".into()
                }
                let (start, end) = TextField::range(u.ctx(), id)
                    .map(|r| r.as_sorted_char_range())
                    .map_or_else(
                        || {
                            let n = self.expr.chars().count();
                            (n, n)
                        },
                        |r| (r.start.max(1), r.end.max(1)),
                    );
                let a = byte(&self.expr, start);
                let b = byte(&self.expr, end);
                let range = if a == b && a == self.expr.len() && a > 1 {
                    1..a
                } else {
                    a..b
                };
                finish(&mut self.expr, range, f)
            };
            edit::focus(u, id, end, end);
            self.changed();
        }
        let completed = self.completion.before(u, id, &mut self.expr);
        let formula = TextField::singleline(&mut self.expr)
            .id(id)
            .desired_width(width)
            .show(u);
        menus::text(&formula, &self.expr);
        if completed || formula.response.changed() {
            self.changed();
        }
        self.preview(u.ctx(), book);
        let (line, color) = match &self.result {
            Some(Ok(value)) => (format!("结果   {}", truncate(value, 44)), GREEN),
            Some(Err(err)) => (format!("暂不能计算   {}", truncate(err, 36)), RED),
            None if self.expr.len() <= 1 || !self.expr.starts_with('=') => {
                ("请输入以 = 开头的公式".into(), SUB)
            }
            None => ("正在试算…".into(), SUB),
        };
        u.label(Caption::new(line).size(13.).color(color));
        let valid = matches!(self.result, Some(Ok(_))) && self.expr != self.original;
        if formula.response.lost_focus() && u.input(|i| i.key_pressed(Key::Enter)) && valid {
            *apply = true;
        }
        u.horizontal(|u| {
            if !self.original.is_empty() {
                u.label(
                    Caption::new(format!("原值   {}", truncate(&self.original, 22)))
                        .size(12.)
                        .color(SUB),
                );
            }
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                *apply |= u
                    .add_enabled_ui(valid, |u| action(u, None, "应用公式", true))
                    .inner;
                *cancel |= action(u, None, "取消", false);
            });
        });
    }
}

pub(in crate::editor::grid) fn poll(ctx: &CanvasContext, tab: &mut Tab) {
    let Some(mut picker) = tab.view.grid.functions.take() else {
        return;
    };
    let Body::Sheet(book) = &mut tab.body else {
        return;
    };
    let version = (tab.serial, tab.at);
    if *picker.version.get_or_insert(version) != version
        || picker.sheet != tab.view.index
        || picker.cell != tab.view.grid.physical(tab.view.grid.at)
    {
        tab.view.message("目标单元格已变化，未修改");
        ctx.request_repaint();
        return;
    }
    let (mut cancel, mut apply) = (false, false);
    let result = Modal::new(Id::new((
        "formula-picker",
        tab.id,
        picker.sheet,
        picker.cell,
    )))
    .backdrop_color(Ink::from_black_alpha(47))
    .frame(Frame::new().fill(WHITE).corner_radius(12).inner_margin(18))
    .show(ctx, |u| picker.draw(u, book, &mut cancel, &mut apply));
    if cancel || result.should_close() {
        ctx.memory_mut(|m| m.stop_text_input());
    } else if apply {
        ctx.memory_mut(|m| m.stop_text_input());
        let (at, value) = (picker.cell, picker.expr);
        prepare::change(
            &mut tab.view,
            &mut book.sheets[picker.sheet],
            move |v, s| {
                if let Err(e) = s.validate_input(at, &value) {
                    v.message(e.to_string());
                    return;
                }
                if !s.locked(at) && s.set(at, value) {
                    v.grid.reset();
                    v.edit();
                }
            },
        );
        tab.record();
    } else {
        tab.view.grid.functions = Some(picker);
        return;
    }
    ctx.request_repaint();
}
