use super::*;
use qingban::office::slides::{Shape, Slide};
use std::sync::Arc;

#[test]
fn sheet_picture_pastes_into_word_and_slides_as_one_undoable_edit() -> Result<()> {
    let mut h = Harness::new();
    h.size = vec2(830., 552.);
    h.run(Command::New(Kind::Sheet));
    h.frame(vec![Event::Paste(
        "门店\t销售额\n一店\t42\n二店\t50".into(),
    )]);
    h.idle();
    h.app.tabs[0].view.grid.select_addresses("A1:B3")?;
    h.idle();
    let serial = h.tab().serial;
    h.activate("palette");
    h.text("复制为图片");
    h.key(Key::Enter, Modifiers::NONE);
    h.wait_for(|t| !t.view.grid.preparing());
    h.idle();
    assert_eq!(h.tab().serial, serial);
    let png = Arc::new(h.copied_png.take().context("选区未写入剪贴板")?);
    assert!(png.starts_with(b"\x89PNG"));
    for kind in [Kind::Word, Kind::Slides] {
        h.run(Command::New(kind));
        let before = h.tab().at;
        h.frame(vec![Event::PasteImage(Arc::new(png[..45].to_vec()))]);
        h.idle();
        assert_eq!(h.tab().at, before);
        h.frame(vec![Event::PasteImage(png.clone())]);
        h.idle();
        assert_eq!(h.tab().at, before + 1, "{:?}", h.app.toast);
        let saved = Body::read(kind, h.tab().body.bytes()?)?;
        let has_image = |doc: &Body| match doc {
            Body::Word(word) => word
                .lines
                .iter()
                .flat_map(|p| &p.images)
                .any(|pic| pic.bytes.as_ref() == png.as_slice()),
            Body::Slides(deck) => deck.slides[0]
                .shapes
                .iter()
                .filter_map(|sh| sh.image.as_ref())
                .any(|pic| pic.bytes.as_ref() == png.as_slice()),
            _ => unreachable!(),
        };
        assert!(has_image(&saved), "{}", kind.label());
        h.key(Key::Z, Modifiers::COMMAND);
        assert!(!has_image(&h.tab().body));
        assert_eq!(h.tab().at, before);
    }
    Ok(())
}

#[test]
fn palette_opens_the_real_tools_without_typing_into_the_document() {
    let mut h = Harness::new();
    h.size = vec2(830., 552.);
    h.run(Command::New(Kind::Sheet));
    h.activate("palette");
    assert!(matches!(h.app.prompt, Some(Prompt::Palette)));
    h.text("对账");
    assert!(h.painted("跨表对账", Rect::EVERYTHING).is_some());
    h.key(Key::Enter, Modifiers::NONE);
    assert!(h.app.prompt.is_none() && h.tab().view.grid.preparing());
    assert!(h.painted("跨表对账", Rect::EVERYTHING).is_some());
    h.key(Key::Escape, Modifiers::NONE);
    assert!(h.sheet().input((0, 0)).is_empty());
    assert_eq!(h.tab().serial, 0);
    h.key(Key::P, Modifiers::COMMAND | Modifiers::SHIFT);
    h.text("套打");
    assert!(h.painted("邮件合并", Rect::EVERYTHING).is_none());
    h.key(Key::Escape, Modifiers::NONE);
    assert!(!h.app.blocked());
    h.run(Command::New(Kind::Word));
    let serial = h.tab().serial;
    h.key(Key::P, Modifiers::COMMAND | Modifiers::SHIFT);
    h.text("页码");
    h.click_label("页脚与页码");
    h.idle();
    assert!(h.painted("插入页码", Rect::EVERYTHING).is_some());
    assert_eq!(h.tab().serial, serial);
    h.key(Key::Escape, Modifiers::NONE);
    h.activate("palette");
    h.text("套打");
    assert!(h.painted("邮件合并", Rect::EVERYTHING).is_some());
    h.key(Key::Escape, Modifiers::NONE);
    assert_eq!(h.tab().serial, serial);
}

#[test]
fn combine_tabs_in_small_window_aligns_headings_before_opening_a_copy() -> Result<()> {
    let mut h = Harness::new();
    h.size = vec2(830., 552.);
    let Body::Sheet(mut b) = Body::read(Kind::Sheet, Kind::Sheet.template().to_vec())? else {
        unreachable!()
    };
    b.sheets[0].paste((0, 0), "编号\t金额\n001\t42")?;
    let n = b.add_sheet();
    b.sheets[n].paste((0, 0), "金额\t编号\n5\t002")?;
    let original = b.bytes()?;
    h.app.add("门店.xlsx".into(), None, Body::Sheet(b));
    h.idle();
    h.click_label("数据");
    h.click_label("合并工作表…");
    h.click_label("全选工作表");
    h.click_label("预览合并");
    h.wait_for(|t| t.view.grid.combined());
    h.idle();
    assert!(h.painted("来源工作表", Rect::EVERYTHING).is_some());
    assert_eq!(h.app.tabs.len(), 1);
    let ok = h.painted("打开合并结果", Rect::EVERYTHING).unwrap();
    assert!(ok.y + 15. <= h.size.y);
    h.click(ok.x, ok.y);
    h.idle();
    assert_eq!(h.app.tabs.len(), 2);
    assert_eq!(h.sheet().literal_text((2, 2)), "002");
    assert_eq!(h.sheet().literal_text((2, 3)), "5");
    assert!(h.tab().dirty());
    h.run(Command::Switch(0));
    let Body::Sheet(b) = &h.tab().body else {
        unreachable!()
    };
    assert_eq!(b.bytes()?, original);
    Ok(())
}

#[test]
fn reconcile_compound_fields_and_open_filtered_records_in_small_window() -> Result<()> {
    let mut h = Harness::new();
    h.size = vec2(830., 552.);
    for (name, text) in [
        (
            "多列订单.csv",
            "订单号,货号,金额,部门,日期\n002,01,6,北区,1\n002,02,7,南区,2\n",
        ),
        (
            "多列实收.csv",
            "部门,金额,货号,日期,订单号\n南区,8,02,2,002\n北区,6,01,1,002\n",
        ),
    ] {
        h.app.add(
            name.into(),
            None,
            Body::read(Kind::Csv, text.as_bytes().to_vec())?,
        );
    }
    h.run(Command::Switch(0));
    h.click_label("数据");
    h.click_label("跨表对账…");
    h.idle();
    h.click_label("选择已打开的工作表");
    h.click_label("多列实收.csv");
    h.wait_for(|t| t.view.grid.reconciliation_ready());
    h.click_label("核对金额");
    for _ in 0..3 {
        h.idle();
        h.click_label("添加匹配列");
    }
    h.idle();
    let go = h.painted("开始核对", Rect::EVERYTHING).unwrap();
    assert!(go.y + 14. <= h.size.y);
    h.click_label("开始核对");
    h.wait_for(|t| t.view.grid.reconciliation_ready());
    h.click_label("优先显示差异");
    h.click_label("不一致  1");
    h.idle();
    h.click_label("打开「不一致」清单");
    h.wait_for(|t| t.body.kind() == Kind::Sheet || t.view.grid.reconciliation_ready());
    assert_eq!(h.app.tabs.len(), 3);
    assert_eq!(h.sheet().input((1, 1)), "002");
    assert_eq!(h.sheet().input((1, 2)), "02");
    assert_eq!(h.sheet().input((1, 9)), "-1");
    assert!(h.sheet().input((2, 0)).is_empty());
    Ok(())
}

#[test]
fn reconcile_two_open_bills_by_id_checks_the_difference_without_mutating_either() -> Result<()> {
    let mut h = Harness::new();
    h.size = vec2(830., 552.);
    for (name, text) in [
        ("开票.csv", "订单号,金额\n0012,37.62\n0008,21\n"),
        ("实收.csv", "金额,订单号\n21.00,0008\n37.58,0012\n"),
    ] {
        h.app.add(
            name.into(),
            None,
            Body::read(Kind::Csv, text.as_bytes().to_vec())?,
        );
    }
    h.run(Command::Switch(0));
    h.click_label("数据");
    h.click_label("跨表对账…");
    h.idle();
    h.click_label("选择已打开的工作表");
    h.click_label("实收.csv");
    h.wait_for(|t| t.view.grid.reconciliation_ready());
    h.click_label("核对金额");
    h.idle();
    h.click_label("开始核对");
    h.wait_for(|t| t.view.grid.reconciliation_ready());
    assert!(
        h.painted("配对净差额（左减右）", Rect::EVERYTHING)
            .is_some()
    );
    assert!(h.painted("0.04", Rect::EVERYTHING).is_some());
    h.click_label("0.04");
    assert!(h.painted("已复制", Rect::EVERYTHING).is_some());
    h.click_label("打开差异清单");
    h.wait_for(|t| t.body.kind() == Kind::Sheet || t.view.grid.reconciliation_ready());
    assert_eq!(h.app.tabs.len(), 3);
    assert_eq!(h.sheet().input((1, 1)), "0012");
    assert_eq!(h.sheet().input((1, 2)), "2");
    assert_eq!(h.sheet().input((1, 3)), "3");
    assert_eq!(h.sheet().input((1, 6)), "0.04");
    assert!(h.sheet().input((2, 0)).is_empty());
    assert!(h.tab().path.is_none() && h.tab().dirty());
    for (i, cell, expected) in [(0, (1, 1), "37.62"), (1, (2, 0), "37.58")] {
        h.run(Command::Switch(i));
        assert_eq!(h.sheet().input(cell), expected);
        assert!(!h.tab().dirty());
    }
    Ok(())
}

#[test]
fn pivot_menu_supports_split_columns_undo_and_csv_copy() {
    let mut h = Harness::new();
    h.size = vec2(836., 558.);
    h.run(Command::New(Kind::Sheet));
    let rows = "部门\t季度\t金额\n北\tQ1\t2\n南\tQ2\t3\n南\tQ1\t7";
    h.frame(vec![Event::Paste(rows.into())]);
    h.idle();
    h.click_label("北");
    h.click_label("数据");
    h.click_label("透视汇总…");
    assert!(
        h.tab().view.grid.preparing(),
        "没有进入汇总面板 · {:?}",
        h.app.toast
    );
    h.wait_for(|t| t.view.grid.pivot_finished());
    h.click_label("不拆分");
    h.click_label("B  季度");
    assert!(h.tab().view.grid.preparing(), "选择列字段时面板被关闭");
    h.wait_for(|t| t.view.grid.pivot_finished());
    h.click_label("生成汇总表");
    assert_eq!(h.sheet().name, "透视汇总");
    assert_eq!(h.sheet().input((3, 3)), "12");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((2, 2)), "3");
    h.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(h.sheet().input((3, 3)), "12");
    assert!(h.sheet().pivot_link().is_some());
    h.click_label("数据");
    h.click_label("定位汇总数据源");
    assert_eq!(h.tab().view.index, 0);
    h.click_label("北");
    h.frame(vec![Event::Paste("北\tQ1\t12".into())]);
    h.idle();
    assert_eq!(h.sheet().input((1, 2)), "12");
    h.click_label("透视汇总");
    h.click_label("数据");
    h.click_label("刷新透视汇总…");
    h.wait_for(|t| t.view.grid.pivot_finished());
    h.click_label("更改范围");
    h.idle();
    h.click_label("预览汇总");
    h.wait_for(|t| t.view.grid.pivot_finished());
    h.click_label("应用刷新");
    assert_eq!(h.sheet().input((3, 3)), "22");
    h.click_label("22");
    h.click_label("数据");
    h.click_label("查看汇总明细…");
    h.wait_for(|t| t.view.grid.pivot_finished());
    h.click_label("打开明细工作簿");
    assert_eq!(h.app.tabs.len(), 2);
    assert_eq!(h.sheet().input((0, 0)), "源行号");
    assert_eq!(h.sheet().input((1, 0)), "2");
    assert_eq!(h.sheet().input((1, 3)), "12");
    assert_eq!(h.sheet().input((3, 3)), "7");
    assert!(h.tab().dirty() && h.tab().path.is_none());
    h.run(Command::Switch(0));
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((3, 3)), "12");
    let mut h = Harness::new();
    h.run(Command::New(Kind::Csv));
    h.frame(vec![Event::Paste(rows.into())]);
    h.idle();
    h.click_label("北");
    h.click_label("数据");
    h.click_label("透视汇总…");
    assert!(h.tab().view.grid.preparing(), "CSV 面板未打开");
    h.wait_for(|t| t.view.grid.pivot_finished());
    h.click_label("生成新工作簿");
    assert_eq!(h.app.tabs.len(), 2);
    assert_eq!(h.app.tabs[0].body.kind(), Kind::Csv);
    assert_eq!(h.tab().body.kind(), Kind::Sheet);
    assert!(h.tab().dirty());
    assert_eq!(h.sheet().input((3, 1)), "12");
}

#[test]
fn replace_across_grouped_textboxes_reopens_and_undoes_as_one_action() {
    fn labels(deck: &Deck) -> Vec<String> {
        let mut out = vec![];
        deck.slides[0].shapes[0].visit_text(|_, sh| {
            out.push(sh.text.clone());
            true
        });
        out
    }
    let mut h = Harness::new();
    h.size = vec2(930., 736.);
    h.run(Command::New(Kind::Slides));
    let mut d = h.deck().clone();
    d.slides = vec![Slide::blank()];
    for (i, text) in ["甲Cat乙cat丙", "🌅 CAT"].iter().enumerate() {
        let mut s = Shape::textbox(45., 60. + i as f32 * 130., 260., 95., text);
        Arc::make_mut(&mut s.design).id = (i + 2) as u32;
        d.slides[0].shapes.push(s);
    }
    d.slides[0].group_objects(&[0, 1]).unwrap();
    h.app.tabs[0] = Tab::new(2, "查找.pptx".into(), None, Body::Slides(d));
    h.idle();
    h.key(Key::F, Modifiers::COMMAND);
    h.text("cat");
    assert!(h.painted("1 / 3", Rect::EVERYTHING).is_some());
    h.click_label("替换");
    h.text("猫");
    h.click_label("替换当前");
    assert_eq!(labels(h.deck()), ["甲猫乙cat丙", "🌅 CAT"]);
    h.click_label("全部替换");
    let Body::Slides(saved) = Body::read(Kind::Slides, h.tab().body.bytes().unwrap()).unwrap()
    else {
        unreachable!()
    };
    assert_eq!(labels(&saved), ["甲猫乙猫丙", "🌅 猫"]);
    h.key(Key::Escape, Modifiers::NONE);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(labels(h.deck()), ["甲猫乙cat丙", "🌅 CAT"]);
}

#[test]
fn markdown_repeated_matches_preserve_utf8_boundaries_and_case() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Markdown));
    assert_eq!(h.tab().view.md.mode, markdown::Mode::Live);
    h.text("甲Cat乙cat丙 🌅 CAT");
    h.key(Key::F, Modifiers::COMMAND);
    h.text("cat");
    assert!(h.painted("1 / 3", Rect::EVERYTHING).is_some());
    h.click_label("Aa");
    assert!(h.painted("1 / 1", Rect::EVERYTHING).is_some());
    h.click_label("替换");
    h.text("猫猫");
    h.click_label("替换当前");
    assert!(h.md().text.contains("甲Cat乙猫猫丙 🌅 CAT"));
    h.click_label("Aa");
    h.click_label("全部替换");
    assert!(h.md().text.contains("甲猫猫乙猫猫丙 🌅 猫猫"));
    h.key(Key::Escape, Modifiers::NONE);
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(h.md().text.contains("甲Cat乙猫猫丙 🌅 CAT"));
    h.click_label("查看");
    assert!(
        h.painted("甲Cat乙猫猫丙 🌅 CAT", Rect::EVERYTHING)
            .is_some()
    );
}

#[test]
fn selection_search_never_expands_after_changing_sheets() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Sheet));
    let mut b = match &h.tab().body {
        Body::Sheet(b) => b.clone(),
        _ => unreachable!(),
    };
    b.sheets[0].set((0, 0), "目标".into());
    let next = b.add_sheet();
    b.sheets[next].name = "另一页".into();
    b.sheets[next].set((0, 0), "目标".into());
    h.app.tabs[0] = Tab::new(2, "文档.xlsx".into(), None, Body::Sheet(b));
    h.idle();
    h.key(Key::F, Modifiers::COMMAND);
    h.click_label("工作簿");
    h.click_label("当前选区");
    h.text("目标");
    assert!(h.painted("1 / 1", Rect::EVERYTHING).is_some());
    h.click_label("替换");
    h.text("超范围");
    h.click_label("另一页");
    h.idle();
    assert_eq!(h.tab().view.index, next);
    assert!(h.painted("查找失败", Rect::EVERYTHING).is_some());
    h.click_label("替换选区");
    assert_eq!(h.sheet().input((0, 0)), "目标");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("视图.xlsx");
    assert!(h.app.save_to(0, path.clone(), true, None).unwrap());
    let Body::Sheet(saved) = Body::open(&path).unwrap() else {
        unreachable!()
    };
    assert_eq!(saved.active, next);
    assert_eq!(saved.sheets[0].input((0, 0)), "目标");
    assert_eq!(saved.sheets[next].input((0, 0)), "目标");
}
