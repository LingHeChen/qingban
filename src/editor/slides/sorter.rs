//! Slide sorter for editing the physical deck. Unlike the projected overview
//! this includes hidden slides. Selection, history and drop behavior are shared
//! with the normal thumbnail rail. Only native PowerPoint sections are saved.
use super::*;
use std::collections::BTreeSet;
mod layout;
mod sections;
mod tiles;
pub(super) use tiles::tiles;

#[derive(Default)]
pub(super) struct State {
    restore: Option<(f32, bool)>,
    folded: BTreeSet<String>,
    name: Option<sections::Name>,
}
impl State {
    pub(super) fn active(&self) -> bool {
        self.restore.is_some()
    }
    pub(super) fn cancel_name(&mut self) {
        self.name = None;
    }
}

pub(super) fn toggle(v: &mut View) {
    if let Some((zoom, fit)) = v.objects.sorter.restore.take() {
        v.zoom = zoom;
        v.fit = fit;
        v.objects.sorter.cancel_name();
    } else {
        if v.inspector.visible() {
            v.inspector.toggle();
        }
        let selected = std::mem::take(&mut v.objects.pages);
        v.goto(v.index);
        v.objects.pages = selected;
        v.objects.sorter.restore = Some((v.zoom, v.fit));
        v.zoom = 1.;
        v.fit = false;
    }
    v.objects.pages.dragged = None;
    v.objects.pages.reveal = true;
}

pub(super) fn heading(d: &Deck, page: usize) -> Option<usize> {
    d.section_at(page)
        .filter(|&i| d.sections()[i].pages.start == page)
}

pub(super) fn name_at_page(d: &Deck, v: &mut View) {
    sections::begin(d, v, heading(d, v.index));
}

pub(super) fn toolbar(ui: &mut Pane, d: &mut Deck, v: &mut View) {
    if v.objects.sorter.name.is_some() {
        ui.label(Caption::new("幻灯片浏览").size(13.5).color(GREEN));
        return;
    }
    let count = pages::count(v);
    if tool(ui, Icon::Plus, "在当前页后新建幻灯片") {
        apply(ui.ctx(), d, v, SlideAction::New);
    }
    if tool(ui, Icon::Duplicate, "复制所选页    ⌘D") {
        pages::duplicate(d, v);
    }
    if button(
        ui,
        Icon::Trash,
        "删除所选页    Delete",
        false,
        d.slides.len() > count,
    ) {
        pages::delete(d, v);
    }
    sep(ui);
    for (icon, down, tip) in [
        (Icon::Up, false, "上移一页    ⌘↑"),
        (Icon::Down, true, "下移一页    ⌘↓"),
    ] {
        if button(ui, icon, tip, false, pages::can_step(d, v, down)) {
            pages::step(d, v, down);
        }
    }
    if action(
        ui,
        None,
        if pages::hidden(d, v) {
            "取消隐藏"
        } else {
            "隐藏"
        },
        false,
    ) {
        pages::toggle_hidden(d, v);
    }
    sep(ui);
    let title = if heading(d, v.index).is_some() {
        "重命名节"
    } else {
        "新增节"
    };
    if action(ui, None, title, false) {
        name_at_page(d, v);
    }
    if let Some(index) = d.section_at(v.index) {
        let mut choice = None;
        edit::dropdown_width(ui, "管理节", 200., |u| {
            sections::menu(u, d, index, &mut choice)
        });
        if let Some(choice) = choice {
            sections::apply(d, v, choice);
        }
    }
}

fn keyboard(ui: &Pane, d: &mut Deck, v: &mut View) {
    if !ui.is_enabled()
        || ui.ctx().wants_keyboard_input()
        || Popup::is_any_open(ui.ctx())
        || v.objects.pages.dragged.is_some()
    {
        return;
    }
    let key = |k| ui.input(|i| i.key_pressed(k));
    let m = ui.input(|i| i.modifiers);
    if key(Key::Escape) || key(Key::Enter) && !m.command {
        toggle(v);
    } else if !m.command && (key(Key::ArrowUp) || key(Key::ArrowDown)) {
        let grid = layout::LayoutGrid::new(ui, d, v, false);
        let next = grid.vertical(v.index, key(Key::ArrowDown));
        if next != v.index {
            pages::pick(v, next, m);
        }
    } else if !m.command && (key(Key::ArrowLeft) || key(Key::PageUp)) {
        pages::pick(v, v.index.saturating_sub(1), m);
    } else if !m.command && (key(Key::ArrowRight) || key(Key::PageDown)) {
        pages::pick(v, (v.index + 1).min(d.slides.len() - 1), m);
    } else {
        pages::keyboard(ui, d, v);
    }
}

pub(super) fn show(ui: &mut Pane, d: &mut Deck, v: &mut View) -> String {
    let mut area = ui.max_rect();
    let naming = v.objects.sorter.name.is_some();
    if naming {
        sections::edit_name(ui, &mut area, d, v);
    }
    let mut pane = sub(ui, area.shrink2(vec2(20., 10.)), "sorter-grid");
    if naming {
        pane.disable();
    } else {
        if v.fit {
            v.zoom = 1.;
        }
        v.gesture(ui, area);
        keyboard(&pane, d, v);
        if !v.objects.sorter.active() {
            ui.ctx().request_repaint();
            return format!("第 {} 页", v.index + 1);
        }
    }
    tiles(&mut pane, d, v, false);
    v.jump = false;
    let n = pages::count(v);
    let mut info = format!("幻灯片浏览    已选 {n} 页 / 共 {} 页", d.slides.len());
    if area.width() >= 800. {
        info.push_str(&shortcut(
            "      拖动排序    ⌘ 拖动复制    Shift 连选    双击编辑",
        ));
    }
    info
}
