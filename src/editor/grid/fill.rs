use super::*;
impl GridState {
    pub(super) fn copy(
        &self,
        sh: &Sheet,
        before: &[Sheet],
        after: &[Sheet],
        lo: Coord,
        hi: Coord,
    ) -> String {
        Sheet::selection_text(Calc::with_siblings(sh, before, after), lo, hi, |at| {
            self.physical(at)
        })
    }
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
