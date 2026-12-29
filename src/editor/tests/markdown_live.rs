use super::*;
use markdown::Mode;

fn position(h: &mut Harness, s: &str, index: usize) -> Location {
    h.rendered()
        .shapes
        .iter()
        .find_map(|p| {
            let Primitive::Text(t) = &p.shape else {
                return None;
            };
            if t.paragraph.text() != s {
                return None;
            }
            let at = t.paragraph.pos_from_cursor(TextOffset::new(index));
            let pos = t.origin + at.center().to_vec2();
            p.clip_rect.contains(pos).then_some(pos)
        })
        .unwrap_or_else(|| panic!("未渲染 {s}"))
}

#[test]
fn double_click_and_view_toggle_keep_the_caret_and_original_bytes() {
    let mut h = Harness::new();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("笔记.md");
    let raw = "\u{feff}# 计划\r\n\r\n准备 **航海图** 和 [资料](资料.md)。\r\n";
    std::fs::write(&path, raw).unwrap();
    h.run(Command::Path(path.clone()));
    assert_eq!(h.tab().view.md.mode, Mode::Live);
    h.click_label("查看");
    assert_eq!(h.tab().view.md.mode, Mode::Preview);
    let pos = position(&mut h, "准备 航海图 和 资料。", 4);
    h.frame(vec![Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        let mut events = vec![Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }];
        if pressed {
            events.push(Event::ClickCount(2));
        }
        h.frame(events);
    }
    h.idle();
    assert_eq!(h.tab().view.md.mode, Mode::Live);
    assert!(
        h.painted("准备 **航海图** 和 资料。", Rect::EVERYTHING)
            .is_some()
    );
    for mode in [Mode::Preview, Mode::Live] {
        h.key(Key::V, Modifiers::COMMAND | Modifiers::SHIFT);
        assert_eq!(h.tab().view.md.mode, mode);
        for removed in ["源码", "分栏"] {
            assert!(h.painted(removed, Rect::EVERYTHING).is_none());
        }
        assert!(!h.tab().dirty());
    }
    h.text("行");
    assert!(h.md().text.contains("**航行海图**"), "{}", h.md().text);
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(!h.tab().dirty());
    h.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    h.key(Key::S, Modifiers::COMMAND);
    assert_eq!(
        std::fs::read_to_string(path).unwrap(),
        raw.replace("航海", "航行海")
    );
}

#[test]
fn editing_preserves_the_table_and_checkbox_actions_are_undoable() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Markdown));
    assert_eq!(h.tab().view.md.mode, Mode::Live);
    h.text("- [ ] 准备出发\n\n| 地点 | 人数 |\n| --- | ---: |\n| 码头 | 3 |\n\n结束");
    let point = position(&mut h, "码头", 1);
    h.click(point.x, point.y);
    assert!(h.painted("3", Rect::EVERYTHING).is_some());
    h.key(Key::Tab, Modifiers::NONE);
    h.text("10");
    assert!(h.md().text.contains("| 码头 | 10 |"), "{}", h.md().text);
    h.key(Key::Tab, Modifiers::NONE);
    h.text("灯塔");
    h.key(Key::Tab, Modifiers::NONE);
    h.text("2");
    assert!(
        h.md().text.ends_with("| 灯塔 | 2 |\n\n结束"),
        "{}",
        h.md().text
    );
    let point = position(&mut h, "准备出发", 0);
    h.click(point.x - 15., point.y);
    assert!(h.md().text.starts_with("- [x] 准备出发"), "{}", h.md().text);
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(h.md().text.starts_with("- [ ] 准备出发"));
    assert!(h.md().text.ends_with("| 灯塔 | 2 |\n\n结束"));
    let count = position(&mut h, "10", 1);
    h.click(count.x, count.y);
    h.key(Key::Enter, Modifiers::NONE);
    h.text("6");
    assert!(h.md().text.ends_with("| 灯塔 | 6 |\n\n结束"));
    h.key(Key::ArrowUp, Modifiers::NONE);
    h.key(Key::End, Modifiers::NONE);
    h.text("5");
    assert!(h.md().text.contains("| 码头 | 105 |"));
}

#[test]
fn table_toolbar_focuses_new_cells_and_preserves_alignment() {
    use qingban::{
        Align,
        markdown::{BlockKind, parse},
    };
    let mut h = Harness::new();
    h.run(Command::New(Kind::Markdown));
    let original = "出发\n\n| 地点 | 人数 |\n| :---: | ---: |\n| 码头 | 3 |\n| 山顶 | 5 |\n\n返程";
    h.text(original);
    for (action, value) in [("右侧插列", "上午"), ("下方插行", "灯塔")] {
        let point = position(&mut h, "码头", 1);
        h.click(point.x, point.y);
        h.click_label("表格");
        h.click_label(action);
        h.text(value);
    }
    let blocks = parse(&h.md().text);
    assert_eq!(blocks.len(), 6);
    assert!(
        matches!(&blocks[1].kind, BlockKind::Row { header: true, columns }
        if matches!(columns.as_ref(), [Align::Center, _, Align::Right]))
    );
    assert_eq!(blocks[0].plain(), "出发");
    assert_eq!(blocks[2].plain(), "码头\t上午\t3");
    assert_eq!(blocks[3].plain(), "灯塔\t\t");
    assert_eq!(blocks[4].plain(), "山顶\t\t5");
    assert_eq!(blocks[5].plain(), "返程");
    for _ in 0..4 {
        h.key(Key::Z, Modifiers::COMMAND);
    }
    assert_eq!(h.md().text, original);
    // A right click in a different column targets the cell under the pointer.
    h.right("5");
    h.click_label("左侧插列");
    h.text("下午");
    assert_eq!(parse(&h.md().text)[3].plain(), "山顶\t下午\t5");
    h.right("山顶");
    h.click_label("上方插行");
    h.text("栈桥");
    let blocks = parse(&h.md().text);
    assert_eq!(blocks[3].plain(), "栈桥\t\t");
    assert_eq!(blocks[4].plain(), "山顶\t下午\t5");
}

#[test]
fn paragraph_breaks_lists_and_code_in_live_mode() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Markdown));
    h.text("第一段");
    h.key(Key::Enter, Modifiers::NONE);
    h.text("第二段");
    h.key(Key::Enter, Modifiers::SHIFT);
    h.text("换行");
    h.key(Key::Enter, Modifiers::NONE);
    h.text("- [x] 记录");
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(
        h.md().text,
        "第一段\n\n第二段  \n换行\n\n- [x] 记录\n- [ ] "
    );
    h.key(Key::Enter, Modifiers::NONE);
    h.text("~~~rust\n- 这是代码");
    h.key(Key::Enter, Modifiers::NONE);
    h.text("~~~");
    assert!(h.md().text.ends_with("记录\n~~~rust\n- 这是代码\n~~~"));
    h.key(Key::A, Modifiers::COMMAND);
    h.text("```rust");
    h.key(Key::Enter, Modifiers::NONE);
    h.text("fn main() {}");
    assert_eq!(h.md().text, "```rust\nfn main() {}\n```");
}

#[test]
fn composition_and_undo_keep_the_insertion_point_in_the_selected_paragraph() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Markdown));
    h.frame(vec![Event::Paste("海岸\r\n\r\n灯塔".into())]);
    h.idle();
    assert_eq!(h.md().text, "海岸\n\n灯塔");
    let point = position(&mut h, "海岸", 1);
    h.click(point.x, point.y);
    let pinyin = "bian1de5lan2se4";
    let input = FrameInput {
        screen_rect: Some(Rect::from_min_size(Location::ZERO, h.size)),
        focused: true,
        preedit: Some(Preedit {
            text: pinyin.into(),
            selection: pinyin.len()..pinyin.len(),
        }),
        events: vec![Event::Key {
            key: Key::Enter,
            pressed: true,
            modifiers: Modifiers::NONE,
        }],
        ..Default::default()
    };
    let output = h.ctx.run(input, |ctx| h.app.draw(ctx));
    let composing = output.ime.expect("输入法候选框位置");
    assert!((point.y - composing.center().y).abs() < 1.);
    assert!(composing.left() > point.x);
    assert_eq!(h.md().text, "海岸\n\n灯塔");
    h.text("边的蓝色");
    assert_eq!(h.md().text, "海边的蓝色岸\n\n灯塔");
    let next = position(&mut h, "灯塔", 1);
    h.click(next.x, next.y);
    h.text("光");
    assert_eq!(h.md().text, "海边的蓝色岸\n\n灯光塔");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.md().text, "海边的蓝色岸\n\n灯塔");
    h.text("火");
    assert_eq!(h.md().text, "海边的蓝色岸\n\n灯火塔");
}

#[test]
fn long_note_keeps_the_visible_paragraph_and_caret_after_a_mode_round_trip() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Markdown));
    let document = (0..280)
        .map(|i| format!("第{i}段 **记录**"))
        .collect::<Vec<_>>()
        .join("\n\n");
    h.frame(vec![Event::Paste(document.clone())]);
    h.idle();
    let tail = "第279段 记录";
    assert!(h.painted(tail, Rect::EVERYTHING).is_some());
    h.key(Key::ArrowUp, Modifiers::NONE);
    h.key(Key::Home, Modifiers::NONE);
    h.key(Key::V, Modifiers::COMMAND | Modifiers::SHIFT);
    assert!(h.painted(tail, Rect::EVERYTHING).is_some());
    h.key(Key::V, Modifiers::COMMAND | Modifiers::SHIFT);
    h.text("原位");
    assert_eq!(h.md().text, document.replace("第278段", "原位第278段"));
}

#[test]
fn hovering_table_edges_inserts_editable_rows_and_columns() {
    let mut h = Harness::new();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("行程.md");
    let original = "出发\n\n| 地点 | 人数 |\n| :--- | ---: |\n| 码头 | 3 |\n| 山顶 | 5 |\n\n返程";
    std::fs::write(&path, original).unwrap();
    h.run(Command::Path(path.clone()));
    h.click_label("返程");
    assert_eq!(h.tab().view.md.mode, Mode::Live);

    let first = position(&mut h, "码头", 0);
    let last = position(&mut h, "山顶", 0);
    // 12 pt of cell padding, then the handle 11 pt outside the grid.
    let row = pos2(first.x - 23., (first.y + last.y) * 0.5);
    h.frame(vec![Event::PointerMoved(row)]);
    assert_eq!(h.md().text, original);
    assert!(!h.tab().dirty());
    h.click(row.x, row.y);
    h.text("灯塔");

    let left = position(&mut h, "地点", 0);
    let right = position(&mut h, "人数", 2);
    let height = position(&mut h, "码头", 0).y - left.y;
    h.click((left.x + right.x) * 0.5, left.y - height * 0.5 - 11.);
    h.text("时间");
    h.key(Key::S, Modifiers::COMMAND);
    assert!(!h.tab().dirty());
    let mut reopened = Harness::new();
    reopened.run(Command::Path(path));
    assert_eq!(reopened.md().text, h.md().text);
    let blocks = qingban::markdown::parse(&reopened.md().text);
    assert_eq!(
        blocks.iter().map(|b| b.plain()).collect::<Vec<_>>(),
        [
            "出发",
            "地点\t时间\t人数",
            "码头\t\t3",
            "灯塔\t\t",
            "山顶\t\t5",
            "返程"
        ]
    );
    for _ in 0..4 {
        h.key(Key::Z, Modifiers::COMMAND);
    }
    assert_eq!(h.md().text, original);
}

#[test]
fn opening_a_table_first_keeps_header_and_insertion_controls_visible() {
    let mut h = Harness::new();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("清单.md");
    let md = "| 地点 | 人数 |\n| --- | ---: |\n| 码头 | 3 |";
    std::fs::write(&path, md).unwrap();
    h.run(Command::Path(path));
    assert!(h.painted("地点", Rect::EVERYTHING).is_some());
    assert!(h.painted("人数", Rect::EVERYTHING).is_some());
    assert!(!h.tab().dirty());
    h.text("游览");
    assert_eq!(h.md().text, md.replacen("地点", "游览地点", 1));
}
