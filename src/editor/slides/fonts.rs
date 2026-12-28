//! Document-wide font replacement. Inventory is built only on demand.
use super::super::form::{note, rule};
use super::*;
use qingban::office::{slides::FontUsage, word::editor_fonts};

#[derive(Default)]
pub(super) struct Panel {
    used: Vec<(FontUsage, bool)>,
    installed: Vec<&'static str>,
    source: usize,
    target: Option<&'static str>,
    query: String,
}

pub(super) fn open(v: &mut View) {
    objects::select(v, None);
    v.graphic.close();
    v.inspector.reset_preview();
    v.inspector.open();
    v.inspector.fonts = Some(Box::default());
}

fn label_name(usage: &FontUsage, missing: bool) -> String {
    if usage.family.is_empty() {
        "默认字体（未指定）".into()
    } else if missing {
        format!("{} · 本机未匹配", truncate(&usage.family, 13))
    } else {
        truncate(&usage.family, 23)
    }
}

impl Panel {
    fn refresh(&mut self, ui: &Pane, deck: &Deck) {
        let old = self.used.get(self.source).map(|(f, _)| f.family.clone());
        ui.text_system(|ts| {
            let mut available: Vec<_> = ts
                .installed_families()
                .filter(|f| !f.is_empty() && f.len() <= 256 && !f.starts_with(['.', '@', '+']))
                .collect();
            let known = !available.is_empty();
            available.sort_by_cached_key(|f| f.to_lowercase());
            self.installed.clear();
            // Keep common, locally available Office families at the top.
            for &(_, family) in editor_fonts() {
                if let Some(name) = ts
                    .installed_family(family)
                    .or_else(|| (!known).then_some(family))
                    && !self.installed.contains(&name)
                {
                    self.installed.push(name);
                }
            }
            let favorites = self.installed.len();
            for name in available {
                if !self.installed[..favorites].contains(&name) {
                    self.installed.push(name);
                }
            }
            self.used = deck
                .font_usage()
                .into_iter()
                .map(|f| {
                    let missing =
                        known && !f.family.is_empty() && ts.installed_family(&f.family).is_none();
                    (f, missing)
                })
                .collect();
            self.used.sort_by_key(|(_, missing)| !missing);
            self.source = old
                .and_then(|old| self.used.iter().position(|(f, _)| f.family == old))
                .unwrap_or(0);
        });
    }

    pub(super) fn show(mut self: Box<Self>, ui: &mut Pane, r: Rect, d: &mut Deck, v: &mut View) {
        if ui.input(|i| i.key_pressed(Key::Escape)) && !Popup::is_any_open(ui.ctx()) {
            v.inspector.toggle();
            return;
        }
        if self.installed.is_empty() {
            self.refresh(ui, d);
        }
        let mut panel = sub(ui, r, "replace-fonts");
        let mut apply = false;
        Scroller::vertical().show(&mut panel, |u| {
            let width = (r.width() - 10.).max(45.);
            u.set_width(width);
            u.spacing_mut().item_spacing.y = 7.;
            u.horizontal(|u| {
                u.label(Caption::new(format!("文稿字体 · {} 种", self.used.len())).size(13.));
                if u.button("刷新").on_hover_text("刷新字体列表").clicked() {
                    self.refresh(u, d);
                }
            });
            if self.used.is_empty() {
                note(u, "没有可替换的文字。已锁定的对象和母版保持原样。");
                return;
            }
            let (current, missing) = &self.used[self.source];
            Choice::from_id_salt("from")
                .width(width)
                .height(268.)
                .selected_text(label_name(current, *missing))
                .show_ui(u, |u| {
                    for (i, (f, missing)) in self.used.iter().enumerate() {
                        if u.selectable_label(i == self.source, label_name(f, *missing)).on_hover_text(&f.family).clicked() {
                            self.source = i;
                            u.close();
                        }
                    }
                });
            let (current, _) = &self.used[self.source];
            note(u, format!("涉及 {} 页，共 {} 处文本框或单元格", current.slides, current.objects));
            rule(u);
            u.label(Caption::new("替换为本机字体").size(13.));
            if self.installed.len() > 15 {
                footers::input(u, &mut self.query, "搜索本机字体");
            }
            let needle = self.query.trim().to_lowercase();
            Choice::from_id_salt("to")
                .width(width)
                .height(268.)
                .selected_text(truncate(self.target.unwrap_or("选择目标字体"), 23))
                .show_ui(u, |u| {
                    let mut any = false;
                    for &face in &self.installed {
                        if !needle.is_empty() && !face.to_lowercase().contains(&needle) {
                            continue;
                        }
                        any = true;
                        if u.selectable_label(self.target == Some(face), truncate(face, 23)).on_hover_text(face).clicked() {
                            self.target = Some(face);
                            self.query.clear();
                            u.close();
                        }
                    }
                    if !any { note(u, "没有匹配字体"); }
                });
            rule(u);
            let enabled = self.target.is_some_and(|t| !t.eq_ignore_ascii_case(&current.family));
            u.add_enabled_ui(enabled, |u| {
                apply = action(u, None, "全部替换", true);
            });
            note(u, "将替换所有页的文字，包括组合内文字和表格。保留锁定对象、母版、动态字段、图表和 SmartArt。");
        });
        if apply && let Some(target) = self.target {
            match d.replace_font(&self.used[self.source].0.family, target) {
                Ok(report) if report.objects > 0 => {
                    objects::select(v, None);
                    v.edit();
                    v.inspector.toggle();
                    v.message(format!(
                        "已将 {} 页的 {} 处文字替换为 {}",
                        report.slides, report.objects, target
                    ));
                    return;
                }
                Ok(_) => {
                    self.refresh(ui, d);
                    v.message("没有需要替换的字体，已刷新列表");
                }
                Err(e) => v.message(format!("无法替换字体 · {e:#}")),
            }
        }
        v.inspector.fonts = Some(self);
    }
}
