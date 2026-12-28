use super::*;

fn visible(v: &View, i: usize) -> bool {
    v.changed
        || v.paper
            .as_ref()
            .and_then(|p| p.rows.get(i))
            .is_none_or(|r| !r.covered)
}
pub(super) fn edge(d: &Word, v: &View, last: bool) -> Point {
    let indices = 0..d.lines.len();
    if last {
        let i = indices.rev().find(|&i| visible(v, i)).unwrap_or(v.index);
        (i, d.lines[i].text.chars().count())
    } else {
        (
            indices
                .into_iter()
                .find(|&i| visible(v, i))
                .unwrap_or(v.index),
            0,
        )
    }
}

// Return None for movement which the current field can handle directly.
pub(super) fn move_to(
    ui: &Pane,
    d: &Word,
    v: &mut View,
    (cw, scale): (f32, f32),
    cursor: TextRange,
    key: Key,
    m: Modifiers,
) -> Option<(Point, Point)> {
    use Key::*;
    let i = v.index;
    let cross = v.word_selection.cross;
    let (anchor, (_, at)) =
        cross.unwrap_or(((i, cursor.secondary.index), (i, cursor.primary.index)));
    let forward = matches!(key, ArrowRight | ArrowDown | End);
    let vertical = matches!(key, ArrowUp | ArrowDown);
    if !vertical {
        v.word_selection.preferred_x = None;
    }
    let to = |pos| Some((if m.shift { anchor } else { pos }, pos));
    if m.command && (vertical || matches!(key, Home | End)) {
        return to(edge(d, v, forward));
    }
    if !m.shift
        && matches!(key, ArrowRight | ArrowLeft)
        && let Some(span) = v.word_selection.span()
    {
        return to(if forward { span.end } else { span.start });
    }
    if !m.shift && cross.is_none() && cursor.primary != cursor.secondary {
        return None;
    }
    let next = || {
        if forward {
            (i + 1..d.lines.len()).find(|&j| visible(v, j))
        } else {
            (0..i).rev().find(|&j| visible(v, j))
        }
    };
    if matches!(key, ArrowRight | ArrowLeft)
        && !(m.command && cfg!(target_os = "macos"))
        && (if forward {
            at == d.lines[i].text.chars().count()
        } else {
            at == 0
        })
        && let Some(j) = next()
    {
        return to((
            j,
            if forward {
                0
            } else {
                d.lines[j].text.chars().count()
            },
        ));
    }
    if !vertical && cross.is_none() {
        return None;
    }
    let layout = |j: usize| {
        let p = &d.lines[j];
        let mut fmt = Format::new(p);
        let (w, starts) = if let Some(row) = v
            .paper
            .as_ref()
            .filter(|_| !v.changed)
            .and_then(|paper| paper.rows.get(j))
        {
            fmt.cuts = Some(&row.cuts);
            (row.line_width, row.starts.as_slice())
        } else {
            let width = p
                .table_row(cw / scale)
                .and_then(|r| r.columns.get(p.cell?.col).map(|c| c.inner_width() * scale))
                .unwrap_or(cw);
            (
                (width - (frame_inset(p) + p.right_indent()) * scale).max(1.),
                &[][..],
            )
        };
        rich_layout(ui, &p.text, &p.runs, fmt, w, scale, starts)
    };
    let from = layout(i);
    if vertical {
        let row = from.row_for(cursor.primary);
        if (if forward {
            row + 1 == from.rows.len()
        } else {
            row == 0
        }) && let Some(j) = next()
        {
            let x = v
                .word_selection
                .preferred_x
                .map_or_else(|| from.pos_from_cursor(cursor.primary).left(), |x| x as f32);
            let target = layout(j);
            let row = if forward {
                target.rows.first()
            } else {
                target.rows.last()
            }?;
            let at = target.cursor_from_pos(vec2(x, row.rect().center().y)).index;
            v.word_selection.preferred_x = Some(x.round() as i32);
            return to((j, at));
        }
        v.word_selection.preferred_x = None;
    }
    cross.and_then(|_| to((i, TextField::next_offset(&from, at, key, m))))
}

/// Tab follows logical cells, skipping subsequent paragraphs in the same
/// cell and invisible vertical continuations. At the end of a plain table,
/// append a row using the same validated operation as the table menu.
pub(super) fn tab(doc: &mut Word, v: &mut View, back: bool) -> Option<usize> {
    let i = v.index;
    let p = &doc.lines[i];
    let mut j = i;
    while let Some(k) = if back { j.checked_sub(1) } else { Some(j + 1) } {
        let Some(q) = doc.lines.get(k).filter(|q| p.same_table(q)) else {
            break;
        };
        j = k;
        if q.cell != p.cell && visible(v, j) {
            while j > 0 && q.same_table(&doc.lines[j - 1]) && doc.lines[j - 1].cell == q.cell {
                j -= 1;
            }
            return Some(j);
        }
    }
    if back {
        return None;
    }
    match doc.table(i, TableAction::AddRow) {
        Ok(k) => {
            let col = doc.lines[k].cell.map_or(0, |c| c.col);
            v.edit();
            v.revision += 1;
            Some(k.saturating_sub(col))
        }
        Err(e) => {
            v.message(e.to_string());
            None
        }
    }
}
