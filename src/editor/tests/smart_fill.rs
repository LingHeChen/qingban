use super::*;

fn book(s: &str) -> Harness {
    let mut h = Harness::new();
    h.activate("new.xlsx");
    h.frame(vec![Event::Paste(s.into())]);
    h.idle();
    h
}
fn handle(h: &mut Harness, selection: &str) -> Location {
    let i = h.app.current.unwrap();
    let grid = &mut h.app.tabs[i].view.grid;
    if grid.projected() {
        // The address box clears filters. Select a visible cell instead.
        grid.select(qingban::office::sheet::parse_address(selection).unwrap());
    } else {
        grid.select_addresses(selection).unwrap();
    }
    h.idle();
    h.rendered()
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Primitive::Quad { rect, fill, .. }
                if *fill == GREEN
                    && rect.size() == Delta::splat(6.)
                    && s.clip_rect.contains(rect.center()) =>
            {
                Some(rect.center())
            }
            _ => None,
        })
        .expect("missing fill handle")
}
fn drag(h: &mut Harness, from: &str, to: &str, cancel: bool) {
    let end = handle(h, to) - vec2(6., 6.);
    let start = handle(h, from);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    h.frame(vec![Event::PointerMoved(start)]);
    h.frame(vec![button(start, true)]);
    h.frame(vec![Event::PointerMoved(end)]);
    if cancel {
        h.key(Key::Escape, Modifiers::NONE);
    }
    h.frame(vec![button(end, false)]);
    h.idle();
}
#[test]
fn drag_cancel_undo_and_mixed_references() {
    let mut h = book("编号\t金额\t计算\nGD008\t0.5\t=B2*$B$2\nGD009\t1\t=B3*$B$2");
    drag(&mut h, "A2:C3", "C5", true);
    assert_eq!(h.sheet().input((4, 0)), "");
    drag(&mut h, "A2:C3", "C5", false);
    assert_eq!(h.sheet().literal_text((4, 0)), "GD011");
    assert_eq!(h.sheet().input((4, 1)), "2");
    assert_eq!(h.sheet().input((4, 2)), "=B5*$B$2");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((3, 0)), "");
    assert_eq!(h.sheet().input((4, 2)), "");
}
#[test]
fn double_click_stops_at_existing_content_and_gaps() {
    let mut h = book("行\t序号\t日期\na\t1\t2024-02-28\nb\t2\nc\nd\t99\ne\n\nf");
    let pos = handle(&mut h, "B2:B3");
    for _ in 0..2 {
        h.press(pos, PointerButton::Primary);
    }
    assert_eq!(h.sheet().input((3, 1)), "3");
    assert_eq!(h.sheet().input((4, 1)), "99");
    assert_eq!(h.sheet().input((5, 1)), "");
    let pos = handle(&mut h, "C2");
    for _ in 0..2 {
        h.press(pos, PointerButton::Primary);
    }
    assert_eq!(h.sheet().input((2, 2)), "2024-02-29");
    assert_eq!(h.sheet().input((4, 2)), "2024-03-02");
    assert_eq!(h.sheet().input((5, 2)), "");
}
#[test]
fn double_click_large_series_and_undo() {
    let mut h = book("项目\t序号\n甲\t1\n乙\t2");
    let i = h.app.current.unwrap();
    let Body::Sheet(b) = &mut h.app.tabs[i].body else {
        panic!()
    };
    for r in 3..=62_822 {
        b.sheets[0].set((r, 0), "明细".into());
    }
    let p = handle(&mut h, "B2:B3");
    let start = std::time::Instant::now();
    for _ in 0..2 {
        h.press(p, PointerButton::Primary);
    }
    eprintln!("62,820 cells: {:?}", start.elapsed());
    assert_eq!(h.sheet().input((62_822, 1)), "62822");
    assert_eq!(h.sheet().input((62_823, 1)), "");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((62_822, 1)), "");
    assert_eq!(h.sheet().input((3, 1)), "");
    assert_eq!(h.sheet().input((2, 1)), "2");
}
#[test]
fn invalid_reference_aborts_other_columns_too() {
    let mut h = book("标题\t计算\n保留\t原值\n10\t=A1");
    drag(&mut h, "A3:B3", "B2", false);
    assert_eq!(h.sheet().input((1, 0)), "保留");
    assert_eq!(h.sheet().input((1, 1)), "原值");
}
#[test]
fn reverse_and_horizontal() {
    let mut h = book("项目\t编号\n甲\n乙\n丙\t10\t20\n丁\t8");
    drag(&mut h, "B4:C4", "E4", false);
    assert_eq!(h.sheet().input((3, 4)), "40");
    drag(&mut h, "B4:C4", "A4", false);
    assert_eq!(h.sheet().input((3, 0)), "0");
    drag(&mut h, "B4:B5", "B2", false);
    assert_eq!(h.sheet().input((1, 1)), "14");
}
#[test]
fn filter_skips_hidden_rows_and_preserves_header() {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Csv));
    h.click_label("筛选");
    h.click_column_filter(6);
    h.wait_painted("(4, 57.1%)");
    h.click_label("已核对");
    h.click_label("确定");
    h.wait_for(|tab| tab.view.grid.projected());
    assert_eq!(&**h.tab().view.grid.rows().unwrap(), &[0, 2, 4, 6]);
    let header = h.sheet().input((0, 0)).into_owned();
    drag(&mut h, "A2", "A1", false);
    assert_eq!(h.sheet().input((0, 0)), header);
    drag(&mut h, "A2", "A4", false);
    assert_eq!(h.sheet().input((6, 0)), "000002");
    assert_eq!(h.sheet().input((5, 0)), "000005");
}
