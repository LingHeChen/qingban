//! Match fields by position. Suggest an unambiguous header on the other sheet,
//! but always show the selected columns so a suggestion can be corrected.
use super::*;

fn header(u: &mut Pane, source: &mut Fields, label: &str) {
    u.push_id(label, |u| {
        info(u, label);
        let input = TextField::singleline(&mut source.header)
            .char_limit(7)
            .desired_width(68.)
            .show(u);
        menus::text(&input, &source.header);
    });
}

fn field(u: &mut Pane, sh: &Sheet, header: Option<usize>, col: &mut usize, id: &str) {
    let mut picked = Some(*col);
    filter::column_menu(u, sh, header, &mut picked, None, 202., id);
    if let Some(c) = picked {
        *col = c;
    }
}

fn suggest(
    a: &Sheet,
    b: &Sheet,
    left: &Fields,
    right: &Fields,
    mode: Mode,
    extra: &[(usize, usize)],
) -> Option<(usize, usize)> {
    if extra.len() + 1 >= MAX_KEYS {
        return None;
    }
    let free = |sh: &Sheet, f: &Fields, occupied: Vec<usize>| {
        let mut slots = (0..=sh.view_extent().1.min(255))
            .filter(|&c| {
                c != f.key && !occupied.contains(&c) && (mode == Mode::Key || f.value != Some(c))
            })
            .collect::<Vec<_>>();
        slots.sort_by_key(|&c| f.value == Some(c));
        slots
    };
    let l = free(a, left, extra.iter().map(|x| x.0).collect());
    let r = free(b, right, extra.iter().map(|x| x.1).collect());
    let fallback = (*l.first()?, *r.first()?);
    if let (Some(la), Some(rb)) = (left.row(), right.row()) {
        let headers = r
            .iter()
            .filter_map(|&c| Some((c, sources::heading(b, rb, c)?)))
            .collect::<Vec<_>>();
        for col in l {
            if let Some(title) = sources::heading(a, la, col) {
                let mut candidates = headers
                    .iter()
                    .filter(|(_, s)| s.eq_ignore_ascii_case(&title));
                if let Some(&(other, _)) = candidates.next()
                    && candidates.next().is_none()
                {
                    return Some((col, other));
                }
            }
        }
    }
    Some(fallback)
}

pub(super) fn settings(
    u: &mut Pane,
    a: &Sheet,
    b: &Sheet,
    left: &mut Fields,
    right: &mut Fields,
    mode: Mode,
    extra: &mut Vec<(usize, usize)>,
) {
    u.spacing_mut().item_spacing.y = 6.;
    u.horizontal(|u| {
        u.add_space(64.);
        header(u, left, "左表 · 表头行");
        u.add_space(70.);
        header(u, right, "右表 · 表头行");
    });
    let (lh, rh) = (left.row(), right.row());
    let mut remove = None;
    let mut add = false;
    for i in 0..=extra.len() {
        u.push_id(("pair", i), |u| {
            u.horizontal(|u| {
                info(u, format!("匹配列 {}", i + 1));
                let (l, r) = if i == 0 {
                    (&mut left.key, &mut right.key)
                } else {
                    let (l, r) = &mut extra[i - 1];
                    (l, r)
                };
                field(u, a, lh, l, "left");
                info(u, "↔");
                field(u, b, rh, r, "right");
                if i == 0 {
                    let count = extra.len() + 1 + usize::from(mode != Mode::Key);
                    let enabled = extra.len() + 1 < MAX_KEYS
                        && a.view_extent().1 >= count
                        && b.view_extent().1 >= count;
                    add = u
                        .add_enabled(enabled, Button::new("添加匹配列"))
                        .on_hover_text("最多 4 组匹配列，全部相同才配对")
                        .clicked();
                } else if tool(u, Icon::Close, "移除这组匹配列") {
                    remove = Some(i - 1);
                }
            });
        });
    }
    if let Some(i) = remove {
        extra.remove(i);
    }
    if add && let Some(pair) = suggest(a, b, left, right, mode, extra) {
        extra.push(pair);
    }
    if mode != Mode::Key {
        u.horizontal(|u| {
            info(
                u,
                if mode == Mode::Amount {
                    "金额列"
                } else {
                    "文本列"
                },
            );
            u.add_space(5.);
            filter::column_menu(u, a, lh, &mut left.value, None, 202., "left-value");
            info(u, "↔");
            filter::column_menu(u, b, rh, &mut right.value, None, 202., "right-value");
        });
    }
}
