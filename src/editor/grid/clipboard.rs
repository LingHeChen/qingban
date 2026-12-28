use super::*;
use qingban::office::sheet::{CellBlock, Paste, PasteOptions};
use std::rc::Rc;
use std::sync::{Arc, Weak};
mod special;
pub(in crate::editor) use special::paste_special;
pub(super) use special::{Dialog, poll};

struct Transfer {
    block: Arc<CellBlock>,
    csv: bool,
    cut: bool,
    revision: u64,
    area: Area,
    rows: Option<Weak<Vec<usize>>>,
}
impl Transfer {
    fn unchanged(&self, sh: &Sheet, v: &View) -> bool {
        self.block.same_sheet(sh)
            && self.revision == v.sheet_generation
            && match (&self.rows, v.grid.rows()) {
                (None, None) => true,
                (Some(prev), Some(now)) => Weak::ptr_eq(prev, &Arc::downgrade(&now)),
                _ => false,
            }
    }
}

/// Only report dimensions when this paste carries the matching local marker.
/// A slide can distinguish a single column from ordinary multiline text.
pub(in crate::editor) fn copied_extent(ctx: &CanvasContext) -> Option<Coord> {
    Some(ctx.local_paste::<Transfer>()?.block.size())
}

pub(super) fn source(ctx: &CanvasContext, sh: &Sheet, v: &View) -> Option<(Coord, Coord)> {
    let t = ctx.local_copy::<Transfer>()?;
    (t.cut && t.unchanged(sh, v)).then_some((t.area.lo, t.area.hi))
}

pub(super) fn cancel(ctx: &CanvasContext, v: &mut View) {
    if let Some(copy) = ctx.local_copy::<Transfer>()
        && copy.cut
    {
        ctx.clear_local_copy();
        v.message("已取消剪切，原内容保留");
    }
}

pub(super) fn copy(
    ui: &Pane,
    v: &mut View,
    sh: &mut Sheet,
    before: &[Sheet],
    after: &[Sheet],
    cut: bool,
) {
    let areas = v.grid.areas();
    if areas.iter().map(|a| region_size(a.lo, a.hi)).sum::<usize>() > 100_000 {
        v.message("选区过大，请分批复制");
        return;
    }
    if cut && areas.len() != 1 {
        v.message("剪切前请先选中一个连续区域");
        return;
    }
    let rows = v.grid.rows();
    let mut parts = Vec::new();
    for &area in &areas {
        let (block, text) = match sh.copy_block(
            before,
            after,
            area.lo,
            area.hi,
            rows.as_deref().map(Vec::as_slice),
        ) {
            Ok(data) => data,
            Err(e) => {
                v.message(e.to_string());
                return;
            }
        };
        if areas.len() == 1 {
            let (height, width) = block.size();
            let moving = cut && block.can_move(sh);
            ui.ctx().copy_local(
                text,
                Transfer {
                    block: Arc::new(block),
                    csv: sh.is_csv(),
                    cut: moving,
                    revision: v.sheet_generation,
                    area,
                    rows: rows.as_ref().map(Arc::downgrade),
                },
            );
            if moving {
                v.message(format!(
                    "已剪切 {height} 行 × {width} 列，粘贴后移动 · Esc 取消"
                ));
            } else if cut {
                v.message("选区含受保护或合并的单元格，已改为复制");
            } else {
                v.message(format!("已复制 {height} 行 × {width} 列"));
            }
            return;
        }
        parts.push(text);
    }
    if !parts.is_empty() {
        ui.ctx().copy_text(parts.join("\n\n"));
        v.message(format!("已复制 {} 个选区的可见值", parts.len()));
    }
}

pub(super) fn paste(
    ui: &Pane,
    v: &mut View,
    sh: &mut Sheet,
    before: &[Sheet],
    after: &[Sheet],
    text: String,
) {
    let ctx = ui.ctx().clone();
    let local = ctx.local_paste::<Transfer>();
    let values_only = ui.input(|i| i.paste_values_only);
    if local.is_none() {
        ctx.clear_local_copy();
    }
    if let Some(t) = &local
        && t.cut
        && !values_only
        && t.block.same_sheet(sh)
    {
        if !t.unchanged(sh, v) {
            v.message("剪切后的表格或筛选已变化，请重新剪切");
            return;
        }
        let sheets = before
            .iter()
            .chain(std::iter::once(&*sh))
            .chain(after)
            .cloned()
            .collect();
        if let Err(e) = prepare::move_cells(v, sheets, t.block.clone()) {
            v.message(format!("无法移动，原内容已保留 · {e}"));
        }
        ctx.request_repaint();
        return;
    }
    let mode = if values_only {
        Paste::Values
    } else {
        Paste::All
    };
    paste_copy(&ctx, v, sh, local, text, mode.into(), false);
}

fn paste_copy(
    ctx: &CanvasContext,
    v: &mut View,
    sh: &mut Sheet,
    local: Option<Rc<Transfer>>,
    text: String,
    options: PasteOptions,
    special: bool,
) {
    let ctx = ctx.clone();
    let start = v.grid.at;
    prepare::change(v, sh, move |v, sh| {
        let rows = v.grid.rows();
        let map = rows.as_deref().map(Vec::as_slice);
        let Some(transfer) = local else {
            match sh.paste_text_special(start, &text, map, options) {
                Ok((true, end)) => {
                    if special {
                        v.grid.pick(start, end, false, false);
                        v.message("已粘贴文本 · 可撤销");
                    }
                    v.edit();
                    v.grid.old_ext = None;
                }
                Ok((false, _)) if special => v.message("没有需要修改的内容"),
                Err(e) => v.message(e.to_string()),
                _ => (),
            }
            return;
        };
        match transfer.block.paste(sh, start, map, options) {
            Ok((changed, end)) => {
                if transfer.cut
                    && ctx
                        .local_copy::<Transfer>()
                        .is_some_and(|current| Rc::ptr_eq(&current, &transfer))
                {
                    ctx.clear_local_copy();
                }
                v.grid.pick(start, end, false, false);
                if changed {
                    v.edit();
                    v.grid.old_ext = None;
                }
                let (h, w) = options.shape(transfer.block.size());
                if transfer.cut {
                    v.message("已粘贴副本，剪切来源保留");
                } else if changed {
                    let verb = match options.kind {
                        Paste::Values => "已粘贴值",
                        Paste::Formulas => "已粘贴公式",
                        Paste::Formats => "已粘贴格式",
                        _ => "已粘贴",
                    };
                    v.message(format!("{verb} {h} 行 × {w} 列"));
                } else {
                    v.message("没有需要修改的内容");
                }
            }
            Err(e) => v.message(e.to_string()),
        }
    })
}
