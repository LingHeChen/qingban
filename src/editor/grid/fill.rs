use super::*;
pub(super) enum CopyTask {
    Waiting(Coord),
    Background {
        _cancel: CancelCopy,
        job: JoinHandle<String>,
    },
}
pub(super) struct CancelCopy(Arc<AtomicBool>);
impl Drop for CancelCopy {
    fn drop(&mut self) {
        self.0.store(true, Relaxed);
    }
}

pub(super) fn copy_text(
    v: &mut View,
    sh: &Sheet,
    before: &[Sheet],
    after: &[Sheet],
    areas: &[Area],
    cut: bool,
) -> Option<String> {
    v.grid.copy_task = None;
    let results = &v.grid.recalc.values;
    let count = areas.iter().map(|a| region_size(a.lo, a.hi)).sum::<usize>();
    if cut || count <= 1024 {
        let parts = areas
            .iter()
            .map(|a| {
                let calc = if cut {
                    // A cut must finish copying before clearing any source cells.
                    Calc::with_siblings(sh, before, after).with_results(results)
                } else {
                    Calc::grid(sh, before, after, results)
                };
                Sheet::try_selection_text(calc, a.lo, a.hi, |at| v.grid.physical(at))
            })
            .collect::<Option<Vec<_>>>();
        if let Some(parts) = parts {
            return Some(parts.join("\n\n"));
        }
        if cut {
            v.message("选区尚未计算完成，请稍后再剪切");
            return None;
        }
        let at = v.grid.physical(v.grid.at);
        if count == 1 && sh.ready(at.0) {
            v.grid.copy_task = Some(CopyTask::Waiting(at));
            v.message("计算完成后将自动复制");
            return None;
        }
    }
    let (sh, before, after) = (sh.clone(), before.to_vec(), after.to_vec());
    let (areas, rows, results) = (areas.to_vec(), v.grid.rows(), results.clone());
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let work = move || {
        let mut parts = Vec::new();
        for area in areas {
            if flag.load(Relaxed) {
                break;
            }
            let calc = Calc::with_siblings(&sh, &before, &after)
                .with_results(&results)
                .cancellable(&flag);
            parts.push(Sheet::selection_text(calc, area.lo, area.hi, |at| {
                filter::mapped(rows.as_deref().map(Vec::as_slice), at)
            }));
        }
        parts.join("\n\n")
    };
    match std::thread::Builder::new()
        .name("copy-selection".into())
        .spawn(work)
    {
        Ok(job) => {
            v.grid.copy_task = Some(CopyTask::Background {
                _cancel: CancelCopy(stop),
                job,
            });
            v.message("正在后台复制选区…");
        }
        Err(e) => v.message(format!("无法复制：{e}")),
    }
    None
}

pub(super) fn poll_copy(ui: &Pane, v: &mut View, sh: &Sheet, before: &[Sheet], after: &[Sheet]) {
    let Some(task) = &v.grid.copy_task else {
        return;
    };
    let text = match task {
        CopyTask::Waiting(at) => {
            if !v.grid.recalc.values.contains_key(at) {
                return;
            }
            if v.grid.physical(v.grid.at) != *at || v.grid.multiple() || v.grid.at != v.grid.anchor
            {
                v.grid.copy_task = None;
                return;
            }
            let calc = Calc::with_siblings(sh, before, after).with_results(&v.grid.recalc.values);
            Sheet::selection_text(calc, *at, *at, |p| p)
        }
        CopyTask::Background { job, .. } => {
            if !job.is_finished() {
                ui.ctx().request_repaint_after(Duration::from_millis(40));
                return;
            }
            let Some(CopyTask::Background { job, .. }) = v.grid.copy_task.take() else {
                unreachable!()
            };
            let Ok(text) = job.join() else {
                v.message("复制失败，请重试");
                return;
            };
            text
        }
    };
    v.grid.copy_task = None;
    ui.ctx().copy_text(text);
    v.message("选区已复制");
}
pub(super) fn fill(v: &mut View, sh: &mut Sheet, right: bool) {
    if v.grid.multiple() {
        v.message("填充前请先选中一个连续区域");
        return;
    }
    let (lo, hi) = v.grid.region();
    if if right { lo.1 == hi.1 } else { lo.0 == hi.0 } {
        v.message(if right {
            "请框选首列和要填充的右侧区域"
        } else {
            "请框选首行和要填充的下方区域"
        });
        return;
    }
    if region_size(lo, hi) > 100_000 {
        v.message("填充区域过大，请分批操作");
        return;
    }
    prepare::change(v, sh, move |v, sh| {
        let mut changes = Vec::new();
        for r in lo.0..=hi.0 {
            for c in lo.1..=hi.1 {
                let src = v.grid.physical(if right { (r, lo.1) } else { (lo.0, c) });
                let dest = v.grid.physical((r, c));
                if src == dest {
                    continue;
                }
                if sh.locked(dest) || sh.locked(src) {
                    v.message("选区包含受保护的单元格，无法填充");
                    return;
                }
                let input = sh.input(src);
                let value = if sh.is_formula(src) {
                    match qingban::office::formula::translate(&input, src, dest) {
                        Some(s) => s,
                        None => {
                            v.message("公式包含无法移动的引用，填充已取消");
                            return;
                        }
                    }
                } else if !sh.is_csv() && sh.is_literal(src) {
                    format!("'{}", sh.literal_text(src))
                } else {
                    input.into_owned()
                };
                changes.push((dest, value));
            }
        }
        let mut count = 0;
        for (at, s) in changes {
            count += usize::from(sh.set(at, s));
        }
        if count > 0 {
            v.edit();
            v.grid.old_ext = None;
            v.message(format!("已填充 {count} 格"));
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
        from: String,
        to: String,
    ) -> Result<()> {
        ensure!(!positions.is_empty(), "本表没有匹配项");
        ensure!(positions.len() <= 100_000, "匹配单元格过多，请先筛选");
        ensure!(!from.is_empty() && from != to, "请输入不同的替换内容");
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let mut updated = sh.clone();
        let job = std::thread::Builder::new()
            .name("replace-text".into())
            .spawn(move || {
                updated.finish_index(&flag)?;
                ensure!(!flag.load(Relaxed) && !updated.readonly(), "工作表不可编辑");
                let mut changes = 0;
                positions.sort_unstable();
                positions.dedup();
                for at in positions {
                    if flag.load(Relaxed) {
                        break;
                    }
                    if updated.locked(at) || !updated.is_csv() && !updated.is_literal(at) {
                        continue;
                    }
                    let value = updated.literal_text(at);
                    let n = value.matches(&from).count();
                    if n == 0 {
                        continue;
                    }
                    let mut replacement = value.replace(&from, &to);
                    if !updated.is_csv()
                        && (replacement.starts_with(['=', '\''])
                            || replacement.parse::<f64>().is_ok())
                    {
                        replacement.insert(0, '\'');
                    }
                    if updated.set(at, replacement) {
                        changes += n;
                    }
                }
                Ok((updated, changes))
            })?;
        self.replacing = Some(Replacement {
            stop,
            job: Some(job),
        });
        Ok(())
    }
}
pub(super) fn poll(ui: &Pane, v: &mut View, sh: &mut Sheet) {
    let Some(p) = &v.grid.replacing else { return };
    if !p.job.as_ref().unwrap().is_finished() {
        ui.ctx().request_repaint_after(Duration::from_millis(40));
        return;
    }
    let mut done = v.grid.replacing.take().unwrap();
    match done.job.take().unwrap().join() {
        Ok(Ok((sheet, n))) => {
            if n != 0 {
                *sh = sheet;
                v.edit();
            }
            v.message(format!("已替换 {n} 处文本（区分大小写，跳过公式与只读格）"))
        }
        Ok(Err(e)) => v.message(e.to_string()),
        Err(_) => v.message("替换未完成，未更改数据"),
    }
}
