use super::*;
fn sheet() -> Harness {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Sheet));
    h.idle();
    h
}
fn has(h: &mut Harness, s: &str) -> bool {
    h.painted(s, Rect::EVERYTHING).is_some()
}

fn preview(h: &mut Harness) -> Vec<String> {
    for _ in 0..9 {
        h.frame(vec![]);
    }
    let frame = FrameInput {
        time: Some(h.ctx.frame_id() as f64 / 60.),
        screen_rect: Some(Rect::from_min_size(Location::ZERO, h.size)),
        ..Default::default()
    };
    h.ctx
        .run(frame, |ctx| h.app.draw(ctx))
        .shapes
        .into_iter()
        .filter_map(|s| {
            let Primitive::Text(t) = s.shape else {
                return None;
            };
            let p = t.visual_bounding_rect().center();
            (p.y < 135. && p.x > h.size.x * 0.55 && s.clip_rect.contains(p))
                .then(|| t.paragraph.text().to_string())
        })
        .collect()
}

#[test]
fn assistant_large_decimal_preview_and_copied_metrics() {
    let mut h = sheet();
    h.text("=SUM(7825142,89.7)");
    assert!(preview(&mut h).iter().any(|s| s == "结果  7825231.7"));
    h.click_label("✓");
    assert_eq!(h.sheet().input((0, 0)), "=SUM(7825142,89.7)");
    h.app.tabs[0].view.grid.select_addresses("A1:A2").unwrap();
    h.idle();
    for id in ["status.sum", "status.avg"] {
        h.activate(id);
        assert_eq!(h.copied.as_deref(), Some("7825231.7"));
    }
}

#[test]
fn copy_uses_painted_result_instead_of_evaluating_formula_again() {
    let mut h = sheet();
    h.frame(vec![Event::Paste("=SUM(B1:B62823)\t12".into())]);
    h.wait_for(|t| t.view.grid.has_computed((0, 0)));
    // Distinguish a cache hit from a second evaluation, without timing assertions.
    h.app.tabs[0].view.grid.seed_result((0, 0), 123.45);
    h.frame(vec![Event::Copy]);
    assert_eq!(h.copied.as_deref(), Some("123.45"));
}

#[test]
fn copy_pending_sum_waits_for_result_and_cancels_on_edit() {
    for edit in [false, true] {
        let mut h = sheet();
        h.frame(vec![Event::Paste("=SUM(B1:B62823)\t12".into())]);
        h.frame(vec![Event::Copy]);
        assert!(h.copied.is_none());
        if edit {
            h.app.tabs[0].view.grid.select((1, 1));
            h.text("5");
        }
        h.wait_for(|t| t.view.grid.has_computed((0, 0)));
        h.idle();
        assert_eq!(h.copied.as_deref(), (!edit).then_some("12"));
    }
}

#[test]
fn copy_pending_range_in_background_preserves_tsv() {
    let mut h = sheet();
    h.frame(vec![Event::Paste("=SUM(B1:B62823)\t12".into())]);
    h.key(Key::ArrowRight, Modifiers::SHIFT);
    h.frame(vec![Event::Copy]);
    let start = std::time::Instant::now();
    while h.copied.is_none() {
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.idle();
    }
    assert_eq!(h.copied.as_deref(), Some("12\t12"));
}

#[test]
fn unrelated_edit_keeps_fragmented_and_conditional_sums() {
    let mut h = sheet();
    let parts = (0..90)
        .map(|i| format!("B{}:B{}", i * 70 + 1, i * 70 + 60))
        .collect::<Vec<_>>()
        .join(",");
    h.frame(vec![Event::Paste(format!(
        "=SUM({parts})\t12\t=SUMIF(B:B,12,D:D)\t5"
    ))]);
    h.app.tabs[0].view.grid.select((6400, 5));
    h.frame(vec![Event::Paste("1".into())]);
    h.app.tabs[0].view.grid.select((0, 0));
    h.wait_for(|t| t.view.grid.has_computed((0, 0)) && t.view.grid.has_computed((0, 2)));
    h.app.tabs[0].view.grid.select((1, 5));
    h.text("7");
    assert!(h.tab().view.grid.has_computed((0, 0)));
    assert!(h.tab().view.grid.has_computed((0, 2)));
    h.key(Key::Enter, Modifiers::default());
    h.app.tabs[0].view.grid.select((0, 3));
    h.text("9");
    assert!(h.tab().view.grid.has_computed((0, 0)));
    assert!(!h.tab().view.grid.has_computed((0, 2)));
    h.wait_for(|t| t.view.grid.has_computed((0, 2)));
}

#[test]
fn shift_command_down_selects_before_totals_and_refreshes_after_edits() {
    let mut h = sheet();
    let Body::Sheet(book) = &mut h.app.tabs[0].body else {
        unreachable!()
    };
    book.sheets[0].set((0, 0), "12".into());
    book.sheets[0].set((9999, 0), "9".into());
    h.app.tabs[0].view.grid.select((0, 0));
    let extend = Modifiers::COMMAND | Modifiers::SHIFT;
    h.frame(vec![Event::Key {
        key: Key::ArrowDown,
        pressed: true,
        modifiers: extend,
    }]);
    assert_eq!(h.tab().view.grid.region(), ((0, 0), (9999, 0)));
    let total = |t: &Tab| {
        t.view
            .grid
            .metrics
            .iter()
            .find(|m| m.key == "sum")
            .map(|m| m.value.clone())
    };
    assert_eq!(
        total(h.tab()),
        None,
        "must not scan all 10000 cells on key down"
    );
    h.frame(vec![Event::Key {
        key: Key::ArrowDown,
        pressed: false,
        modifiers: extend,
    }]);
    for _ in 0..150 {
        if total(h.tab()).is_some() {
            break;
        }
        h.frame(vec![]);
    }
    assert_eq!(total(h.tab()).as_deref(), Some("21"));
    h.app.tabs[0].view.grid.select((9999, 0));
    h.frame(vec![Event::Paste("10".into())]);
    h.key(Key::ArrowUp, extend);
    h.wait_for(|t| total(t).is_some());
    assert_eq!(total(h.tab()).as_deref(), Some("22"));
    h.app.tabs[0].view.grid.select((62822, 0));
    h.frame(vec![Event::Paste("5".into())]);
    h.app.tabs[0].view.grid.select((0, 0));
    h.key(Key::ArrowDown, extend);
    assert_eq!(h.tab().view.grid.region(), ((0, 0), (62822, 0)));
    assert_eq!(h.tab().view.grid.metrics[0].value, "62823");
}

#[test]
fn undo_redo_restores_large_sum_without_waiting_for_a_worker() {
    let mut h = sheet();
    h.frame(vec![Event::Paste("=SUM(B1:B62823)\t12\t=A1+1".into())]);
    h.wait_for(|t| t.view.grid.has_computed((0, 2)));
    let check = |h: &mut Harness, expected: &str| {
        assert!(h.tab().view.grid.has_computed((0, 0)));
        assert!(h.tab().view.grid.has_computed((0, 2)));
        h.app.tabs[0].view.grid.select((0, 2));
        h.copied = None;
        h.frame(vec![Event::Copy]);
        assert_eq!(h.copied.as_deref(), Some(expected));
    };
    let undo = Modifiers::COMMAND;
    let redo = Modifiers::COMMAND | Modifiers::SHIFT;
    let history = |h: &mut Harness, modifiers| {
        let requests = h.tab().view.grid.recalc_requests;
        h.key(Key::Z, modifiers);
        assert_eq!(
            h.tab().view.grid.recalc_requests,
            requests,
            "history triggered a fresh scan"
        );
    };
    h.app.tabs[0].view.grid.select((1, 3));
    h.frame(vec![Event::Paste("7".into())]);
    history(&mut h, undo);
    assert_eq!(h.sheet().input((1, 3)), "");
    check(&mut h, "13");
    history(&mut h, redo);
    assert_eq!(h.sheet().input((1, 3)), "7");
    check(&mut h, "13");
    h.app.tabs[0].view.grid.select((1, 1));
    h.frame(vec![Event::Paste("8".into())]);
    h.wait_for(|t| t.view.grid.has_computed((0, 2)));
    history(&mut h, undo);
    check(&mut h, "13");
    history(&mut h, redo);
    check(&mut h, "21");
    history(&mut h, undo);
    h.app.tabs[0].view.grid.select((1, 1));
    h.frame(vec![Event::Paste("4\n5".into())]);
    h.wait_for(|t| t.view.grid.has_computed((0, 2)));
    check(&mut h, "22");
    history(&mut h, undo);
    check(&mut h, "13");
    history(&mut h, redo);
    check(&mut h, "22");
}

#[test]
fn unrelated_edit_keeps_large_sum_and_updates_dependents() {
    let mut h = sheet();
    h.frame(vec![Event::Paste("=SUM(B1:B62823)\t12\t=A1+1".into())]);
    h.wait_for(|t| t.view.grid.has_computed((0, 0)));
    h.app.tabs[0].view.grid.select((1, 3));
    h.text("7");
    assert!(h.tab().view.grid.has_computed((0, 0)));
    h.key(Key::Enter, Modifiers::default());
    h.app.tabs[0].view.grid.select((1, 1));
    h.text("8");
    assert!(!h.tab().view.grid.has_computed((0, 0)));
    assert!(!h.tab().view.grid.has_computed((0, 2)));
    h.key(Key::Enter, Modifiers::default());
    h.wait_for(|t| t.view.grid.has_computed((0, 0)));
    h.wait_painted("21");
}

#[test]
fn assistant_background_preview_replaced() {
    let mut h = sheet();
    h.text("=SUM(B1:B50000)+7");
    for _ in 0..5 {
        h.idle();
    }
    h.wait_painted("结果  7");
    h.text("+3");
    for _ in 0..5 {
        h.idle();
    }
    h.wait_painted("结果  10");
    h.click_label("✕");
    assert_eq!(h.sheet().input((0, 0)), "");
    assert!(!has(&mut h, "结果  10"));
}

#[test]
fn assistant_preview_and_actions() {
    let mut h = sheet();
    h.frame(vec![Event::Paste("旧值\t45\t24".into())]);
    h.idle();
    h.click(105., 169.);
    h.text("=B1*C1");
    let labels = preview(&mut h);
    assert!(labels.iter().any(|s| s == "结果  1080"), "{labels:?}");
    assert!(
        labels.iter().any(|s| s == "B1 = 45    C1 = 24"),
        "{labels:?}"
    );
    h.text("+1");
    let labels = preview(&mut h);
    assert!(labels.iter().any(|s| s == "结果  1081"), "{labels:?}");
    h.click_label("✕");
    assert_eq!(h.sheet().input((0, 0)), "旧值");
    h.text("=SUM(B1:C1)");
    let labels = preview(&mut h);
    assert!(labels.iter().any(|s| s == "引用 2 个单元格"), "{labels:?}");
    h.click_label("✓");
    assert_eq!(h.sheet().input((0, 0)), "=SUM(B1:C1)");
    assert!(!has(&mut h, "✕"));
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((0, 0)), "旧值");
}

#[test]
fn assistant_function_menu_and_cancel() {
    let mut h = sheet();
    h.click_label("ƒx");
    assert!(has(&mut h, "SUM    求和"), "first popup");
    h.click_label("SUM    求和");
    assert_eq!(h.sheet().input((0, 0)), "=SUM()");
    h.text("1,2");
    assert_eq!(h.sheet().input((0, 0)), "=SUM(1,2)");
    h.click_label("✕");
    assert_eq!(h.sheet().input((0, 0)), "");
    h.text("=1+su");
    h.click_label("ƒx");
    assert!(has(&mut h, "SUM    求和"), "second popup");
    h.click_label("SUM    求和");
    h.text("3,4");
    assert_eq!(h.sheet().input((0, 0)), "=1+SUM(3,4)");
    h.click_label("✓");
    h.click_label("ƒx");
    h.click_label("MAX    最大值");
    assert_eq!(h.sheet().input((0, 0)), "=MAX(1+SUM(3,4))");
    h.click_label("✕");
    assert_eq!(h.sheet().input((0, 0)), "=1+SUM(3,4)");
}

#[test]
fn assistant_cancel_across_editors() {
    let mut h = sheet();
    h.text("=1");
    h.key(Key::Enter, Modifiers::NONE);
    h.key(Key::ArrowUp, Modifiers::NONE);
    h.text("=2");
    h.click(h.size.x - 22., 110.);
    h.text("+3");
    assert_eq!(h.sheet().input((0, 0)), "=2+3");
    h.click_label("✕");
    assert_eq!(h.sheet().input((0, 0)), "=1");
    h.click(230., 110.);
    h.key(Key::A, Modifiers::COMMAND);
    h.text("=1/0");
    assert!(preview(&mut h).iter().any(|s| s == "#DIV/0!"));
    h.click_label("✕");
    assert_eq!(h.sheet().input((0, 0)), "=1");
}
#[test]
fn assistant_formula_indicator_tracks_selection_and_editing() {
    fn badge(h: &mut Harness) -> Option<Ink> {
        let center = h.painted("ƒx", Rect::EVERYTHING).unwrap();
        h.rendered().shapes.iter().find_map(|s| match &s.shape {
            Primitive::Quad { rect, fill, .. }
                if rect.contains(center) && (*fill == GREEN || *fill == MINT) =>
            {
                Some(*fill)
            }
            _ => None,
        })
    }
    let mut h = sheet();
    assert_eq!(badge(&mut h), None);
    h.text("=B2*C2");
    assert_eq!(badge(&mut h), Some(GREEN));
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(badge(&mut h), None);
    h.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(badge(&mut h), Some(MINT));
    h.click(230., 110.);
    assert_eq!(badge(&mut h), Some(GREEN));
    h.key(Key::Escape, Modifiers::NONE);
    assert_eq!(badge(&mut h), Some(MINT));
    h.click(h.size.x - 22., 110.);
    assert_eq!(badge(&mut h), Some(GREEN));
    h.key(Key::Enter, Modifiers::COMMAND);
    assert_eq!(badge(&mut h), Some(MINT));
}
#[test]
fn assistant_matches_reference_colors() {
    let mut h = sheet();
    let formula = "=B1+C2";
    h.text(formula);
    h.idle();
    let shapes = h.rendered().shapes;
    for color in [rgb(0x2465ce), rgb(0xc25b09)] {
        assert!(
            shapes
                .iter()
                .any(|s| matches!(&s.shape,Primitive::Quad{fill,..} if *fill==color.fade(0.1)))
        );
    }
}
#[test]
fn assistant_filtered_pick_uses_sheet_coordinates() {
    let mut h = sheet();
    h.frame(vec![Event::Paste(
        "状态\t编号\n未核对\t11\n已核对\t12\n未核对\t13\n已核对\t14".into(),
    )]);
    h.idle();
    h.click_label("筛选");
    h.click_column_filter(0);
    h.wait_painted("(2, 50.0%)");
    h.click_label("未核对");
    h.click_label("确定");
    h.wait_for(|t| t.view.grid.projected());
    assert_eq!(&**h.tab().view.grid.rows().unwrap(), &[0, 2, 4]);
    h.click(360., 199.);
    h.text("=");
    h.click(236., 230.);
    assert_eq!(h.sheet().input((2, 2)), "=B5");
    assert_eq!(h.sheet().input((3, 2)), "");
    h.key(Key::Escape, Modifiers::NONE);
    h.text("=SUM");
    h.key(Key::Tab, Modifiers::NONE);
    drag_reference(&mut h, pos2(236., 230.), pos2(236., 199.));
    assert_eq!(h.sheet().input((2, 2)), "=SUM(B3:B5)");
    assert!(has(&mut h, "含未选行"));
    assert!(preview(&mut h).iter().any(|s| s == "结果  39"));
    h.click_label("仅可见行");
    assert_eq!(h.sheet().input((2, 2)), "=SUM(B3,B5)");
    assert!(!has(&mut h, "含未选行"));
    assert!(preview(&mut h).iter().any(|s| s == "结果  26"));
    h.click_label("✓");
    assert_eq!(h.sheet().input((2, 2)), "=SUM(B3,B5)");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((2, 2)), "");
}
#[test]
fn assistant_keyboard_and_escape() {
    let mut h = sheet();
    h.text("=su");
    assert!(has(&mut h, "SUMIF"));
    h.key(Key::ArrowDown, Modifiers::NONE);
    h.key(Key::Tab, Modifiers::NONE);
    assert_eq!(h.sheet().input((0, 0)), "=SUMIF()");
    h.text("B2:B3,\"x,y\",");
    assert_eq!(h.sheet().input((0, 0)), "=SUMIF(B2:B3,\"x,y\",)");
    assert!(has(&mut h, "[求和区域]"));
    h.key(Key::Escape, Modifiers::NONE);
    assert!(!has(&mut h, "[求和区域]"));
    assert_eq!(h.sheet().input((0, 0)), "=SUMIF(B2:B3,\"x,y\",)");
    h.key(Key::Escape, Modifiers::NONE);
    assert_eq!(h.sheet().input((0, 0)), "");
}
#[test]
fn assistant_manual_brackets_and_quoted_references() {
    let mut h = sheet();
    h.text("=SUM");
    h.text("(");
    assert_eq!(h.sheet().input((0, 0)), "=SUM()");
    h.text("IF");
    h.text("(");
    h.text("B1;2;3");
    h.text(")");
    h.text(")");
    assert_eq!(h.sheet().input((0, 0)), "=SUM(IF(B1;2;3))");
    h.key(Key::Enter, Modifiers::NONE);
    h.text("=\"A1");
    h.key(Key::F4, Modifiers::NONE);
    assert_eq!(h.sheet().input((1, 0)), "=\"A1");
    h.text("\"&'一月,明细'!B2");
    h.key(Key::F4, Modifiers::NONE);
    assert_eq!(h.sheet().input((1, 0)), "=\"A1\"&'一月,明细'!$B$2");
}
#[test]
fn assistant_chinese_mouse_completion_and_nesting() {
    let mut h = sheet();
    h.text("=IFERROR(查找");
    assert!(has(&mut h, "XLOOKUP"));
    h.click_label("VLOOKUP");
    assert_eq!(h.sheet().input((0, 0)), "=IFERROR(VLOOKUP()");
    h.text("B2,C2:D6,2,0");
    h.text(")");
    h.text(",");
    assert_eq!(h.sheet().input((0, 0)), "=IFERROR(VLOOKUP(B2,C2:D6,2,0),");
    assert!(has(&mut h, "出错时返回"));
}
#[test]
fn assistant_pick_and_lock() {
    for bar in [false, true] {
        let mut h = sheet();
        if bar {
            h.click(230., 110.);
        }
        h.text("=");
        h.click(236., 169.);
        assert_eq!(h.sheet().input((0, 0)), "=B1", "bar={bar}");
        for expected in ["=$B$1", "=B$1", "=$B1", "=B1"] {
            h.key(Key::F4, Modifiers::NONE);
            assert_eq!(h.sheet().input((0, 0)), expected);
        }
        h.text("*");
        h.click(360., 169.);
        assert_eq!(h.sheet().input((0, 0)), "=B1*C1");
        h.key(Key::Enter, Modifiers::NONE);
        assert_eq!(h.tab().view.grid.at, (1, 0));
        h.click(236., 169.);
        assert_eq!(h.tab().view.grid.at, (0, 1));
    }
}
fn drag_reference(h: &mut Harness, start: Location, end: Location) {
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    for e in [
        Event::PointerMoved(start),
        button(start, true),
        Event::PointerMoved(end),
        button(end, false),
    ] {
        h.frame(vec![e]);
    }
    h.idle();
}
#[test]
fn assistant_drag_range() {
    let mut h = sheet();
    h.text("=求和");
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.sheet().input((0, 0)), "=SUM()");
    drag_reference(&mut h, pos2(236., 169.), pos2(360., 230.));
    assert_eq!(h.sheet().input((0, 0)), "=SUM(B1:C3)");
    h.key(Key::F4, Modifiers::NONE);
    assert_eq!(h.sheet().input((0, 0)), "=SUM($B$1:$C$3)");
    h.key(Key::Enter, Modifiers::NONE);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((0, 0)), "");
}
#[test]
fn assistant_formula_bar_and_non_formula() {
    let mut h = sheet();
    h.click(230., 110.);
    h.text("=平均");
    assert!(has(&mut h, "AVERAGE"));
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.sheet().input((0, 0)), "=AVERAGE()");
    h.text("B1:B2");
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.sheet().input((0, 0)), "=AVERAGE(B1:B2)");
    h.text("su");
    assert!(!has(&mut h, "SUMIF"));
    h.key(Key::Tab, Modifiers::NONE);
    assert_eq!(h.tab().view.grid.at, (1, 1));
}
