use super::*;
use crate::controls::text::TextOffset;

fn byte(text: &str, character: usize) -> usize {
    text.char_indices()
        .nth(character)
        .map_or(text.len(), |p| p.0)
}
fn surround(
    d: &mut Markdown,
    m: &mut State,
    ctx: &CanvasContext,
    before: &str,
    after: &str,
    hint: &str,
) {
    let range = m
        .editor_id
        .and_then(|id| TextField::range(ctx, id))
        .map(|r| r.as_sorted_char_range())
        .unwrap_or(0..0);
    let start = byte(&d.text, range.start);
    let end = byte(&d.text, range.end);
    let text = if start == end {
        hint
    } else {
        &d.text[start..end]
    };
    let first = range.start + before.chars().count();
    m.caret = Some((first, first + text.chars().count()));
    d.text
        .replace_range(start..end, &format!("{before}{text}{after}"));
    m.focus = true;
    m.invalidate();
}
pub(super) fn tools(ui: &mut Pane, d: &mut Markdown, m: &mut State, finding: bool) -> bool {
    let mut changed = false;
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
        if tool(ui, icon, tip)
            || ui.is_enabled()
                && !finding
                && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, key))
        {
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
    changed
}
pub(super) fn show(ui: &mut Pane, d: &mut Markdown, m: &mut State, v: &mut View) {
    let r = ui.max_rect();
    let split = m.mode == Mode::Split;
    if split {
        ui.painter().rect_filled(r, 0, PALE);
    }
    let pad = if split {
        20.
    } else {
        ((r.width() - 830.) * 0.5).max(26.)
    };
    let mut panel = sub(ui, r.shrink2(vec2(pad, 0.)), "editor");
    let id = panel.id().with("source-text");
    m.editor_id = Some(id);
    let size = (15. * v.zoom).max(9.);
    let zoomed = m
        .source_layout
        .as_ref()
        .is_some_and(|(old, _, _)| *old != size);
    let anchor = m.source_layout.take().and_then(|(_, origin, layout)| {
        if !zoomed {
            return None;
        }
        let pos = ui
            .input(|i| i.pointer.interact_pos())
            .filter(|p| r.contains(*p))
            .unwrap_or_else(|| r.center());
        let old = layout.upgrade()?;
        let cursor = old.cursor_from_pos(pos - origin);
        let baseline = origin.y + old.pos_from_cursor(cursor).top();
        Some((cursor, baseline))
    });
    let jump = m
        .source_jump
        .take()
        .map(|b| d.text[..d.text.floor_char_boundary(b)].chars().count());
    if m.focus && ui.input(|i| i.pointer.any_released()) {
        ui.ctx().request_repaint();
        if let Some(pos) = jump {
            m.caret.get_or_insert((pos, pos));
        }
    } else if m.focus && !v.find.focused(ui.ctx()) {
        let at = jump.unwrap_or_default();
        let (lo, hi) = m.caret.take().unwrap_or((at, at));
        edit::focus(ui, id, lo, hi);
        m.focus = false;
    }
    let mut changed = false;
    let find = &v.find;
    let mut lay = |ui: &Pane, buffer: &str, width: f32| {
        let mut job = text::AttributedText::default();
        job.width = width.max(1.);
        let mut code = false;
        for line in buffer.split_inclusive('\n') {
            let s = line.trim_start();
            let fence = s.starts_with("~~~") || s.starts_with("\x60\x60\x60");
            let heading = !code && s.starts_with('#') && s.trim_start_matches('#').starts_with(' ');
            let color = if heading {
                GREEN
            } else if fence || s.starts_with("> ") {
                SUB
            } else if code {
                pair(0x415f9c, 0xaac4ff)
            } else {
                INK
            };
            if fence {
                code = !code;
            }
            job.append(
                line,
                TextFormat {
                    font_id: if heading {
                        heavy(size)
                    } else {
                        Typeface::monospace(size)
                    },
                    color,
                    line_height: Some(size * 1.7),
                    background: if find.matches(line) {
                        MATCH
                    } else {
                        Ink::TRANSPARENT
                    },
                    ..Default::default()
                },
            );
        }
        ui.text_system(|f| f.layout_job(job))
    };
    let out = Scroller::vertical()
        .id_salt("md-source")
        .zoom_anchor(size, vec2(0., 23.))
        .auto_shrink([false, false])
        .show_viewport(&mut panel, |ui, viewport| {
            ui.add_space(23.);
            let edit = TextField::multiline(&mut d.text)
                .id(id)
                .desired_width(ui.available_width() - 6.)
                .desired_rows(((r.height() - 44.) / (size * 1.7)).max(2.) as usize)
                .margin(0)
                .frame(false)
                .hint_text("输入 Markdown 内容…")
                .layouter(&mut lay)
                .show(ui);
            menus::text(&edit, &d.text);
            if let Some(offset) = jump {
                let line = edit
                    .paragraph
                    .pos_from_cursor(TextOffset::new(offset))
                    .translate(edit.paragraph_pos.to_vec2());
                ui.scroll_to_rect(line.expand2(vec2(0., 22.)), Some(Align::Min));
            } else if let Some((cursor, baseline)) = anchor {
                let new_y = edit.paragraph_pos.y + edit.paragraph.pos_from_cursor(cursor).top();
                let top = r.top() + new_y - baseline;
                ui.scroll_to_rect(
                    Rect::from_min_size(pos2(r.left() + pad, top), vec2(1., 1.)),
                    Some(Align::Min),
                );
            }
            m.source_layout = Some((size, edit.paragraph_pos, Arc::downgrade(&edit.paragraph)));
            if edit.response.changed() {
                m.invalidate();
                changed = true;
            }
            let top = edit
                .paragraph
                .cursor_from_pos(vec2(0., (viewport.top() - 22.).max(0.)))
                .index;
            ui.add_space(32.);
            top
        });
    if !zoomed && jump.is_none() && (m.source_offset - out.state.offset.y).abs() >= 0.5 {
        let start = byte(&d.text, out.inner);
        let top = m
            .blocks
            .partition_point(|b| b.start <= start)
            .saturating_sub(1);
        if top != m.top {
            m.top = top;
            m.jump = Some(top);
        }
    }
    m.source_offset = out.state.offset.y;
    if changed {
        v.typing(1);
    }
}
