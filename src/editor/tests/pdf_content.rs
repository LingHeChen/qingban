use super::*;
use qingban::pdf_edit::{Content, Id};

fn document(h: &Harness) -> &native::Pdf {
    let Body::Pdf(pdf) = &h.tab().body else {
        panic!("expected a PDF tab")
    };
    pdf
}

#[test]
fn pdf_edit_existing_text_save_undo_and_redo() -> Result<()> {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Pdf));
    h.click_label("编辑 PDF");
    h.click_label("徒步手册");
    h.key(Key::A, Modifiers::COMMAND);
    h.text("旅行指南");
    assert!(h.tab().view.pdf.has_pending());
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("改稿.pdf");
    assert!(h.app.save_to(0, path.clone(), true, None)?);
    assert!(!h.tab().dirty());
    let saved = native::Pdf::read(&std::fs::read(&path)?)?;
    assert!(saved.pages[0].text().contains("旅行指南"));
    assert!(!saved.pages[0].text().contains("徒步手册"));
    h.run(Command::Undo(false));
    assert!(document(&h).pages[0].text().contains("徒步手册"));
    assert!(h.tab().dirty());
    h.run(Command::Undo(true));
    assert!(document(&h).pages[0].text().contains("旅行指南"));
    assert!(!h.tab().dirty());
    Ok(())
}

#[test]
fn pdf_paragraph_is_opt_in_and_applies_in_one_step() -> Result<()> {
    fn select(h: &mut Harness, id: Id) {
        let tab = &mut h.app.tabs[h.app.current.unwrap()];
        let Body::Pdf(d) = &tab.body else {
            unreachable!()
        };
        pdf::focus_item(d, &mut tab.view, id);
        h.idle();
    }
    let mut h = Harness::new();
    h.size = vec2(830., 610.);
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("段落.pdf");
    let bytes = include_bytes!("../../../examples/PDF改稿练习.pdf");
    std::fs::write(&file, bytes)?;
    h.run(Command::Path(file));
    h.wait_for(|t| matches!(t.body, Body::Pdf(_)));
    let d = document(&h);
    let line = d
        .items(0)?
        .iter()
        .find(|it| matches!(&it.content, Content::Text(s) if s.contains("防风外套")))
        .context("找不到第二行原文")?
        .id;
    let block = d.paragraph(0, line).context("找不到可编辑段落")?.id;
    select(&mut h, block);
    assert!(h.painted("整段原文", Rect::EVERYTHING).is_some());
    h.key(Key::Escape, Modifiers::NONE);
    select(&mut h, line);
    h.key(Key::B, Modifiers::COMMAND);
    assert!(h.tab().view.pdf.has_pending());
    assert!(h.painted("整段编辑", Rect::EVERYTHING).is_none());
    h.click_label("取消");
    select(&mut h, line);
    h.click_label("整段编辑");
    assert!(!h.tab().dirty() && !h.tab().view.pdf.has_pending());
    assert!(document(&h).bytes()? == bytes);
    h.key(Key::A, Modifiers::COMMAND);
    h.text("雨天请穿防滑鞋。");
    h.click_label("应用");
    let saved = native::Pdf::read(&document(&h).bytes()?)?;
    let text = saved.pages[0].text();
    assert!(text.contains("雨天请穿防滑鞋"));
    assert!(!text.contains("若遇小雨") && !text.contains("防风外套"));
    h.run(Command::Undo(false));
    assert!(document(&h).bytes()? == bytes);
    Ok(())
}

#[test]
fn pdf_edit_new_text_print_and_draw() -> Result<()> {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Pdf));
    h.click(465., 353.);
    h.text("会面时间 10:30");
    assert!(h.tab().view.pdf.has_pending());
    h.run(Command::Print);
    assert!(h.app.preview.is_some());
    assert!(!h.tab().view.pdf.has_pending());
    h.app.preview = None;
    h.idle();
    let it = &document(&h).items(0)?[0];
    assert!(matches!(it.id, Id::Added(_)));
    assert_eq!(it.content, Content::Text("会面时间 10:30".into()));
    h.click_label("矩形");
    let a = pos2(430., 320.);
    let b = pos2(680., 420.);
    h.frame(vec![Event::PointerMoved(a)]);
    for (pressed, pos) in [(true, a), (false, b)] {
        h.frame(vec![Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }]);
        if pressed {
            h.frame(vec![Event::PointerMoved(b)]);
        }
    }
    h.idle();
    assert_eq!(document(&h).items(0)?[1].content, Content::Rectangle);
    h.run(Command::Undo(false));
    assert_eq!(document(&h).items(0)?.len(), 1);
    h.run(Command::Undo(true));
    h.click_label("完成编辑");
    let saved = native::Pdf::read(&document(&h).bytes()?)?;
    assert_eq!(saved.items(0)?[1].content, Content::Rectangle);
    Ok(())
}

#[test]
fn pdf_replace_all_is_one_undoable_desktop_action() -> Result<()> {
    let mut h = Harness::new();
    h.size = vec2(830., 610.);
    h.run(Command::Example(Kind::Pdf));
    let index = h.app.current.unwrap();
    if let Body::Pdf(d) = &mut h.app.tabs[index].body {
        d.pages.insert(1, d.pages[0].clone());
    }
    h.app.tabs[index].view.edit();
    h.app.tabs[index].record();
    h.key(Key::F, Modifiers::COMMAND);
    h.text("徒步手册");
    h.wait_for(|t| !t.view.find.busy());
    assert!(h.painted("1 / 2", Rect::EVERYTHING).is_some());
    h.click_label("替换");
    h.text("春日指南");
    h.click_label("全部替换");
    h.wait_for(|t| !t.view.find.busy());
    for p in &document(&h).pages[..2] {
        assert!(p.text().contains("春日指南"), "{}", p.text());
    }
    h.key(Key::Z, Modifiers::COMMAND);
    for p in &document(&h).pages[..2] {
        assert!(p.text().contains("徒步手册"));
    }
    h.run(Command::Undo(true));
    let fresh = native::Pdf::read(&document(&h).bytes()?)?;
    assert!(
        fresh.pages[..2]
            .iter()
            .all(|p| p.text().contains("春日指南"))
    );
    Ok(())
}
