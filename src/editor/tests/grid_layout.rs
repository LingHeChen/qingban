use super::*;

#[test]
fn grid_layout_drag_auto_height_and_hide_unhide_roundtrip() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Sheet));
    h.frame(vec![Event::Paste(
        "首行\t数值\n第二行\t1234\n第三行\t3456".into(),
    )]);
    h.idle();
    let marker = |h: &mut Harness, label: &str| h.painted(label, Rect::EVERYTHING).unwrap().y;
    let next = marker(&mut h, "第二行");
    let band = Rect::from_min_max(pos2(0., 115.), pos2(48., 475.));
    let one = h.painted("1", band).unwrap().y;
    let two = h.painted("2", band).unwrap().y;
    let a = pos2(24., (one + two) * 0.5);
    let b = a + vec2(0., 33.);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.frame(vec![Event::PointerMoved(a)]);
    h.frame(vec![button(a, true)]);
    h.frame(vec![Event::PointerMoved(b)]);
    assert!(h.sheet().custom_row_height(0).is_none());
    h.key(Key::Escape, Modifiers::NONE);
    h.frame(vec![button(b, false)]);
    assert!(h.sheet().custom_row_height(0).is_none());
    h.frame(vec![Event::PointerMoved(a)]);
    h.frame(vec![button(a, true)]);
    h.frame(vec![Event::PointerMoved(b)]);
    h.frame(vec![button(b, false)]);
    h.idle();
    assert!(h.sheet().custom_row_height(0).is_some_and(|pt| pt > 32.));
    assert!(marker(&mut h, "第二行") > next + 25.);
    h.key(Key::Z, Modifiers::COMMAND);
    assert!((marker(&mut h, "第二行") - next).abs() < 1.);
    h.click_label("第二行");
    for cmd in ["数据", "行列设置", "隐藏行"] {
        h.click_label(cmd);
    }
    assert!(h.sheet().row_hidden(1));
    assert!(h.painted("第二行", Rect::EVERYTHING).is_none());
    right_cell(&mut h, "第三行");
    for cmd in ["行列设置", "取消隐藏行"] {
        h.click_label(cmd);
    }
    assert!(!h.sheet().row_hidden(1));
    h.click_label("1234");
    for cmd in ["数据", "行列设置", "隐藏列"] {
        h.click_label(cmd);
    }
    assert!(h.sheet().column_hidden(1));
    h.click_label("第二行");
    for cmd in ["数据", "行列设置", "取消隐藏列"] {
        h.click_label(cmd);
    }
    assert_eq!(h.sheet().input((1, 1)), "1234");
    assert!(h.painted("1234", Rect::EVERYTHING).is_some());
}

#[test]
fn grid_layout_merge_and_split_is_undoable_and_keeps_other_content() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Sheet));
    h.text("标题");
    h.key(Key::Enter, Modifiers::NONE);
    let i = h.app.current.unwrap();
    h.app.tabs[i].view.grid.select_addresses("A1:C2").unwrap();
    h.idle();
    right_cell(&mut h, "标题");
    h.click_label("合并");
    h.click_label("合并后居中");
    assert_eq!(h.sheet().merged_bounds((1, 2)), ((0, 0), (1, 2)));
    assert_eq!(h.sheet().input((0, 0)), "标题");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().merged_bounds((1, 2)), ((1, 2), (1, 2)));
    h.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    right_cell(&mut h, "标题");
    h.click_label("合并");
    h.click_label("取消合并");
    assert_eq!(h.sheet().merged_bounds((1, 2)), ((1, 2), (1, 2)));
    assert_eq!(h.sheet().input((0, 0)), "标题");
}

fn right_cell(h: &mut Harness, label: &str) {
    // Also displayed in the formula bar when selected.
    let area = Rect::from_min_max(pos2(50., 154.), pos2(1100., 700.));
    let cell = h.painted(label, area).unwrap();
    h.press(cell, PointerButton::Secondary);
}

#[test]
fn worksheet_tabs_drag_rename_copy_hide_restore_and_undo() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Sheet));
    h.frame(vec![Event::Paste("编号\t总额\n00023\t365".into())]);
    h.idle();
    let tab = |h: &mut Harness, name: &str| {
        h.painted(name, Rect::from_min_max(pos2(49., 700.), pos2(1090., 741.)))
            .unwrap()
    };
    let done = |h: &mut Harness| h.wait_for(|t| !t.view.grid.preparing());
    let first = h.sheet().name.clone();
    let p = tab(&mut h, &first);
    h.press(p, PointerButton::Secondary);
    h.click_label("重命名…");
    h.key(Key::A, Modifiers::COMMAND);
    h.text("季度汇总");
    h.click_label("确定");
    done(&mut h);
    assert_eq!(h.sheet().name, "季度汇总");
    let a = tab(&mut h, "季度汇总");
    h.press(a, PointerButton::Secondary);
    h.click_label("创建副本");
    done(&mut h);
    assert_eq!(h.sheet().name, "季度汇总 (2)");
    assert_eq!(h.sheet().input((1, 1)), "365");
    let from = tab(&mut h, "季度汇总 (2)");
    let to = tab(&mut h, "季度汇总") - vec2(28., 0.);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.frame(vec![Event::PointerMoved(from), button(from, true)]);
    h.frame(vec![Event::PointerMoved(to)]);
    h.frame(vec![button(to, false)]);
    done(&mut h);
    assert_eq!(h.tab().view.index, 0);
    assert_eq!(h.sheet().name, "季度汇总 (2)");
    let p = tab(&mut h, "季度汇总 (2)");
    h.press(p, PointerButton::Secondary);
    h.click_label("隐藏工作表");
    done(&mut h);
    assert_eq!(h.sheet().name, "季度汇总");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().name, "季度汇总 (2)");
    h.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    let p = tab(&mut h, "季度汇总");
    h.press(p, PointerButton::Secondary);
    h.click_label("取消隐藏");
    h.click_label("季度汇总 (2)");
    done(&mut h);
    assert_eq!(h.sheet().name, "季度汇总 (2)");
    h.key(Key::PageDown, Modifiers::COMMAND);
    assert_eq!(h.sheet().name, "季度汇总");
    let p = tab(&mut h, "季度汇总");
    h.press(p, PointerButton::Secondary);
    h.click_label("删除工作表…");
    h.key(Key::Escape, Modifiers::NONE);
    assert_eq!(h.sheet().name, "季度汇总");
    h.press(p, PointerButton::Secondary);
    h.click_label("删除工作表…");
    h.click_label("确认删除");
    done(&mut h);
    assert_eq!(h.sheet().name, "季度汇总 (2)");
    let Body::Sheet(back) = Body::read(Kind::Sheet, h.tab().body.bytes().unwrap()).unwrap() else {
        panic!()
    };
    assert_eq!(back.sheets.len(), 1);
    assert_eq!(back.sheets[0].input((1, 1)), "365");
}

#[test]
fn grid_function_completion_anchors_references_and_keeps_sheet_selection() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Sheet));
    h.text("=su");
    assert!(h.painted("SUM", Rect::EVERYTHING).is_some());
    h.key(Key::Tab, Modifiers::NONE);
    assert_eq!(h.sheet().input((0, 0)), "=SUM()");
    h.text("B4");
    h.key(Key::F4, Modifiers::NONE);
    assert_eq!(h.sheet().input((0, 0)), "=SUM($B$4)");
    h.key(Key::F4, Modifiers::NONE);
    assert_eq!(h.sheet().input((0, 0)), "=SUM(B$4)");
    h.text(")");
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.sheet().input((0, 0)), "=SUM(B$4)");
    assert_eq!(h.tab().view.grid.at, (1, 0));
    h.text("=ave");
    h.click_label("AVERAGE");
    assert_eq!(h.sheet().input((1, 0)), "=AVERAGE()");
    h.key(Key::Escape, Modifiers::NONE);
    assert_eq!(h.sheet().input((1, 0)), "");
}

#[test]
fn grid_function_picker_previews_cancels_applies_and_undoes() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Sheet));
    h.frame(vec![Event::Paste("结果\t金额\n原值\t10\n备注\t20".into())]);
    h.idle();
    h.click_label("原值");
    assert_eq!(h.tab().view.grid.at, (1, 0));
    h.key(Key::F3, Modifiers::SHIFT);
    h.text("求和");
    h.click_label("使用示例");
    let deadline = Instant::now() + Duration::from_secs(3);
    while h.painted("结果   30", Rect::EVERYTHING).is_none() {
        assert!(Instant::now() < deadline, "未显示试算结果");
        std::thread::sleep(Duration::from_millis(18));
    }
    assert_eq!(h.sheet().input((1, 0)), "原值");
    h.click_label("应用公式");
    h.idle();
    assert_eq!(h.sheet().input((1, 0)), "=SUM(B2:B20)");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((1, 0)), "原值");
    h.click_label("ƒx");
    h.text("AVERAGE");
    h.click_label("使用示例");
    h.key(Key::Escape, Modifiers::NONE);
    assert_eq!(h.sheet().input((1, 0)), "原值");
    assert!(!h.tab().view.grid.preparing());
}

#[test]
fn grid_function_trackpad_drags_refs_and_preserves_target() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Sheet));
    h.frame(vec![Event::Paste(
        "目标\t金额\t附加\n原文\t125\t175\n备注\t375\t435".into(),
    )]);
    h.idle();
    let band = Rect::from_min_max(pos2(50., 135.), pos2(1110., 500.));
    let first = h.painted("375", band).unwrap();
    let last = h.painted("125", band).unwrap();
    let extra = h.painted("175", band).unwrap();
    h.click_label("原文");
    h.text("=su");
    h.key(Key::Tab, Modifiers::NONE);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.frame(vec![Event::PointerMoved(first)]);
    h.frame(vec![button(first, true)]);
    h.frame(vec![Event::PointerMoved(last)]);
    h.frame(vec![button(last, false)]);
    h.idle();
    assert_eq!(h.tab().view.grid.at, (1, 0));
    assert_eq!(h.sheet().input((1, 0)), "=SUM(B2:B3)");
    h.text(",");
    h.press(extra, PointerButton::Primary);
    h.idle();
    assert_eq!(h.sheet().input((1, 0)), "=SUM(B2:B3,C2)");
    h.key(Key::F4, Modifiers::NONE);
    assert_eq!(h.sheet().input((1, 0)), "=SUM(B2:B3,$C$2)");
    h.key(Key::Escape, Modifiers::NONE);
    assert_eq!(h.sheet().input((1, 0)), "原文");
}

#[test]
fn grid_trackpad_handle_extends_series_cancels_and_fills_to_blank() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Sheet));
    h.frame(vec![Event::Paste(
        "甲\t1\n乙\t3\n丙\t\n丁\t\n戊\t88".into(),
    )]);
    h.idle();
    let handle = |h: &mut Harness| {
        h.rendered()
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Primitive::Quad { rect, fill, .. }
                    if *fill == GREEN && rect.size() == vec2(6., 6.) =>
                {
                    Some(rect.center())
                }
                _ => None,
            })
            .expect("填充柄")
    };
    let band = Rect::from_min_max(pos2(50., 145.), pos2(1000., 530.));
    let first = h.painted("1", band).unwrap();
    let fourth = h.painted("丁", band).unwrap();
    h.press(first, PointerButton::Primary);
    h.key(Key::ArrowDown, Modifiers::SHIFT);
    assert_eq!(h.tab().view.grid.region(), ((0, 1), (1, 1)));
    let start = handle(&mut h);
    let end = pos2(start.x - 20., fourth.y);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    for cancel in [true, false] {
        h.frame(vec![Event::PointerMoved(start)]);
        h.frame(vec![button(start, true)]);
        h.frame(vec![Event::PointerMoved(end)]);
        if cancel {
            h.key(Key::Escape, Modifiers::NONE);
        }
        h.frame(vec![button(end, false)]);
        h.idle();
        assert_eq!(h.sheet().input((3, 1)), if cancel { "" } else { "7" });
    }
    assert_eq!(h.tab().view.grid.region(), ((0, 1), (3, 1)));
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((2, 1)), "");
    h.press(first, PointerButton::Primary);
    h.key(Key::ArrowDown, Modifiers::SHIFT);
    let p = handle(&mut h);
    for _ in 0..2 {
        h.press(p, PointerButton::Primary);
    }
    assert_eq!(h.sheet().input((2, 1)), "5");
    assert_eq!(h.sheet().input((3, 1)), "7");
    assert_eq!(h.sheet().input((4, 1)), "88");
}

#[test]
fn grid_typography_brush_preserves_values_undo_and_roundtrip() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Sheet));
    h.frame(vec![Event::Paste("来源\t目标\n行二\t=v2+1".into())]);
    h.idle();
    let a = h
        .painted(
            "来源",
            Rect::from_min_max(pos2(50., 145.), pos2(1110., 501.)),
        )
        .unwrap();
    h.press(a, PointerButton::Primary);
    for key in [Key::I, Key::U, Key::B] {
        h.key(key, Modifiers::COMMAND);
    }
    let f = h.sheet().style((0, 0));
    assert!(f.italic && f.underline && f.bold, "{f:?}");
    h.click_label("格式");
    h.click_label("字体");
    h.click_label("宋体");
    h.click_label("格式");
    h.click_label("格式刷");
    h.click_label("目标");
    h.idle();
    let painted = h.sheet().style((0, 1));
    assert_eq!(h.sheet().input((0, 1)), "目标");
    assert!(painted.italic && painted.underline && painted.bold);
    assert!(painted.font.is_some());
    let Body::Sheet(back) = Body::read(Kind::Sheet, h.tab().body.bytes().unwrap()).unwrap() else {
        panic!()
    };
    assert_eq!(back.sheets[0].style((0, 1)), painted);
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(!h.sheet().style((0, 1)).italic);
    assert_eq!(h.sheet().input((0, 1)), "目标");
}

#[test]
fn grid_search_selection_preserves_other_cells_and_formula_values() {
    let mut h = Harness::new();
    h.size = vec2(930., 680.);
    h.run(Command::New(Kind::Sheet));
    h.frame(vec![Event::Paste(
        "aBc\tABC\t=1+1\nABC\tAbC extra\tABC".into(),
    )]);
    h.idle();
    let cell = h
        .painted("aBc", Rect::from_min_max(pos2(50., 140.), pos2(900., 550.)))
        .unwrap();
    h.press(cell, PointerButton::Primary);
    h.key(Key::ArrowDown, Modifiers::SHIFT);
    h.key(Key::ArrowRight, Modifiers::SHIFT);
    if cfg!(target_os = "macos") {
        h.key(
            Key::F,
            Modifiers {
                alt: true,
                ..Modifiers::COMMAND
            },
        );
    } else {
        h.key(Key::H, Modifiers::COMMAND);
    }
    h.idle();
    h.click_label("工作簿");
    h.click_label("当前选区");
    h.click_label("选区");
    h.click_label("单元格完整匹配");
    h.click_label("查找内容");
    h.text("abc");
    assert!(h.painted("1 / 3", Rect::EVERYTHING).is_some());
    h.click_label("替换为");
    h.text("=还原为文本");
    h.click_label("替换选区");
    h.wait_for(|t| !t.view.grid.preparing());
    for at in [(0, 0), (0, 1), (1, 0)] {
        assert_eq!(h.sheet().literal_text(at), "=还原为文本");
        assert!(!h.sheet().is_formula(at));
    }
    assert_eq!(h.sheet().input((1, 1)), "AbC extra");
    assert_eq!(h.sheet().input((1, 2)), "ABC");
    assert_eq!(h.sheet().input((0, 2)), "=1+1");
    h.key(Key::Escape, Modifiers::NONE);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((0, 0)), "aBc");
}

#[test]
fn grid_validation_native_list_trackpad_and_transactional_edit() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Sheet));
    h.idle();
    h.click_label("数据");
    h.click_label("数据验证与下拉列表…");
    h.idle();
    h.text(
        &(1..=32)
            .map(|i| format!("候选{i:02}"))
            .collect::<Vec<_>>()
            .join(","),
    );
    h.click_label("应用验证");
    h.idle();
    assert!(h.sheet().validation((0, 0)).is_some());
    let band = Rect::from_min_max(pos2(52., 104.), pos2(1024., 171.));
    let a = h.painted("A", band).unwrap();
    let b = h.painted("B", band).unwrap();
    let y = h
        .painted("1", Rect::from_min_max(pos2(0., 118.), pos2(48., 321.)))
        .unwrap()
        .y;
    h.click((a.x + b.x) * 0.5 - 13., y);
    h.idle();
    let item = h.painted("候选02", Rect::EVERYTHING).unwrap();
    h.frame(vec![
        Event::PointerMoved(item),
        Event::ScrollBegan,
        Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0., -280.),
            modifiers: Modifiers::NONE,
        },
    ]);
    h.frame(vec![Event::ScrollEnded]);
    h.idle();
    h.click_label("候选14");
    assert_eq!(h.sheet().input((0, 0)), "候选14");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((0, 0)), "");
    h.text("候");
    h.text("选21");
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.sheet().input((0, 0)), "候选21");
    h.click(a.x, y);
    h.text("无效");
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.sheet().input((0, 0)), "候选21");
    h.click(a.x, y);
    h.click_label("数据");
    h.click_label("数据验证与下拉列表…");
    h.idle();
    h.click_label("清除验证");
    assert!(h.sheet().validation((0, 0)).is_none());
    assert_eq!(h.sheet().input((0, 0)), "候选21");
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(h.sheet().validation((0, 0)).is_some());
    let pos = pos2(b.x, y);
    h.frame(vec![Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        h.frame(vec![Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::COMMAND,
        }]);
    }
    h.idle();
    h.press(pos, PointerButton::Secondary);
    h.click_label("数据验证与下拉列表…");
    h.idle();
    h.text("完成,待办");
    h.click_label("应用验证");
    assert_eq!(
        h.sheet().validation_options((0, 0)).unwrap(),
        ["完成", "待办"]
    );
    assert!(h.sheet().validation((0, 1)).is_some());
    assert_eq!(h.sheet().input((0, 0)), "候选21");
}

#[test]
fn grid_validation_pending_text_commits_before_switch_and_undo_cancels_only_draft() {
    use qingban::office::sheet::{Validation, ValidationKind};
    let mut h = Harness::new();
    h.run(Command::New(Kind::Sheet));
    let i = h.app.current.unwrap();
    let tab = &mut h.app.tabs[i];
    let Body::Sheet(b) = &mut tab.body else {
        panic!()
    };
    let next = b.add_sheet();
    let title = b.sheets[next].name.clone();
    let first = b.sheets[0].name.clone();
    b.sheets[0]
        .set_validation(
            &[((0, 0), (0, 0))],
            Some(Validation::new(ValidationKind::Whole(1., 20.))),
        )
        .unwrap();
    tab.view.edit();
    tab.record();
    h.idle();
    h.text("5");
    assert!(h.tab().view.grid.has_validation_draft());
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(!h.tab().view.grid.has_validation_draft());
    assert!(h.sheet().validation((0, 0)).is_some());
    assert_eq!(h.sheet().input((0, 0)), "");
    h.text("8");
    let switch = |h: &mut Harness, s: &str| {
        let p = h
            .painted(s, Rect::from_min_max(pos2(49., 700.), pos2(1090., 741.)))
            .unwrap();
        h.press(p, PointerButton::Primary);
    };
    switch(&mut h, &title);
    assert_eq!(h.sheet().name, title);
    switch(&mut h, &first);
    assert_eq!(h.sheet().input((0, 0)), "8");
    h.text("12");
    h.run(Command::Home);
    h.run(Command::Switch(i));
    assert_eq!(h.sheet().input((0, 0)), "12");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((0, 0)), "8");
}

#[test]
fn worksheet_tab_drag_edges_cancel_safely_and_preserve_hidden_order_on_undo() {
    use qingban::office::sheet::SheetAction;
    use std::sync::atomic::AtomicBool;

    let Body::Sheet(mut book) = Body::read(Kind::Sheet, Kind::Sheet.template().to_vec()).unwrap()
    else {
        unreachable!()
    };
    for _ in 0..15 {
        book.add_sheet();
    }
    let book = book
        .change_sheet(1, SheetAction::Hide, &AtomicBool::new(false))
        .unwrap();
    let mut h = Harness::new();
    h.size = vec2(900., 555.);
    h.app.add("多工作表.xlsx".into(), None, Body::Sheet(book));
    h.idle();
    let order = |h: &Harness| {
        let Body::Sheet(b) = &h.tab().body else {
            unreachable!()
        };
        b.sheets
            .iter()
            .map(|s| (s.name.clone(), s.hidden))
            .collect::<Vec<_>>()
    };
    let before = order(&h);
    assert!(before[1].1);
    let start = h.painted(&before[3].0, Rect::EVERYTHING).unwrap();
    let first = h.painted(&before[0].0, Rect::EVERYTHING).unwrap() - vec2(12., 0.);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    for (p, cancel) in [(first, true), (pos2(18., start.y), false)] {
        h.frame(vec![Event::PointerMoved(start), button(start, true)]);
        if cancel {
            h.frame(vec![Event::PointerMoved(p)]);
            h.key(Key::Escape, Modifiers::NONE);
            h.frame(vec![button(first, false)]);
        } else {
            // A trackpad move outside and release back inside can be batched.
            h.frame(vec![Event::PointerMoved(p), button(first, false)]);
        }
        h.idle();
        assert!(!h.tab().view.grid.preparing() && !h.tab().dirty());
    }
    // Use the host's time, including an extra pass at the same timestamp.
    let frame = |h: &mut Harness, time: f64, focused: bool, events| {
        let raw = FrameInput {
            screen_rect: Some(Rect::from_min_size(Location::ZERO, h.size)),
            focused,
            time: Some(time),
            events,
            ..Default::default()
        };
        let scene = h.ctx.run(raw, |ctx| h.app.draw(ctx));
        scene
            .shapes
            .iter()
            .find_map(|d| match &d.shape {
                Primitive::Text(t) if t.paragraph.text() == before[3].0 => Some(t.origin.x),
                _ => None,
            })
            .unwrap()
    };
    let edge = pos2(h.size.x - 4., start.y);
    frame(
        &mut h,
        1.,
        true,
        vec![Event::PointerMoved(start), button(start, true)],
    );
    let now = 1. + 1. / 120.;
    let x = frame(&mut h, now, true, vec![Event::PointerMoved(edge)]);
    let next = frame(&mut h, now, true, vec![]);
    assert!((x - next - 4.).abs() < 0.1, "{x} -> {next}");
    assert_eq!(next, frame(&mut h, now, true, vec![]));
    assert_eq!(next, frame(&mut h, now + 0.05, false, vec![]));
    frame(&mut h, now + 0.1, true, vec![button(edge, false)]);
    h.idle();
    assert!(!h.tab().view.grid.preparing() && !h.tab().dirty());
    h.frame(vec![Event::PointerMoved(start), button(start, true)]);
    h.frame(vec![Event::PointerMoved(first), button(first, false)]);
    h.wait_for(|t| !t.view.grid.preparing());
    let mut moved = before.clone();
    let source = moved.remove(3);
    moved.insert(0, source);
    assert_eq!(order(&h), moved);
    assert_eq!(h.sheet().name, before[3].0);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(order(&h), before);
}

#[test]
fn grid_multi_column_sort_changes_priority_and_clears_without_losing_filter_or_original_rows() {
    let mut h = Harness::new();
    h.size = vec2(830., 555.);
    h.run(Command::New(Kind::Sheet));
    h.frame(vec![Event::Paste("部门\t金额\t编号\t状态\nB\t3\tK1\t有效\nA\t20\tK2\t有效\nA\t1\tK3\t有效\nA\t10\tK4\t有效\nB\t\tK5\t有效\nB\t30\tK6\t作废".into())]);
    h.idle();
    let revision = h.tab().serial;
    let expect = |h: &mut Harness, expected: &[usize]| {
        let start = Instant::now();
        while !h
            .tab()
            .view
            .grid
            .rows()
            .is_some_and(|r| r.as_slice() == expected)
        {
            assert!(
                start.elapsed() < Duration::from_secs(3),
                "expected {expected:?}, got {:?}",
                h.tab().view.grid.rows()
            );
            std::thread::sleep(Duration::from_millis(5));
            h.idle();
        }
    };
    right_cell(&mut h, "有效");
    h.click_label("按此值筛选");
    expect(&mut h, &[0, 1, 2, 3, 4, 5]);
    h.click_label("部门");
    h.click_label("数据");
    h.click_label("多列排序…");
    h.click_label("+ 添加列");
    let pt = h.painted("B  金额", Rect::EVERYTHING).unwrap();
    let second_row = Rect::from_min_max(pos2(550., pt.y - 10.), pos2(830., pt.y + 10.));
    let toggle = h.painted("升序", second_row).unwrap();
    h.click(toggle.x, toggle.y);
    h.click_label("应用");
    expect(&mut h, &[0, 2, 4, 3, 1, 5]);
    assert_eq!(h.tab().view.grid.physical((1, 2)), (2, 2));
    let bar = Rect::from_min_max(pos2(52., 123.), pos2(530., 162.));
    let at = h.painted("A", bar).unwrap();
    h.press(at, PointerButton::Secondary);
    h.click_label("多列排序…");
    let toggle = h.painted("降序", second_row).unwrap();
    h.click(toggle.x + 42., toggle.y); // Move the second key up.
    h.click_label("应用");
    expect(&mut h, &[0, 2, 4, 1, 3, 5]);
    h.click_label("数据");
    h.click_label("清除排序");
    expect(&mut h, &[0, 1, 2, 3, 4, 5]);
    assert_eq!(h.tab().serial, revision);
    assert_eq!(h.sheet().input((1, 2)), "K1");
    h.click_label("金额");
    h.click_label("数据");
    h.click_label("当前列降序");
    expect(&mut h, &[0, 2, 4, 1, 3, 5]);
    h.click_label("K2");
    h.text("修改");
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.sheet().input((2, 2)), "修改");
    assert_eq!(h.sheet().input((1, 2)), "K1");
}
