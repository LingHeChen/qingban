//! Excel stores protection and merged ranges *after* the rows. A first
//! edit needs that metadata. Keep user input while the worker checks it.
use super::*;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread::{self, JoinHandle},
};

type Apply = Box<dyn FnOnce(&mut View, &mut Sheet)>;
enum Change {
    Action(Apply),
    Text {
        value: String,
        focus: bool,
        enter: bool,
    },
}
pub(super) struct Pending {
    index: usize,
    job: JoinHandle<Result<()>>,
    change: Change,
    _stop: Cancel,
}
struct Cancel(Arc<AtomicBool>);
impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.store(true, Relaxed);
    }
}
impl GridState {
    pub(in crate::editor) fn preparing(&self) -> bool {
        self.pending.is_some() || self.structure.is_some() || self.cleanup.is_some()
    }
}
pub(super) fn change(
    v: &mut View,
    sh: &mut Sheet,
    action: impl FnOnce(&mut View, &mut Sheet) + 'static,
) {
    if sh.complete() {
        action(v, sh)
    } else {
        start(v, sh, Change::Action(Box::new(action)))
    }
}
pub(super) fn text(v: &mut View, sh: &mut Sheet, value: String) {
    if sh.complete() {
        if sh.set(v.grid.physical(v.grid.at), value) {
            v.typing(group(v.grid.physical(v.grid.at)))
        }
    } else {
        start(
            v,
            sh,
            Change::Text {
                value,
                focus: true,
                enter: false,
            },
        )
    }
}
fn start(v: &mut View, sh: &Sheet, change: Change) {
    if v.grid.pending.is_some() {
        return;
    }
    v.grid.viewport.cancel();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let sheet = sh.reader();
    match thread::Builder::new()
        .name("xlsx-protection".into())
        .spawn(move || sheet.finish_index(&flag))
    {
        Ok(job) => {
            v.grid.pending = Some(Pending {
                job,
                _stop: Cancel(stop),
                change,
                index: v.index,
            })
        }
        Err(e) => v.message(format!("无法检查工作表保护状态 · {e}")),
    }
}
pub(in crate::editor) fn poll(ctx: &CanvasContext, tab: &mut Tab) {
    if tab.view.grid.cleanup.is_some() {
        return super::clean::poll(ctx, tab);
    }
    let v = &mut tab.view;
    if let Some(task) = v.grid.structure.take() {
        finish_structure(ctx, tab, task);
        return;
    }
    let Some(mut task) = v.grid.pending.take() else {
        return;
    };
    let Body::Sheet(book) = &mut tab.body else {
        return;
    };
    let sh = &mut book.sheets[task.index];
    let mut cancel = false;
    let dialog = Modal::new(Id::new("checking-sheet"))
        .backdrop_color(Ink::from_black_alpha(35))
        .frame(Frame::new().fill(WHITE).corner_radius(10).inner_margin(18))
        .show(ctx, |ui| {
            ui.set_width(344.);
            ui.horizontal(|ui| {
                ui.label(Caption::new("首次编辑，正在检查工作表保护…").font(heavy(15.)));
                ui.with_layout(Layout::right_to_left(Align::Center), |u| {
                    cancel = tool(u, Icon::Close, "取消此次编辑   Esc");
                });
            });
            let n = sh.indexed_through();
            let total = sh.view_extent().0 + 1;
            ui.label(
                Caption::new(format!("已读取至第 {n} 行"))
                    .size(12.5)
                    .color(SUB),
            );
            if sh.has_dimension() {
                ui.add(
                    ProgressMeter::new((n as f32 / total as f32).min(1.))
                        .desired_height(4.)
                        .fill(GREEN),
                );
            }
            if let Change::Text {
                value,
                focus,
                enter,
            } = &mut task.change
            {
                ui.add_space(6.);
                let id = ui.id().with("draft");
                // A modal can have a sizing pass before it can own focus.
                // Keep requesting it until the editor has accepted the cursor.
                if !*enter && (*focus || !ui.memory(|m| m.has_focus(id))) {
                    *focus = false;
                    let end = value.chars().count();
                    edit::focus(ui, id, end, end);
                }
                let field = ui.add(
                    TextField::singleline(value)
                        .id(id)
                        .desired_width(f32::INFINITY),
                );
                *enter |= field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            }
        });
    if cancel || dialog.should_close() {
        v.grid.reset();
        v.message("已取消本次编辑");
    } else if task.job.is_finished() {
        let result = task
            .job
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("检查工作表时出现异常")));
        if let Err(e) = result {
            v.grid.reset();
            v.message(format!("无法检查工作表 · {e}"));
        } else if sh.readonly() {
            v.grid.reset();
            v.message("工作表受保护，无法编辑");
        } else {
            match task.change {
                Change::Action(run) => run(v, sh),
                Change::Text { value, enter, .. } => {
                    let at = v.grid.physical(v.grid.at);
                    if sh.locked(at) {
                        v.message("此单元格只读");
                        v.grid.reset();
                    } else {
                        if v.grid.original.is_none() {
                            v.grid.original = Some(sh.input(at).into_owned());
                        }
                        text(v, sh, value);
                        if enter {
                            v.grid.move_by(sh, 0, 1, false);
                            v.jump = true;
                        } else {
                            v.grid.inline = true;
                            v.grid.focus = true;
                        }
                    }
                }
            }
        }
        tab.record();
    } else {
        v.grid.pending = Some(task);
        ctx.request_repaint_after(Duration::from_millis(30));
        return;
    }
    ctx.request_repaint();
}

pub(super) struct Structure {
    at: Coord,
    job: JoinHandle<Result<Book>>,
}
pub(super) fn structure(
    v: &mut View,
    book: &Book,
    action: qingban::office::sheet::Shift,
) -> Result<()> {
    ensure!(
        !v.grid.preparing() && !v.grid.projected(),
        "请先恢复原表后再调整行列"
    );
    let (i, at) = (v.index, v.grid.at);
    let source = book.clone();
    let job = thread::Builder::new()
        .name("sheet-structure".into())
        .spawn(move || source.shifted(i, at, action))?;
    v.grid.structure = Some(Structure { at, job });
    Ok(())
}
fn finish_structure(ctx: &CanvasContext, tab: &mut Tab, task: Structure) {
    if task.job.is_finished() {
        match task.job.join() {
            Ok(Ok(next)) => {
                tab.body = Body::Sheet(next);
                let v = &mut tab.view;
                v.find.pause();
                v.grid = Default::default();
                v.grid.select(task.at);
                v.jump = true;
                v.revision += 1;
                v.edit();
                tab.record();
            }
            Ok(Err(e)) => tab.view.message(format!("{e:#}")),
            Err(_) => tab.view.message("行列未能更改，原表已保留"),
        }
        ctx.request_repaint();
        return;
    }
    let mut cancel = false;
    let dialog = Modal::new(Id::new("sheet-structure"))
        .backdrop_color(Ink::from_black_alpha(35))
        .frame(Frame::new().fill(WHITE).corner_radius(10).inner_margin(18))
        .show(ctx, |u| {
            u.horizontal(|u| {
                u.label(Caption::new("正在检查并调整行列…").font(heavy(15.)));
                cancel = action(u, None, "取消", false);
            });
        });
    if cancel || dialog.should_close() {
        tab.view.message("已取消行列更改");
        ctx.request_repaint();
    } else {
        tab.view.grid.structure = Some(task);
        ctx.request_repaint_after(Duration::from_millis(35));
    }
}
