use super::*;
use layout::{DropTarget, LayoutGrid};

enum Intent {
    Drop(DropTarget, bool),
    Page(SlideAction),
    Group(sections::Choice),
    Edit,
}

fn menu(resp: &Hit, d: &Deck, v: &View, i: usize) -> Option<Intent> {
    let count = pages::count(v);
    let mut choice = None;
    menus::show(resp, |u| {
        if count == 1 {
            if menus::item(u, "编辑幻灯片", "Enter", true) {
                choice = Some(Intent::Edit);
            }
            if menus::item(u, "从此页放映", "F5", true) {
                choice = Some(Intent::Page(SlideAction::Present { windowed: false }));
            }
            u.separator();
            if menus::item(u, "新建幻灯片", "", true) {
                choice = Some(Intent::Page(SlideAction::New));
            }
            let title = if heading(d, i).is_some() {
                "重命名节…"
            } else {
                "新增节…"
            };
            if menus::item(u, title, "", true) {
                choice = Some(Intent::Page(SlideAction::Section));
            }
            if let Some(section) = d.section_at(i)
                && menus::item(u, "选择整节", "", true)
            {
                choice = Some(Intent::Group(sections::Choice::Select(section)));
            }
        } else {
            u.label(
                Caption::new(format!("已选 {count} 页"))
                    .size(12.)
                    .color(SUB),
            );
        }
        if menus::item(u, "移到开头", "⇧⌘↑", pages::can_step(d, v, false)) {
            choice = Some(Intent::Page(SlideAction::First));
        }
        if menus::item(u, "移到末尾", "⇧⌘↓", pages::can_step(d, v, true)) {
            choice = Some(Intent::Page(SlideAction::Last));
        }
        let hide = if pages::hidden(d, v) {
            "取消隐藏所选页"
        } else {
            "隐藏所选页"
        };
        if menus::item(u, hide, "", true) {
            choice = Some(Intent::Page(SlideAction::Hidden));
        }
        u.separator();
        if menus::item(u, "复制所选页", "⌘D", true) {
            choice = Some(Intent::Page(SlideAction::Duplicate));
        }
        if menus::item(u, "删除所选页", "Delete", count < d.slides.len()) {
            choice = Some(Intent::Page(SlideAction::Remove));
        }
    });
    choice
}

fn caption(s: &Slide) -> &str {
    let text = |o: &&Object| !o.design.hidden && !o.text.trim().is_empty();
    s.shapes
        .iter()
        .filter(text)
        .find(|o| matches!(o.design.placeholder.as_deref(), Some("title" | "ctrTitle")))
        .or_else(|| s.shapes.iter().find(text))
        .and_then(|o| o.text.trim().lines().next())
        .unwrap_or_default()
}

fn paint(ui: &mut Pane, d: &Deck, v: &mut View, grid: &LayoutGrid, i: usize, resp: &Hit) {
    let r = resp.rect;
    let selected = pages::includes(v, i);
    let slide = &d.slides[i];
    let page = Rect::from_min_size(
        r.min
            + if grid.rail {
                vec2(21., 5.)
            } else {
                Delta::ZERO
            },
        grid.preview,
    );
    let tone = if selected { GREEN } else { SUB };
    if grid.rail {
        label(
            ui.painter(),
            r.left_top() + vec2(0., 9.),
            Align2::LEFT_TOP,
            i + 1,
            font(11.5),
            tone,
        );
    } else {
        let center = page.left_bottom() + vec2(0., 16.);
        let num = (i + 1).to_string();
        let start = num.len() as f32 * 8. + 9.;
        let width = page.width() - start - if slide.scene.hidden { 32. } else { 0. };
        let max = (width / 13.) as usize;
        let title = caption(slide);
        label(
            ui.painter(),
            center,
            Align2::LEFT_CENTER,
            num,
            heavy(12.),
            tone,
        );
        if max > 1 {
            let prefix: String = title.chars().take(max + 1).collect();
            label(
                ui.painter(),
                center + vec2(start, 0.),
                Align2::LEFT_CENTER,
                truncate(&prefix, max),
                font(12.),
                tone,
            );
        }
        if slide.scene.hidden {
            label(
                ui.painter(),
                page.right_bottom() + vec2(0., 16.),
                Align2::RIGHT_CENTER,
                "隐藏",
                font(11.),
                SUB,
            );
        }
    }
    draw(ui, page, d.width, slide, v, false);
    ui.painter().rect_stroke(
        page.expand(2.),
        3,
        Stroke::new(
            if selected {
                if v.index == i { 2.5 } else { 1.5 }
            } else {
                1.
            },
            if selected {
                GREEN
            } else if resp.hovered() {
                LIGHT
            } else {
                LINE
            },
        ),
        StrokeKind::Outside,
    );
    if slide.scene.hidden {
        if grid.rail {
            line(
                ui.painter(),
                r.left_top() + vec2(0., 23.),
                r.left_top() + vec2(15., 9.),
                SUB,
            );
        }
        ui.painter().rect_filled(page, 0, WHITE.fade(0.48));
    }
}

pub(in super::super) fn tiles(ui: &mut Pane, d: &mut Deck, v: &mut View, rail: bool) {
    let reveal = std::mem::take(&mut v.objects.pages.reveal) || v.jump;
    if reveal && let Some(index) = d.section_at(v.index) {
        v.objects.sorter.folded.remove(&d.sections()[index].id);
    }
    let grid = LayoutGrid::new(ui, d, v, rail);
    let mut intent = None;
    let mut marker = None;
    Scroller::vertical().show_viewport(ui, |u, viewport| {
        let origin = u.max_rect().min;
        u.set_min_size(vec2(grid.width, grid.height));
        if reveal {
            let band = &grid.bands[grid.band(v.index)];
            let mut tile = grid.tile(origin, band, v.index);
            if v.index == band.pages.start {
                tile.min.y -= grid.header;
            }
            u.scroll_to_rect(tile, None);
        }
        let first = grid.bands.partition_point(|g| g.end <= viewport.top());
        let end = grid.bands.partition_point(|g| g.top < viewport.bottom());
        // Keep one hit target alive when the original slide scrolls off screen.
        let drag = v.objects.pages.dragged.filter(|&i| i < d.slides.len());
        let extra = drag
            .map(|i| grid.band(i))
            .filter(|g| !(first..end).contains(g));
        for index in (first..end).chain(extra) {
            let band = &grid.bands[index];
            if let Some(i) = band.section {
                let rect = grid.heading(origin, band);
                if u.is_rect_visible(rect)
                    && let Some(choice) = sections::header(u, rect, d, v, i, rail)
                {
                    intent = Some(Intent::Group(choice));
                }
            }
            if band.folded {
                continue;
            }
            let visible = grid.range(band, viewport);
            let extra = drag.filter(|i| band.pages.contains(i) && !visible.contains(i));
            for i in visible.chain(extra) {
                let r = grid.tile(origin, band, i);
                let resp = u.interact(
                    r,
                    u.id().with(("thumbnail", i)),
                    Interaction::click_and_drag(),
                );
                if let Some(point) = pages::drag_pointer(u, v, i, &resp) {
                    let target = grid.target(origin, point);
                    if resp.drag_stopped() {
                        intent = Some(Intent::Drop(target, u.input(|i| i.modifiers.command)));
                    } else {
                        marker = Some(target.marker);
                    }
                }
                if !u.is_rect_visible(r) {
                    continue;
                }
                if resp.secondary_clicked() && (!pages::includes(v, i) || v.selection.is_some()) {
                    pages::pick(v, i, Modifiers::NONE);
                }
                paint(u, d, v, &grid, i, &resp);
                let choice = if rail {
                    let n = if pages::includes(v, i) {
                        pages::count(v)
                    } else {
                        1
                    };
                    let hidden = if n > 1 {
                        pages::hidden(d, v)
                    } else {
                        d.slides[i].scene.hidden
                    };
                    slide_menu(
                        &resp,
                        d.slides.len() > n,
                        hidden,
                        n,
                        heading(d, i).is_some(),
                    )
                    .map(Intent::Page)
                } else {
                    menu(&resp, d, v, i)
                };
                if let Some(choice) = choice {
                    if !pages::includes(v, i) {
                        pages::pick(v, i, Modifiers::NONE);
                    }
                    intent = Some(choice);
                }
                if resp.on_hover_cursor(Cursor::PointingHand).clicked() {
                    pages::pick(v, i, u.input(|i| i.modifiers));
                    if !rail && resp.double_clicked() {
                        intent = Some(Intent::Edit);
                    }
                }
            }
        }
        if let Some(points) = marker {
            u.painter().line_segment(points, Stroke::new(2.5, GREEN));
        }
        if !u.input(|i| i.pointer.primary_down()) {
            v.objects.pages.dragged = None;
        }
    });
    match intent {
        Some(Intent::Drop(target, copy)) => pages::place(d, v, target.slot, target.section, copy),
        Some(Intent::Page(choice)) => apply(ui.ctx(), d, v, choice),
        Some(Intent::Group(choice)) => sections::apply(d, v, choice),
        Some(Intent::Edit) => toggle(v),
        None => {}
    }
}
