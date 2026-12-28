use super::super::form::{note, rule, segments};
use super::*;
use qingban::office::slides::SlideFooter;

pub(super) struct Panel {
    settings: SlideFooter,
    date_enabled: bool,
    date: String,
    footer_enabled: bool,
    footer: String,
    today: String,
}

pub(super) fn open(v: &mut View, d: &Deck) {
    let settings = d.slides[v.index].footer_settings();
    objects::select(v, None);
    v.graphic.close();
    v.inspector.reset_preview();
    v.inspector.open();
    let today = SlideFooter::today();
    v.inspector.footer = Some(Panel {
        date_enabled: settings.date.is_some(),
        date: settings.date.clone().unwrap_or_else(|| today.clone()),
        footer_enabled: settings.footer.is_some(),
        footer: settings.footer.clone().unwrap_or_default(),
        today,
        settings,
    });
}

pub(super) fn input(ui: &mut Pane, value: &mut String, hint: &str) {
    let w = (ui.available_width() - 10.).max(45.);
    let f = TextField::singleline(value)
        .id(ui.id().with(hint))
        .hint_text(hint)
        .desired_width(w)
        .min_size(vec2(w, 29.))
        .font(font(13.))
        .show(ui);
    menus::text(&f, value);
}

impl Panel {
    pub(super) fn show(mut self, ui: &mut Pane, r: Rect, d: &mut Deck, v: &mut View) {
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            v.inspector.toggle();
            return;
        }
        let mut panel = sub(ui, r, "footers");
        let mut apply = None;
        Scroller::vertical().show(&mut panel, |u| {
            u.set_width((r.width() - 8.).max(50.));
            u.checkbox(&mut self.settings.number, "幻灯片编号");
            u.checkbox(&mut self.footer_enabled, "页脚文字");
            if self.footer_enabled {
                input(u, &mut self.footer, "输入页脚内容");
            }
            u.checkbox(&mut self.date_enabled, "日期");
            if self.date_enabled {
                segments(
                    u,
                    &mut self.settings.automatic_date,
                    &[(false, "固定日期"), (true, "自动更新")],
                );
                if self.settings.automatic_date {
                    note(u, format!("打开文件时更新 · {}", self.today));
                } else {
                    input(u, &mut self.date, "输入日期");
                }
            }
            rule(u);
            u.checkbox(&mut self.settings.omit_first, "首页不显示");
            note(u, "保留首页编号，从第二页显示。重新排序时编号随页面更新。");
            rule(u);
            u.horizontal(|u| {
                if action(u, None, "应用到本页", false) {
                    apply = Some(false)
                }
                if action(u, None, "全部应用", true) {
                    apply = Some(true)
                }
            });
            note(
                u,
                "全部应用会保留其他页面手写的原生页脚，普通文本框不受影响。",
            );
        });
        if let Some(all) = apply {
            self.settings.footer = self.footer_enabled.then(|| self.footer.trim().to_owned());
            self.settings.date = self.date_enabled.then(|| {
                if self.settings.automatic_date {
                    self.today.clone()
                } else {
                    self.date.trim().to_owned()
                }
            });
            match d.apply_footer(v.index, all, &self.settings) {
                Ok(report) => {
                    if report.changed_pages != 0 {
                        v.edit()
                    }
                    let mut msg = format!("已更新 {} 页", report.changed_pages);
                    if report.protected > 0 {
                        msg.push_str(&format!(
                            " · 已保留 {} 处原有字段或手写内容",
                            report.protected
                        ));
                    }
                    v.message(msg);
                    v.inspector.toggle();
                    return;
                }
                Err(e) => v.message(e.to_string()),
            }
        }
        v.inspector.footer = Some(self);
    }
}
