use super::*;

fn open(h: &mut Harness) {
    let pos = h
        .painted(
            "粘贴起点",
            Rect::from_min_max(pos2(48., 157.), h.size.to_pos2()),
        )
        .unwrap();
    h.press(pos, PointerButton::Secondary);
    h.click_label("选择性粘贴…");
}

#[test]
fn paste_special_dialog_captures_one_copy_and_records_one_undo() {
    let mut h = Harness::new();
    h.activate("new.xlsx");
    h.frame(vec![Event::Paste(
        "10\t=A1*2\t3\n\t\t\t粘贴起点\n\t\t\t19\n\t\t\t20".into(),
    )]);
    h.app.tabs[0].view.grid.select_addresses("A1:C1").unwrap();
    h.frame(vec![Event::Copy]);
    open(&mut h);
    assert!(h.paste_requested);
    h.frame(vec![Event::PasteWithOptions {
        text: h.copied.clone().unwrap(),
        marker: h.copy_marker.clone(),
        values_only: false,
    }]);
    h.click_label("转置");
    h.click_label("仅公式");
    assert_eq!(h.sheet().input((2, 3)), "19");
    h.click_label("确认粘贴");
    h.wait_for(|t| !t.view.grid.preparing());
    assert_eq!(h.sheet().input((1, 3)), "粘贴起点");
    assert_eq!(h.sheet().input((2, 3)), "=C3*2");
    assert_eq!(h.sheet().input((3, 3)), "20");
    assert_eq!(h.tab().view.grid.region(), ((1, 3), (3, 3)));
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((2, 3)), "19");

    open(&mut h);
    h.frame(vec![Event::Paste("外部\t\t文本".into())]);
    assert!(h.painted("仅公式", Rect::EVERYTHING).is_none());
    h.click_label("跳过空白");
    h.click_label("转置");
    h.key(Key::Enter, Modifiers::NONE);
    h.wait_for(|t| !t.view.grid.preparing());
    assert_eq!(h.sheet().input((1, 3)), "外部");
    assert_eq!(h.sheet().input((2, 3)), "19");
    assert_eq!(h.sheet().input((3, 3)), "文本");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((1, 3)), "粘贴起点");
    assert_eq!(h.sheet().input((3, 3)), "20");
    open(&mut h);
    h.frame(vec![Event::Paste("取消".into())]);
    h.key(Key::Escape, Modifiers::NONE);
    assert!(!h.tab().view.grid.preparing());
    assert_eq!(h.sheet().input((1, 3)), "粘贴起点");
}
