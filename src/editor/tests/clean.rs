use super::*;

fn table() -> Harness {
    let mut h = Harness::new();
    h.size = vec2(830., 555.);
    let b=Body::read(Kind::Csv,"编号,城市,信息,备注\n001,上海,0012，茶,保留\n001,上海,0100，伞,重复\n001,苏州,0022，竹,另一地\n002,成都,乙::杯,保留\n".as_bytes().to_vec()).unwrap();
    h.app.add("订单.csv".into(), None, b);
    h.idle();
    h
}
fn command(h: &mut Harness, area: &str, tool: &str) {
    let i = h.app.current.unwrap();
    h.app.tabs[i].view.grid.select_addresses(area).unwrap();
    h.idle();
    h.click_label("数据");
    h.click_label(tool);
    assert!(h.app.blocked());
}
fn wait_text(h: &mut Harness, text: &str) {
    let start = Instant::now();
    loop {
        let frame = h.rendered();
        let labels: Vec<_> = frame
            .shapes
            .iter()
            .filter_map(|s| {
                if let Primitive::Text(t) = &s.shape
                    && s.clip_rect.contains(t.visual_bounding_rect().center())
                {
                    return Some(t.paragraph.text().to_owned());
                }
                None
            })
            .collect();
        if labels.iter().any(|s| s.contains(text)) {
            h.idle();
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "没有显示 {text}，画面上有 {labels:?}"
        );
        std::thread::sleep(Duration::from_millis(8));
    }
}
fn marked(h: &mut Harness) -> usize {
    h.rendered()
        .shapes
        .iter()
        .filter(|d| matches!(d.shape,Primitive::Quad{fill,..} if fill==rgb(0xffded8)))
        .count()
}

#[test]
fn fill_preview_changes_direction_and_the_whole_edit_can_be_undone() {
    let mut h = Harness::new();
    h.size = vec2(830., 552.);
    let doc = Body::read(
        Kind::Csv,
        "编号,城市\n001,上海\n002,\n003,\n004,杭州\n"
            .as_bytes()
            .to_vec(),
    )
    .unwrap();
    h.app.add("订单.csv".into(), None, doc);
    h.idle();
    command(&mut h, "B1:B5", "填充空白…");
    wait_text(&mut h, "将填充 2 个空白格");
    wait_text(&mut h, "B2 → B3");
    h.click_label("同下方");
    wait_text(&mut h, "B5 → B4");
    assert!(!h.tab().dirty());
    h.click_label("应用填充");
    assert_eq!(h.sheet().input((2, 1)), "杭州");
    assert_eq!(h.sheet().input((3, 1)), "杭州");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((2, 1)), "");
    assert!(!h.tab().dirty());
}

#[test]
fn preview_requires_overwrite_confirmation_and_undo_restores_all_fields() {
    let mut h = table();
    command(&mut h, "C1:C5", "数据分列…");
    wait_text(&mut h, "3 行可分列");
    h.click_label("应用分列");
    assert!(h.app.blocked());
    assert!(!h.tab().dirty());
    h.click_label("允许覆盖 3 个已有值（首个为 D2）");
    h.click_label("应用分列");
    assert!(!h.app.blocked());
    assert_eq!(h.sheet().input((1, 2)), "0012");
    assert_eq!(h.sheet().input((1, 3)), "茶");
    assert_eq!(h.sheet().input((4, 3)), "保留");
    assert_eq!(h.tab().serial, 1);
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(!h.tab().dirty());
    assert_eq!(h.sheet().input((1, 3)), "保留");
    assert_eq!(h.sheet().input((1, 2)), "0012，茶");
    h.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(h.sheet().input((1, 3)), "茶");
}

#[test]
fn custom_split_updates_live_resetting_previous_approval_and_cancel_discards_work() {
    let mut h = table();
    command(&mut h, "C1:C5", "数据分列…");
    wait_text(&mut h, "3 行可分列");
    h.click_label("允许覆盖 3 个已有值（首个为 D2）");
    h.click_label("自定义");
    h.frame(vec![Event::Paste("::".into())]);
    wait_text(&mut h, "1 行可分列");
    h.click_label("应用分列");
    assert!(!h.tab().dirty());
    h.click_label("追加到末列，保留原文");
    h.key(Key::Escape, Modifiers::NONE);
    assert!(!h.app.blocked());
    assert_eq!(h.tab().serial, 0);
    command(&mut h, "C1:C5", "数据分列…");
    h.click_label("追加到末列，保留原文");
    wait_text(&mut h, "写入 E 至 F 列");
    h.click_label("应用分列");
    assert_eq!(h.sheet().input((1, 2)), "0012，茶");
    assert_eq!(h.sheet().input((1, 4)), "0012");
    assert_eq!(h.sheet().input((1, 5)), "茶");
}
#[test]
fn composite_dedup_preview_last_row_and_undo_in_small_window() {
    let mut h = table();
    command(&mut h, "A1:B5", "数据去重…");
    wait_text(&mut h, "将删除 1 行");
    h.click_label("B · 城市");
    h.click_label("最后一条");
    wait_text(&mut h, "将删除 2 行");
    assert_eq!(h.sheet().extent(), (4, 3));
    h.click_label("删除重复行");
    assert_eq!(h.sheet().extent(), (2, 3));
    assert_eq!(h.sheet().input((1, 3)), "另一地");
    assert_eq!(h.tab().serial, 1);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().extent(), (4, 3));
    assert!(!h.tab().dirty());
    h.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(h.sheet().extent(), (2, 3));
}
#[test]
fn highlight_is_non_destructive_marks_first_reacts_to_edits_undo_and_clear() {
    let mut h = table();
    command(&mut h, "A2", "重复项高亮…");
    wait_text(&mut h, "高亮 3 处");
    h.click_label("应用高亮");
    assert!(!h.tab().dirty());
    assert_eq!(marked(&mut h), 3);
    assert_eq!(h.sheet().style((1, 0)).fill, None);
    for expected in [(2, 0), (3, 0), (1, 0)] {
        h.click_label("数据");
        h.click_label("下一个重复项");
        assert_eq!(h.tab().view.grid.at, expected);
        assert!(!h.tab().dirty());
    }
    h.frame(vec![Event::Paste("003".into())]);
    h.idle();
    h.wait_for(|tab| tab.view.status.contains("高亮 2 处"));
    assert_eq!(marked(&mut h), 2);
    h.key(Key::Z, Modifiers::COMMAND);
    h.wait_for(|tab| tab.view.status.contains("高亮 3 处"));
    assert_eq!(marked(&mut h), 3);
    h.click_label("数据");
    h.click_label("清除重复高亮");
    assert_eq!(marked(&mut h), 0);
    assert!(!h.tab().dirty());
}
#[test]
fn selecting_record_mode_highlights_every_selected_column_and_ignores_header() {
    let mut h = table();
    command(&mut h, "A1:B5", "重复项高亮…");
    h.click_label("相同记录");
    wait_text(&mut h, "高亮 2 处");
    h.click_label("应用高亮");
    assert_eq!(marked(&mut h), 4);
    assert!(!h.tab().dirty());
}
