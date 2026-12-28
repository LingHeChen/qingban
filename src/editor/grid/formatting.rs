use super::*;
use qingban::office::{
    sheet::{Format, StyleBrush, Vertical},
    word::editor_fonts,
};

#[derive(Clone, Copy)]
pub(super) enum Change {
    Font(&'static str),
    Size(f32),
    Bold(bool),
    Italic(bool),
    Underline(bool),
    Vert(Vertical),
    Brush,
    Reset,
}
pub(super) fn menu(u: &mut Pane, f: Format, painting: bool, multiple: bool) -> Option<Change> {
    let mut choice = None;
    u.menu_button("字体", |u| {
        Scroller::vertical().max_height(294.).show(u, |u| {
            for &(label, name) in editor_fonts() {
                if u.selectable_label(f.font == Some(name), label).clicked() {
                    choice = Some(Change::Font(name));
                }
            }
        });
    });
    u.menu_button(format!("字号    {} 磅", f.size), |u| {
        Scroller::vertical().max_height(310.).show(u, |u| {
            for size in [
                6., 7., 8., 9., 10., 10.5, 11., 12., 14., 16., 18., 20., 22., 24., 26., 28., 32.,
                36., 40., 48., 56., 64., 72., 96.,
            ] {
                if u.selectable_label(f.size == size, format!("{size} 磅"))
                    .clicked()
                {
                    choice = Some(Change::Size(size));
                }
            }
        });
    });
    for (label, on, op) in [
        ("加粗     ⌘B", f.bold, Change::Bold(!f.bold)),
        ("斜体     ⌘I", f.italic, Change::Italic(!f.italic)),
        ("下划线   ⌘U", f.underline, Change::Underline(!f.underline)),
    ] {
        if u.selectable_label(on, shortcut(label)).clicked() {
            choice = Some(op);
        }
    }
    u.separator();
    u.menu_button("垂直对齐", |u| {
        for (label, v) in [
            ("顶端对齐", Vertical::Top),
            ("垂直居中", Vertical::Center),
            ("底端对齐", Vertical::Bottom),
        ] {
            if u.selectable_label(f.vertical == v, label).clicked() {
                choice = Some(Change::Vert(v));
            }
        }
    });
    if u.add_enabled_ui(!multiple || painting, |u| {
        u.selectable_label(
            painting,
            if painting {
                "取消格式刷"
            } else {
                "格式刷"
            },
        )
    })
    .inner
    .on_hover_text("点按或拖选目标区域，只复制格式")
    .clicked()
    {
        choice = Some(Change::Brush);
    }
    if u.button("清除格式")
        .on_hover_text("保留数据和公式，恢复工作簿的默认格式")
        .clicked()
    {
        choice = Some(Change::Reset);
    }
    if choice.is_some() {
        u.close();
    }
    choice
}
pub(super) fn tools(u: &mut Pane, v: &mut View, sh: &mut Sheet, fmt: Format, writable: bool) {
    let mut op = None;
    let painting = v.grid.brush.is_some();
    if button(u, Icon::Bold, "加粗   ⌘B", fmt.bold, writable) {
        op = Some(Change::Bold(!fmt.bold));
    }
    if writable && u.is_enabled() && !Popup::is_any_open(u.ctx()) && !u.ctx().wants_keyboard_input()
    {
        for (k, toggle) in [
            (Key::B, Change::Bold(!fmt.bold)),
            (Key::I, Change::Italic(!fmt.italic)),
            (Key::U, Change::Underline(!fmt.underline)),
        ] {
            if u.input_mut(|i| i.consume_key(Modifiers::COMMAND, k)) {
                op = Some(toggle);
            }
        }
    }
    if painting {
        if filter::compact(u, None, "取消格式刷", true) {
            op = Some(Change::Brush);
        }
    } else {
        u.add_enabled_ui(writable, |u| {
            edit::dropdown_width(u, "格式", 180., |u| {
                super::conditional::menu(u, v, sh);
                u.separator();
                if let Some(change) = menu(u, fmt, false, v.grid.multiple()) {
                    op = Some(change);
                }
            });
        });
    }
    if let Some(op) = op {
        apply(v, sh, op);
    }
}
pub(super) fn apply(v: &mut View, sh: &mut Sheet, change: Change) {
    use Change::*;
    if matches!(change, Brush) {
        if v.grid.brush.take().is_some() {
            v.message("已取消格式刷");
            return;
        }
        let (a, b) = v.grid.region();
        prepare::change(v, sh, move |v, sh| {
            match sh.style_brush(a, b, v.grid.rows().as_deref().map(Vec::as_slice)) {
                Ok(brush) => {
                    v.grid.brush = Some(Box::new(brush));
                    v.message("格式刷已就绪，点按或拖选目标区域");
                }
                Err(e) => v.message(e.to_string()),
            }
        });
        return;
    }
    v.grid.brush = None;
    each(v, sh, move |sh, at| {
        let mut f = sh.style(at);
        match change {
            Font(face) => f.font = Some(face),
            Size(pt) => f.size = pt,
            Bold(on) => f.bold = on,
            Italic(on) => f.italic = on,
            Underline(on) => f.underline = on,
            Vert(a) => f.vertical = a,
            Reset => return sh.reset_style(at),
            Brush => unreachable!(),
        }
        sh.set_style(at, f)
    })
}
pub(super) fn paint(v: &mut View, sh: &mut Sheet) {
    let Some(brush): Option<Box<StyleBrush>> = v.grid.brush.take() else {
        return;
    };
    if v.grid.multiple() {
        v.message("请拖选一个连续的目标区域");
        return;
    }
    let (lo, hi) = v.grid.region();
    match brush.paint(sh, lo, hi, v.grid.rows().as_deref().map(Vec::as_slice)) {
        Ok(count) if count > 0 => {
            v.edit();
            v.message(format!("已对 {count} 格应用格式"))
        }
        Ok(_) => v.message("目标格式相同"),
        Err(e) => v.message(e.to_string()),
    }
}
