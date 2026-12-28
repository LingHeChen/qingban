//! Validate split boundaries in the dialog before asking for a destination.
use super::*;
use qingban::printing::{MAX_OUTPUT_PAGES, PageChoice, page_numbers};

pub(super) struct Dialog {
    fixed: bool,
    value: String,
    focus: bool,
}

impl Default for Dialog {
    fn default() -> Self {
        Self {
            fixed: true,
            value: "1".into(),
            focus: true,
        }
    }
}

impl Dialog {
    fn ends(&self, total: usize) -> Result<Vec<usize>> {
        ensure!(total > 1, "至少需要两页才能拆分");
        let limit = MAX_OUTPUT_PAGES;
        let mut ends: Vec<usize> = if self.fixed {
            let max = (total - 1).min(limit);
            let step = self.value.trim().parse::<usize>().unwrap_or_default();
            ensure!((1..=max).contains(&step), "每份页数应在 1 到 {max} 之间");
            ensure!(
                total.div_ceil(step) <= limit,
                "最多生成 {limit} 份，请增加每份页数"
            );
            (step..total).step_by(step).collect()
        } else {
            let pages = page_numbers(PageChoice::Custom, 0, total - 1, &self.value)?;
            ensure!(pages.len() < limit, "最多生成 {limit} 份");
            pages.into_iter().map(|p| p + 1).collect()
        };
        ends.push(total);
        ensure!(
            ends[0] <= limit && ends.windows(2).all(|w| w[1] - w[0] <= limit),
            "每份最多 {limit} 页，请添加分隔页码"
        );
        Ok(ends)
    }
}

pub(super) fn dialog(ctx: &CanvasContext, d: &Pdf, v: &mut View, cmd: &mut Command) {
    let Some(form) = v.pdf.split.as_mut() else {
        return;
    };
    let mut close = false;
    let modal = Modal::new(Id::new("pdf-split-pages"))
        .frame(Frame::new().corner_radius(10).inner_margin(20).fill(WHITE));
    let dialog = modal.show(ctx, |u| {
        u.set_width(364.);
        u.label(Caption::new(format!("拆分 PDF  ·  共 {} 页", d.pages.len())).font(heavy(16.)));
        u.add_space(9.);
        u.horizontal(|u| {
            for (fixed, title) in [(true,"固定页数"),(false,"指定分隔页")] {
                if u.selectable_label(form.fixed == fixed, title).clicked() && form.fixed != fixed {
                    *form = Dialog { fixed, ..Dialog::default() };
                }
            }
        });
        u.add_space(5.);
        let hint = if form.fixed {
            "每份页数，填 1 则每页单独保存"
        } else {
            "在指定页后拆分，多个页码用逗号分隔"
        };
        u.label(Caption::new(hint).size(13.).color(SUB));
        let id = u.id().with("split-pages");
        if std::mem::take(&mut form.focus) {
            edit::focus(u, id, 0, form.value.chars().count());
        }
        // Consume the dialog's submit key before the single-line editor
        // relinquishes focus. Invalid input stays ready for correction.
        let enter = u.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        let out = TextField::singleline(&mut form.value)
            .id(id)
            .font(font(14.))
            .char_limit(4096)
            .hint_text(if form.fixed {"1"} else {"1, 3, 5"})
            .desired_width(348.)
            .min_size(vec2(364., 33.))
            .margin(Margin::symmetric(8, 4))
            .vertical_align(Align::Center)
            .show(u);
        menus::text(&out, &form.value);
        let ends = form.ends(d.pages.len());
        form.focus = enter && ends.is_err();
        match &ends {
            Ok(parts) => u.label(Caption::new(format!("将生成 {} 个 PDF，存入新文件夹",parts.len())).size(13.).color(GREEN)),
            Err(e) => u.label(Caption::new(e.to_string()).size(13.).color(rgb(0xb6382c))),
        };
        u.add_space(6.);
        u.label(Caption::new("按原页码命名，重名目录自动编号。文档级书签、附件和标签可能不随页复制，原件保持不变。").size(13.).color(SUB));
        u.add_space(12.);
        u.horizontal(|u| {
            u.add_enabled_ui(ends.is_ok(), |u| {
                let submit = action(u, None, "选择输出目录…", true) || enter;
                if submit && let Ok(ends) = ends {
                    *cmd = Command::SplitPages(ends);
                    close = true;
                }
            });
            if action(u,None,"取消",false) {
                close = true;
            }
        });
    });
    if close || dialog.should_close() {
        v.pdf.split = None;
        ctx.memory_mut(|m| m.stop_text_input());
        ctx.request_repaint();
    }
}
