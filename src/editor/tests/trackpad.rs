use super::*;

fn wheel(delta: Delta, modifiers: Modifiers) -> Event {
    Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta,
        modifiers,
    }
}

#[test]
fn trackpad_header_browses_other_tabs_without_switching_the_editor() {
    let mut h = Harness::new();
    h.size = vec2(855., 583.);
    for _ in 0..8 {
        h.run(Command::New(Kind::Sheet));
    }
    let current = h.app.current;
    let first = format!("tab.{}", h.app.tabs[0].id);
    let last = format!("tab.{}", h.tab().id);
    let (mut shell, initial) = h.shell();
    assert!(initial.find(&last).is_some() && initial.find(&first).is_none());
    shell.pan_tabs(-8).unwrap();
    let visible = shell.present(h.app.model(855, 583)).unwrap();
    assert!(visible.find(&last).is_none() && visible.find(&first).is_some());
    assert_eq!(h.app.current, current);
    let (cmd, arg) = shell.click(&first, "").unwrap();
    h.app.action(&h.ctx, &cmd, &arg);
    assert_eq!(h.app.current, Some(0));
    assert!(
        shell
            .present(h.app.model(855, 583))
            .unwrap()
            .find(&first)
            .is_some()
    );
}

#[test]
fn trackpad_reorder_keeps_document_identity_and_unsaved_text() {
    let mut h = Harness::new();
    for kind in [Kind::Sheet, Kind::Slides, Kind::Word] {
        h.run(Command::New(kind));
    }
    h.text("标签拖动前");
    let ids = |h: &Harness| h.app.tabs.iter().map(|t| t.id).collect::<Vec<_>>();
    let start = ids(&h);
    let active = h.tab().id;
    h.app
        .action(&h.ctx, "tab_move", &format!("{active},{}", start[0]));
    h.idle();
    assert_eq!(ids(&h), [active, start[0], start[1]]);
    assert!(h.tab().dirty());
    assert_eq!(h.tab().id, active);
    assert_eq!(h.word().lines[0].text, "标签拖动前");
    let (mut shell, _) = h.shell();
    shell.context("tab", start[1], 195., 20.).unwrap();
    let root = shell.present(h.app.model(1160, 774)).unwrap();
    assert!(root.find("context.tab_first").is_some());
    assert!(root.find("context.tab_last").is_none());
    let (cmd, arg) = shell.click("context.tab_first", "").unwrap();
    h.app.action(&h.ctx, &cmd, &arg);
    h.idle();
    assert_eq!(ids(&h), [start[1], active, start[0]]);
    assert_eq!(h.tab().id, active);
    h.app.action(&h.ctx, "tab_move", &format!("{active},999"));
    assert_eq!(ids(&h), [start[1], active, start[0]]);
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(h.word().lines[0].text.is_empty());
    h.run(Command::Home);
    h.app.action(&h.ctx, "tab_last", &active.to_string());
    assert_eq!(ids(&h), [start[1], start[0], active]);
    assert!(h.app.current.is_none());
}

#[test]
fn trackpad_drag_extends_past_the_viewport_and_stops_on_release() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Sheet));
    let start = pos2(105., 165.);
    let edge = pos2(1159., 735.);
    let press = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    h.frame(vec![Event::PointerMoved(start), press(start, true)]);
    h.frame(vec![Event::PointerMoved(edge)]);
    let first = h.tab().view.grid.at;
    for _ in 0..60 {
        h.frame(vec![]);
    }
    let last = h.tab().view.grid.at;
    assert!(
        last.0 > first.0 && last.1 > first.1,
        "{first:?} to {last:?}"
    );
    assert_eq!(h.tab().view.grid.region().0, (0, 0));
    h.frame(vec![press(edge, false)]);
    let selected = h.tab().view.grid.region();
    for _ in 0..8 {
        h.frame(vec![]);
    }
    assert_eq!(h.tab().view.grid.region(), selected);
    assert!(!h.tab().dirty());
}

#[test]
fn trackpad_header_drag_extends_rows_cols_and_captures_the_last_point() {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Csv));
    let band = Rect::from_min_max(pos2(0., 146.), pos2(48., 700.));
    let r2 = h.painted("2", band).unwrap();
    let r4 = h.painted("4", band).unwrap();
    let button = |pos, pressed, modifiers| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers,
    };
    h.frame(vec![
        Event::PointerMoved(r4),
        button(r4, true, Modifiers::NONE),
    ]);
    h.frame(vec![
        Event::PointerMoved(r2),
        button(r2, false, Modifiers::NONE),
    ]);
    h.idle();
    assert_eq!(h.tab().view.grid.region(), ((1, 0), (3, 7)));
    let source = h.sheet().input((4, 0)).into_owned();
    h.press(r2, PointerButton::Secondary);
    h.click_label("删除所选 3 行");
    h.wait_for(|t| !t.view.grid.preparing());
    assert_eq!(h.sheet().input((1, 0)), source);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((4, 0)), source);
    let b = h.painted("B", Rect::EVERYTHING).unwrap();
    let d = h.painted("D", Rect::EVERYTHING).unwrap();
    h.frame(vec![
        Event::PointerMoved(b),
        button(b, true, Modifiers::NONE),
    ]);
    h.frame(vec![Event::PointerMoved(d)]);
    h.frame(vec![button(d, false, Modifiers::NONE)]);
    h.idle();
    let last = h.sheet().extent().0;
    assert_eq!(h.tab().view.grid.region(), ((0, 1), (last, 3)));
    let shift = Modifiers {
        shift: true,
        ..Default::default()
    };
    let e = h.painted("E", Rect::EVERYTHING).unwrap();
    h.frame(vec![Event::PointerMoved(e), button(e, true, shift)]);
    h.frame(vec![button(e, false, shift)]);
    h.idle();
    assert_eq!(h.tab().view.grid.region(), ((0, 1), (last, 4)));
    assert!(!h.tab().dirty());
    h.press(d, PointerButton::Secondary);
    assert!(h.painted("在左侧插入 4 列", Rect::EVERYTHING).is_some());
    h.key(Key::Escape, Modifiers::NONE);
    h.click_label("数据");
    h.click_label("插入或删除行列");
    assert!(h.painted("删除当前行", Rect::EVERYTHING).is_none());
    h.click_label("在左侧插入 4 列");
    h.wait_for(|t| !t.view.grid.preparing());
    assert_eq!(h.sheet().input((0, 5)), "日期");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((0, 1)), "日期");
}

#[test]
fn trackpad_resize_selected_headers_commits_only_when_released() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Sheet));
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let band = Rect::from_min_max(pos2(55., 123.), pos2(609., 162.));
    let (a, b, c) = (
        h.painted("A", band).unwrap(),
        h.painted("B", band).unwrap(),
        h.painted("C", band).unwrap(),
    );
    h.frame(vec![Event::PointerMoved(c), button(c, true)]);
    h.frame(vec![Event::PointerMoved(a), button(a, false)]);
    h.idle();
    assert_eq!(
        h.tab().view.grid.region(),
        ((0, 0), (0, 2)),
        "{a:?} {b:?} {c:?}"
    );
    let grip = pos2((a.x + b.x) * 0.5 + 2., a.y);
    let old = h.sheet().column_width(0);
    h.frame(vec![Event::PointerMoved(grip)]);
    h.frame(vec![button(grip, true)]);
    h.frame(vec![Event::PointerMoved(grip + vec2(13., 1.))]);
    assert!(!h.tab().dirty());
    let end = grip + vec2(37., 1.);
    h.frame(vec![Event::PointerMoved(end), button(end, false)]);
    h.idle();
    assert_eq!(h.sheet().column_width(3), old);
    for col in 0..3 {
        assert_eq!(h.sheet().column_width(col), old + 37., "{col} {grip:?}");
    }
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(!h.tab().dirty());
    for col in 0..3 {
        assert_eq!(h.sheet().column_width(col), old);
    }
}

#[test]
fn trackpad_outline_moves_copies_and_confirms_overwrites_without_using_the_clipboard() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Sheet));
    h.frame(vec![Event::Paste("甲\t资料\n乙\t现有".into())]);
    h.wait_for(|t| !t.view.grid.preparing());
    let band = Rect::from_min_max(pos2(55., 123.), pos2(609., 162.));
    let col = |h: &mut Harness, name| h.painted(name, band).unwrap().x;
    let (a, b, c) = (col(&mut h, "A"), col(&mut h, "B"), col(&mut h, "C"));
    let row = Rect::from_min_max(pos2(0., 146.), pos2(48., 700.));
    let y = h.painted("1", row).unwrap().y;
    let grip = pos2(a, y + 14.);
    h.click(a, y);
    h.frame(vec![Event::Copy]);
    assert_eq!(h.copied.as_deref(), Some("甲"));
    let drag = |h: &mut Harness, x, modifiers, cancel| {
        let to = pos2(x, grip.y);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers,
        };
        h.frame(vec![Event::PointerMoved(grip), button(grip, true)]);
        h.frame(vec![Event::PointerMoved(to)]);
        if cancel {
            h.key(Key::Escape, Modifiers::NONE);
        }
        h.frame(vec![button(to, false)]);
        h.idle();
    };
    drag(&mut h, c, Modifiers::NONE, true);
    assert_eq!(h.sheet().input((0, 0)), "甲");
    assert_eq!(h.sheet().input((0, 2)), "");
    drag(&mut h, c, Modifiers::NONE, false);
    h.wait_for(|t| !t.view.grid.preparing());
    assert_eq!(h.tab().view.grid.region(), ((0, 2), (0, 2)));
    assert_eq!(h.sheet().input((0, 2)), "甲");
    assert_eq!(h.sheet().input((0, 0)), "");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((0, 0)), "甲");
    for accept in [false, true] {
        if h.tab().view.grid.region() != ((0, 0), (0, 0)) {
            h.click(a, y);
        }
        drag(&mut h, b, Modifiers::COMMAND, false);
        let start = Instant::now();
        while h.painted("确认覆盖", Rect::EVERYTHING).is_none() {
            assert!(
                start.elapsed() < Duration::from_secs(3),
                "missing overwrite dialog"
            );
            std::thread::sleep(Duration::from_millis(5));
            h.idle();
        }
        assert_eq!(h.sheet().input((0, 1)), "资料");
        if accept {
            h.click_label("确认覆盖");
            assert_eq!(h.sheet().input((0, 0)), "甲");
            assert_eq!(h.sheet().input((0, 1)), "甲");
            h.key(Key::Z, Modifiers::COMMAND);
        } else {
            h.key(Key::Escape, Modifiers::NONE);
            h.idle();
        }
        assert!(!h.tab().view.grid.preparing());
        assert_eq!(h.sheet().input((0, 1)), "资料");
        assert_eq!(h.sheet().input((1, 1)), "现有");
        assert_eq!(h.copied.as_deref(), Some("甲"));
    }
}

#[test]
fn trackpad_pick_filter_values_keeps_header_and_other_filters_on_search_and_cancel() {
    let mut h = Harness::new();
    h.size = vec2(840., 548.);
    h.run(Command::New(Kind::Sheet));
    h.frame(vec![Event::Paste(
        "地区\t状态\n华南\t已付\n华北\t已付\n华东\t未付\n华东\t已付\n\t未付".into(),
    )]);
    h.idle();
    let revision = h.tab().serial;
    let area = Rect::from_min_max(pos2(235., 52.), pos2(610., 525.));
    let pick = |h: &mut Harness, column, label| {
        let bar = Rect::from_min_max(pos2(52., 123.), pos2(530., 162.));
        let at = h.painted(column, bar).unwrap();
        h.press(at, PointerButton::Secondary);
        h.click_label("勾选筛选值…");
        let start = Instant::now();
        while h.painted(label, area).is_none() {
            assert!(
                start.elapsed() < Duration::from_secs(3),
                "missing choice {label}"
            );
            std::thread::sleep(Duration::from_millis(5));
            h.idle();
        }
    };
    let check = |h: &mut Harness, button, rows: &[usize]| {
        h.click_label(button);
        let start = Instant::now();
        while !h
            .tab()
            .view
            .grid
            .rows()
            .is_some_and(|m| m.as_slice() == rows)
        {
            assert!(
                start.elapsed() < Duration::from_secs(3),
                "expected {rows:?}, got {:?}",
                h.tab().view.grid.rows()
            );
            std::thread::sleep(Duration::from_millis(5));
            h.idle();
        }
        h.idle();
    };
    pick(&mut h, "A", "（空白）");
    h.text("华南");
    assert!(h.painted("华北", area).is_none());
    h.click_label("全选搜索结果");
    assert!(h.painted("已选 1 项", area).is_some());
    h.click_label("清除搜索");
    h.click_label("华东");
    check(&mut h, "应用筛选", &[0, 1, 3, 4]);
    pick(&mut h, "B", "已付");
    h.click_label("排除所选");
    h.click_label("未付");
    check(&mut h, "应用筛选", &[0, 1, 4]);
    // Applied filters have a separate tap target next to the column title.
    let bar = Rect::from_min_max(pos2(52., 123.), pos2(530., 162.));
    let at = h.painted("A", bar).unwrap();
    h.click(at.x + h.sheet().column_width(0) * 0.5 - 17., at.y);
    assert!(h.painted("已选 2 项", area).is_some());
    h.click_label("清空勾选");
    h.key(Key::Escape, Modifiers::NONE);
    assert_eq!(h.tab().view.grid.rows().unwrap().as_slice(), &[0, 1, 4]);
    pick(&mut h, "B", "未付");
    check(&mut h, "移除此条件", &[0, 1, 3, 4]);
    h.click_label("筛选");
    assert!(h.painted("华东、华南", Rect::EVERYTHING).is_some());
    assert_eq!(h.tab().serial, revision);
    assert_eq!(h.sheet().input((2, 0)), "华北");
}

#[test]
fn trackpad_scrolls_in_both_axes_and_zoom_holds_the_pointed_cell() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Sheet));
    let i = h.app.current.unwrap();
    let Body::Sheet(book) = &mut h.app.tabs[i].body else {
        panic!()
    };
    book.sheets[0].set((12, 6), "定位点".into());
    h.idle();
    let target = |h: &mut Harness| h.painted("定位点", Rect::EVERYTHING).unwrap();
    let initial = target(&mut h);
    let mut input = crate::app::input::Input::default();
    let pixels = |x, y| gpui::point(gpui::px(x), gpui::px(y));
    input.push_scroll(&gpui::ScrollWheelEvent {
        position: pixels(initial.x, initial.y),
        delta: gpui::ScrollDelta::Pixels(pixels(-143.5, -96.25)),
        touch_phase: gpui::TouchPhase::Started,
        modifiers: gpui::Modifiers::default(),
    });
    h.frame(input.events);
    h.idle();
    let anchor = target(&mut h);
    assert!((initial.x - anchor.x - 143.5).abs() < 1.);
    assert!((initial.y - anchor.y - 96.25).abs() < 1.);
    h.frame(vec![
        Event::PointerMoved(anchor),
        wheel(vec2(0., 84.), Modifiers::COMMAND),
    ]);
    h.idle();
    let zoomed = target(&mut h);
    assert!(h.tab().view.zoom > 1.2);
    assert!((anchor.x - zoomed.x).abs() < 3., "{anchor:?} {zoomed:?}");
    assert!((anchor.y - zoomed.y).abs() < 3., "{anchor:?} {zoomed:?}");
    assert!(!h.tab().dirty());
    h.frame(vec![wheel(vec2(0., -38.), Modifiers::SHIFT)]);
    let shifted = target(&mut h);
    assert!((zoomed.x - shifted.x - 38.).abs() < 1.);
    assert!((zoomed.y - shifted.y).abs() < 1.);
}

#[cfg(target_os = "macos")]
#[test]
fn trackpad_pinch_is_scoped_to_each_document_and_does_not_edit_it() {
    for kind in [Kind::Sheet, Kind::Word, Kind::Slides, Kind::Pdf] {
        let mut h = Harness::new();
        h.run(if kind == Kind::Pdf {
            Command::Example(kind)
        } else {
            Command::New(kind)
        });
        let zoom = h.tab().view.zoom;
        let fitted = h.tab().view.fit;
        let dirty = h.tab().dirty();
        let smart = Event::Magnify {
            delta: 0.,
            smart: true,
        };
        h.frame(vec![Event::PointerMoved(pos2(628., 383.)), smart.clone()]);
        h.idle();
        assert!((h.tab().view.zoom - zoom).abs() > 0.01, "{kind:?}");
        h.frame(vec![smart]);
        h.idle();
        assert_eq!(h.tab().view.fit, fitted, "{kind:?}");
        assert!((h.tab().view.zoom - zoom).abs() < 0.001, "{kind:?}");
        let pinch = Event::Magnify {
            delta: 0.2,
            smart: false,
        };
        h.frame(vec![Event::PointerMoved(pos2(125., 20.)), pinch.clone()]);
        assert_eq!(h.tab().view.zoom, zoom);
        h.frame(vec![Event::PointerMoved(pos2(627., 384.)), pinch]);
        h.idle();
        assert!((h.tab().view.zoom - zoom * 1.2).abs() < 0.01, "{kind:?}");
        assert!(!h.tab().view.fit);
        assert_eq!(h.tab().dirty(), dirty);
    }
}

#[test]
fn trackpad_frozen_rows_and_columns_hit_the_original_cells_after_panning() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Sheet));
    let i = h.app.current.unwrap();
    let Body::Sheet(book) = &mut h.app.tabs[i].body else {
        panic!()
    };
    book.sheets[0].set((15, 5), "滚动区目标".into());
    book.sheets[0].set((15, 0), "左侧目标".into());
    book.sheets[0].set((0, 5), "顶部目标".into());
    h.frame(vec![Event::Paste(
        "顶角\t日期\t表头\n账号\t金额\t姓名\n记录\t分析\t分界".into(),
    )]);
    h.idle();
    h.click_label("分界");
    h.click_label("数据");
    h.click_label("冻结窗格");
    h.click_label("冻结至 C3 左上方");
    assert_eq!(h.sheet().frozen_panes(), (2, 2));
    let pos = |h: &mut Harness, label: &str| h.painted(label, Rect::EVERYTHING).unwrap();
    let corner = pos(&mut h, "金额");
    h.frame(vec![
        Event::PointerMoved(pos2(623., 385.)),
        Event::ScrollBegan,
        wheel(vec2(-235., -270.), Modifiers::NONE),
    ]);
    h.idle();
    assert_eq!(corner, pos(&mut h, "金额"));
    assert!(h.painted("姓名", Rect::EVERYTHING).is_none());
    assert!(h.painted("分析", Rect::EVERYTHING).is_none());
    h.click(corner.x, corner.y);
    assert_eq!(h.tab().view.grid.at, (1, 1));
    for (label, at) in [
        ("左侧目标", (15, 0)),
        ("顶部目标", (0, 5)),
        ("滚动区目标", (15, 5)),
    ] {
        h.click_label(label);
        assert_eq!(h.tab().view.grid.at, at);
    }
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().frozen_panes(), (0, 0));
    h.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(h.sheet().frozen_panes(), (2, 2));
    h.click_label("数据");
    h.click_label("冻结窗格");
    h.click_label("取消冻结");
    assert_eq!(h.sheet().frozen_panes(), (0, 0));
}

#[test]
fn trackpad_markdown_code_keeps_the_reading_line_across_zoom() {
    let mut h = Harness::new();
    h.size = vec2(948., 672.);
    h.run(Command::New(Kind::Markdown));
    let code = (0..180)
        .map(|i| format!("row_{i:03}\n"))
        .collect::<String>();
    h.text(&format!("开头\n\n~~~text\n{code}~~~\n\n完成"));
    h.click_label("查看");
    assert_eq!(h.tab().view.md.mode, markdown::Mode::Preview);
    h.key(Key::Home, Modifiers::NONE);
    let cursor = pos2(479., 343.);
    h.frame(vec![
        Event::PointerMoved(cursor),
        wheel(vec2(0., -1900.), Modifiers::NONE),
    ]);
    h.idle();
    let line = |h: &mut Harness| {
        let doc = h.rendered();
        let (text, at) = doc
            .shapes
            .iter()
            .find_map(|s| {
                let Primitive::Text(t) = &s.shape else {
                    return None;
                };
                if !t.paragraph.text().contains("row_010") {
                    return None;
                }
                Some((
                    t.paragraph.text(),
                    t.paragraph.cursor_from_pos(cursor - t.origin).index,
                ))
            })
            .expect("代码段应在可见区域");
        text.chars().take(at).filter(|&c| c == '\n').count()
    };
    let old = line(&mut h);
    assert!(old > 50, "{old}");
    h.frame(vec![wheel(vec2(0., 126.), Modifiers::COMMAND)]);
    h.idle();
    let now = line(&mut h);
    assert!(h.tab().view.zoom > 1.3);
    assert!(old.abs_diff(now) <= 1, "{old} → {now}");
}

#[test]
fn trackpad_toolbar_and_arrows_reveal_the_same_commands_without_moving_cells() {
    let mut h = Harness::new();
    h.size = vec2(835., 595.);
    h.run(Command::New(Kind::Sheet));
    h.text("定位标记");
    h.key(Key::Enter, Modifiers::NONE);
    let cell = Rect::from_min_max(pos2(46., 140.), pos2(400., 408.));
    let target = h.painted("定位标记", cell).unwrap();
    let bar = Rect::from_min_max(pos2(193., 43.), pos2(762., 93.));
    assert!(h.painted("自动求和", bar).is_none());
    let p = pos2(460., 66.);
    h.frame(vec![
        Event::PointerMoved(p),
        wheel(vec2(-600., 0.), Modifiers::NONE),
    ]);
    h.idle();
    assert!(h.painted("自动求和", bar).is_some());
    assert!(h.painted("合并", bar).is_some());
    assert_eq!(h.painted("定位标记", cell).unwrap(), target);
    h.click(215., 66.);
    assert!(h.painted("筛选", bar).is_some());
    h.click(735., 66.);
    assert!(h.painted("自动求和", bar).is_some());
    h.size = vec2(1460., 770.);
    h.idle();
    assert!(h.painted("筛选", bar).is_some());
    assert!(h.painted("自动求和", Rect::EVERYTHING).is_some());
}
