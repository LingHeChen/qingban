use super::*;

pub(super) fn table_menu(ui: &mut Pane, header: bool) -> Option<table::Insert> {
    use table::Insert::*;
    for (label, action, enabled) in [
        ("上方插行", Above, !header),
        ("下方插行", Below, true),
        ("左侧插列", Left, true),
        ("右侧插列", Right, true),
    ] {
        if matches!(action, Left) {
            ui.separator();
        }
        if menus::item(ui, label, "", enabled) {
            return Some(action);
        }
    }
    None
}

fn surround(
    d: &mut Markdown,
    m: &mut State,
    ctx: &CanvasContext,
    before: &str,
    after: &str,
    hint: &str,
) {
    let range = m.selection(ctx).unwrap_or_default();
    m.caret = Some(typing::wrap(
        &mut d.text,
        range.secondary.index,
        range.primary.index,
        before,
        after,
        hint,
    ));
    m.focus = true;
    m.invalidate();
}
pub(super) fn tools(ui: &mut Pane, d: &mut Markdown, m: &mut State, finding: bool) -> bool {
    let mut changed = false;
    let keys = ui.is_enabled()
        && !finding
        && !Popup::is_any_open(ui.ctx())
        && ui.input(|i| i.preedit.is_none());
    for (icon, tip, key, left, right, hint) in [
        (Icon::Bold, "加粗   ⌘B", Key::B, "**", "**", "文字"),
        (Icon::Italic, "斜体   ⌘I", Key::I, "*", "*", "文字"),
        (
            Icon::Link,
            "链接   ⌘K",
            Key::K,
            "[",
            "](https://)",
            "链接文字",
        ),
    ] {
        if tool(ui, icon, tip) || keys && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, key)) {
            surround(d, m, ui.ctx(), left, right, hint);
            changed = true;
        }
    }
    ui.menu_button("插入", |u| {
        for (name, left, right, hint) in [
            ("标题", "## ", "", "标题"),
            ("行内代码", "\x60", "\x60", "代码"),
            ("代码块", "\n~~~\n", "\n~~~\n", "代码"),
            (
                "Mermaid 图表",
                "\n~~~mermaid\n",
                "\n~~~\n",
                "flowchart LR\n    A[开始] --> B[处理] --> C[完成]",
            ),
            ("引用", "> ", "", "引用内容"),
            ("无序列表", "- ", "", "条目"),
            ("任务清单", "- [ ] ", "", "待办事项"),
            ("图片", "![", "](图片.png)", "图片说明"),
            (
                "表格",
                "\n| ",
                " | 数量 |\n| --- | ---: |\n| 示例 | 1 |\n",
                "项目",
            ),
        ] {
            if u.button(name).clicked() {
                surround(d, m, u.ctx(), left, right, hint);
                changed = true;
                u.close();
            }
        }
    });
    if !finding
        && ui.input(|i| i.preedit.is_none())
        && let Some(range) = m.selection(ui.ctx())
        && let Some(header) = m.live.table_header(&m.blocks, range.as_sorted_char_range())
    {
        ui.menu_with_width("表格", 156., |u| {
            m.live.insert = table_menu(u, header);
        });
    }
    changed
}
