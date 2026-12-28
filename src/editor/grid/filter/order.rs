//! Sorting is a property of the current projection. Keep its draft in the
//! existing filter pane, and only install a new view when the query succeeds.
use super::*;

pub(in crate::editor::grid) fn open(v: &mut View, sh: &Sheet, col: usize) {
    v.grid.filter.job = None;
    v.grid.prepare_query(sh, col);
    let f = &mut v.grid.filter;
    f.open = true;
    f.sort_first = true;
    if f.query.sort.is_empty() {
        f.query.sort.push((col, false));
    }
    v.jump = true;
}

pub(super) fn menu(u: &mut Pane, v: &mut View, book: &Book, col: usize) {
    if u.button("多列排序…")
        .on_hover_text("按优先级设置各列的升降序，仅改变显示顺序")
        .clicked()
    {
        open(v, &book.sheets[v.index], col);
        u.close();
    }
    if let Some(applied) = &v.grid.filter.applied
        && !applied.sort.is_empty()
        && u.button("清除排序")
            .on_hover_text("保留已应用的筛选和合计")
            .clicked()
    {
        v.grid.filter.job = None;
        v.grid.filter.query = applied.clone();
        v.grid.filter.query.sort.clear();
        apply(v, book, u.ctx());
        u.close();
    }
}

fn next_column(q: &Query, last: usize, current: usize) -> Option<usize> {
    let start = if current <= last && q.sort.iter().all(|s| s.0 != current) {
        current
    } else {
        q.sort.last().map_or(0, |s| (s.0 + 1) % (last + 1))
    };
    (start..=last)
        .chain(0..start)
        .find(|&c| q.sort.iter().all(|s| s.0 != c))
}

pub(super) fn panel(ui: &mut Pane, q: &mut Query, sh: &Sheet, current: usize) {
    let width = ui.available_width();
    let next = next_column(q, sh.view_extent().1, current);
    ui.horizontal(|u| {
        heading(u, "排序");
        u.with_layout(Layout::right_to_left(Align::Center), |u| {
            if let Some(col) = next
                && u.add(Button::new(Caption::new("+ 添加列").size(12.5).color(GREEN)).frame(false))
                    .clicked()
            {
                q.sort.push((col, false));
            }
            if !q.sort.is_empty()
                && u.add(Button::new(Caption::new("清空").size(12.5).color(SUB)).frame(false))
                    .on_hover_text("移除所有排序列，保留筛选条件")
                    .clicked()
            {
                q.sort.clear();
            }
        });
    });
    if q.sort.is_empty() {
        let mut first = None;
        column_menu(
            ui,
            sh,
            q.header,
            &mut first,
            Some("原始顺序"),
            width,
            "sort",
        );
        if let Some(col) = first {
            q.sort.push((col, false));
        }
        return;
    }
    let count = q.sort.len();
    let mut remove = None;
    let mut swap = None;
    for idx in 0..count {
        ui.push_id(("sort-key", idx), |u| {
            u.horizontal(|u| {
                let (col, desc) = q.sort[idx];
                let mut selected = Some(col);
                let tools = 1 + usize::from(idx > 0) + usize::from(idx + 1 < count);
                u.style_mut().spacing.item_spacing.x = 3.;
                column_menu(
                    u,
                    sh,
                    q.header,
                    &mut selected,
                    None,
                    width - 51. - 33. * tools as f32,
                    "sort",
                );
                if let Some(new) = selected.filter(|&new| new != col) {
                    if let Some(other) = q.sort.iter().position(|s| s.0 == new) {
                        // A key cannot occur twice. Choosing an existing key moves
                        // it to this priority, with its direction intact.
                        swap = Some((idx, other));
                    } else {
                        q.sort[idx].0 = new;
                    }
                }
                if u.add_sized([48., 31.], Button::new(if desc { "降序" } else { "升序" }))
                    .on_hover_text(if desc {
                        "切换为升序"
                    } else {
                        "切换为降序"
                    })
                    .clicked()
                {
                    q.sort[idx].1 = !desc;
                }
                if idx > 0 && tool(u, Icon::Up, "提高排序优先级") {
                    swap = Some((idx, idx - 1));
                }
                if idx + 1 < count && tool(u, Icon::Down, "降低排序优先级") {
                    swap = Some((idx, idx + 1));
                }
                if tool(u, Icon::Close, "移除排序列") {
                    remove = Some(idx);
                }
            });
        });
    }
    if let Some(i) = remove {
        q.sort.remove(i);
    } else if let Some((a, b)) = swap {
        q.sort.swap(a, b);
    }
    ui.label(
        Caption::new("从上到下依次排序，空白排在最后")
            .size(12.)
            .color(SUB),
    );
}
