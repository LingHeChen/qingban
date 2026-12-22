//! Exercise the GPUI event route, including host focus and undo. Do not
//! synthesize editor mutations behind the toolbar's back.
use super::*;
use graphic::Target;
use qingban::office::slides::{Graphic, SlideTable, SmartArt};

fn insert(h: &mut Harness, name: &str) {
    h.click_label("插入");
    h.click_label(name);
    assert!(
        h.tab().view.graphic.target.is_some(),
        "未打开图形面板 {name}"
    );
}
fn table(h: &Harness) -> &SlideTable {
    let Graphic::Table(t) = h.deck().slides[0].shapes.last().unwrap().graphic().unwrap() else {
        panic!()
    };
    t
}
fn diagram(h: &Harness) -> &SmartArt {
    let Graphic::SmartArt(a) = h.word().lines[1].drawings[0].object().unwrap().graphic() else {
        panic!()
    };
    a
}
fn on_canvas(h: &mut Harness, label: &str) -> Location {
    h.painted(
        label,
        Rect::from_min_max(pos2(192., 95.), pos2(h.size.x - 325., h.size.y - 30.)),
    )
    .unwrap_or_else(|| panic!("未绘制 {label}"))
}
#[test]
fn slide_table_edit_and_undo() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Slides));
    let count = h.deck().slides[0].shapes.len();
    insert(&mut h, "表格");
    assert_eq!(h.tab().view.graphic.target, Some(Target::Slide(0, count)));
    assert_eq!((table(&h).rows(), table(&h).cols()), (4, 4));
    h.key(Key::Enter, Modifiers::NONE);
    h.key(Key::A, Modifiers::COMMAND);
    h.frame(vec![Event::Paste("区域\t收入\n华北\t220".into())]);
    h.idle();
    assert_eq!(table(&h).cells[1][1].body.text, "220");
    let pt = on_canvas(&mut h, "220");
    h.click(pt.x, pt.y);
    assert_eq!(h.tab().view.graphic.cell, (1, 1));
    h.click_label("行列");
    h.click_label("下方加行");
    assert_eq!(table(&h).rows(), 5);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(table(&h).rows(), 4);
    h.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(table(&h).rows(), 5);
}
#[test]
fn smartart_in_body_selects_node_and_keeps_focus() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Word));
    h.text("计划");
    insert(&mut h, "SmartArt");
    assert_eq!(h.tab().view.graphic.target, Some(Target::Word(1, 0)));
    let pt = on_canvas(&mut h, "方案设计");
    h.click(pt.x, pt.y);
    assert_eq!(h.tab().view.graphic.node, 1);
    h.click_label("加子级");
    h.key(Key::A, Modifiers::COMMAND);
    h.text("梳理需求");
    assert_eq!(h.word().lines[0].text, "计划");
    assert_eq!(diagram(&h).nodes[2].level, 1);
    assert_eq!(diagram(&h).nodes[2].text, "梳理需求");
    h.click_label("升级");
    assert_eq!(diagram(&h).nodes[2].level, 0);
    h.click_label("大纲");
    h.click_label("复制大纲");
    assert!(h.copied.as_deref().unwrap().contains("梳理需求"));
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(diagram(&h).nodes[2].level, 1);
}
#[test]
fn slide_chart_replaces_data_and_reopens() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Slides));
    insert(&mut h, "图表");
    h.click_label("数据");
    h.click_label("整块编辑 / 粘贴");
    h.key(Key::A, Modifiers::COMMAND);
    h.frame(vec![Event::Paste(
        "月份\t销量\n一月\t220\n二月\t333".into(),
    )]);
    h.idle();
    h.click_label("应用数据");
    let bytes = h.tab().body.bytes().unwrap();
    let Body::Slides(deck) = Body::read(Kind::Slides, bytes).unwrap() else {
        panic!()
    };
    let Graphic::Chart(c) = deck.slides[0].shapes.last().unwrap().graphic().unwrap() else {
        panic!()
    };
    assert_eq!(c.series[0].name, "销量");
    assert_eq!(c.series[0].values, [Some(220.), Some(333.)]);
    assert_eq!(c.categories, ["一月", "二月"]);
}
#[test]
fn sheet_range_chart_and_smartart() {
    let mut h = Harness::new();
    h.activate("new.xlsx");
    h.frame(vec![Event::Paste("产品\t金额\n铅笔\t20\n橡皮\t60".into())]);
    h.idle();
    assert_eq!(h.sheet().input((2, 1)), "60");
    h.click(82., 165.);
    h.key(Key::ArrowDown, Modifiers::SHIFT);
    h.key(Key::ArrowDown, Modifiers::SHIFT);
    h.key(Key::ArrowRight, Modifiers::SHIFT);
    h.idle();
    insert(&mut h, "图表");
    assert_eq!(h.tab().view.graphic.target, Some(Target::Sheet(0, 0)));
    let item = &h.sheet().drawings()[0];
    assert_eq!(item.from, (0, 2));
    let Graphic::Chart(chart) = item.object.graphic() else {
        panic!()
    };
    assert!(chart.linked());
    assert_eq!(chart.series[0].values, [Some(20.), Some(60.)]);
    h.click(88., 260.);
    assert_eq!(h.tab().view.graphic.target, None);
    insert(&mut h, "SmartArt");
    assert_eq!(h.sheet().drawings().len(), 2);
    h.click_label("加同级");
    h.key(Key::A, Modifiers::COMMAND);
    h.text("试制");
    let Graphic::SmartArt(a) = h.sheet().drawings()[1].object.graphic() else {
        panic!()
    };
    assert_eq!(a.nodes[1].text, "试制");
    assert_eq!(h.sheet().input((2, 1)), "60");
}

#[test]
fn chart_grid_keeps_unfinished_negative_decimals() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Slides));
    insert(&mut h, "图表");
    h.click_label("数据");
    let point = h
        .painted(
            "26",
            Rect::from_min_max(pos2(h.size.x - 325., 94.), pos2(h.size.x, h.size.y)),
        )
        .expect("图表数据单元格");
    h.click(point.x, point.y);
    h.key(Key::A, Modifiers::COMMAND);
    for s in ["-", "1", "2", ".", "0", "5"] {
        h.text(s);
        h.idle();
    }
    let Graphic::Chart(c) = h.deck().slides[0].shapes.last().unwrap().graphic().unwrap() else {
        panic!()
    };
    assert_eq!(c.series[0].values[0], Some(-12.05));
    assert_eq!(c.series[1].values[0], Some(21.));
    h.click_label("样式");
    h.key(Key::Z, Modifiers::COMMAND);
    let Graphic::Chart(c) = h.deck().slides[0].shapes.last().unwrap().graphic().unwrap() else {
        panic!()
    };
    assert_eq!(c.series[0].values[0], Some(26.));
}

#[test]
fn slide_range_merge_split_and_tab_navigation() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Slides));
    insert(&mut h, "表格");
    h.frame(vec![Event::Paste("产品\t价格\t库存\n苹果\t108\t30".into())]);
    h.idle();
    let pos = on_canvas(&mut h, "价格");
    h.frame(vec![Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        h.frame(vec![Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::SHIFT,
        }]);
    }
    h.idle();
    assert_eq!(h.tab().view.graphic.cell, (0, 0));
    assert_eq!(h.tab().view.graphic.end, (0, 1));
    h.frame(vec![Event::Copy]);
    assert_eq!(h.copied.as_deref(), Some("产品\t价格"));
    h.click_label("合并");
    assert_eq!(table(&h).span_at(0, 1).cols, 2);
    h.key(Key::Tab, Modifiers::NONE);
    assert_eq!(h.tab().view.graphic.cell, (0, 2));
    h.key(Key::A, Modifiers::COMMAND);
    h.text("数量");
    assert_eq!(table(&h).cells[0][2].body.text, "数量");
    h.key(Key::Tab, Modifiers::SHIFT);
    assert_eq!(h.tab().view.graphic.cell, (0, 0));
    h.click_label("拆分单元格");
    assert_eq!(table(&h).span_at(0, 1).cols, 1);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(table(&h).span_at(0, 1).cols, 2);
}
