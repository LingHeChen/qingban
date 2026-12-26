use super::*;

fn wait_for_report(h: &mut Harness) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while h.painted("复制报告", Rect::EVERYTHING).is_none() {
        assert!(
            h.app.comparing() && Instant::now() < deadline,
            "未生成比对报告"
        );
        std::thread::yield_now();
        h.idle();
    }
    h.idle();
}

#[test]
fn comparison_jump_edit_return_refresh_and_copy() -> Result<()> {
    let mut h = Harness::new();
    h.size = vec2(830., 610.);
    for (name, kind, data) in [
        (
            "修订稿.docx",
            Kind::Word,
            include_bytes!("../../../examples/春山漫步修订稿.docx").as_slice(),
        ),
        (
            "原稿.pdf",
            Kind::Pdf,
            include_bytes!("../../../examples/PDF改稿练习.pdf").as_slice(),
        ),
    ] {
        h.app
            .add(name.to_owned(), None, Body::read(kind, data.to_vec())?);
    }
    h.idle();
    h.click_label("比对");
    wait_for_report(&mut h);
    h.click_label("复制报告");
    assert!(h.copied.as_deref().unwrap().contains("共 9 处文字差异"));
    assert!(h.copied.as_deref().unwrap().contains("文件结构"));
    h.click_label("文件结构");
    h.click_label("全部结构");
    h.click_label("表格");
    assert!(h.painted("表格结构", Rect::EVERYTHING).is_some());
    h.click_label("页面比对");
    h.key(Key::ArrowRight, Modifiers::NONE);
    h.click_label("文字比对");
    h.click_label("新增  1");
    h.click_label("第 13 段");
    assert!(!h.app.comparing());
    assert_eq!(h.tab().view.index, 12);
    assert!(!h.tab().dirty());
    h.text("请带水。");
    assert!(h.word().lines[12].text.ends_with("防风外套。请带水。"));
    assert!(h.tab().dirty());
    h.click_label("返回比对");
    wait_for_report(&mut h);
    h.click_label("复制报告");
    let summary = h.copied.as_deref().unwrap();
    assert!(summary.contains("【请带水。】") && !summary.contains("请自备雨具"));
    h.click_label("删除  1");
    h.click_label("第 2 页");
    assert!(!h.app.comparing() && matches!(h.tab().body, Body::Pdf(_)));
    assert_eq!(h.tab().view.index, 1);
    assert!(!h.tab().dirty());
    h.click_label("返回比对");
    h.key(Key::Escape, Modifiers::NONE);
    assert!(h.app.comparison.is_none() && h.app.tabs[0].dirty());
    Ok(())
}

#[test]
fn comparison_chooser_needs_two_documents_and_protects_pending_input() {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Pdf));
    h.click_label("文档比对");
    assert!(h.painted("选择修订稿", Rect::EVERYTHING).is_some());
    h.click_label("原稿");
    h.click_label("取消选择");
    assert!(h.painted("选择修订稿", Rect::EVERYTHING).is_some());
    h.key(Key::Escape, Modifiers::NONE);
    h.click_label("编辑 PDF");
    h.click_label("徒步手册");
    h.key(Key::A, Modifiers::COMMAND);
    h.text("待处理的改稿");
    h.click_label("文档比对");
    assert!(!h.app.comparing() && h.tab().view.pdf.has_pending());
}
