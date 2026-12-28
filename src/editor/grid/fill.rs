use super::*;
use qingban::office::sheet::FillMode;
mod handle;
pub(super) use handle::{Gesture, Handle};

pub(super) fn fill(v: &mut View, sh: &mut Sheet, right: bool) {
    if v.grid.multiple() {
        v.message("填充前请先选中一个连续区域");
        return;
    }
    let (lo, to) = v.grid.region();
    let mut hi = to;
    if right {
        hi.1 = lo.1
    } else {
        hi.0 = lo.0
    }
    if hi == to {
        v.message(if right {
            "请框选首列和要填充的右侧区域"
        } else {
            "请框选首行和要填充的下方区域"
        });
        return;
    }
    apply(v, sh, lo, hi, to, FillMode::Copy, false);
}
fn apply(
    v: &mut View,
    sh: &mut Sheet,
    lo: Coord,
    hi: Coord,
    to: Coord,
    mode: FillMode,
    extend: bool,
) {
    prepare::change(v, sh, move |v, sh| {
        let rows = v.grid.rows();
        let result = sh.autofill(lo, hi, to, mode, rows.as_deref().map(Vec::as_slice));
        match result {
            Err(e) => v.message(e.to_string()),
            Ok(0) => v.message("没有需要填充的可见单元格"),
            Ok(count) => {
                if extend {
                    v.grid.select((lo.0.min(to.0), lo.1.min(to.1)));
                    v.grid.anchor = (hi.0.max(to.0), hi.1.max(to.1));
                }
                v.edit();
                v.grid.old_ext = None;
                v.message(format!("已填充 {count} 格"));
            }
        }
    })
}

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread::JoinHandle,
};
pub(super) struct Replacement {
    target: (u64, usize),
    started: Instant,
    stop: Arc<AtomicBool>,
    job: Option<JoinHandle<Result<(Sheet, usize)>>>,
}
impl Drop for Replacement {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}
impl GridState {
    pub(in crate::editor) fn replace(
        &mut self,
        sh: &Sheet,
        mut positions: Vec<Coord>,
        text: search::cells::Substitute,
        target: (u64, usize),
    ) -> Result<()> {
        ensure!(!positions.is_empty(), "本表没有匹配项");
        ensure!(positions.len() <= 100_000, "匹配单元格过多，请先筛选");
        ensure!(!self.preparing(), "请先完成当前操作");
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let mut updated = sh.clone();
        let job = std::thread::Builder::new()
            .name("replace-text".into())
            .spawn(move || {
                updated.finish_index(&flag)?;
                ensure!(!flag.load(Relaxed) && !updated.readonly(), "工作表不可编辑");
                let mut changes = 0;
                let mut remaining = 32 * 1024 * 1024;
                positions.sort_unstable();
                positions.dedup();
                for at in positions {
                    if flag.load(Relaxed) {
                        break;
                    }
                    if updated.locked(at)
                        || updated.cell_hidden(at)
                        || !updated.is_csv() && !updated.is_literal(at)
                    {
                        continue;
                    }
                    let value = updated.literal_text(at);
                    let Some((mut replacement, n)) = text.apply(&value, remaining)? else {
                        continue;
                    };
                    remaining -= replacement.len();
                    ensure!(
                        updated.is_csv() || replacement.encode_utf16().count() <= 32767,
                        "{} 超出单元格长度限制，替换已取消",
                        address(at)
                    );
                    if !updated.is_csv()
                        && (replacement.starts_with(['=', '\''])
                            || replacement.parse::<f64>().is_ok())
                    {
                        replacement.insert(0, '\'');
                    }
                    updated.validate_input(at, &replacement).with_context(|| {
                        format!("{} 未通过数据验证，本次替换已取消", address(at))
                    })?;
                    if updated.set(at, replacement) {
                        changes += n;
                    }
                }
                Ok((updated, changes))
            })?;
        self.replacing = Some(Replacement {
            target,
            started: Instant::now(),
            stop,
            job: Some(job),
        });
        Ok(())
    }
}
pub(super) fn poll(ctx: &CanvasContext, tab: &mut Tab) {
    let v = &mut tab.view;
    let Some(job) = &v.grid.replacing else {
        return;
    };
    if job.target != (v.sheet_generation, v.index) || v.changed {
        v.grid.replacing = None;
        v.message("工作表已更改，请重新查找后再替换");
        ctx.request_repaint();
        return;
    }
    if !job.job.as_ref().unwrap().is_finished() {
        if job.started.elapsed() >= Duration::from_millis(170) {
            let mut cancel = false;
            let reply = Modal::new(Id::new(("cell-replace", tab.id)))
                .backdrop_color(Ink::from_black_alpha(40))
                .frame(Frame::new().fill(WHITE).corner_radius(10).inner_margin(18))
                .show(ctx, |u| {
                    u.set_width(298.);
                    u.horizontal(|u| {
                        u.label(Caption::new("正在检查并替换单元格…").font(heavy(15.)));
                        u.with_layout(Layout::right_to_left(Align::Center), |u| {
                            cancel = action(u, None, "取消", false)
                        });
                    });
                });
            if cancel || reply.should_close() {
                v.grid.replacing = None;
                v.message("已取消替换");
                ctx.request_repaint();
                return;
            }
        }
        ctx.request_repaint_after(Duration::from_millis(38));
        return;
    }
    let mut task = v.grid.replacing.take().unwrap();
    if let Body::Sheet(b) = &mut tab.body {
        match task.job.take().unwrap().join() {
            Ok(Ok((sheet, n))) => {
                if n > 0 {
                    b.sheets[v.index] = sheet;
                    v.edit();
                }
                v.message(format!("已替换 {n} 处文本，跳过公式、数值和只读格"));
            }
            Ok(Err(e)) => v.message(e.to_string()),
            Err(_) => v.message("替换未完成，未更改数据"),
        }
        tab.record();
    }
    ctx.request_repaint();
}
