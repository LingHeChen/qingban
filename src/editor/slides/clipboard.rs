//! Keep editable objects inside this app. A matching system clipboard marker
//! is required even when other programs put exactly the same text back.
use super::*;
use qingban::office::slides::ObjectBlock;
use std::cell::Cell;

struct Transfer {
    block: ObjectBlock,
    cut: Cell<bool>,
}
pub(super) fn copy(ctx: &CanvasContext, d: &Deck, v: &mut View, cut: bool) {
    let ids = objects::indices(v, &d.slides[v.index]);
    if ids.is_empty() {
        return;
    }
    let block = match d.copy_objects(v.index, &ids) {
        Ok(value) => value,
        Err(e) => return v.message(format!("无法复制 · {e}")),
    };
    let moving = cut && block.can_move(d);
    let message = if !block.portable() {
        "所选对象含特殊关联，仅能在本页复制".into()
    } else if moving {
        format!(
            "已剪切 {} 个对象，粘贴到本演示文稿后移动 · Esc 取消",
            block.len()
        )
    } else if cut {
        "为保留原有对象与关联，本次已改为复制".into()
    } else {
        format!(
            "已复制 {} 个对象，可粘贴到其他幻灯片或演示文稿",
            block.len()
        )
    };
    ctx.copy_local(
        block.text(),
        Transfer {
            block,
            cut: Cell::new(moving),
        },
    );
    v.message(message);
}

pub(super) fn keyboard(ui: &Pane, d: &mut Deck, v: &mut View) -> bool {
    if ui.input(|i| i.key_pressed(Key::Escape))
        && let Some(t) = ui.ctx().local_copy::<Transfer>()
        && t.cut.replace(false)
    {
        v.message("已取消剪切，原对象保留");
        return true;
    }
    let event = ui.input_mut(|i| {
        let index = i
            .events
            .iter()
            .position(|event| matches!(event, Event::Copy | Event::Cut | Event::Paste(_)))?;
        Some(i.events.remove(index))
    });
    match event {
        Some(Event::Copy) => copy(ui.ctx(), d, v, false),
        Some(Event::Cut) => copy(ui.ctx(), d, v, true),
        Some(Event::Paste(text)) => {
            let plain = ui.input(|i| i.paste_values_only);
            if !plain && let Some(t) = ui.ctx().local_paste::<Transfer>() {
                paste(d, v, &t);
            } else {
                paste_external(d, v, text, grid::copied_extent(ui.ctx()), plain);
            }
        }
        _ => return false,
    }
    true
}

pub(super) fn paste_menu(u: &mut Pane) {
    if menus::item(u, "粘贴", "⌘V", true) {
        u.ctx().send(HostCommand::RequestPaste);
    }
    if menus::item(u, "粘贴为纯文本", "⇧⌘V", true) {
        u.ctx().send(HostCommand::RequestPasteValues);
    }
}

fn paste_external(
    d: &mut Deck,
    v: &mut View,
    text: String,
    extent: Option<(usize, usize)>,
    plain: bool,
) {
    // One copied cell can itself contain line breaks, quotes and tabs. Only
    // unescape its TSV envelope when the clipboard marker identifies it.
    if extent == Some((1, 1))
        && let Some(cell) = text.strip_prefix('"').and_then(|s| s.strip_suffix('"'))
    {
        return paste_text(d, v, cell.replace("\"\"", "\""));
    }
    if !plain && !text.trim().is_empty() {
        match Object::from_spreadsheet(&text, extent, [d.width, d.height]) {
            Ok(Some(shape)) => {
                let list = &mut d.slides[v.index].shapes;
                list.push(shape);
                open_graphic(v, list.len() - 1);
                v.edit();
                return v.message("已粘贴为可编辑表格 · 数据独立于原电子表格");
            }
            Err(e) => return v.message(format!("未粘贴 · {e}")),
            Ok(None) => {}
        }
    }
    paste_text(d, v, text);
}

fn paste(d: &mut Deck, v: &mut View, t: &Transfer) {
    let source = t.block.source_page(d);
    let moving = t.cut.get() && source.is_some();
    let result = if moving {
        d.move_objects(v.index, &t.block)
    } else {
        d.paste_objects(v.index, &t.block)
    };
    match result {
        Ok(ids) => {
            let n = ids.len();
            let cut = t.cut.replace(false);
            v.media.leave_page();
            objects::set(v, ids);
            if moving && source == Some(v.index) {
                v.message("所选对象已在本页，位置未改变");
                return;
            }
            v.edit();
            v.message(if moving {
                format!("已移动 {n} 个对象 · 可撤销")
            } else if cut {
                format!("已粘贴 {n} 个对象，原文稿保留原件")
            } else {
                format!("已粘贴 {n} 个对象")
            });
        }
        Err(e) => v.message(format!("未粘贴，原对象保留 · {e}")),
    }
}

fn paste_text(d: &mut Deck, v: &mut View, text: String) {
    if text.trim().is_empty() {
        return;
    }
    if text.len() > 128 * 1024 || text.chars().count() > 32767 || text.lines().count() > 512 {
        v.message("文字内容过长，请分段粘贴");
        return;
    }
    let text = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\t', "    ");
    let w = d.width * 0.65;
    let lines = text
        .split('\n')
        .map(|s| {
            let units = s
                .chars()
                .map(|c| if c.is_ascii() { 11. } else { 20. })
                .sum::<f32>();
            (units / w.max(1.)).ceil().max(1.)
        })
        .sum::<f32>();
    let h = (lines * 27. + 20.).min(d.height * 0.8);
    let list = &mut d.slides[v.index].shapes;
    let mut item = Object::textbox((d.width - w) * 0.5, (d.height - h) * 0.5, w, h, &text);
    item.style.size = 20.;
    list.push(item);
    objects::select(v, Some(list.len() - 1));
    v.edit();
    v.message("已粘贴为文本框，双击可编辑");
}
