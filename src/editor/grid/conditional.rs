//! Selection-based native conditional formatting. The paint loop evaluates
//! only visible values. Aggregate rules share a cancellable, versioned scan.
use super::*;
use qingban::office::sheet::{Accent, Comparison, Condition, ConditionalStats, Format};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread::JoinHandle,
};
struct Job {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<Result<ConditionalStats>>>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

#[derive(Default)]
pub(super) struct State {
    key: Option<(usize, u64)>,
    job: Option<Job>,
    stats: ConditionalStats,
    error: Option<String>,
}

pub(super) fn update(ctx: &CanvasContext, book: &Book, v: &mut View) {
    let state = &mut v.grid.conditional;
    let key = (v.index, v.sheet_generation);
    let sheet = &book.sheets[v.index];
    if v.changed || !sheet.complete() || !sheet.has_conditional() {
        if state.key.is_some() {
            *state = State::default();
        }
        return;
    }
    let was_failed = state.key == Some(key) && state.error.is_some();
    if state.key != Some(key) {
        *state = State {
            key: Some(key),
            ..State::default()
        };
        if !sheet.conditional_aggregates() {
            return;
        }
        let b = book.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let wake = ctx.waker();
        match std::thread::Builder::new()
            .name("conditional-formatting".into())
            .spawn(move || {
                let values = b.conditional_statistics(key.0, &flag);
                wake.request_repaint();
                values
            }) {
            Ok(handle) => {
                state.job = Some(Job {
                    stop,
                    handle: Some(handle),
                })
            }
            Err(e) => state.error = Some(e.to_string()),
        }
    }
    if let Some(job) = &mut state.job {
        if job.handle.as_ref().is_some_and(|h| h.is_finished()) {
            let result = job
                .handle
                .take()
                .unwrap()
                .join()
                .unwrap_or_else(|_| Err(anyhow::anyhow!("条件格式统计已中断")));
            state.job = None;
            match result {
                Ok(stats) => state.stats = stats,
                Err(e) => state.error = Some(e.to_string()),
            }
        } else {
            ctx.request_repaint_after(Duration::from_millis(90));
        }
    }
    if !was_failed && let Some(msg) = state.error.clone() {
        v.message(msg);
    }
}

impl State {
    pub(super) fn apply(
        &self,
        sheet: &Sheet,
        at: Coord,
        calc: &mut Calc<'_>,
        f: &mut Format,
    ) -> Option<(u32, f32, f32)> {
        self.key?;
        sheet.conditional_output(at, calc, &self.stats).apply(f)
    }
}

pub(super) fn bar(p: &Brush, rect: Rect, (color, a, b): (u32, f32, f32)) {
    let mut inner = rect.shrink2(vec2(2., 3.));
    if !inner.is_positive() {
        return;
    }
    let width = inner.width();
    inner.max.x = inner.min.x + b * width;
    inner.min.x += a * width;
    p.rect_filled(inner, 1, rgb(color).fade(0.44));
}

#[derive(Clone)]
struct Draft {
    mode: Condition,
    first: String,
    second: String,
    accent: Accent,
    frame: u64,
}

fn threshold(u: &mut Pane, text: &mut String, hint: &str, width: f32) {
    let out = TextField::singleline(text)
        .char_limit(40)
        .hint_text(hint)
        .desired_width(width)
        .show(u);
    menus::text(&out, text);
}
impl Draft {
    fn draw(&mut self, u: &mut Pane) -> Option<Condition> {
        use Comparison::*;
        use Condition::*;
        let compare = |op| Value(op, 0., 0.);
        for row in [
            &[
                (compare(Greater), "大于"),
                (compare(Less), "小于"),
                (compare(Equal), "等于"),
            ][..],
            &[
                (compare(AtLeast), "≥"),
                (compare(AtMost), "≤"),
                (compare(Unequal), "≠"),
            ],
            &[(compare(Between), "介于"), (compare(Outside), "不介于")],
            &[(Duplicate, "重复值"), (Unique, "唯一值")],
            &[(DataBar, "数据条"), (ColorScale, "双色刻度")],
        ] {
            u.horizontal(|u| {
                u.spacing_mut().item_spacing.x = 3.;
                for &(kind, label) in row {
                    if u.selectable_label(self.mode == kind, label).clicked() {
                        self.mode = kind;
                    }
                }
            });
        }
        let value = if let Value(op, ..) = self.mode {
            if op.interval() {
                u.horizontal(|u| {
                    threshold(u, &mut self.first, "下限", 69.);
                    threshold(u, &mut self.second, "上限", 69.);
                });
            } else {
                threshold(u, &mut self.first, "输入阈值", 156.);
            }
            let number = |s: &str| s.trim().parse::<f64>().ok().filter(|n| n.is_finite());
            let upper = if op.interval() {
                number(&self.second)
            } else {
                Some(0.)
            };
            match number(&self.first).zip(upper) {
                Some((a, b)) if !op.interval() || a <= b => Some(Value(op, a, b)),
                Some(_) => {
                    u.label(Caption::new("下限不能大于上限").size(12.).color(RED));
                    None
                }
                None => None,
            }
        } else {
            Some(self.mode)
        };
        u.horizontal(|u| {
            for (a, hint) in Accent::ALL
                .into_iter()
                .zip(["红色", "绿色", "蓝色", "黄色"])
            {
                let (r, hit) = u.allocate_exact_size(vec2(32., 24.), Interaction::click());
                let (fill, fg, strong) = a.colors();
                let solid = matches!(self.mode, DataBar | ColorScale);
                frame(
                    u.painter(),
                    r,
                    4,
                    if solid { rgb(strong) } else { rgb(fill) },
                    if self.accent == a || hit.hovered() {
                        rgb(fg)
                    } else {
                        LINE
                    },
                );
                if self.accent == a {
                    u.painter().rect_filled(
                        r.shrink2(vec2(11., 7.)),
                        5,
                        if solid { WHITE } else { rgb(fg) },
                    );
                }
                if hit.on_hover_text(hint).clicked() {
                    self.accent = a;
                }
            }
        });
        value
    }
}

pub(super) fn menu(ui: &mut Pane, v: &mut View, sheet: &mut Sheet) {
    ui.menu_button("条件格式", |u| {
        if v.grid.projected() {
            u.label(
                Caption::new("请先恢复原始行序再设置条件格式")
                    .size(12.)
                    .color(SUB),
            );
            return;
        }
        if let Some(msg) = &v.grid.conditional.error {
            u.label(Caption::new(msg).size(12.).color(RED));
        } else if v.grid.conditional.job.is_some() {
            u.label(Caption::new("正在计算条件格式…").size(12.).color(SUB));
        }
        if let Some(label) = sheet.condition_label(v.grid.at) {
            u.label(
                Caption::new(format!("当前 · {}", truncate(&label, 15)))
                    .size(12.)
                    .color(SUB),
            );
        }
        let id = u.id().with("conditional-draft");
        let now = u.ctx().frame_id();
        let mut draft = u
            .ctx()
            .data(|d| d.get_temp::<Draft>(id))
            .filter(|d| d.frame + 1 >= now)
            .unwrap_or_else(|| Draft {
                mode: Condition::Value(Comparison::Greater, 0., 0.),
                first: String::new(),
                second: String::new(),
                accent: Accent::Red,
                frame: now,
            });
        draft.frame = now;
        let value = draft.draw(u);
        u.separator();
        let apply = u
            .add_enabled(value.is_some(), Button::new("应用到选区"))
            .on_hover_text("替换所选区域内已有的简单规则")
            .clicked();
        let clear = u.button("清除选区规则").clicked();
        if apply || clear {
            let areas = v
                .grid
                .areas()
                .into_iter()
                .map(|a| (a.lo, a.hi))
                .collect::<Vec<_>>();
            let setting = if clear {
                None
            } else {
                value.map(|c| (c, draft.accent))
            };
            prepare::change(v, sheet, move |v, sh| {
                match sh.set_conditional(&areas, setting) {
                    Ok(true) => {
                        v.grid.conditional = State::default();
                        v.edit();
                        v.message(if clear {
                            "已清除选区条件格式"
                        } else {
                            "条件格式已应用到选区"
                        });
                    }
                    Ok(false) => v.message("选区没有条件格式"),
                    Err(e) => v.message(e.to_string()),
                }
            });
            u.ctx().data_mut(|d| d.remove::<Draft>(id));
            u.close();
        } else {
            u.ctx().data_mut(|d| d.insert_temp(id, draft));
        }
    });
}
