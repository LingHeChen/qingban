//! A page draft lives only while this menu is open. The application gets one
//! undo record when the user applies it; an inspection never changes the file.
use super::bar::{option, option_width, setting};
use super::*;
use qingban::{
    office::word::{PageBand, PageSetup, TocStatus},
    printing::{POINTS_PER_MM, Paper as SheetSize},
};

#[derive(Clone)]
struct Draft {
    initial: PageSetup,
    value: PageSetup,
    tab: usize,
    toc_depth: u8,
    last_frame: u64,
    error: Option<String>,
}

fn toggle_ruler(u: &mut Pane, v: &mut View, ready: bool) {
    if u.checkbox(&mut v.word_ruler, "显示标尺")
        .on_hover_text("在页面上方拖动首行、左侧和右侧缩进")
        .changed()
        && ready
    {
        selection::restore_focus(v);
        u.close();
    }
}

pub(super) fn request(ctx: &CanvasContext, tab: usize) {
    let frame = ctx.frame_id();
    ctx.data_mut(|s| s.insert_temp(Id::new("word-page-request"), (frame, tab)));
    ctx.request_repaint();
}

pub(super) fn menu(ui: &mut Pane, doc: &mut Word, v: &mut View) {
    let request = ui.ctx().data_mut(|s| {
        let key = Id::new("word-page-request");
        let target = s.get_temp::<(u64, usize)>(key)?;
        s.remove::<(u64, usize)>(key);
        Some(target)
    });
    let target = request
        .filter(|(frame, _)| frame + 1 >= ui.ctx().frame_id())
        .map(|(_, tab)| tab);
    bar::trigger(ui, "页面", "页面", 48., 414., target.is_some(), |u| {
        let id = u.id().with(("page-setup", v.index, v.revision));
        let now = u.ctx().frame_id();
        let mut draft = if let Some(previous) = u
            .ctx()
            .data(|s| s.get_temp::<Draft>(id))
            .filter(|d| target.is_none() && d.last_frame + 1 >= now)
        {
            previous
        } else {
            match doc.page_setup(v.index) {
                Ok(value) => Draft {
                    initial: value.clone(),
                    value,
                    tab: target.unwrap_or_default(),
                    toc_depth: if let TocStatus::Editable(levels) = doc.toc_status() {
                        levels
                    } else {
                        3
                    },
                    last_frame: now,
                    error: None,
                },
                Err(e) => {
                    toggle_ruler(u, v, true);
                    u.label(e.to_string());
                    return;
                }
            }
        };
        draft.last_frame = now;
        let separate_ruler = u.available_width() < 340.;
        u.horizontal(|u| {
            // Leave one checkbox and a divider at the end of the tab row.
            let reserved = if separate_ruler { 0. } else { 92. };
            let width = option_width(u, 4) - reserved / 4.;
            for (i, name) in ["版式", "页眉", "页脚", "自动目录"].into_iter().enumerate()
            {
                if option(u, width, draft.tab == i, name) {
                    draft.tab = i;
                }
            }
            if !separate_ruler {
                u.separator();
                toggle_ruler(u, v, draft.initial == draft.value);
            }
        });
        if separate_ruler {
            toggle_ruler(u, v, draft.initial == draft.value);
        }
        u.separator();
        if draft.tab == 3 {
            if contents(u, doc, v, &mut draft) {
                u.ctx().data_mut(|s| s.remove::<Draft>(id));
                u.close();
            } else {
                u.ctx().data_mut(|s| s.insert_temp(id, draft));
            }
            return;
        }
        let previous = draft.value.clone();
        match draft.tab {
            0 => geometry(u, &mut draft.value),
            i => story(
                u,
                &mut draft.value,
                i - 1,
                v.paper.as_ref().map_or(1, |p| p.pages.len()),
            ),
        }
        if draft.value != previous {
            draft.error = None;
        }
        u.separator();
        let issue = draft
            .value
            .validate()
            .err()
            .map(|e| e.to_string())
            .or_else(|| draft.error.clone());
        if let Some(message) = &issue {
            u.label(
                Caption::new(message.clone())
                    .size(12.)
                    .color(pair(0xb83b38, 0xff938c)),
            );
        }
        let mut close = false;
        if draft.tab == 0 && page_break(u, doc, v, draft.initial == draft.value) {
            u.ctx().data_mut(|s| s.remove::<Draft>(id));
            u.close();
            return;
        }
        u.horizontal(|u| {
            let enabled = issue.is_none() && draft.initial != draft.value;
            if u.add_enabled(
                enabled,
                Button::new(Caption::new("应用页面设置").color(GREEN)),
            )
            .clicked()
            {
                match doc.apply_page_setup(v.index, &draft.value) {
                    Ok(changed) => {
                        if changed {
                            v.paper = None;
                            v.revision += 1;
                            v.jump = true;
                            v.edit();
                            selection::restore_focus(v);
                        }
                        close = true;
                    }
                    Err(e) => {
                        draft.error = Some(e.to_string());
                    }
                }
            }
            if draft.value.sections > 1 {
                u.label(
                    Caption::new(format!(
                        "第 {} / {} 节",
                        draft.value.section + 1,
                        draft.value.sections
                    ))
                    .size(12.)
                    .color(SUB),
                );
            }
            let size = [54., u.spacing().interact_size.y];
            u.add_space((u.available_width() - size[0] * 2. - u.spacing().item_spacing.x).max(0.));
            if u.add_sized(size, Button::new("取消")).clicked() {
                close = true;
            }
            if u.add_sized(size, Button::new("还原")).clicked() {
                draft.value = draft.initial.clone();
                draft.error = None;
            }
        });
        if close {
            u.ctx().data_mut(|s| s.remove::<Draft>(id));
            u.close();
        } else {
            u.ctx().data_mut(|s| s.insert_temp(id, draft));
        }
    });
}

fn page_break(u: &mut Pane, doc: &mut Word, v: &mut View, ready: bool) -> bool {
    use qingban::office::word::TextSpan;
    let span = selection::selected(v);
    let (line, at) = span.start;
    let allowed = ready && v.word_selection.cells.is_none() && span.editable(doc);
    let adjacent = if allowed && span.start == span.end {
        let p = &doc.lines[line];
        [at, at.saturating_add(1)]
            .into_iter()
            .find(|&i| i > 0 && p.page_break_at(i))
    } else {
        None
    };
    let mut changed = None;
    u.horizontal(|u| {
        let label = if span.start == span.end {
            "插入分页符"
        } else {
            "替换为分页符"
        };
        if u.add_enabled(allowed, Button::new(label)).clicked() {
            changed = span.replace_with_page_break(doc);
        }
        if let Some(i) = adjacent
            && u.button("删除分页符").clicked()
        {
            changed = TextSpan::new((line, i - 1), (line, i)).replace_text(doc, "");
        }
        let key = if cfg!(windows) {
            "Ctrl+Enter"
        } else {
            "⌘↵"
        };
        let hint = if allowed {
            key
        } else if ready {
            "请选择正文段落"
        } else {
            "先应用页面设置"
        };
        u.with_layout(Layout::right_to_left(Align::Center), |u| {
            u.label(Caption::new(hint).size(12.).color(SUB));
        });
    });
    u.separator();
    if let Some((i, at)) = changed {
        v.goto(i);
        v.focus = Some(at);
        v.paper = None;
        v.revision += 1;
        v.edit();
        return true;
    }
    false
}

fn mm(u: &mut Pane, label: &str, points: &mut f32) {
    setting(u, label, |u| {
        let mut value = *points / POINTS_PER_MM;
        if u.add_sized(
            [u.available_width(), u.spacing().interact_size.y],
            DragValue::new(&mut value)
                .max_decimals(1)
                .speed(0.1)
                .range(0.0..=508.)
                .suffix(" mm"),
        )
        .changed()
        {
            *points = value * POINTS_PER_MM;
        }
    });
}

fn geometry(u: &mut Pane, state: &mut PageSetup) {
    let landscape = state.size[0] > state.size[1];
    let across = if u.available_width() < 350. { 3 } else { 6 };
    for (i, papers) in SheetSize::STANDARD.chunks(across).enumerate() {
        setting(u, if i == 0 { "纸张" } else { "" }, |u| {
            let width = option_width(u, papers.len());
            for paper in papers {
                let mut size = paper.size();
                if landscape {
                    size.swap(0, 1);
                }
                let selected = state.size.iter().zip(size).all(|(a, b)| (a - b).abs() < 1.);
                if option(u, width, selected, paper.name()) {
                    state.size = size;
                }
            }
        });
    }
    setting(u, "方向", |u| {
        let width = option_width(u, 4);
        for (wide, name) in [(false, "纵向"), (true, "横向")] {
            if option(u, width, landscape == wide, name) && landscape != wide {
                state.size.swap(0, 1);
            }
        }
        let [w, h] = state.size.map(|v| v / POINTS_PER_MM);
        u.with_layout(Layout::right_to_left(Align::Center), |u| {
            u.label(
                Caption::new(format!("{w:.0} × {h:.0} mm"))
                    .size(12.)
                    .color(SUB),
            );
        });
    });
    u.separator();
    setting(u, "页边距", |u| {
        let width = option_width(u, 4);
        for (name, edges) in [
            ("常规", [72.; 4]),
            ("窄边距", [36.; 4]),
            ("适中", [72., 54., 72., 54.]),
            ("宽边距", [72., 144., 72., 144.]),
        ] {
            if option(u, width, state.margins == edges, name) {
                state.margins = edges;
            }
        }
    });
    for row in [[("上", 0), ("下", 2)], [("左", 3), ("右", 1)]] {
        u.columns(2, |cols| {
            for (col, (name, i)) in cols.iter_mut().zip(row) {
                mm(col, name, &mut state.margins[i]);
            }
        });
    }
}

fn story(u: &mut Pane, state: &mut PageSetup, index: usize, pages: usize) {
    let name = if index == 0 { "页眉" } else { "页脚" };
    let Some(band) = &mut state.bands[index] else {
        let message = if state.sections > 1 {
            "分节文档可能共用页眉页脚，当前保留原内容。"
        } else {
            "此处含特殊版式、图文或复杂域，已保留原内容。"
        };
        u.label(Caption::new(message).size(13.).color(SUB));
        return;
    };
    let id = u.id().with(("page-story", index));
    let out = TextField::singleline(&mut band.text)
        .id(id)
        .font(font(13.))
        .min_size(vec2(0., u.spacing().interact_size.y))
        .char_limit(512)
        .hint_text(format!("输入{name}文字，也可插入页码"))
        .show(u);
    menus::text(&out, &band.text);
    u.horizontal(|u| {
        if u.available_width() < 310. {
            u.spacing_mut().button_padding.x = 4.;
        }
        for (label, template) in [
            ("插入页码", PageBand::PAGE),
            ("总页数", PageBand::COUNT),
            ("第 N 页 / 共 M 页", "第 {页码} 页 / 共 {总页数} 页"),
        ] {
            if u.button(label).clicked() {
                let mut chars: Vec<_> = band.text.chars().collect();
                let n = chars.len();
                let range =
                    TextField::range(u.ctx(), id).map_or(n..n, |r| r.as_sorted_char_range());
                let at = range.start.min(n);
                chars.splice(at..range.end.min(n), template.chars());
                band.text = chars.into_iter().collect();
                let caret = at + template.chars().count();
                edit::focus(u, id, caret, caret);
            }
        }
        if u.with_layout(Layout::right_to_left(Align::Center), |u| u.button("清空"))
            .inner
            .clicked()
        {
            band.text.clear();
            edit::focus(u, id, 0, 0);
        }
    });
    u.separator();
    setting(u, "对齐", |u| {
        let width = option_width(u, 3);
        for (label, align) in [
            ("左对齐", Justify::Left),
            ("居中", Justify::Center),
            ("右对齐", Justify::Right),
        ] {
            if option(u, width, band.align == align, label) {
                band.align = align;
            }
        }
    });
    u.columns(2, |cols| {
        mm(&mut cols[0], "距边界", &mut state.distances[index])
    });
    let example = band
        .text
        .replace(PageBand::PAGE, "1")
        .replace(PageBand::COUNT, &pages.to_string());
    if !example.is_empty() {
        u.label(
            Caption::new(format!("首页预览  {}", truncate(&example, 30)))
                .size(12.)
                .color(SUB),
        );
    }
}

fn contents(u: &mut Pane, doc: &mut Word, v: &mut View, draft: &mut Draft) -> bool {
    let existing = match doc.toc_status() {
        TocStatus::ReadOnly => {
            u.label("此目录含外部格式或复杂域，为保留原内容仅支持查看。");
            return u.button("关闭").clicked();
        }
        TocStatus::Absent => false,
        TocStatus::Editable(_) => true,
    };
    u.label(if existing {
        "修改标题或分页后，请刷新目录和页码。"
    } else {
        "将目录插入当前段落前。请先为正文设置标题级别。"
    });
    setting(u, "收录标题", |u| {
        let width = option_width(u, 4);
        for (depth, label) in [(1, "一级"), (2, "前两级"), (3, "前三级"), (6, "前六级")]
        {
            if option(u, width, depth == draft.toc_depth, label) {
                draft.toc_depth = depth;
                draft.error = None;
            }
        }
    });
    if draft.initial != draft.value {
        u.label("请先在版式、页眉或页脚中应用或还原页面设置。");
        return false;
    }
    if let Some(ref message) = draft.error {
        u.label(
            Caption::new(message.clone())
                .size(12.)
                .color(pair(0xb83b38, 0xff938c)),
        );
    }
    let mut action = None;
    let mut close = false;
    u.separator();
    u.horizontal(|u| {
        let label = if existing {
            "刷新目录"
        } else {
            "插入目录"
        };
        if u.button(Caption::new(label).color(GREEN)).clicked() {
            action = Some(Some(draft.toc_depth));
        }
        if existing && u.button("移除目录").clicked() {
            action = Some(None);
        }
        close = u
            .with_layout(Layout::right_to_left(Align::Center), |u| u.button("取消"))
            .inner
            .clicked();
    });
    if let Some(levels) = action {
        let geometry = v.paper.as_ref().map_or(
            [
                u.ctx().content_rect().width(),
                v.zoom * 1.28,
                u.ctx().pixels_per_point(),
            ],
            |p| p.geometry,
        );
        match doc.update_toc(v.index, levels, |d| {
            layout_paper(u, d, geometry)
                .rows
                .iter()
                .map(|r| r.page + 1)
                .collect()
        }) {
            Ok(Some(index)) => {
                v.goto(index);
                v.focus = Some(0);
                v.paper = None;
                v.revision += 1;
                v.edit();
                v.message(if levels.is_none() {
                    "已移除目录"
                } else if existing {
                    "已刷新目录和页码"
                } else {
                    "已插入目录，单击目录项可跳转到对应标题"
                });
                close = true;
            }
            Ok(None) => {
                v.message("目录与页码已是最新");
                close = true;
            }
            Err(e) => draft.error = Some(e.to_string()),
        }
    }
    close
}
