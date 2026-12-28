use super::*;
use qingban::office::word::Rule;

pub(super) fn menu(ui: &mut Pane, regular: bool) -> Option<CellFormat> {
    use CellFormat::*;
    let mut change = None;
    ui.menu_button("单元格格式", |u| {
        u.label(Caption::new("垂直对齐").size(12.).color(SUB));
        u.horizontal(|u| {
            for (label, value) in [("靠上", Top), ("居中", Middle), ("靠下", Bottom)] {
                if u.button(label).clicked() {
                    change = Some(value);
                    u.close();
                }
            }
        });
        u.separator();
        u.label(Caption::new("底纹").size(12.).color(SUB));
        if let Some(c) = edit::palette(u, None) {
            change = Some(Fill(Some(c)));
        }
        if menus::item(u, "无底纹", "", true) {
            change = Some(Fill(None));
        }
        if !regular {
            return;
        }
        u.separator();
        let id = u.id().with("word-border");
        let (mut color, mut width) = u
            .ctx()
            .data(|s| s.get_temp::<(u32, f32)>(id))
            .unwrap_or((0x263337, 0.75));
        u.horizontal(|u| {
            u.label(Caption::new("边框").size(12.).color(SUB));
            u.add(
                DragValue::new(&mut width)
                    .range(0.25..=6.)
                    .speed(0.125)
                    .suffix(" 磅"),
            );
        });
        u.horizontal(|u| {
            u.spacing_mut().item_spacing.x = 4.;
            for (c, label) in [
                (0x263337, "深灰"),
                (0x97a6b0, "浅灰"),
                (0x087a68, "墨绿"),
                (0x3869d4, "蓝色"),
                (0xa83c3c, "红色"),
            ] {
                let (r, response) = u.allocate_exact_size(Delta::splat(23.), Interaction::click());
                frame(
                    u.painter(),
                    r,
                    4,
                    rgb(c),
                    if c == color || response.hovered() {
                        GREEN
                    } else {
                        LINE
                    },
                );
                if c == color {
                    u.painter().rect_filled(r.shrink(9.), 2, WHITE);
                }
                if response.on_hover_text(label).clicked() {
                    color = c;
                }
            }
        });
        u.ctx().data_mut(|s| s.insert_temp(id, (color, width)));
        for (name, outline, clear) in [
            ("全部边框", false, false),
            ("外框线", true, false),
            ("无边框", false, true),
        ] {
            if menus::item(u, name, "", true) {
                change = Some(Borders {
                    outline,
                    rule: (!clear).then_some(Rule { color, width }),
                });
            }
        }
        u.separator();
        if menus::item(u, "整表均分列宽", "", true) {
            change = Some(DistributeColumns);
        }
    });
    change
}
