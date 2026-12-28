//! Text controls share Word's local font list. Imported font and paragraph
//! defaults are only overridden after an explicit choice.
use super::super::form::{field, segments};
use super::*;
use qingban::office::{
    slides::{Anchor, TextBoxStyle, TextList},
    word::editor_fonts,
};

/// Copy only supported formatting, never the object's identity, coordinates,
/// text, actions or relationships. Complex fills are left intact.
#[derive(Clone, Copy)]
pub(super) struct FormatBrush {
    style: qingban::Style,
    layout: TextBoxStyle,
    list: TextList,
    fill: Option<Option<u32>>,
}
impl FormatBrush {
    pub(super) fn toggle(v: &mut View, obj: &Object) {
        if v.objects.brush.take().is_some() {
            return;
        }
        let mut style = obj.style;
        if style.font.is_none() {
            let font = obj
                .rich_text()
                .and_then(|t| t.paragraphs.iter().flat_map(|p| &p.runs).next())
                .map(|r| {
                    if !r.east_asian.is_empty() && !obj.text.is_ascii() {
                        r.east_asian.as_str()
                    } else {
                        r.latin.as_str()
                    }
                });
            style.font = editor_fonts().iter().find_map(|&(name, face)| {
                (font == Some(name) || font == Some(face)).then_some(face)
            });
        }
        let simple = obj.can_fill()
            && obj.design.paint.as_ref().is_none_or(|p| {
                p.pattern.is_none() && p.stops.len() == 1 && p.stops[0].alpha == 1.
            });
        v.objects.brush = Some(Self {
            style,
            layout: obj.text_box_style(),
            list: obj.text_list(),
            fill: simple.then_some(obj.fill),
        });
        v.editing = false;
        v.focus = None;
        v.message("单击目标文本框或形状，复制文字、段落和纯色填充。Esc 取消");
    }

    pub(super) fn apply(self, obj: &mut Object) -> bool {
        let mut style = self.style;
        // An unresolved theme font shouldn't erase the target font.
        style.font = style.font.or(obj.style.font);
        let mut changed = false;
        if obj.style != style {
            obj.style = style;
            obj.sync_text();
            changed = true;
        }
        if obj.text_box_style() != self.layout {
            obj.set_text_box_style(self.layout);
            changed = true;
        }
        if obj.text_list() != self.list {
            changed |= obj.set_text_list(self.list);
        }
        if let Some(fill) = self.fill
            && obj.can_fill()
            && obj.fill != fill
        {
            obj.set_fill(fill);
            changed = true;
        }
        changed
    }
}

pub(super) fn options(ui: &mut Pane, obj: &mut Object, v: &mut View, index: usize) {
    let fonts = editor_fonts();
    let first = obj
        .rich_text()
        .and_then(|s| s.paragraphs.iter().flat_map(|p| &p.runs).next());
    let current = obj.style.font.or_else(|| {
        first.map(|r| {
            if r.east_asian.is_empty() || obj.text.is_ascii() {
                r.latin.as_str()
            } else {
                r.east_asian.as_str()
            }
        })
    });
    let label = fonts
        .iter()
        .find(|(_, face)| Some(*face) == current)
        .map(|(name, _)| *name)
        .or(current)
        .filter(|s| !s.is_empty())
        .unwrap_or("跟随主题");
    let mut face = obj.style.font;
    field(ui, "字体", |u| {
        Choice::from_id_salt("font")
            .width(u.available_width())
            .height(282.)
            .selected_text(truncate(label, 15))
            .show_ui(u, |u| {
                for &(name, family) in fonts {
                    if u.selectable_label(current == Some(family), name).clicked() {
                        face = Some(family);
                        u.close();
                    }
                }
            });
    });
    let before = obj.text_box_style();
    let mut flow = before;
    let old_list = obj.text_list();
    let mut list = old_list;
    field(ui, "列表", |u| {
        segments(
            u,
            &mut list,
            &[
                (TextList::None, "无"),
                (TextList::Bullet, "• 项目"),
                (TextList::Numbered, "1. 编号"),
            ],
        );
    });
    if list != old_list && obj.set_text_list(list) {
        v.edit();
    }
    field(ui, "垂直", |u| {
        segments(
            u,
            &mut flow.anchor,
            &[
                (Anchor::Top, "顶端"),
                (Anchor::Center, "居中"),
                (Anchor::Bottom, "底端"),
            ],
        );
    });
    field(ui, "行距", |u| {
        let label = |n| match n {
            100 => "单倍".to_owned(),
            200 => "双倍".to_owned(),
            _ => format!("{} 倍", f32::from(n) / 100.),
        };
        Choice::from_id_salt("leading")
            .width(u.available_width())
            .selected_text(label(flow.line_percent))
            .show_ui(u, |u| {
                for n in [100, 115, 125, 150, 175, 200, 250, 300] {
                    u.selectable_value(&mut flow.line_percent, n, label(n));
                }
            });
    });
    field(ui, "段间距", |u| {
        for (label, n) in [("前", &mut flow.before), ("后", &mut flow.after)] {
            u.add_sized(
                [88., 28.],
                DragValue::new(n)
                    .prefix(label)
                    .suffix(" pt")
                    .max_decimals(1)
                    .speed(0.25)
                    .range(0.0..=4096.0),
            );
        }
    });
    ui.checkbox(&mut flow.wrap, "文本框内自动换行");
    if flow != before {
        obj.set_text_box_style(flow);
        if flow.before != before.before || flow.after != before.after {
            v.typing(7600000 + index as u64);
        } else {
            v.edit();
        }
    }
    obj.style.font = face;
    ui.separator();
    if ui.button("替换整份文稿的字体").clicked() {
        fonts::open(v);
        ui.close();
    }
}
