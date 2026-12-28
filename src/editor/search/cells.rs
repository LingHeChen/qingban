use super::*;
use qingban::office::sheet::{CellSearch, SearchIn};

#[derive(Default, Clone, Copy, PartialEq)]
enum Where {
    #[default]
    Book,
    Sheet,
    Areas,
}
#[derive(Default)]
pub(super) struct Options {
    target: Where,
    selection: Option<Capture>,
    pub query: CellSearch,
}
struct Capture {
    sheet: usize,
    areas: Vec<grid::Area>,
    projection: Option<std::sync::Weak<Vec<usize>>>,
}
impl Options {
    pub fn menu(&mut self, u: &mut Pane, index: usize, state: &grid::GridState, csv: bool) -> bool {
        let mut changed = false;
        let label = if self.target == Where::Areas {
            "选区"
        } else if self.target == Where::Sheet || state.projected() || csv {
            "本表"
        } else {
            "工作簿"
        };
        edit::dropdown_width(u, label, 186., |u| {
            if !csv
                && !state.projected()
                && u.selectable_label(self.target == Where::Book, "整个工作簿")
                    .clicked()
            {
                self.target = Where::Book;
                changed = true;
            }
            if u.selectable_label(
                self.target != Where::Areas
                    && (csv || state.projected() || self.target == Where::Sheet),
                if state.projected() {
                    "筛选结果"
                } else {
                    "当前工作表"
                },
            )
            .clicked()
            {
                self.target = Where::Sheet;
                changed = true;
            }
            if !state.empty_projection()
                && u.selectable_label(self.target == Where::Areas, "当前选区")
                    .on_hover_text("使用此时选中的区域，可包含多个选区")
                    .clicked()
            {
                self.selection = Some(Capture {
                    sheet: index,
                    areas: state.areas(),
                    projection: state.rows().as_ref().map(Arc::downgrade),
                });
                self.target = Where::Areas;
                changed = true;
            }
            u.separator();
            for (field, name) in [
                (SearchIn::Both, "内容和公式"),
                (SearchIn::Values, "只查值"),
                (SearchIn::Formulas, "只查公式"),
            ] {
                if !csv
                    && u.selectable_label(field == self.query.field, name)
                        .clicked()
                {
                    self.query.field = field;
                    changed = true;
                }
            }
            if !csv {
                u.separator();
            }
            for (flag, name) in [
                (&mut self.query.sensitive, "区分大小写"),
                (&mut self.query.whole, "单元格完整匹配"),
            ] {
                if u.selectable_label(*flag, name).clicked() {
                    *flag = !*flag;
                    changed = true;
                }
            }
            if changed {
                u.close();
            }
        });
        changed
    }
    pub fn scope(&mut self, index: usize, grid: &grid::GridState) -> Result<Option<Arc<Scope>>> {
        let rows = grid.rows();
        let mut regions = Vec::new();
        if self.target == Where::Areas {
            let selected = self.selection.as_ref().context("请重新选择查找范围")?;
            let unchanged = match (&selected.projection, &rows) {
                (None, None) => true,
                (Some(a), Some(b)) => a.ptr_eq(&Arc::downgrade(b)),
                _ => false,
            };
            ensure!(
                selected.sheet == index && unchanged && !selected.areas.is_empty(),
                "工作表或筛选结果已改变，请重新选择查找范围"
            );
            regions.clone_from(&selected.areas);
        } else {
            self.selection = None;
        }
        self.query.visible_only = true;
        self.query.sheet = (self.target != Where::Book || rows.is_some()).then_some(index);
        Ok((rows.is_some() || !regions.is_empty()).then(|| {
            Arc::new(Scope::new(
                index,
                rows.as_deref().map(Vec::as_slice),
                regions,
            ))
        }))
    }
    pub fn selected(&self) -> bool {
        self.target == Where::Areas
    }
}

/// A bounded literal replacement. Unicode ranges are measured in characters of
/// the original cell, so case folding can never split a UTF-8 sequence.
pub(in crate::editor) struct Substitute {
    matcher: literal::Literal,
    pub replacement: String,
    whole: bool,
}
impl Substitute {
    pub fn new(from: &str, to: &str, options: CellSearch) -> Self {
        Self {
            matcher: literal::Literal::new(from, options.sensitive),
            replacement: to.to_owned(),
            whole: options.whole,
        }
    }
    pub fn apply(&self, s: &str, max_bytes: usize) -> Result<Option<(String, usize)>> {
        let found = self.matcher.bytes(s, 100_001);
        if found.is_empty() {
            return Ok(None);
        }
        if self.whole && !(found.len() == 1 && found[0] == (0..s.len())) {
            return Ok(None);
        }
        ensure!(
            found.len() <= 100_000
                && self.replacement.len().saturating_mul(found.len()) <= max_bytes,
            "替换结果过大，请缩小查找范围"
        );
        let mut out = String::new();
        let mut bytes = 0;
        let mut count = 0;
        for range in found {
            if s[range.clone()] != self.replacement {
                count += 1;
            }
            out.push_str(&s[bytes..range.start]);
            out.push_str(&self.replacement);
            bytes = range.end;
        }
        out.push_str(&s[bytes..]);
        ensure!(out.len() <= max_bytes, "替换结果过大，请缩小查找范围");
        Ok((count > 0).then_some((out, count)))
    }
}
