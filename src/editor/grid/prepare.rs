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
enum Cancel {
    Flag(Arc<AtomicBool>),
    Pivot(Arc<qingban::office::sheet::query::Progress>),
}
impl Drop for Cancel {
    fn drop(&mut self) {
        match self {
            Self::Flag(flag) => flag.store(true, Relaxed),
            Self::Pivot(progress) => progress.stop.store(true, Relaxed),
        }
    }
}
impl GridState {
    pub(in crate::editor) fn preparing(&self) -> bool {
        self.pending.is_some()
            || self.filter.choosing()
            || self.structure.is_some()
            || self.overwrite.is_some()
            || self.cleanup.is_some()
            || self.paste_special.is_some()
            || self.pivot.is_some()
            || self.details.is_some()
            || self.reconcile.is_some()
            || self.combine.is_some()
            || self.snapshot.is_some()
            || self.validation.is_open()
            || self.sheet_dialog.is_some()
            || self.functions.is_some()
            || self.replacing.is_some()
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
        if let Some(value) = validation::stage(v, sh, value)
            && sh.set(v.grid.physical(v.grid.at), value)
        {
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
                _stop: Cancel::Flag(stop),
                change,
                index: v.index,
            })
        }
        Err(e) => v.message(format!("无法检查工作表保护状态 · {e}")),
    }
}
pub(in crate::editor) fn poll(ctx: &CanvasContext, tab: &mut Tab) {
    if tab.view.grid.paste_special.is_some() {
        return super::clipboard::poll(ctx, tab);
    }
    if tab.view.grid.filter.choosing() {
        return super::filter::poll_values(ctx, tab);
    }
    if tab.view.grid.overwrite.is_some() {
        return super::relocate::poll(ctx, tab);
    }
    if tab.view.grid.validation.is_open() {
        return super::validation::poll(ctx, tab);
    }
    if tab.view.grid.replacing.is_some() {
        return super::fill::poll(ctx, tab);
    }
    if tab.view.grid.functions.is_some() {
        return super::functions::picker::poll(ctx, tab);
    }
    if tab.view.grid.sheet_dialog.is_some() {
        return super::tabs::poll(ctx, tab);
    }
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
                            if validation::finish(v, sh) {
                                v.grid.move_by(sh, 0, 1, false);
                                v.jump = true;
                            } else {
                                v.grid.reset();
                            }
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
    job: JoinHandle<Result<Prepared>>,
    _cancel: Option<Cancel>,
    op: Operation,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Refresh,
    Layout,
    Directory,
    Cut,
    Drag,
}
enum Prepared {
    Refresh(Book, usize),
    Shift(Book),
    Sheets(Book),
    Merge(Option<Box<Sheet>>, Coord, qingban::office::sheet::Merge),
    Move(Vec<Sheet>, bool, Coord),
    Drag(relocate::Candidate),
}
pub(super) fn refresh_summaries(v: &mut View, book: &Book) -> Result<()> {
    ensure!(
        !v.grid.preparing() && !v.grid.editing_cell(),
        "请先完成当前编辑"
    );
    let mut snapshot = book.clone();
    snapshot.active = v.index;
    let progress = Arc::new(qingban::office::sheet::query::Progress::default());
    let worker = progress.clone();
    let job = thread::Builder::new()
        .name("refresh-summaries".into())
        .spawn(move || {
            snapshot
                .refresh_all_pivots(&worker)
                .map(|(b, n)| Prepared::Refresh(b, n))
        })?;
    v.find.pause();
    v.grid.structure = Some(Structure {
        at: v.grid.physical(v.grid.at),
        job,
        _cancel: Some(Cancel::Pivot(progress)),
        op: Operation::Refresh,
    });
    Ok(())
}
pub(super) fn sheet_action(
    v: &mut View,
    book: &Book,
    index: usize,
    action: qingban::office::sheet::SheetAction,
) -> Result<()> {
    ensure!(!v.grid.preparing(), "请先完成当前编辑");
    let mut book = book.clone();
    book.active = v.index;
    let flag = Arc::new(AtomicBool::new(false));
    let cancel = Some(Cancel::Flag(flag.clone()));
    let job = thread::Builder::new()
        .name("workbook-sheets".into())
        .spawn(move || {
            book.change_sheet(index, action, &flag)
                .map(Prepared::Sheets)
        })?;
    v.grid.structure = Some(Structure {
        at: v.grid.physical(v.grid.at),
        job,
        _cancel: cancel,
        op: Operation::Directory,
    });
    Ok(())
}
pub(super) fn merge(
    v: &mut View,
    sh: &Sheet,
    at: Coord,
    hi: Coord,
    mode: qingban::office::sheet::Merge,
) -> Result<()> {
    ensure!(!v.grid.preparing(), "请先完成当前编辑");
    let mut next = Box::new(sh.clone());
    let job = thread::Builder::new()
        .name("sheet-merge".into())
        .spawn(move || {
            let changed = next.merge_cells(at, hi, mode)?;
            Ok(Prepared::Merge(changed.then_some(next), hi, mode))
        })?;
    v.grid.structure = Some(Structure {
        at,
        job,
        _cancel: None,
        op: Operation::Layout,
    });
    Ok(())
}
pub(super) fn move_cells(
    v: &mut View,
    sheets: Vec<Sheet>,
    block: Arc<qingban::office::sheet::CellBlock>,
) -> Result<()> {
    ensure!(!v.grid.preparing(), "请先完成当前编辑");
    let (index, at, rows) = (v.index, v.grid.at, v.grid.rows());
    let flag = Arc::new(AtomicBool::new(false));
    let cancel = Some(Cancel::Flag(flag.clone()));
    let job = thread::Builder::new()
        .name("sheet-move".into())
        .spawn(move || {
            let (sheets, changed, end) =
                block.moved(sheets, index, at, rows.as_deref().map(Vec::as_slice), &flag)?;
            Ok(Prepared::Move(sheets, changed, end))
        })?;
    v.grid.structure = Some(Structure {
        at,
        job,
        _cancel: cancel,
        op: Operation::Cut,
    });
    Ok(())
}
pub(super) fn drag_cells(v: &mut View, sheets: Vec<Sheet>, intent: relocate::Drop) -> Result<()> {
    ensure!(
        filter::can_shift(v) && !v.grid.multiple(),
        "请在原表中选择一个连续区域"
    );
    let index = v.index;
    let at = intent.to.lo;
    let flag = Arc::new(AtomicBool::new(false));
    let cancel = Cancel::Flag(flag.clone());
    let job = thread::Builder::new()
        .name("sheet-drag".into())
        .spawn(move || {
            let (sheets, changed, end, occupied) = qingban::office::sheet::CellBlock::dragged(
                sheets,
                index,
                (intent.source.lo, intent.source.hi),
                at,
                intent.copy,
                &flag,
            )?;
            ensure!(end == intent.to.hi, "目标区域已变化，原内容已保留");
            Ok(Prepared::Drag(relocate::Candidate {
                intent,
                sheets,
                changed,
                occupied,
            }))
        })?;
    v.grid.structure = Some(Structure {
        at,
        job,
        _cancel: Some(cancel),
        op: Operation::Drag,
    });
    Ok(())
}
pub(super) fn structure(
    v: &mut View,
    book: &Book,
    action: qingban::office::sheet::Shift,
    range: (Coord, Coord),
) -> Result<()> {
    ensure!(
        !v.grid.preparing() && !v.grid.projected(),
        "请先恢复原表后再调整行列"
    );
    let (i, at) = (v.index, range.0);
    let mut source = book.clone();
    source.active = i;
    let flag = Arc::new(AtomicBool::new(false));
    let cancel = Some(Cancel::Flag(flag.clone()));
    let job = thread::Builder::new()
        .name("sheet-structure".into())
        .spawn(move || {
            source
                .shifted_range(i, range, action, &flag)
                .map(Prepared::Shift)
        })?;
    v.grid.structure = Some(Structure {
        at,
        job,
        _cancel: cancel,
        op: Operation::Directory,
    });
    Ok(())
}
fn finish_structure(ctx: &CanvasContext, tab: &mut Tab, task: Structure) {
    if task.job.is_finished() {
        match task.job.join() {
            Ok(Ok(Prepared::Refresh(next, count))) => {
                let v = &mut tab.view;
                v.find.stale = true;
                v.grid.mark_changed();
                v.grid.old_ext = None;
                v.revision += 1;
                v.edit();
                v.message(format!("已刷新 {count} 张汇总表，可一次撤销"));
                tab.body = Body::Sheet(next);
                tab.record();
            }
            Ok(Ok(Prepared::Sheets(next))) => {
                ctx.clear_local_copy();
                let v = &mut tab.view;
                let keep = matches!(&tab.body,Body::Sheet(old) if old.sheets[v.index].name==next.sheets[next.active].name);
                v.goto(next.active);
                v.find.pause();
                v.find.stale = true;
                v.grid = Default::default();
                if keep {
                    v.grid.select(task.at)
                }
                v.sheet_places.clear();
                v.revision += 1;
                v.edit();
                v.message("已更新工作表 · 可撤销");
                tab.body = Body::Sheet(next);
                tab.record();
            }
            Ok(Ok(Prepared::Shift(next))) => {
                ctx.clear_local_copy();
                tab.body = Body::Sheet(next);
                let v = &mut tab.view;
                v.find.pause();
                v.find.stale = true;
                v.grid = Default::default();
                v.grid.select(task.at);
                v.jump = true;
                v.revision += 1;
                v.edit();
                v.message("已调整行列 · 可撤销");
                tab.record();
            }
            Ok(Ok(Prepared::Merge(next, hi, mode))) => {
                let v = &mut tab.view;
                if let (Body::Sheet(book), Some(sheet)) = (&mut tab.body, next) {
                    book.sheets[v.index] = *sheet;
                    super::merge::finish(v, task.at, hi, mode);
                    tab.record();
                } else {
                    v.message("选区中没有已合并的单元格");
                }
            }
            Ok(Ok(Prepared::Drag(result))) => result.ready(tab),
            Ok(Ok(Prepared::Move(sheets, changed, end))) => {
                if let Body::Sheet(book) = &mut tab.body {
                    ctx.clear_local_copy();
                    let v = &mut tab.view;
                    v.grid.pick(task.at, end, false, false);
                    if changed {
                        book.sheets = sheets;
                        v.grid.old_ext = None;
                        v.message("已移动单元格 · 可撤销");
                        v.edit();
                        tab.record();
                    } else {
                        v.message("目标内容相同，未修改");
                    }
                }
            }
            Ok(Err(e)) => tab.view.message(format!("{e:#}")),
            Err(_) => tab.view.message("操作未完成，原表已保留"),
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
                let title = match task.op {
                    Operation::Refresh => "正在刷新汇总表…",
                    Operation::Directory => "正在更新工作表和关联公式…",
                    Operation::Cut => "正在核对移动后的公式引用…",
                    Operation::Layout => "正在检查工作表布局…",
                    Operation::Drag => "正在核对目标区域与公式引用…",
                };
                u.label(Caption::new(title).font(heavy(15.)));
                cancel = action(u, None, "取消", false);
            });
        });
    if cancel || dialog.should_close() {
        if task.op == Operation::Cut {
            ctx.clear_local_copy();
            tab.view.message("已取消移动，原内容保留");
        } else {
            tab.view.message("已取消工作表更改");
        }
        ctx.request_repaint();
    } else {
        tab.view.grid.structure = Some(task);
        ctx.request_repaint_after(Duration::from_millis(35));
    }
}
