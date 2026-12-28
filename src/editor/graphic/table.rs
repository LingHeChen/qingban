use super::*;

pub(in crate::editor) fn selection(t: &SlideTable, state: &State) -> TableSpan {
    let span = |(r, c): Coord| t.span_at(r.min(t.rows() - 1), c.min(t.cols() - 1));
    let a = span(state.cell);
    let b = span(state.end);
    let row = a.row.min(b.row);
    let col = a.col.min(b.col);
    TableSpan {
        row,
        col,
        rows: (a.row + a.rows).max(b.row + b.rows) - row,
        cols: (a.col + a.cols).max(b.col + b.cols) - col,
    }
}
fn apply(t: &SlideTable, f: impl FnOnce(&mut SlideTable) -> Result<()>) -> Edits {
    let mut next = t.clone();
    f(&mut next)?;
    change(Graphic::Table(next))
}
/// Tab advances through visible cells, skipping all the covered cells of
/// a merge. Keep keyboard focus in the panel rather than cycling objects.
fn traverse(t: &SlideTable, s: &mut State, back: bool) -> Edits {
    let span = selection(t, s);
    let cols = t.cols();
    let mut at = span.row * cols + span.col;
    while let Some(idx) = at.checked_add_signed(if back { -1 } else { 1 }) {
        if idx >= t.rows() * cols {
            return apply(t, |t| {
                t.insert_row(t.rows())?;
                s.pick((t.rows() - 1, 0), false);
                s.focus();
                Ok(())
            });
        }
        let target = (idx / cols, idx % cols);
        let cell = t.span_at(target.0, target.1);
        if (cell.row, cell.col) == target {
            s.pick(target, false);
            s.focus();
            break;
        }
        at = idx;
    }
    Ok(None)
}
fn clear_contents(t: &SlideTable, span: TableSpan) -> Edits {
    let mut next = None;
    for (r, row) in t.cells.iter().enumerate().skip(span.row).take(span.rows) {
        for (c, cell) in row.iter().enumerate().skip(span.col).take(span.cols) {
            if cell.body.text.is_empty() {
                continue;
            }
            // Imported merge continuations may still contain an original
            // value. Only clear the visible, selected cell bodies.
            let visible = t.span_at(r, c);
            if (visible.row, visible.col) == (r, c) {
                next.get_or_insert_with(|| t.clone()).cells[r][c].set_text("");
            }
        }
    }
    match next {
        Some(next) => change(Graphic::Table(next)),
        None => Ok(None),
    }
}

fn cell_keys(u: &Pane, t: &SlideTable, s: &mut State) -> Edits {
    let mods = u.input(|i| i.modifiers);
    let take = |key| u.input_mut(|i| i.consume_key(mods, key));
    if take(Key::Delete) || take(Key::Backspace) {
        return clear_contents(t, selection(t, s));
    }
    if mods.command && take(Key::A) {
        s.pick((0, 0), false);
        s.pick((t.rows() - 1, t.cols() - 1), true);
        return Ok(None);
    }
    if mods.command || mods.alt || mods.ctrl {
        return Ok(None);
    }
    if take(Key::Enter) || take(Key::F2) {
        s.panel = 0;
        s.focus();
        return Ok(None);
    }
    let Some(key) = [
        Key::ArrowLeft,
        Key::ArrowRight,
        Key::ArrowUp,
        Key::ArrowDown,
    ]
    .into_iter()
    .find(|&key| take(key)) else {
        return Ok(None);
    };
    let at = t.span_at(s.end.0.min(t.rows() - 1), s.end.1.min(t.cols() - 1));
    let mut dest = (at.row, at.col);
    match key {
        Key::ArrowDown => dest.0 += at.rows,
        Key::ArrowUp => dest.0 = dest.0.saturating_sub(1),
        _ if (key == Key::ArrowRight) != t.rtl => dest.1 += at.cols,
        _ => dest.1 = dest.1.saturating_sub(1),
    }
    if dest.0 < t.rows() && dest.1 < t.cols() {
        let next = t.span_at(dest.0, dest.1);
        s.pick((next.row, next.col), mods.shift);
    }
    Ok(None)
}

fn clipboard(u: &mut Pane, t: &SlideTable, span: TableSpan, typing: bool) -> Edits {
    let event = u.input_mut(|input| {
        let index = input.events.iter().position(|e| match e {
            Event::Paste(v) => !typing || v.contains('\t'),
            Event::Cut | Event::Copy => !typing,
            _ => false,
        })?;
        Some(input.events.remove(index))
    });
    match event {
        Some(Event::Paste(text)) => apply(t, |t| {
            if !text.contains(['\t', '\n', '\r']) && span == t.span_at(span.row, span.col) {
                t.cells[span.row][span.col].set_text(text);
                Ok(())
            } else {
                t.paste(span.row, span.col, &text)
            }
        }),
        Some(event @ (Event::Copy | Event::Cut)) => {
            u.ctx().copy_text(t.selection_text(span));
            if matches!(event, Event::Cut) {
                return clear_contents(t, span);
            }
            Ok(None)
        }
        _ => Ok(None),
    }
}

pub(super) fn controls(u: &mut Pane, t: &SlideTable, s: &mut State) -> Edits {
    if s.focus {
        s.panel = 0;
    }
    let slide = matches!(s.target, Some(Target::Slide(..)));
    if (s.panel == 0 || slide) && u.is_enabled() && !Popup::is_any_open(u.ctx()) {
        let span = selection(t, s);
        let id = u.id().with(("cell", span.row, span.col));
        let editing = s.panel == 0 && u.memory(|m| m.has_focus(id));
        if editing || !u.ctx().wants_keyboard_input() {
            if slide
                && !editing
                && let Some(change) = cell_keys(u, t, s)?
            {
                return Ok(Some(change));
            }
            let span = selection(t, s);
            if let Some(change) = clipboard(u, t, span, editing)? {
                return Ok(Some(change));
            }
            let back = u.input(|i| i.modifiers.shift);
            if u.input_mut(|i| {
                i.consume_key(
                    if back {
                        Modifiers::SHIFT
                    } else {
                        Modifiers::NONE
                    },
                    Key::Tab,
                )
            }) && let Some(change) = traverse(t, s, back)?
            {
                return Ok(Some(change));
            }
        }
    }
    let span = selection(t, s);
    let (r, c) = (span.row, span.col);
    let merged = t.span_at(r, c);
    let range = span.rows > 1 || span.cols > 1;
    let cell = &t.cells[r][c];
    let address = sheet::address((r, c));
    let end = sheet::address((r + span.rows - 1, c + span.cols - 1));
    let name = if range {
        format!("{address} – {end}")
    } else {
        address
    };
    segments(u, &mut s.panel, &[(0, "单元格"), (1, "行列"), (2, "样式")]);
    if s.panel == 2 {
        heading(u, "表格配色");
        let chosen = palette(u, t.accent);
        let mut header = t.header;
        let mut banded = t.banded;
        let mut rtl = t.rtl;
        u.checkbox(&mut header, "突出首行");
        u.checkbox(&mut banded, "隔行底色");
        u.checkbox(&mut rtl, "从右向左排列");
        if rtl != t.rtl {
            return apply(t, |t| {
                t.rtl = rtl;
                Ok(())
            });
        }
        if chosen.is_some() || header != t.header || banded != t.banded {
            let color = chosen.map_or(t.accent, |v| v[0]);
            return apply(t, |t| {
                t.apply_style(color, header, banded);
                Ok(())
            });
        }
        rule(u);
        note(u, "切换整表样式会重设单元格的底色、文字颜色和边框。");
        return Ok(None);
    }
    u.horizontal(|ui| {
        heading(ui, &name);
        ui.label(
            Caption::new(format!("  {} 行 × {} 列", t.rows(), t.cols()))
                .size(12.)
                .color(SUB),
        );
    });
    if s.panel == 1 {
        let mut row = r + 1;
        let mut col = c + 1;
        field(u, "定位", |u| {
            u.add_sized(
                [82., 28.],
                DragValue::new(&mut row).range(1..=t.rows()).suffix(" 行"),
            );
            u.add_sized(
                [82., 28.],
                DragValue::new(&mut col).range(1..=t.cols()).suffix(" 列"),
            );
        });
        if row != r + 1 || col != c + 1 {
            s.pick((row - 1, col - 1), false);
        }
        let mut x = t.widths[c];
        let mut y = t.heights[r];
        field(u, "列宽", |u| {
            size_control(u, &mut x, 1., 2400., " pt");
        });
        field(u, "行高", |u| {
            size_control(u, &mut y, 1., 2400., " pt");
        });
        if t.widths[c] != x || t.heights[r] != y {
            return apply(t, |t| {
                if t.widths[c] != x {
                    t.widths[c..c + span.cols].fill(x);
                }
                if t.heights[r] != y {
                    t.heights[r..r + span.rows].fill(y);
                }
                Ok(())
            });
        }
        // A single click on a merged cell is not a request to delete all
        // covered rows or columns. Bulk edits need an explicit selection.
        let rows = if s.cell.0 == s.end.0 { 1 } else { span.rows };
        let cols = if s.cell.1 == s.end.1 { 1 } else { span.cols };
        if rows > 1 || cols > 1 {
            note(u, format!("已选 {rows} 行 × {cols} 列，按选中行列数增删。"));
        }
        let mut cmd = None;
        u.horizontal(|u| {
            if u.button("上方加行").clicked() {
                cmd = Some(0);
            }
            if u.button("下方加行").clicked() {
                cmd = Some(1);
            }
            if u.button(if rows > 1 {
                format!("删{rows}行")
            } else {
                "删行".into()
            })
            .clicked()
            {
                cmd = Some(2);
            }
        });
        u.horizontal(|u| {
            if u.button("左侧加列").clicked() {
                cmd = Some(3);
            }
            if u.button("右侧加列").clicked() {
                cmd = Some(4);
            }
            if u.button(if cols > 1 {
                format!("删{cols}列")
            } else {
                "删列".into()
            })
            .clicked()
            {
                cmd = Some(5);
            }
        });
        u.horizontal(|u| {
            if u.button("均分列宽").clicked() {
                cmd = Some(6);
            }
            if u.button("均分行高").clicked() {
                cmd = Some(7);
            }
        });
        if let Some(cmd) = cmd {
            return apply(t, |t| {
                let mut at = (r, c);
                match cmd {
                    0 | 1 => {
                        if cmd == 1 {
                            at.0 = r + span.rows;
                        }
                        for offset in 0..rows {
                            t.insert_row(at.0 + offset)?;
                        }
                    }
                    2 => {
                        for index in (r..r + rows).rev() {
                            t.remove_row(index)?;
                        }
                    }
                    3 | 4 => {
                        let after = (cmd == 4) != t.rtl;
                        at.1 = if after { c + span.cols } else { c };
                        for offset in 0..cols {
                            t.insert_column(at.1 + offset)?;
                        }
                    }
                    5 => {
                        for index in (c..c + cols).rev() {
                            t.remove_column(index)?;
                        }
                    }
                    _ => {
                        let dims = if cmd == 6 {
                            if cols > 1 {
                                &mut t.widths[c..c + cols]
                            } else {
                                &mut t.widths[..]
                            }
                        } else {
                            if rows > 1 {
                                &mut t.heights[r..r + rows]
                            } else {
                                &mut t.heights[..]
                            }
                        };
                        let size = dims.iter().sum::<f32>() / dims.len() as f32;
                        dims.fill(size);
                        return Ok(());
                    }
                }
                s.pick((at.0.min(t.rows() - 1), at.1.min(t.cols() - 1)), false);
                Ok(())
            });
        }
        rule(u);
        note(u, "行高和列宽按比例分配。拖动表格四角可以改变整体大小。");
        if matches!(s.target, Some(Target::Slide(..))) {
            note(u, "拖动表格内的分隔线可调整相邻两行或两列的尺寸。");
        }
        return Ok(None);
    }

    let mut value = cell.body.text.clone();
    let changed = text(
        u,
        ("cell", r, c),
        &mut value,
        "输入文字，或从 Excel 粘贴区域",
        3,
        std::mem::take(&mut s.focus),
    );
    if changed && value != cell.body.text {
        if value.contains('\t') {
            return apply(t, |t| t.paste(r, c, &value));
        }
        let mut next = t.clone();
        next.cells[r][c].set_text(value);
        return typing(Graphic::Table(next), r as u64 * 4096 + c as u64);
    }
    let mut style = cell.body.style;
    let mut align = cell.anchor;
    let mut fill = None;
    let mut border = None;
    let mut line_width = cell.edges[0].map_or(1., |v| v.width);
    let initial = line_width;
    u.horizontal(|u| {
        size_control(u, &mut style.size, 3., 200., " pt");
        for (icon, name, b) in [
            (Icon::Bold, "加粗", &mut style.bold),
            (Icon::Italic, "斜体", &mut style.italic),
            (Icon::Under, "下划线", &mut style.underline),
        ] {
            if button(u, icon, name, *b, true) {
                *b = !*b;
            }
        }
        edit::color_picker(u, &mut style.color, "文字颜色");
    });
    u.horizontal(|u| {
        for (icon, name, a) in [
            (Icon::AlignL, "左对齐", Justify::Left),
            (Icon::AlignC, "居中", Justify::Center),
            (Icon::AlignR, "右对齐", Justify::Right),
        ] {
            if button(u, icon, name, a == style.align, true) {
                style.align = a;
            }
        }
        choose(
            u,
            &mut align,
            &[
                (Anchor::Top, "顶端"),
                (Anchor::Center, "垂直居中"),
                (Anchor::Bottom, "底端"),
            ],
        );
    });
    u.horizontal(|u| {
        fill = color(u, cell.body.fill, "填充");
        border = color(u, cell.edges[0].map(|v| v.color), "边框");
        size_control(u, &mut line_width, 0.25, 12., " pt");
    });
    let old = cell.body.style;
    if old != style
        || align != cell.anchor
        || fill.is_some()
        || border.is_some()
        || initial != line_width
    {
        return apply(t, |next| {
            for row in &mut next.cells[r..r + span.rows] {
                for edit in &mut row[c..c + span.cols] {
                    if let Some(v) = fill {
                        edit.set_fill(v);
                    }
                    if border.is_some() || initial != line_width {
                        edit.set_border(
                            border.unwrap_or_else(|| {
                                Some(edit.edges[0].map_or(0x677989, |v| v.color))
                            }),
                            line_width,
                        );
                    }
                    if align != cell.anchor {
                        edit.anchor = align;
                    }
                    let st = &mut edit.body.style;
                    if old.bold != style.bold {
                        st.bold = style.bold;
                    }
                    if old.italic != style.italic {
                        st.italic = style.italic;
                    }
                    if old.underline != style.underline {
                        st.underline = style.underline;
                    }
                    if old.color != style.color {
                        st.color = style.color;
                    }
                    if old.size != style.size {
                        st.size = style.size;
                    }
                    if old.align != style.align {
                        st.align = style.align;
                    }
                    edit.body.sync_text();
                }
            }
            Ok(())
        });
    }
    rule(u);
    if span == merged && range {
        if u.button("拆分单元格").clicked() {
            return apply(t, |t| {
                t.split(r, c);
                s.pick((r, c), false);
                Ok(())
            });
        }
    } else {
        let mut rows = span.rows;
        let mut cols = span.cols;
        let mut merge = false;
        u.horizontal(|u| {
            u.add_sized(
                [72., 28.],
                DragValue::new(&mut rows)
                    .range(1..=t.rows() - r)
                    .suffix(" 行"),
            );
            u.add_sized(
                [72., 28.],
                DragValue::new(&mut cols)
                    .range(1..=t.cols() - c)
                    .suffix(" 列"),
            );
            merge = u.button("合并").clicked();
        });
        if (rows, cols) != (span.rows, span.cols) {
            s.cell = (r, c);
            s.end = (r + rows - 1, c + cols - 1);
        }
        if merge {
            return apply(t, |t| {
                t.merge(TableSpan {
                    row: r,
                    col: c,
                    rows,
                    cols,
                })?;
                s.pick((r, c), false);
                Ok(())
            });
        }
        if slide {
            note(u, "方向键移动，Shift 扩选，回车编辑，Delete 清空内容。");
        } else {
            note(u, "Shift 点选另一格可框选，Tab 切换单元格。");
        }
    }
    rule(u);
    if u.button("复制整表").clicked() {
        u.ctx().copy_text(t.tsv());
    }
    Ok(None)
}
