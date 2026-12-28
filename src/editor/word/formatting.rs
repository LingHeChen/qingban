//! Word-specific controls share the existing formatting strip. Only the
//! changed property is applied across the selection, preserving mixed styles.
use super::*;
use qingban::office::word::{LineSpacing, editor_fonts};

mod brush;
pub(super) mod effects;
pub(in crate::editor) use brush::FormatBrush;

pub(super) fn controls(ui: &mut Pane, d: &mut Word, v: &mut View) {
    if v.word_brush.is_some()
        && !Popup::is_any_open(ui.ctx())
        && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
    {
        v.word_brush = None;
        ui.ctx().request_repaint();
    }
    let span = selection::selected(v);

    ui.add_enabled_ui(!v.word_selection.protected(), |u| {
        let shortcuts = u.is_enabled()
            && !Popup::is_any_open(u.ctx())
            && !v.find.focused(u.ctx())
            && !outline::focused(u.ctx())
            && u.input(|i| i.preedit.is_none());
        headings(u, d, v, shortcuts);
        let p = &d.lines[span.start.0];
        let old = if span.start != span.end {
            p.style_at(span.start.1)
        } else {
            p.style
        };
        let mut style = old;
        if let Some(change) = font_menu(u, &mut style) {
            change.apply(d, v, span);
        }
        if u.ctx().content_rect().width() < 1100. {
            edit::dropdown_width(u, "文字", 350., |u| {
                u.horizontal(|u| edit::format_controls(u, &mut style, true, false));
            });
            if shortcuts {
                for (key, target) in [
                    (Key::B, &mut style.bold),
                    (Key::I, &mut style.italic),
                    (Key::U, &mut style.underline),
                ] {
                    if u.input_mut(|i| i.consume_key(Modifiers::COMMAND, key)) {
                        *target = !*target;
                    }
                }
            }
        } else {
            edit::format_controls(u, &mut style, true, shortcuts);
        }
        if style != old {
            selection::apply_style(d, v, span, old, style);
        }

        if shortcuts && u.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::J)) {
            let value = !d.lines[span.start.0].justified();
            for i in selection::targets(v, span) {
                d.lines[i].set_justified(value);
            }
            v.edit();
            selection::restore_focus(v);
        }
        let mut clear = false;
        u.menu_with_width("段落", 344., |u| {
            paragraph(u, d, v);
            u.separator();
            if u.button("清除格式")
                .on_hover_text("清除选中文字格式，整段选中时也还原段落排版")
                .clicked()
            {
                clear = true;
                u.close();
            }
        });
        if clear {
            FormatBrush::clear(d, v, span);
        }
    });
}

fn font_menu(ui: &mut Pane, style: &mut RunStyle) -> Option<effects::Change> {
    let mut change = None;
    let fonts = editor_fonts();
    let current = fonts
        .iter()
        .find(|(_, face)| style.font == Some(*face))
        .map_or("字体", |(label, _)| *label);
    let label = if ui.ctx().content_rect().width() < 1000. {
        String::from("字体")
    } else {
        truncate(current, 9)
    };
    edit::dropdown_width(ui, &label, 179., |u| {
        change = effects::draw(u, style.effects);
        u.separator();
        Scroller::vertical().max_height(315.).show(u, |u| {
            for &(name, face) in fonts {
                if u.selectable_label(style.font == Some(face), name).clicked() {
                    style.font = Some(face);
                    u.close();
                }
            }
        });
    });
    change
}

fn headings(ui: &mut Pane, d: &mut Word, v: &mut View, shortcuts: bool) {
    let span = selection::selected(v);
    let level = d.lines[span.start.0].heading_level().unwrap_or(0);
    let caption = if level > 0 {
        format!("标题 {level}")
    } else {
        "正文".to_owned()
    };
    let mut choice = None;
    edit::dropdown_width(ui, &caption, 172., |u| {
        for n in 0..=6 {
            let name = if n == 0 {
                "正文".to_owned()
            } else {
                format!("标题 {n}")
            };
            if u.selectable_label(level == n, name)
                .on_hover_text(if cfg!(windows) {
                    format!("Ctrl+Alt+{n}")
                } else {
                    format!("⌘⌥{n}")
                })
                .clicked()
            {
                choice = Some(n);
                u.close();
            }
        }
    });
    if shortcuts {
        let modifiers = Modifiers {
            alt: true,
            ..Modifiers::COMMAND
        };
        for (n, key) in [
            Key::Num0,
            Key::Num1,
            Key::Num2,
            Key::Num3,
            Key::Num4,
            Key::Num5,
            Key::Num6,
        ]
        .into_iter()
        .enumerate()
        {
            if ui.input_mut(|input| input.consume_key(modifiers, key)) {
                choice = Some(n as u8);
            }
        }
    }
    if let Some(n) = choice {
        let size = [12., 26., 17., 14., 13., 12., 11.][usize::from(n)];
        for i in selection::targets(v, span) {
            let p = &mut d.lines[i];
            p.set_heading_level((n > 0).then_some(n));
            p.set_keep_next(n > 0);
            let mut st = p.style;
            st.size = size;
            st.bold = n > 0;
            p.format(0..0, p.style, st);
        }
        v.edit();
        selection::restore_focus(v);
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Settings {
    list: Option<List>,
    left: f32,
    right: f32,
    first: f32,
    rule: LineSpacing,
    before: f32,
    after: f32,
    justify: bool,
    page: bool,
    keep_next: bool,
    keep_lines: bool,
    widow: bool,
}
impl Settings {
    fn read(p: &Paragraph) -> Self {
        Self {
            list: p.list,
            left: p.indent,
            right: p.right_indent(),
            first: p.first_indent_chars(),
            rule: p.line_rule(),
            before: p.before,
            after: p.after,
            justify: p.justified(),
            page: p.page_break,
            keep_next: p.keep_next(),
            keep_lines: p.keep_lines(),
            widow: p.widow_control(),
        }
    }
    fn apply(self, old: Self, p: &mut Paragraph) {
        if self.left != old.left {
            p.indent = self.left;
        }
        if self.right != old.right {
            p.set_right_indent(self.right);
        }
        if self.first != old.first {
            p.set_first_indent_chars(self.first);
        }
        if self.rule != old.rule {
            p.set_line_rule(self.rule);
        }
        if self.before != old.before {
            p.before = self.before;
        }
        if self.after != old.after {
            p.after = self.after;
        }
        if self.justify != old.justify {
            p.set_justified(self.justify);
        }
        if self.page != old.page {
            p.page_break = self.page;
        }
        if self.keep_next != old.keep_next {
            p.set_keep_next(self.keep_next);
        }
        if self.keep_lines != old.keep_lines {
            p.set_keep_lines(self.keep_lines);
        }
        if self.widow != old.widow {
            p.set_widow_control(self.widow);
        }
    }
}

fn pair(u: &mut Pane, left: (&str, &mut f32), right: (&str, &mut f32), limit: f32) {
    u.horizontal(|u| {
        for (name, value) in [left, right] {
            u.label(name);
            u.add(DragValue::new(value).range(0.0..=limit).suffix(" pt"));
        }
    });
}

fn paragraph(u: &mut Pane, d: &mut Word, v: &mut View) {
    use LineSpacing::*;
    let span = selection::selected(v);
    let p = &d.lines[span.start.0];
    let old = Settings::read(p);
    let mut draft = old;
    let mut list = None;
    let mut level = None;
    let mut restart = None;
    if p.cell.is_none() {
        u.horizontal(|u| {
            u.label("列表");
            for (style, name) in [
                (None, "无"),
                (Some(List::Bullet), "• 项目符号"),
                (Some(List::Number), "1. 编号"),
            ] {
                let hit = u.selectable_label(draft.list == style, name);
                let hit = if style == Some(List::Bullet) {
                    hit.on_hover_text(shortcut("项目符号  ⇧⌘L"))
                } else {
                    hit
                };
                if hit.clicked() {
                    list = Some(style);
                }
            }
        });
        if let Some(n) = p.list_level() {
            u.horizontal(|u| {
                u.label(format!("第 {n} 级"));
                if u.button(if n == 1 {
                    "退出列表"
                } else {
                    "减少缩进"
                })
                .on_hover_text("Shift+Tab")
                .clicked()
                {
                    level = Some(false);
                }
                if u.add_enabled(n < 9, Button::new("增加缩进"))
                    .on_hover_text("Tab")
                    .clicked()
                {
                    level = Some(true);
                }
            });
        }
        if p.list == Some(List::Number) && p.list_level() == Some(1) {
            u.horizontal(|u| {
                if u.button("从 1 重新编号").clicked() {
                    restart = Some(true);
                }
                if u.button("继续前一列表").clicked() {
                    restart = Some(false);
                }
            });
        }
        u.separator();
        pair(
            u,
            ("左缩进", &mut draft.left),
            ("右缩进", &mut draft.right),
            280.,
        );
        if draft.list.is_none() {
            u.horizontal(|u| {
                u.label("特殊");
                for (chars, name) in [(0., "无"), (2., "首行 2 字"), (-2., "悬挂 2 字")] {
                    if u.selectable_label(draft.first == chars, name).clicked() {
                        draft.first = chars;
                    }
                }
                u.add(
                    DragValue::new(&mut draft.first)
                        .speed(0.1)
                        .range(-16.0..=16.)
                        .suffix(" 字"),
                );
            });
        }
        pair(
            u,
            ("段前", &mut draft.before),
            ("段后", &mut draft.after),
            200.,
        );
        u.separator();
    }
    u.horizontal(|u| {
        u.label("行距");
        for s in [1., 1.15, 1.5, 2.] {
            if u.selectable_label(draft.rule == Multiple(s), format!("{s} 倍"))
                .clicked()
            {
                draft.rule = Multiple(s);
            }
        }
    });
    u.horizontal(|u| {
        let height = match draft.rule {
            Multiple(_) => p.line_height(p.style.size).round(),
            Exactly(n) | AtLeast(n) => n,
        };
        if u.selectable_label(matches!(draft.rule, Multiple(_)), "多倍")
            .clicked()
            && !matches!(draft.rule, Multiple(_))
        {
            draft.rule = Multiple(1.5);
        }
        if u.selectable_label(matches!(draft.rule, Exactly(_)), "固定值")
            .clicked()
        {
            draft.rule = Exactly(height);
        }
        if u.selectable_label(matches!(draft.rule, AtLeast(_)), "最小值")
            .clicked()
        {
            draft.rule = AtLeast(height);
        }
        match &mut draft.rule {
            Multiple(n) => u.add(DragValue::new(n).speed(0.05).range(0.5..=10.).suffix(" 倍")),
            Exactly(n) | AtLeast(n) => u.add(DragValue::new(n).range(1.0..=720.).suffix(" pt")),
        };
    });
    u.horizontal(|u| {
        u.checkbox(&mut draft.justify, "两端对齐")
            .on_hover_text(shortcut("两端对齐  ⌘J"));
        if p.cell.is_none() {
            u.checkbox(&mut draft.page, "段前分页");
        }
    });
    if p.cell.is_none() {
        u.horizontal(|u| {
            u.checkbox(&mut draft.keep_next, "与下段同页");
            u.checkbox(&mut draft.keep_lines, "段中不分页");
            u.checkbox(&mut draft.widow, "孤行控制");
        });
    }
    if let Some(kind) = list {
        selection::list_result(v, d.set_list(selection::paragraphs(span), kind));
        u.close();
    } else if let Some(deeper) = level {
        selection::list_result(v, d.change_list_level(selection::paragraphs(span), deeper));
        u.close();
    } else if let Some(restart) = restart {
        selection::list_result(v, d.renumber(span.start.0, restart));
        u.close();
    } else if draft != old {
        for i in selection::targets(v, span) {
            draft.apply(old, &mut d.lines[i]);
        }
        v.edit();
    }
}
