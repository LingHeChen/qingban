use super::*;

pub(super) struct Name {
    page: usize,
    rename: Option<usize>,
    text: String,
    focus: bool,
}

pub(super) fn begin(d: &Deck, v: &mut View, rename: Option<usize>) {
    if let Err(e) = d.check_sections() {
        return v.message(e.to_string());
    }
    if !v.objects.sorter.active() {
        toggle(v);
    }
    v.objects.sorter.name = Some(Name {
        page: v.index,
        rename,
        text: rename.map_or_else(|| "未命名节".to_owned(), |i| d.sections()[i].name.clone()),
        focus: true,
    });
}

/// Keep the name field on the canvas, out of the horizontally scrolling
/// toolbar. Even in a narrow window both confirmation buttons stay visible.
pub(super) fn edit_name(ui: &mut Pane, area: &mut Rect, d: &mut Deck, v: &mut View) {
    let Some(mut name) = v.objects.sorter.name.take() else {
        return;
    };
    let bar = Rect::from_min_size(area.min, vec2(area.width(), 48.));
    area.min.y += bar.height();
    ui.painter().rect_filled(bar, 0, WHITE);
    line(ui.painter(), bar.left_bottom(), bar.right_bottom(), LINE);
    let mut u = strip(ui, bar.shrink2(vec2(18., 5.)), "sorter-name");
    u.spacing_mut().item_spacing.x = 8.;
    let title = if name.rename.is_some() {
        "重命名节".into()
    } else {
        format!("从第 {} 页开始新节", name.page + 1)
    };
    u.label(Caption::new(title).size(13.5).color(TEXT));
    let width = (u.available_width() - 130.).clamp(72., 320.);
    let key = u.id().with("name");
    if std::mem::take(&mut name.focus) {
        edit::focus(&mut u, key, 0, name.text.chars().count());
    }
    let field = TextField::singleline(&mut name.text)
        .id(key)
        .desired_width(width)
        .min_size(vec2(width, 30.))
        .hint_text("输入节名称")
        .font(font(14.))
        .show(&mut u);
    menus::text(&field, &name.text);
    let submit = action(&mut u, None, "确定", true)
        || u.input(|i| i.key_pressed(Key::Enter)) && !Popup::is_any_open(u.ctx());
    let cancel = action(&mut u, None, "取消", false)
        || u.input(|i| i.key_pressed(Key::Escape)) && !Popup::is_any_open(u.ctx());
    if cancel {
        field.response.surrender_focus();
        return;
    }
    if submit {
        let change = if let Some(index) = name.rename {
            d.rename_section(index, &name.text)
        } else {
            d.add_section(name.page, &name.text).map(|_| true)
        };
        match change {
            Ok(changed) => {
                field.response.surrender_focus();
                if changed {
                    v.edit();
                    if name.rename.is_none() {
                        v.objects.pages.reveal = true;
                    }
                }
                return;
            }
            Err(e) => {
                v.message(e.to_string());
                field.response.request_focus();
            }
        }
    }
    v.objects.sorter.name = Some(name);
}

pub(super) enum Choice {
    Select(usize),
    Rename(usize),
    Remove(usize),
    Shift(usize, bool),
    Toggle(usize),
    All(bool),
}

pub(super) fn apply(d: &mut Deck, v: &mut View, choice: Choice) {
    use Choice::*;
    match choice {
        Select(i) => {
            pages::select_range(v, d.sections()[i].pages.clone());
        }
        Rename(i) => begin(d, v, Some(i)),
        Remove(i) => match d.remove_section(i) {
            Ok(()) => {
                v.objects.pages.reveal = true;
                v.edit();
                v.message("已移除节标题，所有幻灯片均已保留");
            }
            Err(e) => v.message(e.to_string()),
        },
        Shift(i, down) => match d.move_section(i, down) {
            Ok(pages) => {
                pages::select_range(v, pages);
                v.edit();
            }
            Err(e) => v.message(e.to_string()),
        },
        Toggle(i) => {
            let id = &d.sections()[i].id;
            let folded = &mut v.objects.sorter.folded;
            if !folded.remove(id) {
                folded.insert(id.clone());
            }
        }
        All(fold) => {
            let folded = &mut v.objects.sorter.folded;
            folded.clear();
            if fold {
                folded.extend(d.sections().iter().map(|s| s.id.clone()));
            } else {
                v.objects.pages.reveal = true;
            }
        }
    }
}

pub(super) fn menu(ui: &mut Pane, d: &Deck, i: usize, result: &mut Option<Choice>) {
    use Choice::*;
    let mut item = |u: &mut Pane, title: &str, enabled, choice| {
        if menus::item(u, title, "", enabled) {
            *result = Some(choice);
        }
    };
    item(ui, "选择整节", !d.sections()[i].pages.is_empty(), Select(i));
    item(ui, "重命名节…", true, Rename(i));
    item(ui, "上移节", i > 0, Shift(i, false));
    item(ui, "下移节", i + 1 < d.sections().len(), Shift(i, true));
    item(ui, "移除节，保留幻灯片", true, Remove(i));
    ui.separator();
    item(ui, "折叠所有节", true, All(true));
    item(ui, "展开所有节", true, All(false));
}

pub(super) fn header(
    ui: &mut Pane,
    rect: Rect,
    d: &Deck,
    v: &View,
    i: usize,
    rail: bool,
) -> Option<Choice> {
    let section = &d.sections()[i];
    let folded = v.objects.sorter.folded.contains(&section.id);
    let active = section.pages.contains(&v.index);
    let mut result = None;
    let mut title = rect;
    title.min.x += 23.;
    title.max.x -= 26.;
    let fold = hit(
        ui,
        Rect::from_min_max(rect.min, title.left_bottom()),
        ("fold", i),
    );
    let select = hit(ui, title, ("section", i));
    let more = hit(
        ui,
        Rect::from_min_max(title.right_top(), rect.max),
        ("section-menu", i),
    );
    let hovered = select.hovered() || fold.hovered() || more.hovered();
    let p = ui.painter();
    if hovered || (active && rail) {
        p.rect_filled(rect, 4, if active { MINT } else { HOVER });
    }
    let tone = if active { GREEN } else { TEXT };
    on_center(
        p,
        if folded { Icon::Right } else { Icon::Down },
        fold.rect.center(),
        15.,
        tone,
    );
    let count = section.pages.len().to_string();
    let reserve = count.len() as f32 * 8. + if rail { 8. } else { 30. };
    let max = ((title.width() - reserve) / 14.).max(2.) as usize;
    label(
        p,
        title.left_center(),
        Align2::LEFT_CENTER,
        truncate(&section.name, max),
        heavy(if rail { 12. } else { 14. }),
        tone,
    );
    if rail {
        label(
            p,
            title.right_center(),
            Align2::RIGHT_CENTER,
            &count,
            font(11.),
            SUB,
        );
    } else {
        label(
            p,
            title.right_center(),
            Align2::RIGHT_CENTER,
            format!("{count} 页"),
            font(12.),
            SUB,
        );
    }
    on_center(
        p,
        Icon::More,
        more.rect.center(),
        16.,
        if more.hovered() { GREEN } else { SUB },
    );
    if fold
        .on_hover_text(if folded { "展开节" } else { "折叠节" })
        .clicked()
    {
        result = Some(Choice::Toggle(i));
    }
    if select.double_clicked() {
        result = Some(Choice::Rename(i));
    } else if select.clicked() && !section.pages.is_empty() {
        result = Some(Choice::Select(i));
    }
    select.on_hover_text(format!(
        "{} · {} 页\n单击选择整节，双击重命名",
        section.name, count
    ));
    menus::show(&select, |u| menu(u, d, i, &mut result));
    more.on_hover_text("管理节")
        .dropdown_menu(|u| menu(u, d, i, &mut result));
    result
}
