//! Use the existing font selector and context menu to keep the toolbar narrow.
use super::*;
use qingban::office::word::TextSpan;
use qingban::{FontEffects, FontScript, Highlight, Strike};

#[derive(Clone, Copy)]
pub(in crate::editor::word) enum Change {
    Highlight(Highlight),
    Strike(Strike),
    Script(FontScript),
}
impl Change {
    pub(in crate::editor::word) fn apply(self, d: &mut Word, v: &mut View, span: TextSpan) {
        let targets = selection::targets(v, span);
        if v.word_selection.protected()
            || v.word_tracking
            || selection::targets(v, span)
                .any(|i| d.lines[i].has_revisions() || d.lines[i].is_toc())
        {
            v.message("请先处理选区中的修订或目录");
            return;
        }
        let mut changed = false;
        for i in targets {
            let p = &mut d.lines[i];
            let range = if v.word_selection.cells.is_some() || span.start == span.end {
                0..0
            } else {
                let Some(r) = span.range(i, p.text.chars().count()) else {
                    continue;
                };
                if r.is_empty() {
                    continue;
                }
                r
            };
            changed |= p.change_effects(range, |f| match self {
                Self::Highlight(color) => f.highlight = color,
                Self::Strike(strike) => f.strike = strike,
                Self::Script(script) => f.script = script,
            });
        }
        if changed {
            v.edit();
        }
        selection::restore_focus(v);
    }
}

pub(in crate::editor::word) fn draw(u: &mut Pane, current: FontEffects) -> Option<Change> {
    let mut change = None;
    u.horizontal(|u| {
        u.spacing_mut().item_spacing.x = 3.;
        let strike = current.strike != Strike::None;
        if u.selectable_label(strike, "删除线").clicked() {
            change = Some(Change::Strike(if strike {
                Strike::None
            } else {
                Strike::Single
            }));
        }
        for (script, label) in [
            (FontScript::Superscript, "上标"),
            (FontScript::Subscript, "下标"),
        ] {
            let selected = current.script == script;
            if u.selectable_label(selected, label).clicked() {
                change = Some(Change::Script(if selected {
                    FontScript::Baseline
                } else {
                    script
                }));
            }
        }
    });
    u.menu_button("文字高亮", |u| {
        let palette = [
            (Highlight::Yellow, "黄色"),
            (Highlight::Green, "绿色"),
            (Highlight::Cyan, "青色"),
            (Highlight::Magenta, "洋红"),
            (Highlight::Blue, "蓝色"),
            (Highlight::Red, "红色"),
            (Highlight::DarkBlue, "深蓝"),
            (Highlight::DarkCyan, "深青"),
            (Highlight::DarkGreen, "深绿"),
            (Highlight::DarkMagenta, "深洋红"),
            (Highlight::DarkRed, "暗红"),
            (Highlight::DarkYellow, "深黄"),
            (Highlight::DarkGray, "深灰"),
            (Highlight::LightGray, "浅灰"),
            (Highlight::Black, "黑色"),
            (Highlight::White, "白色"),
        ];
        for row in palette.chunks(4) {
            u.horizontal(|u| {
                u.spacing_mut().item_spacing.x = 4.;
                for &(tone, name) in row {
                    let (rect, hit) = u.allocate_exact_size(vec2(27., 24.), Interaction::click());
                    let selected = current.highlight == tone;
                    frame(
                        u.painter(),
                        rect,
                        4,
                        WHITE,
                        if selected || hit.hovered() {
                            GREEN
                        } else {
                            LINE
                        },
                    );
                    frame(
                        u.painter(),
                        rect.shrink(if selected { 4. } else { 2. }),
                        2,
                        rgb(tone.rgb().unwrap()),
                        LINE,
                    );
                    if hit.on_hover_text(name).clicked() {
                        change = Some(Change::Highlight(tone));
                        u.close();
                    }
                }
            });
        }
        if u.button("取消高亮").clicked() {
            change = Some(Change::Highlight(Highlight::None));
            u.close();
        }
    });
    if change.is_some() {
        u.close();
    }
    change
}
