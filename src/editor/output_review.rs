//! Ask once for the data actually staged for export. Never recalculate the
//! workbook between confirmation and delivery.
use super::*;
use qingban::office::formula::{FormulaLocation, FormulaReport};

pub(super) enum Decision {
    Locate,
    Cancel,
    Submit,
}

// Keep the user's filter and the workbook's hidden state intact. Formula
// addresses always refer to the source row, even for a sorted CSV export.
fn locate(tab: &mut Tab, first: &FormulaLocation) -> Result<()> {
    let Body::Sheet(book) = &tab.body else {
        anyhow::bail!("来源工作簿已关闭");
    };
    let (index, sh) = book
        .sheets
        .iter()
        .enumerate()
        .find(|(_, sh)| sh.name == first.sheet)
        .context("来源工作表已变化")?;
    ensure!(
        !sh.hidden && !sh.cell_hidden(first.at),
        "{first} 位于隐藏区域"
    );
    let v = &mut tab.view;
    ensure!(!v.grid.editing_cell(), "请先完成当前编辑，再核对 {first}");
    let row = if let Some(rows) = v.grid.rows() {
        ensure!(v.index == index, "请切换工作表核对 {first}，当前筛选已保留");
        rows.iter()
            .position(|&r| r == first.at.0)
            .with_context(|| format!("{first} 不在当前筛选结果内"))?
    } else {
        first.at.0
    };
    if index != v.index {
        v.grid = Default::default();
    }
    v.find.pause();
    v.find.stale = true;
    v.goto(index);
    v.grid.select((row, first.at.1));
    Ok(())
}

impl App {
    pub(super) fn review_formula(&mut self, index: usize, report: &FormulaReport) {
        let Some(first) = &report.first else {
            self.say("已取消输出", false);
            return;
        };
        let result = self
            .tabs
            .get_mut(index)
            .filter(|_| self.current == Some(index))
            .context("来源工作簿已切换")
            .and_then(|tab| locate(tab, first));
        match result {
            Ok(()) => self.say(format!("已取消输出，已定位到 {first}"), false),
            Err(e) => self.say(format!("已取消输出，{e}"), true),
        }
    }
}

pub(super) fn confirm(
    ctx: &CanvasContext,
    report: &FormulaReport,
    submit: &str,
    preview: bool,
) -> Option<Decision> {
    let mut answer = None;
    let dialog = Modal::new(Id::new("review-output-formulas"))
        .frame(Frame::new().corner_radius(10).inner_margin(20).fill(WHITE))
        .show(ctx, |u| {
            u.set_width(360.);
            u.label(Caption::new("部分公式结果需要核对").font(heavy(16.)));
            u.add_space(7.);
            if report.cached > 0 {
                u.label(
                    Caption::new(format!(
                        "有 {} 处使用文件中的缓存值，可能已过期。",
                        report.cached
                    ))
                    .size(13.5),
                );
            }
            if report.unavailable > 0 {
                u.label(
                    Caption::new(format!(
                        "有 {} 处无法计算，将输出错误标记。",
                        report.unavailable
                    ))
                    .size(13.5),
                );
            }
            if let Some(first) = &report.first {
                u.add_space(4.);
                u.label(
                    Caption::new(format!("首处位于 {first}"))
                        .color(SUB)
                        .size(13.),
                );
            }
            u.add_space(13.);
            u.horizontal(|u| {
                if action(u, None, "返回核对", true) {
                    answer = Some(Decision::Locate);
                }
                if action(u, None, submit, false) {
                    answer = Some(Decision::Submit);
                }
                if preview && action(u, None, "留在预览", false) {
                    answer = Some(Decision::Cancel);
                }
            });
        });
    if dialog.should_close() {
        answer = Some(Decision::Cancel);
    }
    if answer.is_some() {
        ctx.request_repaint();
    }
    answer
}
