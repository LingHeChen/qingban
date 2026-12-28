use super::*;
use crate::editor::output_review::{self, Decision};
use qingban::printing::{SheetSnapshot, sheet_snapshot};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread::{Builder, JoinHandle},
};

enum Stage {
    Rendering(JoinHandle<Result<SheetSnapshot>>),
    Review(SheetSnapshot),
}

pub(super) struct Job {
    started: Instant,
    focused: bool,
    version: Option<(u64, usize)>,
    stop: Arc<AtomicBool>,
    stage: Option<Stage>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

pub(super) fn start(v: &mut View, b: &Book, ctx: &CanvasContext) {
    let g = &v.grid;
    let sh = &b.sheets[v.index];
    if g.preparing() || g.editing_cell() || g.filter.busy() {
        v.message("请先完成当前编辑或筛选");
        return;
    }
    if sh.chart_sheet() || g.empty_projection() || g.multiple() {
        v.message("请选择一块连续的单元格区域");
        return;
    }
    if g.print_stale() {
        v.message("数据已变化，请重新应用筛选后再复制图片");
        return;
    }
    let view = g.print_view(v.index);
    let lines = g.grid_lines.unwrap_or_else(|| sh.show_grid_lines());
    let stop = Arc::new(AtomicBool::new(false));
    let cancel = stop.clone();
    let book = b.clone();
    match Builder::new()
        .name("sheet-image".into())
        .spawn(move || sheet_snapshot(&book, &view, lines, &cancel))
    {
        Ok(handle) => {
            v.grid.snapshot = Some(Box::new(Job {
                started: Instant::now(),
                focused: ctx.input(|i| i.frame.focused),
                version: None,
                stop,
                stage: Some(Stage::Rendering(handle)),
            }));
        }
        Err(e) => v.message(format!("无法开始复制图片  {e}")),
    }
    ctx.request_repaint();
}

fn cancelled(ctx: &CanvasContext, start: Instant) -> bool {
    if start.elapsed() < Duration::from_millis(180) {
        return ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
    }
    let mut cancel = false;
    let modal = Modal::new(Id::new("copy-selection-image"))
        .backdrop_color(Ink::from_black_alpha(36))
        .frame(Frame::new().fill(WHITE).corner_radius(10).inner_margin(18))
        .show(ctx, |u| {
            u.horizontal(|u| {
                u.label("正在生成选区图片…");
                u.add_space(14.);
                cancel = action(u, None, "取消", false);
            });
        });
    cancel || modal.should_close()
}

pub(super) fn poll(ctx: &CanvasContext, app: &mut App, index: usize) {
    let t = &mut app.tabs[index];
    let Some(mut job) = t.view.grid.snapshot.take() else {
        return;
    };
    ctx.request_repaint_after(Duration::from_millis(32));
    let version = (t.serial, t.at);
    if *job.version.get_or_insert(version) != version {
        app.say("原表已变化，请重新复制图片", true);
        return;
    }
    // A delayed job must not overwrite what was copied in another window.
    if job.focused && !ctx.input(|i| i.frame.focused) {
        app.say("已切换窗口，取消复制图片", false);
        return;
    }
    let image = match job.stage.take() {
        Some(Stage::Rendering(task)) => {
            if cancelled(ctx, job.started) {
                return;
            }
            if !task.is_finished() {
                job.stage = Some(Stage::Rendering(task));
                t.view.grid.snapshot = Some(job);
                return;
            }
            match task
                .join()
                .unwrap_or_else(|_| Err(anyhow::anyhow!("生成图片失败")))
            {
                Ok(image) => image,
                Err(e) => {
                    app.say(e.to_string(), true);
                    return;
                }
            }
        }
        Some(Stage::Review(image)) => image,
        None => return,
    };
    if image.formulas.needs_review() {
        match output_review::confirm(ctx, &image.formulas, "仍然复制图片", false) {
            Some(Decision::Submit) => {}
            Some(Decision::Cancel) => return,
            Some(Decision::Locate) => {
                app.review_formula(index, &image.formulas);
                return;
            }
            None => {
                job.stage = Some(Stage::Review(image));
                t.view.grid.snapshot = Some(job);
                return;
            }
        }
    }
    ctx.copy_png(image.png);
    app.say(
        format!("已复制选区图片  ·  {} × {} 像素", image.width, image.height),
        false,
    );
    ctx.request_repaint();
}
