//! Hold a single clipboard snapshot while the dialog is open. A matching
//! marker from the host is required before enabling formulas and formatting.
use super::*;

pub(in crate::editor::grid) struct Dialog {
    at: Coord,
    index: usize,
    source: Option<Rc<Transfer>>,
    text: String,
    options: PasteOptions,
}

pub(in crate::editor) fn paste_special(ctx: &CanvasContext, v: &mut View) {
    if v.grid.preparing() || v.grid.editing_cell() || v.grid.ref_pick.is_some() {
        v.message("请先完成当前编辑");
        return;
    }
    if v.grid.multiple() {
        v.message("粘贴前请先选中一个连续区域");
        return;
    }
    ctx.memory_mut(|m| m.stop_text_input());
    v.grid.paste_special = Some(Box::new(Dialog {
        at: v.grid.at,
        index: v.index,
        source: None,
        text: String::new(),
        options: PasteOptions::default(),
    }));
    ctx.send(HostCommand::RequestPaste);
    ctx.request_repaint();
}

impl Dialog {
    fn receive(&mut self, ctx: &CanvasContext) {
        let Some(text) = ctx.input_mut(|i| {
            i.events.iter_mut().rev().find_map(|e| match e {
                Event::Paste(text) => Some(std::mem::take(text)),
                _ => None,
            })
        }) else {
            return;
        };
        self.source = ctx.local_paste::<Transfer>();
        if self.source.is_some() {
            self.text.clear();
        } else {
            ctx.clear_local_copy();
            self.text = text;
        }
    }

    fn controls(&mut self, u: &mut Pane, target: Coord, csv: bool) -> (bool, bool) {
        let rich = !csv && self.source.as_ref().is_some_and(|t| !t.csv);
        let ready = self.source.is_some() || !self.text.is_empty();
        let options = &mut self.options;
        if !rich && matches!(options.kind, Paste::Formulas | Paste::Formats) {
            options.kind = Paste::All;
        }
        u.set_width(344.);
        u.spacing_mut().item_spacing = vec2(10., 11.);
        u.label(Caption::new("选择性粘贴").font(heavy(16.)));
        let source = if let Some(t) = &self.source {
            let (rows, cols) = options.shape(t.block.size());
            format!("{rows} 行 × {cols} 列")
        } else if ready {
            "剪贴板文本".to_owned()
        } else {
            "尚未读取到表格或文本".to_owned()
        };
        u.label(
            Caption::new(format!("从 {} 开始  ·  {source}", address(target)))
                .color(SUB)
                .size(13.),
        );
        u.horizontal(|u| {
            u.selectable_value(&mut options.kind, Paste::All, "全部");
            u.selectable_value(&mut options.kind, Paste::Values, "仅值");
            if rich {
                u.selectable_value(&mut options.kind, Paste::Formulas, "仅公式");
                u.selectable_value(&mut options.kind, Paste::Formats, "仅格式");
            }
        });
        let hint = match options.kind {
            _ if !ready => "请复制单元格，回到此处粘贴以重新读取。",
            Paste::Formats => "只更改目标格式，保留已有值和公式。",
            Paste::Formulas => "平移公式引用，跳过普通值，保留目标格式。",
            _ if csv => "CSV 只保留数据，无法保存公式和格式。",
            Paste::Values if self.source.is_none() => "以等号开头的内容将作为普通文本粘贴。",
            Paste::Values => "粘贴公式结果和普通值，保留目标格式。",
            _ if !rich => "仅轻办内复制的工作表单元格支持公式与格式。",
            _ => "粘贴单元格内容和格式，平移相对引用。",
        };
        u.label(Caption::new(hint).size(12.5).color(SUB));
        u.horizontal(|u| {
            u.checkbox(&mut options.transpose, "转置");
            if options.kind != Paste::Formulas {
                u.checkbox(&mut options.skip_blanks, "跳过空白");
            }
        });
        if self.source.as_ref().is_some_and(|t| t.cut) {
            u.label(
                Caption::new("将粘贴副本，保留剪切来源。")
                    .color(SUB)
                    .size(12.5),
            );
        }
        let mut confirm = false;
        let mut cancel = false;
        u.horizontal(|u| {
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                confirm = u
                    .add_enabled_ui(ready, |u| action(u, None, "确认粘贴", true))
                    .inner;
                cancel = action(u, None, "取消", false);
            });
        });
        (
            cancel,
            ready && (confirm || u.input(|i| i.key_pressed(Key::Enter))),
        )
    }
}

pub(in crate::editor::grid) fn poll(ctx: &CanvasContext, tab: &mut Tab) {
    let v = &mut tab.view;
    let Some(mut dialog) = v.grid.paste_special.take() else {
        return;
    };
    let Body::Sheet(book) = &mut tab.body else {
        return;
    };
    let sh = &mut book.sheets[v.index];
    if sh.readonly() || dialog.at != v.grid.at || dialog.index != v.index {
        v.message("粘贴位置已变化或工作表只读，请重新选择");
        return;
    }
    dialog.receive(ctx);
    let mut choice = (false, false);
    let modal = Modal::new(Id::new(("grid-paste", tab.id)))
        .backdrop_color(Ink::from_black_alpha(40))
        .frame(Frame::new().fill(WHITE).corner_radius(12).inner_margin(18))
        .show(ctx, |u| {
            choice = dialog.controls(u, v.grid.physical(dialog.at), sh.is_csv());
        });
    let (cancel, confirm) = choice;
    if cancel || modal.should_close() {
        v.message("已取消粘贴");
    } else if confirm {
        paste_copy(ctx, v, sh, dialog.source, dialog.text, dialog.options, true);
        tab.record();
    } else {
        v.grid.paste_special = Some(dialog);
        return;
    }
    ctx.request_repaint();
}
