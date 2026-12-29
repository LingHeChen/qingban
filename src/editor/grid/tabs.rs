use super::*;
use qingban::office::sheet::SheetAction;

pub(super) struct Dialog {
    index: usize,
    name: Option<String>,
    focus: bool,
}

pub(super) fn poll(ctx: &CanvasContext, tab: &mut Tab) {
    let v = &mut tab.view;
    let Some(mut dialog) = v.grid.sheet_dialog.take() else {
        return;
    };
    let Body::Sheet(book) = &tab.body else { return };
    let Some(sheet) = book.sheets.get(dialog.index) else {
        return;
    };
    let old = &sheet.name;
    let mut cancel = false;
    let mut apply = false;
    let result = Modal::new(Id::new(("sheet-dialog", tab.id, dialog.index)))
        .backdrop_color(Ink::from_black_alpha(40))
        .frame(Frame::new().fill(WHITE).corner_radius(12).inner_margin(20))
        .show(ctx, |u| {
            u.set_width(364.);
            u.spacing_mut().item_spacing = vec2(8., 10.);
            let deleting = dialog.name.is_none();
            let title = if deleting {
                "删除工作表？"
            } else {
                "重命名工作表"
            };
            u.label(Caption::new(title).font(heavy(18.)));
            let mut valid = true;
            if let Some(name) = &mut dialog.name {
                let id = u.id().with("sheet-name");
                if dialog.focus {
                    edit::focus(u, id, 0, name.chars().count());
                }
                let out = TextField::singleline(name)
                    .id(id)
                    .desired_width(f32::INFINITY)
                    .show(u);
                dialog.focus &= !out.response.has_focus();
                menus::text(&out, name);
                let field = out.response;
                if let Err(e) = book.validate_sheet_name(name, Some(dialog.index)) {
                    u.label(Caption::new(e.to_string()).size(12.5).color(RED));
                    valid = false;
                } else {
                    u.label(
                        Caption::new("同时更新引用本表的公式、图表和打印区域。")
                            .size(12.5)
                            .color(SUB),
                    );
                }
                apply = valid && u.input(|i| i.key_pressed(Key::Enter)) && field.lost_focus();
            } else {
                u.label(format!("将移除「{old}」中的全部内容。"));
                u.label(
                    Caption::new("如果其他工作表仍在引用它，本次删除会取消。")
                        .size(12.5)
                        .color(SUB),
                );
            }
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                apply |= u
                    .add_enabled_ui(valid, |u| {
                        action(
                            u,
                            None,
                            if deleting { "确认删除" } else { "确定" },
                            !deleting,
                        )
                    })
                    .inner;
                cancel = action(u, None, "取消", false);
            });
        });
    if cancel || result.should_close() {
        ctx.memory_mut(|m| m.stop_text_input());
    } else if apply {
        ctx.memory_mut(|m| m.stop_text_input());
        if dialog.name.as_ref() != Some(old) {
            let op = dialog.name.map_or(SheetAction::Remove, SheetAction::Rename);
            if let Err(e) = prepare::sheet_action(v, book, dialog.index, op) {
                v.message(e.to_string())
            }
        }
    } else {
        v.grid.sheet_dialog = Some(dialog);
        return;
    }
    ctx.request_repaint();
}

#[derive(Clone, Copy)]
struct Reorder {
    sheet: usize,
    revision: u64,
    time: Option<f64>,
}

fn pan(u: &Pane, strip: Rect, places: &[Rect], x: f32, elapsed: f32) {
    // Match 8 px at 60 Hz without advancing twice on a same-time layout pass.
    let step = 480. * elapsed.clamp(0., 1. / 30.);
    let dx = if x < strip.left() + 16. {
        -step.min((strip.left() - places[0].left()).max(0.))
    } else if x > strip.right() - 16. {
        step.min((places[places.len() - 1].right() - strip.right()).max(0.))
    } else {
        0.
    };
    if dx != 0. {
        // Scroller requests a repaint only when its clamped offset changes.
        u.scroll_to_rect(strip.translate(vec2(dx, 0.)), Some(Align::Min));
    }
}

pub(super) fn show(ui: &mut Pane, book: &mut Book, v: &mut View, r: Rect, cmd: &mut Command) {
    ui.painter().rect_filled(r, 0, PALE);
    line(ui.painter(), r.left_top(), r.right_top(), LINE);

    let mut btn = strip(
        ui,
        Rect::from_min_max(r.min + vec2(10., 0.), r.left_bottom() + vec2(47., 0.)),
        "addsheet",
    );
    let mut add = tool(&mut btn, Icon::Plus, "新建工作表");
    let mut tabs = sub(
        ui,
        Rect::from_min_max(r.min + vec2(51., 0.), r.max),
        "sheets",
    );
    let visible: Vec<_> = book
        .sheets
        .iter()
        .enumerate()
        .filter_map(|(i, s)| (!s.hidden).then_some(i))
        .collect();
    let mut task = None;
    let mut show_dialog = None;
    let mut next = None;
    if ui.is_enabled() && !Popup::is_any_open(ui.ctx()) && ui.memory(|m| m.focused().is_none()) {
        for (key, dir) in [(Key::PageDown, 1isize), (Key::PageUp, -1)] {
            if ui.input_mut(|i| {
                i.consume_key(Modifiers::COMMAND, key)
                    || cfg!(target_os = "macos")
                        && i.consume_key(
                            Modifiers {
                                ctrl: true,
                                ..Default::default()
                            },
                            key,
                        )
            }) && let Some(pos) = visible.iter().position(|&i| i == v.index)
            {
                next = visible.get(pos.saturating_add_signed(dir)).copied();
            }
        }
    }
    let strip = tabs.max_rect().intersect(tabs.clip_rect());
    let key = tabs.id();
    let (press, down, now) = ui.input(|i| {
        let press = i.events.iter().rev().find_map(|e| match *e {
            Event::PointerButton {
                button: PointerButton::Primary,
                pressed: true,
                pos,
                ..
            } => Some(pos),
            _ => None,
        });
        (press, i.pointer.primary_down(), i.time)
    });
    // Renew the capture only while the source still owns the pointer inside
    // this strip. A late release after Esc, blur or leaving it cannot commit.
    let previous = ui.ctx().data_mut(|s| {
        let old = s.get_temp::<Reorder>(key);
        s.remove::<Reorder>(key);
        old.filter(|d| press.is_none() && d.revision == v.revision)
    });
    let origin = press.filter(|&p| strip.contains(p));
    let cancelled = (origin.is_some() || previous.is_some())
        && ui.input_mut(|i| {
            i.consume_key(Modifiers::NONE, Key::Escape)
                || i.key_down(Key::Escape)
                || previous.is_some()
                    && i.events
                        .iter()
                        .any(|e| matches!(*e, Event::PointerMoved(p) if !strip.contains(p)))
        });
    Scroller::horizontal().hide_bars().show(&mut tabs, |u| {
        u.horizontal(|u| {
            let mut places = Vec::with_capacity(visible.len());
            let mut drag = None;
            for (slot, &i) in visible.iter().enumerate() {
                let sh = &book.sheets[i];
                let current = i == v.index;
                let w = u
                    .painter()
                    .layout_no_wrap(sh.name.clone(), font(13.5), TEXT)
                    .size()
                    .x;
                let (rect, resp) =
                    u.allocate_exact_size(vec2(w + 38., r.height()), Interaction::click_and_drag());
                places.push(rect);
                let mut moving = false;
                if visible.len() > 1
                    && !cancelled
                    && (origin.is_some_and(|p| rect.contains(p))
                        || previous.is_some_and(|old| old.sheet == i))
                    && let Some(pos) = resp.interact_pointer_pos()
                    && strip.contains(pos)
                {
                    if down {
                        u.ctx().data_mut(|s| {
                            s.insert_temp(
                                key,
                                Reorder {
                                    sheet: i,
                                    revision: v.revision,
                                    time: now,
                                },
                            )
                        });
                    }
                    if resp.dragged() || resp.drag_stopped() {
                        moving = true;
                        drag = Some((slot, pos, resp.drag_stopped()));
                    }
                }
                if current || resp.hovered() || moving {
                    u.painter().rect_filled(
                        rect,
                        0,
                        if moving {
                            pair(0xe0f4ee, 0x183f38)
                        } else {
                            WHITE
                        },
                    );
                }
                if current {
                    u.painter().rect_filled(
                        Rect::from_min_size(
                            rect.left_bottom() - vec2(0., 2.),
                            vec2(rect.width(), 2.),
                        ),
                        0,
                        GREEN,
                    );
                    if v.jump {
                        u.scroll_to_rect(rect, None)
                    }
                }
                label(
                    u.painter(),
                    rect.center(),
                    Align2::CENTER_CENTER,
                    &sh.name,
                    if current { heavy(13.5) } else { font(13.5) },
                    if current { GREEN } else { SUB },
                );
                if resp.double_clicked() {
                    show_dialog = Some(Dialog {
                        index: i,
                        name: Some(sh.name.clone()),
                        focus: true,
                    });
                } else if resp.clicked() && !current {
                    next = Some(i);
                }
                if !down {
                    resp.on_hover_cursor(Cursor::PointingHand)
                        .on_hover_text("双击重命名 · 拖动排序 · 右键管理工作表");
                }
                menus::show(&resp, |u| {
                    if menus::item(u, "新建工作表", "", true) {
                        add = true;
                    }
                    if menus::item(u, "重命名…", "", true) {
                        show_dialog = Some(Dialog {
                            index: i,
                            name: Some(sh.name.clone()),
                            focus: true,
                        });
                    }
                    if menus::item(u, "创建副本", "", true) {
                        task = Some((i, SheetAction::Duplicate(book.duplicate_name(i))));
                    }
                    if menus::item(u, "复制工作表名称", "", true) {
                        u.ctx().copy_text(sh.name.clone());
                    }
                    u.separator();
                    if visible.len() > 1 {
                        u.menu_button("移动工作表", |u| {
                            if menus::item(u, "移到最前", "", slot > 0) {
                                task = Some((i, SheetAction::Position(visible[0])));
                            }
                            if menus::item(u, "向左移动", "", slot > 0) {
                                task = Some((i, SheetAction::Position(visible[slot - 1])));
                            }
                            if menus::item(u, "向右移动", "", slot + 1 < visible.len()) {
                                task = Some((i, SheetAction::Position(visible[slot + 1])));
                            }
                            if menus::item(u, "移到最后", "", slot + 1 < visible.len()) {
                                task = Some((i, SheetAction::Position(visible[visible.len() - 1])));
                            }
                        });
                    }
                    if menus::item(u, "隐藏工作表", "", visible.len() > 1) {
                        task = Some((i, SheetAction::Hide));
                    }
                    if book.sheets.iter().any(Sheet::can_unhide) {
                        u.menu_button("取消隐藏", |u| {
                            for (j, other) in book
                                .sheets
                                .iter()
                                .enumerate()
                                .filter(|(_, s)| s.can_unhide())
                            {
                                if menus::item(u, &other.name, "", true) {
                                    task = Some((j, SheetAction::Show));
                                }
                            }
                        });
                    }
                    if menus::item(u, "删除工作表…", "", visible.len() > 1) {
                        show_dialog = Some(Dialog {
                            index: i,
                            name: None,
                            focus: false,
                        });
                    }
                    u.separator();
                    if menus::item(
                        u,
                        if current && v.grid.projected() {
                            "导出筛选结果 XLSX…"
                        } else {
                            "导出此表 XLSX…"
                        },
                        "",
                        true,
                    ) {
                        next = Some(i);
                        *cmd = Command::ExportValues { selection: false };
                    }
                    if menus::item(
                        u,
                        if current && v.grid.projected() {
                            "导出筛选结果 CSV…"
                        } else {
                            "导出此表 CSV…"
                        },
                        "",
                        true,
                    ) {
                        next = Some(i);
                        *cmd = Command::ExportCsv;
                    }
                });
            }
            if let Some((slot, p, released)) = drag {
                let boundary = places.partition_point(|rect| rect.center().x < p.x);
                let dest = if boundary > slot {
                    boundary - 1
                } else {
                    boundary
                };
                if slot != dest {
                    let x = places
                        .get(boundary)
                        .map_or_else(|| places[places.len() - 1].right(), |p| p.left());
                    u.painter().rect_filled(
                        Rect::from_min_size(
                            pos2(x - 1., strip.top() + 4.),
                            vec2(2., strip.height() - 8.),
                        ),
                        1,
                        GREEN,
                    );
                    if released {
                        task = Some((visible[slot], SheetAction::Position(visible[dest])));
                    }
                }
                if !released {
                    u.ctx().set_cursor_icon(Cursor::Grabbing);
                    let elapsed = previous
                        .and_then(|old| old.time)
                        .zip(now)
                        .map_or(1. / 60., |(then, now)| (now - then) as f32);
                    pan(u, strip, &places, p.x, elapsed);
                }
            }
        });
    });
    if (add || next.is_some_and(|i| i != v.index) || show_dialog.is_some() || task.is_some())
        && !validation::before_switch(v, book)
    {
        ui.ctx().request_repaint();
        return;
    }
    if add {
        if let Err(e) = book.check_add_sheet() {
            v.message(e.to_string());
            return;
        }
        next = Some(book.add_sheet());
        v.edit();
    }
    if let Some(i) = next
        && i != v.index
    {
        ui.memory_mut(|m| m.stop_text_input());
        v.sheet_places.insert(v.index, v.grid.physical(v.grid.at));
        v.goto(i);
        v.find.pause();
        v.find.stale = true;
        v.grid = Default::default();
        if let Some(&at) = v.sheet_places.get(&i) {
            v.grid.select(at);
        }
        ui.ctx().request_repaint();
    }
    if let Some(dialog) = show_dialog {
        ui.memory_mut(|m| m.stop_text_input());
        v.grid.sheet_dialog = Some(dialog);
        ui.ctx().request_repaint();
    } else if let Some((i, op)) = task {
        ui.memory_mut(|m| m.stop_text_input());
        if let Err(e) = prepare::sheet_action(v, book, i, op) {
            v.message(e.to_string())
        }
        ui.ctx().request_repaint();
    }
}
