use super::*;
use qingban::pdf_edit::{Content, Id};

fn document(h: &Harness) -> &native::Pdf {
    let Body::Pdf(pdf) = &h.tab().body else {
        panic!("expected a PDF tab")
    };
    pdf
}

#[test]
fn page_jump_preserves_notes_and_page_changes_save_to_a_copy() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let original = temp.path().join("原件.pdf");
    let copy = temp.path().join("调整页序.pdf");
    let input = Kind::Pdf.example().1;
    std::fs::write(&original, input)?;
    let mut h = Harness::new();
    h.run(Command::Path(original.clone()));
    h.wait_for(|t| matches!(t.body, Body::Pdf(_)));
    assert!(document(&h).pages.len() > 1);
    h.key(Key::G, Modifiers::COMMAND);
    h.idle();
    h.text("2");
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.tab().view.index, 1);
    h.key(Key::G, Modifiers::COMMAND);
    h.idle();
    h.text("99999");
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.tab().view.index, 1);
    h.key(Key::Escape, Modifiers::NONE);
    h.press(pos2(632., 281.), PointerButton::Secondary);
    h.click_label("添加便签");
    h.idle();
    h.text("尚未放置的便签");
    assert!(h.tab().dirty());
    h.key(Key::G, Modifiers::COMMAND);
    h.idle();
    h.text("1");
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.tab().view.index, 0);
    assert!(h.tab().view.pdf.has_note_input());
    assert!(h.app.save_to(0, original.clone(), false, None).is_err());
    h.idle();
    h.key(Key::A, Modifiers::COMMAND);
    h.key(Key::Backspace, Modifiers::NONE);
    assert!(!h.tab().view.pdf.has_note_input());
    h.press(pos2(632., 281.), PointerButton::Secondary);
    h.click_label("在后面插入空白页");
    assert!(h.tab().assembling_pdf());
    assert!(h.shell().1.find("compat.save").is_some());
    assert!(h.app.save_to(0, original.clone(), true, None).is_err());
    assert!(h.app.save_to(0, copy.clone(), true, None)?);
    assert!(!h.tab().assembling_pdf());
    assert!(h.app.save_to(0, copy.clone(), false, None)?);
    assert_eq!(std::fs::read(&original)?, input);
    assert_eq!(
        native::Pdf::read(&std::fs::read(&copy)?)?.pages.len(),
        document(&h).pages.len()
    );
    Ok(())
}
#[test]
fn pdf_edit_existing_text_save_undo_and_redo() -> Result<()> {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Pdf));
    h.click_label("编辑 PDF");
    h.click_label("徒步手册");
    let d = document(&h);
    let title = d
        .items(0)?
        .iter()
        .find(|i| matches!(&i.content,Content::Text(s) if s=="徒步手册"))
        .context("缺少原文")?;
    let original_font = d.source_font(0, title.id).context("缺少原文字体")?;
    let label = format!("原字体  {}", truncate(original_font, 21));
    assert!(h.painted(&label, Rect::EVERYTHING).is_some());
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

#[test]
fn pdf_choose_matches_by_context_keeps_unchecked_page_and_undo() -> Result<()> {
    let mut h = Harness::new();
    h.size = vec2(830., 610.);
    h.run(Command::Example(Kind::Pdf));
    let tab = &mut h.app.tabs[0];
    let Body::Pdf(d) = &mut tab.body else {
        unreachable!()
    };
    d.pages.insert(1, d.pages[0].clone());
    tab.view.edit();
    tab.record();
    let revision = tab.at;
    h.key(Key::F, Modifiers::COMMAND);
    h.text("徒步手册");
    h.wait_for(|t| !t.view.find.busy());
    h.click_label("替换");
    h.text("春日指南");
    h.click_label("选择替换");
    h.click_label("清空");
    assert!(h.painted("已选 0 / 2 处", Rect::EVERYTHING).is_some());
    h.click_label("第 2 页");
    assert!(h.painted("已选 1 / 2 处", Rect::EVERYTHING).is_some());
    assert_eq!(h.tab().at, revision);
    h.click_label("替换所选");
    h.wait_for(|t| !t.view.find.busy());
    assert_eq!(h.tab().at, revision + 1);
    let saved = native::Pdf::read(&document(&h).bytes()?)?;
    assert!(saved.pages[0].text().contains("徒步手册"));
    assert!(saved.pages[1].text().contains("春日指南"));
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.tab().at, revision);
    assert!(document(&h).pages[1].text().contains("徒步手册"));
    Ok(())
}

fn pdf_paper(h: &mut Harness) -> Rect {
    // An equally wide neighbor can peek into the continuous viewport.
    // Target the sheet with the largest visible area.
    h.rendered()
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Primitive::Picture(r, _) => {
                let visible = r.intersect(s.clip_rect);
                visible
                    .is_positive()
                    .then_some((*r, visible.width() * visible.height()))
            }
            _ => None,
        })
        .max_by(|(_, a), (_, b)| a.total_cmp(b))
        .expect("missing PDF paper")
        .0
}

fn pdf_paper_at(h: &mut Harness, point: Location) -> Rect {
    h.rendered()
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Primitive::Picture(r, _) if r.width() > 200. && r.contains(point) => Some(*r),
            _ => None,
        })
        .expect("missing page under the gesture")
}

fn pdf_viewport(h: &mut Harness) -> (Rect, Rect) {
    h.rendered()
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Primitive::Picture(r, _) if r.contains(s.clip_rect.center()) => Some((*r, s.clip_rect)),
            _ => None,
        })
        .max_by(|(a, _), (b, _)| a.width().total_cmp(&b.width()))
        .expect("missing PDF viewport")
}

fn visible_text_start(h: &Harness, paper: Rect, clip: Rect) -> Result<(usize, Location)> {
    let text = document(h).pages[h.tab().view.index].selectable_text()?;
    text.all()
        .find_map(|i| {
            let [x, y, w, height] = *text.rects(i..i + 1).first()?;
            let point = [x + w * 0.5, y + height * 0.5];
            let p = paper.min + vec2(point[0], point[1]) * h.tab().view.zoom;
            (clip.shrink(40.).contains(p) && w > 5. && text.nearest(point, false) == Some(i))
                .then_some((i, p))
        })
        .context("页面没有可见正文")
}

#[test]
fn pdf_edge_drag_selects_with_a_stationary_pointer_then_stops() -> Result<()> {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Pdf));
    let text = document(&h).pages[0].selectable_text()?;
    let second = document(&h).pages[1].selectable_text()?;
    for cross_page in [false, true] {
        let v = &mut h.app.tabs[0].view;
        v.zoom = if cross_page { 1. } else { 1.6 };
        v.fit = false;
        v.goto(0);
        h.idle();
        let (paper, clip) = pdf_viewport(&mut h);
        let (index, from) = visible_text_start(&h, paper, clip)?;
        let edge = pos2(from.x, clip.bottom() - 2.);
        h.frame(vec![
            Event::PointerMoved(from),
            press(from, true, Modifiers::NONE),
        ]);
        h.frame(vec![Event::PointerMoved(edge)]);
        for _ in 0..4 {
            h.idle();
        }
        assert!(pdf_paper_at(&mut h, edge).top() < paper.top() - 40.);
        if cross_page {
            // Keep holding until the page where the selection started
            // has entirely left the viewport.
            let first = |h: &Harness| {
                h.tab()
                    .view
                    .rendered
                    .keys()
                    .any(|&(i, w)| i == 0 && w > 210)
            };
            for _ in 0..120 {
                h.frame(vec![]);
                if !first(&h) {
                    break;
                }
            }
            assert!(!first(&h));
        } else {
            h.key(Key::PageDown, Modifiers::NONE);
            assert_eq!(h.tab().view.index, 0);
            h.key(Key::Escape, Modifiers::NONE);
        }
        let stopped = pdf_paper_at(&mut h, edge).top();
        h.frame(vec![press(edge, false, Modifiers::NONE)]);
        h.idle();
        assert!((pdf_paper_at(&mut h, edge).top() - stopped).abs() < 15.);
        h.frame(vec![Event::Copy]);
        if cross_page {
            let copied = h.copied.take().context("跨页文字未复制")?;
            let rest = text.text(index..text.all().end).replace("\r\n", "\n");
            assert!(copied.starts_with(rest.trim_end()));
            assert!(copied.contains(second.text(0..8).trim()));
        } else {
            assert!(h.copied.is_none());
        }
        assert!(!h.tab().dirty());
    }
    Ok(())
}

#[test]
fn pdf_edge_drag_keeps_the_page_when_a_landscape_sheet_is_measured() -> Result<()> {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Pdf));
    let tab = &mut h.app.tabs[0];
    let Body::Pdf(d) = &mut tab.body else {
        unreachable!()
    };
    d.pages = vec![d.pages[0].clone(); 6];
    d.pages[1].rotate();
    tab.view.zoom = 1.;
    tab.view.fit = false;
    tab.view.goto(3);
    h.idle();
    let (paper, clip) = pdf_viewport(&mut h);
    let (_, from) = visible_text_start(&h, paper, clip)?;
    let edge = pos2(from.x, clip.top() + 2.);
    h.frame(vec![
        Event::PointerMoved(from),
        press(from, true, Modifiers::NONE),
    ]);
    h.frame(vec![Event::PointerMoved(edge)]);
    // Fast forward to the last few frames before page 2, which is
    // landscape and was not measured on the initial jump to page 4.
    for _ in 0..((paper.height() - 110.) / 11.) as usize {
        h.frame(vec![]);
    }
    let before = pdf_paper_at(&mut h, clip.center());
    for _ in 0..8 {
        h.idle();
    }
    let after = pdf_paper_at(&mut h, clip.center());
    assert!(after.top() > before.top(), "{before:?} -> {after:?}");
    h.frame(vec![press(edge, false, Modifiers::NONE)]);
    assert!(!h.tab().dirty());
    Ok(())
}

#[test]
fn pdf_edge_drag_moves_canvas_until_cancel_and_ignores_wheel_on_release() -> Result<()> {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Pdf));
    let tab = &mut h.app.tabs[0];
    let Body::Pdf(d) = &mut tab.body else {
        unreachable!()
    };
    d.pages.push(d.pages[0].clone());
    tab.view.fit = false;
    tab.view.zoom = 2.;
    tab.view.jump = true;
    h.idle();
    h.click_label("矩形");
    let (paper, clip) = pdf_viewport(&mut h);
    let from = clip.center();
    let edge = clip.right_bottom() - vec2(2., 2.);
    h.frame(vec![
        Event::PointerMoved(from),
        press(from, true, Modifiers::NONE),
    ]);
    h.frame(vec![Event::PointerMoved(edge)]);
    for _ in 0..4 {
        h.idle();
    }
    let moved = paper.min - pdf_paper_at(&mut h, edge).min;
    assert!(moved.x > 40. && moved.y > 40., "未随边缘拖动平移 {moved:?}");
    h.key(Key::Escape, Modifiers::NONE);
    let stop = pdf_paper_at(&mut h, edge);
    h.frame(vec![press(edge, false, Modifiers::NONE)]);
    h.idle();
    assert_eq!(pdf_paper_at(&mut h, edge), stop);
    assert!(document(&h).items(0)?.is_empty());
    h.activate("zoom.fit");
    h.click_label("矩形");
    let start = pdf_paper(&mut h).center() - vec2(20., 10.);
    let end = start + vec2(60., 40.);
    let zoom = h.tab().view.zoom;
    h.frame(vec![
        Event::PointerMoved(start),
        press(start, true, Modifiers::NONE),
    ]);
    h.frame(vec![Event::PointerMoved(start + vec2(5., 6.))]);
    let wheel = Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: vec2(0., -110.),
        modifiers: Modifiers::NONE,
    };
    h.frame(vec![
        Event::ScrollBegan,
        wheel.clone(),
        press(end, false, Modifiers::NONE),
    ]);
    assert_eq!(h.tab().view.index, 0);
    h.frame(vec![wheel.clone()]);
    assert_eq!(h.tab().view.index, 0);
    let items = document(&h).items(0)?;
    assert_eq!(items.len(), 1);
    let original = items[0].rect;
    assert!((original[2] * zoom - 60.).abs() < 0.3);
    h.frame(vec![Event::ScrollBegan, wheel]);
    assert_eq!(h.tab().view.index, 1);
    assert!(document(&h).items(1)?.is_empty());
    // Moving the existing annotation while the paper pans still produces
    // exactly one edit on its own page. The preview is never persisted.
    h.key(Key::PageUp, Modifiers::NONE);
    let grip = vec2(original[0] + original[2] * 0.5, original[1]);
    let at = pdf_paper(&mut h).min + grip * zoom;
    h.frame(vec![
        Event::PointerMoved(at),
        Event::Magnify {
            delta: 1.4,
            smart: false,
        },
    ]);
    let (paper, clip) = pdf_viewport(&mut h);
    let at = paper.min + grip * h.tab().view.zoom;
    let end = pos2(at.x, clip.bottom() - 2.);
    h.frame(vec![
        Event::PointerMoved(at),
        press(at, true, Modifiers::NONE),
    ]);
    h.frame(vec![Event::PointerMoved(end)]);
    h.idle();
    assert!(pdf_paper_at(&mut h, end).top() < paper.top() - 20.);
    assert_eq!(document(&h).items(0)?[0].rect, original);
    h.frame(vec![press(end, false, Modifiers::NONE)]);
    assert!(document(&h).items(0)?[0].rect[1] > original[1]);
    h.run(Command::Undo(false));
    assert_eq!(document(&h).items(0)?[0].rect, original);
    Ok(())
}

#[test]
fn reader_click_count_selects_word_or_line_and_extends_by_whole_words() -> Result<()> {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Pdf));
    let mut original = native::Pdf::read(Kind::Pdf.template())?;
    for (x, width, label) in [
        (60., 260., "alpha beta gamma\nsecond line"),
        (380., 125., "other"),
    ] {
        original.apply_item(
            0,
            None,
            Some(qingban::pdf_edit::Item {
                id: Id::New,
                rect: [x, 255., width, 58.],
                size: 16.,
                style: Default::default(),
                color: 0x126954,
                content: Content::Text(label.into()),
            }),
        )?;
    }
    let tab = &mut h.app.tabs[0];
    tab.body = Body::Pdf(native::Pdf::read(&original.bytes()?)?);
    tab.view.rendered.clear();
    tab.view.goto(0);
    h.idle();
    let map = document(&h).pages[0].selectable_text()?;
    let point = |h: &mut Harness, word: &str| -> Result<Location> {
        let at = map.text(map.all()).find(word).context("missing word")? + 1;
        let [x, y, w, height] = map.rects(at..at + 1)[0];
        Ok(pdf_paper(h).min + vec2(x + 0.5 * w, y + 0.5 * height) * h.tab().view.zoom)
    };
    for (word, count, expected) in [
        ("beta", 2, "beta"),
        ("beta", 3, "alpha beta gamma"),
        ("second", 3, "second line"),
    ] {
        let pos = point(&mut h, word)?;
        h.frame(vec![
            Event::PointerMoved(pos),
            press(pos, true, Modifiers::NONE),
            Event::ClickCount(count),
        ]);
        h.frame(vec![press(pos, false, Modifiers::NONE)]);
        h.frame(vec![Event::Copy]);
        assert_eq!(h.copied.take().as_deref(), Some(expected));
    }
    let pos = point(&mut h, "beta")?;
    h.frame(vec![
        Event::PointerMoved(pos),
        press(pos, true, Modifiers::NONE),
        Event::ClickCount(2),
    ]);
    let left = point(&mut h, "alpha")?;
    h.frame(vec![Event::PointerMoved(left)]);
    h.frame(vec![Event::Copy]);
    assert_eq!(h.copied.take().as_deref(), Some("alpha beta"));
    let right = point(&mut h, "gamma")?;
    h.frame(vec![
        Event::PointerMoved(right),
        press(right, false, Modifiers::NONE),
    ]);
    h.frame(vec![Event::Copy]);
    assert_eq!(h.copied.as_deref(), Some("beta gamma"));
    h.click(pos.x, pos.y);
    assert!(h.painted("编辑 PDF", Rect::EVERYTHING).is_some());
    Ok(())
}

#[test]
fn reader_drag_copy_mark_zoom_and_undo() -> Result<()> {
    use unicode_segmentation::UnicodeSegmentation;
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Pdf));
    let text = document(&h).pages[0].selectable_text()?;
    let raw = text.text(text.all());
    let offset = raw.find("徒步手册").context("missing title")?;
    let start = raw[..offset].graphemes(true).count() + 1;
    let center = |i: usize| {
        let [x, y, w, h] = text.rects(i..i + 1)[0];
        [x + w * 0.5, y + h * 0.5]
    };
    let screen =
        |h: &mut Harness, [x, y]: [f32; 2]| pdf_paper(h).min + vec2(x, y) * h.tab().view.zoom;
    let a = screen(&mut h, center(start + 1));
    let b = screen(&mut h, center(start));
    let mouse = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    h.frame(vec![Event::PointerMoved(a)]);
    h.frame(vec![mouse(a, true)]);
    h.frame(vec![Event::PointerMoved(b)]);
    h.frame(vec![mouse(b, false)]);
    h.idle();
    h.key(Key::Equals, Modifiers::COMMAND);
    h.frame(vec![Event::Copy]);
    assert_eq!(h.copied.as_deref(), Some("步手"));
    let b = screen(&mut h, center(start));
    h.press(b, PointerButton::Secondary);
    h.click_label("高亮");
    assert!(h.tab().dirty());
    assert!(document(&h).pages[0].has_text_mark(center(start)));
    h.run(Command::Undo(false));
    assert!(!document(&h).pages[0].has_text_mark(center(start)));
    h.run(Command::Undo(true));
    assert!(document(&h).pages[0].has_text_mark(center(start)));
    let b = screen(&mut h, center(start));
    h.press(b, PointerButton::Secondary);
    h.click_label("移除文字标记");
    assert!(!document(&h).pages[0].has_text_mark(center(start)));
    h.key(Key::A, Modifiers::COMMAND);
    h.frame(vec![Event::Copy]);
    assert_eq!(
        h.copied.as_deref(),
        Some(raw.replace("\r\n", "\n").as_str())
    );
    h.key(Key::Escape, Modifiers::NONE);
    assert!(h.painted("编辑 PDF", Rect::EVERYTHING).is_some());
    Ok(())
}

#[test]
fn reader_scrolls_freely_across_pages_and_horizontal_swipes_only_pan() {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Pdf));
    let tab = &mut h.app.tabs[0];
    tab.view.fit = false;
    tab.view.zoom = 2.5;
    tab.view.jump = true;
    h.idle();
    let wheel = |x, y| Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: vec2(x, y),
        modifiers: Modifiers::NONE,
    };
    let top = pdf_paper(&mut h);
    h.frame(vec![
        Event::PointerMoved(pos2(560., 380.)),
        Event::ScrollBegan,
        wheel(-97., -8000.),
    ]);
    h.idle();
    let bottom = pdf_paper(&mut h);
    assert!(bottom.top() < top.top() && bottom.left() < top.left());
    assert_eq!(h.tab().view.index, document(&h).pages.len() - 1);
    h.frame(vec![wheel(0., 95.)]);
    h.idle();
    let returned = pdf_paper(&mut h);
    assert!((returned.left() - bottom.left()).abs() < 1.);
    assert!((returned.top() - bottom.top() - 95.).abs() < 1.);
    h.frame(vec![wheel(0., 8000.)]);
    h.idle();
    assert_eq!(h.tab().view.index, 0);
    assert!((pdf_paper(&mut h).top() - top.top()).abs() < 1.);
    h.frame(vec![Event::ScrollBegan, wheel(-8_000., 0.)]);
    h.frame(vec![wheel(-120., 0.)]);
    h.idle();
    assert_eq!(h.tab().view.index, 0, "放大后横向滚动不应翻页");
    h.app.tabs[0].view.fit = true;
    h.idle();
    h.frame(vec![Event::ScrollBegan, wheel(-92., 0.)]);
    h.frame(vec![Event::ScrollEnded, wheel(-132., 0.)]);
    h.idle();
    assert_eq!(h.tab().view.index, 0, "连续滚动不应被横滑翻页打断");
    h.frame(vec![Event::ScrollBegan, wheel(92., 0.)]);
    h.idle();
    assert_eq!(h.tab().view.index, 0);
}

#[test]
fn reader_returns_after_jump_and_previews_extraction_range() -> Result<()> {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Pdf));
    h.key(Key::G, Modifiers::COMMAND);
    h.text("2");
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.tab().view.index, 1);
    h.click_label("返回");
    assert_eq!(h.tab().view.index, 0);
    h.click_label("前进");
    assert_eq!(h.tab().view.index, 1);
    let alt = Modifiers {
        alt: true,
        ..Modifiers::NONE
    };
    h.key(Key::ArrowLeft, alt);
    assert_eq!(h.tab().view.index, 0);
    h.key(Key::ArrowRight, alt);
    assert_eq!(h.tab().view.index, 1);
    h.key(Key::End, Modifiers::NONE);
    assert_eq!(h.tab().view.index + 1, document(&h).pages.len());
    h.key(Key::Home, Modifiers::NONE);
    assert_eq!(h.tab().view.index, 0);
    h.click_label("页面");
    h.click_label("提取页面…");
    h.key(Key::A, Modifiers::COMMAND);
    h.text("1，2-2");
    assert!(
        h.painted("将按原页序提取 2 页，自动去重", Rect::EVERYTHING)
            .is_some()
    );
    h.key(Key::A, Modifiers::COMMAND);
    h.text("0");
    h.key(Key::Enter, Modifiers::NONE);
    assert!(h.app.panel.is_none());
    h.key(Key::Escape, Modifiers::NONE);
    assert!(h.painted("另存为 PDF…", Rect::EVERYTHING).is_none());
    assert!(!h.tab().dirty());
    Ok(())
}

#[test]
fn pdf_image_export_dialog_validates_ranges_and_outputs_joined_jpg_at_minimum_size() -> Result<()> {
    let work = tempfile::tempdir()?;
    let path = work.path().join("原件.pdf");
    let bytes = Kind::Pdf.example().1;
    std::fs::write(&path, bytes)?;
    let mut h = Harness::new();
    h.size = vec2(830., 555.);
    h.run(Command::Path(path.clone()));
    h.wait_for(|t| matches!(t.body, Body::Pdf(_)));
    h.idle();
    h.click_label("页面");
    h.click_label("PDF 转图片…");
    h.idle();
    h.click_label("自定义");
    h.key(Key::A, Modifiers::COMMAND);
    h.text("0, 3");
    h.key(Key::Enter, Modifiers::NONE);
    assert!(h.app.panel.is_none(), "invalid pages must not be exported");
    h.key(Key::A, Modifiers::COMMAND);
    h.text("1，3");
    h.click_label("合成长图");
    h.click_label("JPG");
    h.click_label("灰度");
    h.click_label("96 DPI");
    h.click_label("精细");
    let until = Instant::now() + Duration::from_secs(10);
    let summary = "2 页拼成一张长图，存入新文件夹。重名自动编号，原件保持不变。";
    while h.painted(summary, Rect::EVERYTHING).is_none() {
        assert!(Instant::now() < until, "no valid image preview");
        h.frame(vec![]);
        std::thread::sleep(Duration::from_millis(4));
    }
    let ok = h.painted("选择输出目录…", Rect::EVERYTHING).unwrap();
    assert!(ok.y + 16. < h.size.y);
    h.click_label("选择输出目录…");
    let done = h
        .app
        .take_panel()
        .unwrap()
        .select_folder(work.path().into());
    h.app.complete_panel(&h.ctx, done);
    assert!(h.app.blocked() && !h.app.can_close());
    let until = Instant::now() + Duration::from_secs(15);
    while h.app.io.saving() {
        assert!(Instant::now() < until, "image export did not finish");
        h.frame(vec![]);
        std::thread::sleep(Duration::from_millis(4));
    }
    let image = image::open(work.path().join("原件-长图/长图.jpg"))?;
    assert_eq!(image.color(), image::ColorType::L8);
    assert!(image.height() > image.width());
    assert_eq!(std::fs::read(&path)?, bytes);
    assert!(!h.tab().dirty());
    Ok(())
}

#[test]
fn pdf_split_dialog_validates_boundaries_and_exports_an_unchanged_snapshot() -> Result<()> {
    let work = tempfile::tempdir()?;
    let path = work.path().join("原件.pdf");
    let bytes = Kind::Pdf.example().1;
    std::fs::write(&path, bytes)?;
    let mut h = Harness::new();
    h.run(Command::Path(path.clone()));
    h.wait_for(|t| matches!(t.body, Body::Pdf(_)));
    let finish = |h: &mut Harness| {
        let until = Instant::now() + Duration::from_secs(10);
        while h.app.io.saving() {
            assert!(Instant::now() < until, "split did not complete");
            h.frame(vec![]);
            std::thread::sleep(Duration::from_millis(4));
        }
    };
    for cancel in [true, false] {
        h.idle();
        h.click_label("页面");
        h.click_label("拆分 PDF…");
        h.idle();
        assert!(
            h.painted("将生成 3 个 PDF，存入新文件夹", Rect::EVERYTHING)
                .is_some()
        );
        h.click_label("指定分隔页");
        h.key(Key::A, Modifiers::COMMAND);
        h.text("3");
        h.key(Key::Enter, Modifiers::NONE);
        assert!(h.app.panel.is_none(), "last page cannot be a separator");
        h.key(Key::A, Modifiers::COMMAND);
        h.text("2");
        assert!(
            h.painted("将生成 2 个 PDF，存入新文件夹", Rect::EVERYTHING)
                .is_some()
        );
        h.click_label("选择输出目录…");
        let done = h
            .app
            .take_panel()
            .unwrap()
            .select_folder(work.path().into());
        h.app.complete_panel(&h.ctx, done);
        assert!(h.app.blocked() && !h.app.can_close());
        if cancel {
            h.app.io.split.as_ref().unwrap().cancel();
        }
        finish(&mut h);
        assert_eq!(std::fs::read(&path)?, bytes);
        assert!(!h.tab().dirty());
        assert_eq!(
            std::fs::read_dir(work.path())?.count(),
            if cancel { 1 } else { 2 }
        );
    }
    let first = std::fs::read(work.path().join("原件-拆分/001-002.pdf"))?;
    let last = std::fs::read(work.path().join("原件-拆分/003.pdf"))?;
    assert_eq!(native::Pdf::read(&first)?.pages.len(), 2);
    assert_eq!(
        native::Pdf::read(&last)?.pages[0].text(),
        document(&h).pages[2].text()
    );
    Ok(())
}

/// A real annotation page without a network request, font or image fixture.
fn pdf_link_example(signature_marker: bool) -> Result<native::Pdf> {
    use std::fmt::Write;
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Contents [] /Resources <<>> /Annots [5 0 R 6 0 R 7 0 R] >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Contents [] /Resources <<>> >>",
        "<< /Type /Annot /Subtype /Link /Rect [60 400 200 450] /Dest [4 0 R /XYZ 0 200 null] >>",
        "<< /Type /Annot /Subtype /Link /Rect [60 500 200 550] /A << /S /URI /URI (https://example.org/notes) >> >>",
        "<< /Type /Annot /Subtype /Link /Rect [60 600 200 650] /A << /S /URI /URI (file:///private/hidden) >> >>",
    ];
    if signature_marker {
        // Synthetic signature dictionary, sufficient to exercise the editor's
        // fail-closed policy without changing the native page permissions.
        objects.push("<< /Type /Sig /ByteRange [0 1 3 4] /Contents <00> >>");
    }
    let count = objects.len() + 1;
    let mut pdf = String::from("%PDF-1.4\n");
    let mut table = String::from("0000000000 65535 f \n");
    for (i, obj) in objects.iter().enumerate() {
        writeln!(table, "{:010} 00000 n ", pdf.len())?;
        writeln!(pdf, "{} 0 obj\n{obj}\nendobj", i + 1)?;
    }
    let end = pdf.len();
    writeln!(
        pdf,
        "xref\n0 {count}\n{table}trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{end}\n%%EOF"
    )?;
    native::Pdf::read(pdf.as_bytes())
}

#[test]
fn pdf_reader_defers_signature_check_until_edit_and_keeps_the_source_read_only() -> Result<()> {
    let mut h = Harness::new();
    let doc = pdf_link_example(true)?;
    let original = doc.bytes()?;
    h.app.add("签名.pdf".into(), None, Body::Pdf(doc));
    h.idle();
    h.key(Key::PageDown, Modifiers::NONE);
    h.key(Key::F, Modifiers::COMMAND);
    h.idle();
    h.key(Key::F, Modifiers::COMMAND);
    assert!(document(&h).edit_available(), "绘制或翻页触发了签名扫描");
    h.click_label("编辑 PDF");
    assert!(!document(&h).edit_available());
    assert!(!h.tab().view.pdf.editing() && !h.tab().dirty());
    assert_eq!(document(&h).bytes()?, original);
    Ok(())
}

#[test]
fn reader_links_return_and_never_open_web_without_confirmation() -> Result<()> {
    let mut h = Harness::new();
    h.app
        .add("链接.pdf".into(), None, Body::Pdf(pdf_link_example(false)?));
    h.idle();
    let origin = pdf_paper(&mut h).min;
    let zoom = h.tab().view.zoom;
    let at = |top| origin + vec2(90., top) * zoom;
    h.press(at(375.), PointerButton::Primary);
    assert_eq!(h.tab().view.index, 1);
    h.click_label("返回");
    assert_eq!(h.tab().view.index, 0);
    h.press(at(175.), PointerButton::Primary);
    assert!(h.opened_url.is_none() && h.painted("打开网页", Rect::EVERYTHING).is_none());
    h.press(at(275.), PointerButton::Primary);
    assert!(h.painted("https://example.org", Rect::EVERYTHING).is_some());
    assert!(h.opened_url.is_none());
    h.click_label("取消");
    assert!(h.opened_url.is_none());
    h.press(at(275.), PointerButton::Primary);
    h.click_label("打开网页");
    assert_eq!(h.opened_url.as_deref(), Some("https://example.org/notes"));
    assert!(!h.tab().dirty());
    Ok(())
}

#[test]
fn reader_reorders_rotates_and_duplicates_pages_as_a_new_document() -> Result<()> {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Pdf));
    let before = document(&h);
    let original = before.pages[0].text().to_owned();
    let [w, height] = before.pages[0].size();
    let n = before.pages.len();
    h.press(pos2(75., 175.), PointerButton::Secondary);
    h.click_label("向后移动一页");
    assert_eq!(h.tab().view.index, 1);
    assert_eq!(document(&h).pages[1].text(), original);
    h.click_label("页面");
    h.click_label("逆时针旋转 90°");
    h.click_label("页面");
    h.click_label("复制此页");
    assert_eq!(h.tab().view.index, 2);
    let output = native::Pdf::read(&document(&h).bytes()?)?;
    assert_eq!(output.pages.len(), n + 1);
    for p in &output.pages[1..=2] {
        assert_eq!(p.text(), original);
        assert_eq!(p.size(), [height, w]);
    }
    h.run(Command::Undo(false));
    assert_eq!(document(&h).pages.len(), n);
    Ok(())
}

#[test]
fn pdf_handwriting_undo_clear_place_and_reopen() -> Result<()> {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Pdf));
    let count = document(&h).items(0)?.len();
    h.click_label("手写签名");
    let center = h
        .painted("在这里按住鼠标或触控板签写", Rect::EVERYTHING)
        .context("签写板未打开")?;
    let draw = |h: &mut Harness, p: Location| {
        let mouse = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
            pressed,
        };
        let end = p + vec2(86., 22.);
        h.frame(vec![Event::PointerMoved(p)]);
        h.frame(vec![mouse(p, true)]);
        h.frame(vec![
            Event::PointerMoved(p + vec2(45., -13.)),
            Event::PointerMoved(end),
        ]);
        h.frame(vec![mouse(end, false)]);
        h.idle();
    };
    draw(&mut h, center);
    assert!(h.tab().view.pdf.has_pending());
    h.click_label("撤销一笔");
    assert!(!h.tab().view.pdf.has_pending());
    h.click_label("重做");
    assert!(h.tab().view.pdf.has_pending());
    h.click_label("清空");
    assert!(!h.tab().view.pdf.has_pending());
    h.click_label("蓝色");
    draw(&mut h, center - vec2(92., 10.));
    draw(&mut h, center + vec2(14., 5.));
    h.run(Command::Undo(false));
    assert!(h.tab().view.pdf.has_pending());
    h.run(Command::Undo(true));
    h.click_label("放置签名");
    assert!(h.painted("点击页面放置签名", Rect::EVERYTHING).is_some());
    assert_eq!(document(&h).items(0)?.len(), count);
    let temp = tempfile::tempdir()?;
    let file = temp.path().join("已签写.pdf");
    assert!(h.app.save_to(0, file.clone(), true, None).is_err());
    assert!(!file.exists());
    let paper = pdf_paper(&mut h);
    h.press(paper.center(), PointerButton::Primary);
    assert!(!h.tab().view.pdf.has_pending());
    assert_eq!(document(&h).items(0)?.len(), count + 1);
    assert!(h.painted("替换图片…", Rect::EVERYTHING).is_some());
    h.click_label("居中裁切");
    assert!(
        h.painted("等比填满原图框，裁去多余部分", Rect::EVERYTHING)
            .is_some()
    );
    assert!(h.app.save_to(0, file.clone(), true, None)?);
    let pdf = native::Pdf::read(&std::fs::read(&file)?)?;
    let stamp = pdf
        .items(0)?
        .iter()
        .find_map(|i| match &i.content {
            Content::Image(bytes) if matches!(i.id, Id::Added(_)) => Some(bytes),
            _ => None,
        })
        .context("签名图片未存入 PDF")?;
    let img = image::load_from_memory(stamp)?.into_rgba8();
    assert!(img.pixels().any(|p| p[3] == 0));
    assert!(img.pixels().any(|p| p[3] == 255 && p[2] > p[0]));
    assert!(img.width() > 500);
    h.run(Command::Undo(false));
    assert_eq!(document(&h).items(0)?.len(), count);
    h.run(Command::Undo(true));
    assert_eq!(document(&h).items(0)?.len(), count + 1);
    let center = pdf_paper(&mut h).center();
    h.press(center, PointerButton::Primary);
    h.press(center, PointerButton::Primary);
    assert!(h.app.panel.is_some(), "双击图片应请求打开替换对话框");
    assert_eq!(document(&h).items(0)?.len(), count + 1);
    Ok(())
}

#[test]
fn pdf_failed_replace_all_reveals_conflict_then_retries_without_retyping() -> Result<()> {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Pdf));
    let mut original = document(&h).clone();
    original.pages.insert(1, original.pages[0].clone());
    for (page, y, text) in [(0, 340., "room"), (1, 340., "room"), (1, 362., "keep")] {
        original.apply_item(
            page,
            None,
            Some(qingban::pdf_edit::Item {
                id: Id::New,
                rect: [60., y, 120., 22.],
                size: 16.,
                style: Default::default(),
                color: 0x126954,
                content: Content::Text(text.into()),
            }),
        )?;
    }
    let bytes = original.bytes()?;
    let tab = &mut h.app.tabs[0];
    tab.body = Body::Pdf(native::Pdf::read(&bytes)?);
    tab.view.edit();
    tab.record();
    let at = tab.at;
    h.key(Key::F, Modifiers::COMMAND);
    h.text("room");
    h.wait_for(|t| !t.view.find.busy());
    h.click_label("替换");
    h.text("room name with a second line");
    h.click_label("全部替换");
    assert_eq!(h.tab().view.index, 1);
    assert_eq!(h.tab().at, at);
    assert!(
        h.tab()
            .view
            .pdf
            .replacement_issue
            .is_some_and(|issue| issue.conflict.is_some())
    );
    assert!(h.painted("2 / 2", Rect::EVERYTHING).is_some());
    assert!(document(&h).bytes()? == bytes);
    h.text("hall");
    h.click_label("全部替换");
    h.wait_for(|t| !t.view.find.busy());
    assert!(h.tab().view.pdf.replacement_issue.is_none());
    let reopened = native::Pdf::read(&document(&h).bytes()?)?;
    assert!(
        reopened
            .pages
            .iter()
            .take(2)
            .all(|p| p.text().contains("hall"))
    );
    assert!(reopened.pages[1].text().contains("keep"));
    Ok(())
}

#[test]
fn pdf_continuous_scrolls_across_pages_and_selects_visible_neighbor() -> Result<()> {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Pdf));
    let tab = &mut h.app.tabs[0];
    if let Body::Pdf(d) = &mut tab.body {
        d.pages.insert(1, d.pages[0].clone());
        for _ in 0..80 {
            d.pages.push(d.pages[0].clone());
        }
    }
    tab.view.fit = false;
    tab.view.zoom = 0.5;
    tab.view.jump = true;
    h.idle();
    assert!(h.painted("单页阅读", Rect::EVERYTHING).is_none());
    assert!(h.painted("连续阅读", Rect::EVERYTHING).is_none());
    let papers = |h: &mut Harness| {
        let mut pages = h
            .rendered()
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Primitive::Picture(r, _) if r.width() > 200. => Some(*r),
                _ => None,
            })
            .collect::<Vec<_>>();
        pages.sort_by(|a, b| a.top().total_cmp(&b.top()));
        pages
    };
    let initial = papers(&mut h);
    assert!(initial.len() >= 2 && initial.len() <= 4);
    assert!(initial[0].bottom() < initial[1].top());
    let mid = initial[0].center();
    let wheel = |dy| Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: vec2(0., dy),
        modifiers: Modifiers::NONE,
    };
    h.frame(vec![
        Event::PointerMoved(mid),
        Event::ScrollBegan,
        wheel(-235.),
    ]);
    h.idle();
    let shifted = papers(&mut h);
    assert!((initial[0].top() - shifted[0].top() - 235.).abs() < 1.);
    assert_eq!(h.tab().view.index, 1);
    h.frame(vec![wheel(235.)]);
    h.idle();
    assert_eq!(h.tab().view.index, 0);
    let text = document(&h).pages[1].selectable_text()?;
    let mut at = None;
    for i in text.all() {
        let glyph = text.text(i..i + 1);
        if glyph.trim().is_empty() {
            continue;
        }
        let Some([x, y, w, height]) = text.rects(i..i + 1).first().copied() else {
            continue;
        };
        if w > 2. && y < 200. {
            at = Some(initial[1].min + vec2(x + w * 0.5, y + height * 0.5) * 0.5);
            break;
        }
    }
    let p = at.context("找不到第二页文字")?;
    h.press(p, PointerButton::Primary);
    assert_eq!(h.tab().view.index, 1);
    h.key(Key::A, Modifiers::COMMAND);
    h.frame(vec![Event::Copy]);
    assert_eq!(
        h.copied.as_deref(),
        Some(text.text(text.all()).replace("\r\n", "\n").as_str())
    );
    h.key(Key::Escape, Modifiers::NONE);
    // The active page starts below the top of the viewport. The editor
    // cannot scroll to a negative offset, but returning must restore it.
    h.click_label("编辑 PDF");
    h.click_label("完成编辑");
    h.idle();
    assert_eq!(h.tab().view.index, 1);
    assert!((papers(&mut h)[1].top() - initial[1].top()).abs() < 0.3);
    h.frame(vec![Event::PointerMoved(mid), wheel(-9500.)]);
    h.idle();
    assert!(h.tab().view.index > 12);
    assert!(
        h.tab()
            .view
            .rendered
            .keys()
            .filter(|(_, w)| *w > 210)
            .count()
            <= 4
    );
    h.app.tabs[0].view.zoom = 1.5;
    h.idle();
    h.frame(vec![Event::PointerMoved(mid), wheel(-7000.)]);
    assert!(h.tab().view.rendered.keys().all(|(_, w)| *w <= 480));
    h.idle();
    assert!(h.tab().view.rendered.keys().any(|(_, w)| *w > 480));
    assert!(!h.tab().dirty());
    Ok(())
}

#[test]
fn pdf_continuous_long_doc_preserves_page_anchor_and_reuses_pinched_bitmap() -> Result<()> {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Pdf));
    let tab = &mut h.app.tabs[0];
    let Body::Pdf(d) = &mut tab.body else {
        unreachable!()
    };
    d.pages = vec![d.pages[0].clone(); 100];
    d.pages[59].rotate();
    let [w, height] = d.pages[0].size();
    tab.view.fit = false;
    tab.view.zoom = 1.;
    tab.view.jump = true;
    h.idle();
    let sheet = pdf_paper_at;
    let pointer = pos2(674., 341.);
    let initial = sheet(&mut h, pointer);
    let travel = 60. * (height + 16.) + 58.;
    h.frame(vec![
        Event::PointerMoved(pointer),
        Event::ScrollBegan,
        Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0., -travel),
            modifiers: Modifiers::NONE,
        },
        Event::ScrollEnded,
    ]);
    for _ in 0..5 {
        h.idle();
    }
    let current = sheet(&mut h, pointer);
    assert_eq!(h.tab().view.index, 60);
    assert!(
        (current.top() - initial.top() + 58.).abs() < 0.2,
        "deferred previous-page size shifted the viewport: before={initial:?}, after={current:?}"
    );
    let original = h.tab().view.rendered[&(60, w.round() as usize)].0.clone();
    let at = (pointer - current.min) / current.size();
    for _ in 0..12 {
        h.frame(vec![Event::Magnify {
            delta: 0.055,
            smart: false,
        }]);
        h.frame(vec![]);
        let paper = sheet(&mut h, pointer);
        let target = paper.min + paper.size() * at;
        assert!(
            (target.y - pointer.y).abs() < 0.3,
            "pinch shifted the point on page 61"
        );
        assert_eq!(h.tab().view.index, 60);
        assert!(
            h.tab()
                .view
                .rendered
                .values()
                .any(|tex| std::sync::Arc::ptr_eq(&tex.0, &original)),
            "repainted the PDF while magnification was still active"
        );
    }
    // The previous landscape page becomes visible. Zoom immediately on
    // the next frame, before the new scroll extent has had an idle paint.
    let pan = |dy| {
        vec![
            Event::ScrollBegan,
            Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: vec2(0., dy),
                modifiers: Modifiers::NONE,
            },
            Event::ScrollEnded,
        ]
    };
    let point = pos2(756., 370.);
    let page = sheet(&mut h, point);
    let dy = initial.top() - page.top() + 62.;
    let rel = (point - page.min - vec2(0., dy)) / page.size();
    h.frame(pan(dy));
    h.frame(vec![
        Event::PointerMoved(point),
        Event::Magnify {
            delta: 0.09,
            smart: false,
        },
    ]);
    let page = sheet(&mut h, point);
    let drift = page.min + page.size() * rel - point;
    assert!(drift.x.abs() < 0.3 && drift.y.abs() < 0.3, "{drift:?}");
    assert_eq!(h.tab().view.index, 60);
    h.frame(pan(-120.));
    for _ in 0..6 {
        h.idle();
    }
    let settled = sheet(&mut h, pointer);
    assert!((settled.top() - page.top() + 120.).abs() < 0.2);
    let full = (w * h.tab().view.zoom).round() as usize;
    assert!(h.tab().view.rendered.contains_key(&(60, full)));
    h.click_label("编辑 PDF");
    h.idle();
    h.click_label("完成编辑");
    h.idle();
    let moved = sheet(&mut h, pointer).min - settled.min;
    assert!(moved.x.abs() < 0.3 && moved.y.abs() < 0.3, "{moved:?}");
    let previous = h.tab().view.rendered[&(60, full)].0.clone();
    h.frame(vec![
        Event::PointerMoved(pointer),
        Event::Magnify {
            delta: 0.09,
            smart: false,
        },
    ]);
    h.idle();
    assert!(std::sync::Arc::ptr_eq(
        &h.tab().view.rendered[&(60, full)].0,
        &previous
    ));
    h.click_label("编辑 PDF");
    h.idle();
    let edit = (w * h.tab().view.zoom).round() as usize;
    assert_ne!(edit, full);
    assert!(h.tab().view.rendered.contains_key(&(60, edit)));
    assert!(!h.tab().dirty());
    Ok(())
}

#[test]
fn pdf_fit_width_tracks_each_page_and_keeps_reading_position() {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Pdf));
    let tab = &mut h.app.tabs[0];
    let Body::Pdf(d) = &mut tab.body else {
        unreachable!()
    };
    d.pages = vec![d.pages[0].clone(); 96];
    d.pages[59].rotate();
    tab.view.sidebar = false;
    tab.view.goto(60);
    h.idle();
    let whole = pdf_paper(&mut h);
    h.click_label("页面");
    h.click_label("适应宽度");
    let wide = pdf_paper(&mut h);
    assert!(h.tab().view.fit && h.tab().view.pdf.width_mode);
    assert!(wide.width() > whole.width() && wide.height() > h.size.y);
    let p = pos2(604., 360.);
    let scroll = |dy| {
        vec![
            Event::PointerMoved(p),
            Event::ScrollBegan,
            Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: vec2(0., dy),
                modifiers: Modifiers::NONE,
            },
            Event::ScrollEnded,
        ]
    };
    h.frame(scroll(-180.));
    h.size.x -= 130.;
    h.idle();
    let resized = pdf_paper(&mut h);
    assert!((resized.width() - wide.width() + 130.).abs() < 0.3);
    assert!((wide.top() - resized.top() - 180. * resized.width() / wide.width()).abs() < 0.3);
    h.key(Key::G, Modifiers::COMMAND);
    h.text("62");
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.tab().view.index, 61);
    h.activate("zoom.out");
    assert!(!h.tab().view.fit);
    h.activate("zoom.fit");
    assert!(h.tab().view.fit && !h.tab().view.pdf.width_mode);
    h.size.x += 130.;
    h.click_label("返回");
    assert!(h.tab().view.fit && h.tab().view.pdf.width_mode);
    assert_eq!(h.tab().view.index, 60);
    assert!((pdf_paper_at(&mut h, p).top() - wide.top() + 180.).abs() < 0.3);
    h.size.x -= 130.;
    h.idle();
    let flow = pdf_paper(&mut h);
    assert!((flow.top() - resized.top()).abs() < 0.3);
    h.size.x += 130.;
    h.idle();
    let restored = pdf_paper(&mut h);
    assert!((restored.top() - wide.top() + 180.).abs() < 0.3);
    let smart = Event::Magnify {
        delta: 0.,
        smart: true,
    };
    h.frame(vec![Event::PointerMoved(p), smart.clone()]);
    assert!(!h.tab().view.fit);
    h.frame(vec![smart]);
    assert!(h.tab().view.fit && h.tab().view.pdf.width_mode);
    assert!((pdf_paper_at(&mut h, p).top() - restored.top()).abs() < 0.3);
    h.frame(scroll(330.));
    for _ in 0..4 {
        h.idle();
    }
    let pages = h
        .rendered()
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Primitive::Picture(r, _) if r.width() > 200. => Some(*r),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(pages.len(), 2);
    assert!(pages.iter().all(|r| (r.width() - wide.width()).abs() < 0.3));
    let portrait = pages.iter().find(|r| r.contains(p)).unwrap();
    let point = (p - portrait.min) / portrait.size();
    h.frame(vec![Event::Magnify {
        delta: 0.1,
        smart: false,
    }]);
    assert!(!h.tab().view.fit);
    let enlarged = pdf_paper_at(&mut h, p);
    let drift = enlarged.min + enlarged.size() * point - p;
    assert!(drift.x.abs() < 0.3 && drift.y.abs() < 0.3, "{drift:?}");
    h.press(p, PointerButton::Secondary);
    h.click_label("适应整页");
    assert!(h.tab().view.fit && !h.tab().view.pdf.width_mode);
    assert_eq!(h.tab().view.index, 60);
    assert!((pdf_paper_at(&mut h, p).height() - whole.height()).abs() < 0.3);
    assert!(!h.tab().dirty());
}

#[test]
fn pdf_continuous_drag_both_ways_marks_and_undoes_as_one_edit() -> Result<()> {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Pdf));
    let view = &mut h.app.tabs[0].view;
    view.fit = false;
    view.zoom = 0.4;
    view.jump = true;
    h.idle();
    let mut pages = h
        .rendered()
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Primitive::Picture(r, _) if r.width() > 180. => Some(*r),
            _ => None,
        })
        .collect::<Vec<_>>();
    pages.sort_by(|a, b| a.top().total_cmp(&b.top()));
    let first = document(&h).pages[0].selectable_text()?;
    let second = document(&h).pages[1].selectable_text()?;
    let sample = |map: &qingban::pdf_edit::PageText| {
        map.all()
            .filter_map(|i| {
                let [x, y, w, height] = map.rects(i..i + 1).first().copied()?;
                let at = [x + w * 0.5, y + height * 0.5];
                (w > 5. && y < 240. && map.nearest(at, false) == Some(i)).then_some((i, at))
            })
            .nth(3)
            .context("缺少可选择的文字")
    };
    let (i, a) = sample(&first)?;
    let (j, b) = sample(&second)?;
    let start = pages[0].min + vec2(a[0], a[1]) * 0.4;
    let end = pages[1].min + vec2(b[0], b[1]) * 0.4;
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    let expected = format!(
        "{}\n{}",
        first
            .text(i..first.all().end)
            .trim_end_matches(['\r', '\n']),
        second.text(0..j + 1)
    )
    .replace("\r\n", "\n");
    for (from, to) in [(start, end), (end, start)] {
        h.frame(vec![Event::PointerMoved(from)]);
        h.frame(vec![button(from, true)]);
        h.frame(vec![Event::PointerMoved(to)]);
        h.frame(vec![button(to, false)]);
        h.idle();
        h.frame(vec![Event::Copy]);
        assert_eq!(h.copied.take().as_deref(), Some(expected.as_str()));
    }
    h.press(start, PointerButton::Secondary);
    h.click_label("高亮");
    assert!(h.tab().dirty());
    let checked = native::Pdf::read(&document(&h).bytes()?)?;
    assert!(checked.pages[0].has_text_mark(a));
    assert!(checked.pages[1].has_text_mark(b));
    h.run(Command::Undo(false));
    assert!(!document(&h).pages[0].has_text_mark(a));
    assert!(!document(&h).pages[1].has_text_mark(b));
    Ok(())
}

#[test]
fn pdf_merge_dialog_inserts_ranges_as_one_edit_and_requires_a_copy() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let target = tmp.path().join("原稿.pdf");
    let source = tmp.path().join("要插入的材料.pdf");
    let copy = tmp.path().join("合并.pdf");
    let bytes = Kind::Pdf.example().1;
    for file in [&target, &source] {
        std::fs::write(file, bytes)?;
    }
    let mut h = Harness::new();
    h.size = vec2(832., 616.);
    h.run(Command::Path(target.clone()));
    h.wait_for(|t| matches!(t.body, Body::Pdf(_)));
    let old: Vec<_> = document(&h)
        .pages
        .iter()
        .map(|p| p.text().to_owned())
        .collect();
    let revision = h.tab().at;
    for cancel in [true, false] {
        let tab = &mut h.app.tabs[0];
        let Body::Pdf(doc) = &tab.body else {
            unreachable!()
        };
        pdf::merge_sources(doc, &mut tab.view, vec![source.clone()])?;
        let start = Instant::now();
        while h.painted("插入页面", Rect::EVERYTHING).is_none() {
            assert!(start.elapsed() < Duration::from_secs(8));
            std::thread::sleep(Duration::from_millis(8));
        }
        h.idle();
        if cancel {
            h.text("12");
            h.click_label("插入页面");
            assert_eq!(h.tab().at, revision);
            h.key(Key::Escape, Modifiers::NONE);
            assert!(!h.tab().dirty());
            continue;
        }
        h.text("1,3");
        h.click_label("指定页后");
        h.text("2");
        assert!(
            h.painted("将插入 2 页，合并后为第 3–4 页，共 5 页", Rect::EVERYTHING)
                .is_some()
        );
        h.click_label("插入页面");
    }
    h.wait_for(|t| matches!(&t.body,Body::Pdf(doc) if doc.pages.len()==5));
    assert_eq!(h.tab().at, revision + 1);
    assert_eq!(h.tab().view.index, 2);
    assert!(h.tab().assembling_pdf());
    assert!(h.app.save_to(0, target.clone(), true, None).is_err());
    h.run(Command::Undo(false));
    assert_eq!(document(&h).bytes()?, bytes);
    assert!(!h.tab().assembling_pdf());
    h.run(Command::Undo(true));
    assert!(h.tab().assembling_pdf());
    assert!(h.app.save_to(0, copy.clone(), true, None)?);
    let saved = native::Pdf::read(&std::fs::read(copy)?)?;
    for (page, i) in saved.pages.iter().zip([0, 1, 0, 2, 2]) {
        assert_eq!(page.text(), old[i]);
    }
    assert_eq!(std::fs::read(target)?, bytes);
    assert_eq!(std::fs::read(source)?, bytes);
    assert!(!h.tab().assembling_pdf());
    Ok(())
}

fn thumbs(h: &mut Harness) -> Vec<Rect> {
    let mut items = h
        .rendered()
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Primitive::Picture(r, _) if r.center().x < 170. && r.height() > 60. => Some(*r),
            _ => None,
        })
        .collect::<Vec<_>>();
    items.sort_by(|a, b| a.top().total_cmp(&b.top()));
    items
}
fn press(pos: Location, pressed: bool, modifiers: Modifiers) -> Event {
    Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers,
    }
}

#[test]
fn pdf_thumbnails_hold_group_while_scrolling_out_of_view_and_cancel_outside() {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Pdf));
    let tab = &mut h.app.tabs[0];
    let Body::Pdf(d) = &mut tab.body else {
        unreachable!()
    };
    d.pages = (0..15)
        .map(|i| {
            let mut page = d.pages[0].clone();
            page.notes.push(native::Note {
                x: 0.3,
                y: 0.1,
                text: i.to_string(),
                inline: false,
                size: 12.,
            });
            page
        })
        .collect();
    tab.view.jump = true;
    h.idle();
    let drag = |h: &mut Harness, from, to| {
        h.frame(vec![Event::PointerMoved(from)]);
        h.frame(vec![press(from, true, Modifiers::NONE)]);
        h.frame(vec![Event::PointerMoved(to)]);
    };
    h.click_label("编辑 PDF");
    let rail = thumbs(&mut h);
    let end = rail[1].center_bottom();
    drag(&mut h, rail[0].center(), end);
    h.frame(vec![press(end, false, Modifiers::NONE)]);
    assert!(
        !h.tab().dirty(),
        "thumbnail drag reordered pages while editing text"
    );
    h.click_label("完成编辑");
    let rail = thumbs(&mut h);
    let step = rail[1].top() - rail[0].top();
    let (start, second) = (rail[0].center(), rail[1].center());
    h.frame(vec![Event::PointerMoved(second)]);
    h.frame(vec![press(second, true, Modifiers::COMMAND)]);
    h.frame(vec![press(second, false, Modifiers::COMMAND)]);
    h.idle();
    let outside = pos2(414., second.y);
    drag(&mut h, start, outside);
    h.frame(vec![press(outside, false, Modifiers::NONE)]);
    assert!(!h.tab().dirty());
    let end = rail[1].center_bottom();
    drag(&mut h, start, end);
    h.frame(vec![
        Event::ScrollBegan,
        Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0., -step * 5.),
            modifiers: Modifiers::NONE,
        },
        Event::ScrollEnded,
    ]);
    h.idle();
    h.frame(vec![press(end, false, Modifiers::NONE)]);
    h.idle();
    let order: Vec<_> = document(&h)
        .pages
        .iter()
        .map(|p| p.notes[0].text.as_str())
        .collect();
    assert_eq!(&order[..8], ["2", "3", "4", "5", "6", "0", "1", "7"]);
    assert_eq!(h.tab().view.index, 6);
}

#[test]
fn pdf_thumbnails_pick_drag_rotate_extract_and_protect_original() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let source = tmp.path().join("原件.pdf");
    let copy = tmp.path().join("整理后.pdf");
    let bytes = Kind::Pdf.example().1;
    std::fs::write(&source, bytes)?;
    let mut h = Harness::new();
    h.run(Command::Path(source.clone()));
    h.wait_for(|t| matches!(t.body, Body::Pdf(_)));
    assert_eq!(document(&h).pages.len(), 3);
    let old: Vec<_> = document(&h)
        .pages
        .iter()
        .map(|p| p.text().to_string())
        .collect();
    let choose = |h: &mut Harness, i: usize, mods| {
        let at = thumbs(h)[i].center();
        h.frame(vec![Event::PointerMoved(at)]);
        h.frame(vec![press(at, true, mods)]);
        h.frame(vec![press(at, false, mods)]);
        h.idle();
    };
    choose(&mut h, 2, Modifiers::COMMAND);
    assert_eq!(h.tab().view.index, 2);
    assert!(!h.tab().dirty());
    h.click_label("提取");
    assert!(
        h.painted("将按原页序提取 2 页，自动去重", Rect::EVERYTHING)
            .is_some()
    );
    h.key(Key::Escape, Modifiers::NONE);
    let before = thumbs(&mut h);
    let (start, end) = (before[0].center(), before[1].center_bottom());
    h.frame(vec![Event::PointerMoved(start)]);
    h.frame(vec![press(start, true, Modifiers::NONE)]);
    h.frame(vec![Event::PointerMoved(end)]);
    h.frame(vec![press(end, false, Modifiers::NONE)]);
    h.idle();
    assert_eq!(document(&h).pages[0].text(), old[1]);
    assert_eq!(document(&h).pages[1].text(), old[0]);
    assert_eq!(document(&h).pages[2].text(), old[2]);
    let [w, height] = document(&h).pages[1].size();
    h.click_label("旋转");
    let reopened = native::Pdf::read(&document(&h).bytes()?)?;
    assert_eq!(reopened.pages[0].size(), [w, height]);
    assert_eq!(reopened.pages[1].size(), [height, w]);
    assert_eq!(reopened.pages[2].size(), [height, w]);
    h.key(Key::Delete, Modifiers::NONE);
    h.click_label("确认删除");
    assert!(h.tab().assembling_pdf());
    assert_eq!(document(&h).pages.len(), 1);
    assert!(h.app.save_to(0, source.clone(), false, None).is_err());
    assert!(h.app.save_to(0, copy.clone(), true, None)?);
    assert_eq!(std::fs::read(&source)?, bytes);
    assert_eq!(
        native::Pdf::read(&std::fs::read(&copy)?)?.pages[0].text(),
        old[1]
    );
    h.run(Command::Undo(false));
    assert_eq!(document(&h).pages.len(), 3);
    choose(&mut h, 1, Modifiers::NONE);
    choose(&mut h, 2, Modifiers::SHIFT);
    h.key(Key::D, Modifiers::COMMAND);
    assert_eq!(document(&h).pages.len(), 5);
    h.run(Command::Undo(false));
    assert_eq!(document(&h).pages.len(), 3);
    Ok(())
}

#[test]
fn pdf_sidebar_manages_native_bookmarks_and_undo() -> Result<()> {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Pdf));
    let before = document(&h).bytes()?;
    let stop = std::sync::atomic::AtomicBool::new(false);
    let original = document(&h)
        .search_source()?
        .outline(&stop)?
        .bookmarks
        .len();
    let wait = |h: &mut Harness, caption: &str| {
        let start = Instant::now();
        while h.painted(caption, Rect::EVERYTHING).is_none() {
            assert!(
                start.elapsed() < Duration::from_secs(4),
                "书签未显示 {caption}"
            );
            std::thread::sleep(Duration::from_millis(12));
        }
    };
    h.click_label("书签");
    h.click_label("添加书签");
    h.text("起点");
    h.click_label("添加");
    wait(&mut h, "起点");
    assert!(!h.tab().view.pdf.has_pending());
    assert_eq!(
        document(&h)
            .search_source()?
            .outline(&stop)?
            .bookmarks
            .len(),
        original + 1
    );
    h.run(Command::Undo(false));
    assert!(document(&h).bytes()? == before);
    h.run(Command::Undo(true));
    wait(&mut h, "起点");
    h.right("起点");
    h.click_label("重命名书签");
    h.text("行程路线");
    h.click_label("确定");
    wait(&mut h, "行程路线");
    h.key(Key::G, Modifiers::COMMAND);
    h.text("2");
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.tab().view.index, 1);
    h.right("行程路线");
    h.click_label("将目标设为当前页");
    h.click_label("设为当前页");
    h.wait_for(|t| !t.view.pdf.has_pending());
    let saved = native::Pdf::read(&document(&h).bytes()?)?;
    let outline = saved.search_source()?.outline(&stop)?;
    assert_eq!(outline.bookmarks.last().unwrap().title, "行程路线");
    assert_eq!(outline.bookmarks.last().unwrap().page, Some(1));
    wait(&mut h, "行程路线");
    h.right("行程路线");
    h.click_label("添加下级书签");
    h.text("步道方向");
    h.click_label("添加");
    wait(&mut h, "步道方向");
    let nested = native::Pdf::read(&document(&h).bytes()?)?;
    assert_eq!(
        nested
            .search_source()?
            .outline(&stop)?
            .bookmarks
            .last()
            .unwrap()
            .level,
        2
    );
    let row = h.painted("行程路线", Rect::EVERYTHING).unwrap();
    h.click(16., row.y);
    assert!(h.painted("步道方向", Rect::EVERYTHING).is_none());
    h.click(16., row.y);
    wait(&mut h, "步道方向");
    h.right("步道方向");
    h.click_label("删除书签");
    h.click_label("删除");
    h.wait_for(|t| !t.view.pdf.has_pending());
    wait(&mut h, "行程路线");
    h.right("行程路线");
    h.click_label("删除书签");
    h.click_label("删除");
    h.wait_for(|t| !t.view.pdf.has_pending());
    let reopened = native::Pdf::read(&document(&h).bytes()?)?;
    assert_eq!(
        reopened.search_source()?.outline(&stop)?.bookmarks.len(),
        original
    );
    assert_eq!(reopened.pages.len(), saved.pages.len());
    h.key(Key::A, Modifiers::COMMAND);
    h.key(Key::D, Modifiers::COMMAND);
    h.click_label("添加");
    h.wait_for(|t| !t.view.pdf.has_pending());
    let saved = native::Pdf::read(&document(&h).bytes()?)?;
    let outline = saved.search_source()?.outline(&stop)?;
    let last = outline.bookmarks.last().unwrap();
    assert!(last.point.is_some() && last.page == Some(1) && !last.title.is_empty());
    Ok(())
}

mod form_sample {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/engine/src/pdf_edit/forms/fixture.rs"
    ));
}

#[test]
fn pdf_acroform_click_tab_undo_and_save() -> Result<()> {
    use qingban::pdf_edit::FormValue::{Selected, Text};
    let temp = tempfile::tempdir()?;
    let src = temp.path().join("交互.pdf");
    let input = form_sample::bytes();
    std::fs::write(&src, &input)?;
    let mut h = Harness::new();
    h.run(Command::Path(src.clone()));
    h.wait_for(|t| matches!(t.body, Body::Pdf(_)));
    let begin = |h: &mut Harness| {
        h.click_label("填写表单");
        let start = Instant::now();
        while h.painted("完成填写", Rect::EVERYTHING).is_none() {
            assert!(start.elapsed() < Duration::from_secs(5), "未进入填写模式");
            std::thread::sleep(Duration::from_millis(10));
        }
        h.idle();
    };
    begin(&mut h);
    h.text("林晓");
    assert!(h.tab().view.pdf.has_pending());
    h.key(Key::Tab, Modifiers::NONE);
    h.key(Key::Space, Modifiers::NONE);
    assert!(h.painted("已选中", Rect::EVERYTHING).is_some());
    h.run(Command::Undo(false));
    assert!(h.painted("选中此项", Rect::EVERYTHING).is_some());
    h.run(Command::Undo(true));
    assert!(h.painted("已选中", Rect::EVERYTHING).is_some());
    let before = h.tab().view.zoom;
    h.frame(vec![
        Event::PointerMoved(pos2(627., 384.)),
        Event::Magnify {
            delta: 0.2,
            smart: false,
        },
    ]);
    h.idle();
    assert!(h.tab().view.zoom > before);
    let at = pdf_paper(&mut h).min + vec2(120., 190.) * h.tab().view.zoom;
    h.press(at, PointerButton::Primary);
    h.key(Key::Tab, Modifiers::NONE);
    h.click_label("Beijing");
    h.click_label("Shanghai");
    h.key(Key::Tab, Modifiers::NONE);
    assert_eq!(h.tab().view.index, 1);
    h.text("第一行\n第二行");
    h.key(Key::Tab, Modifiers::SHIFT);
    assert_eq!(h.tab().view.index, 0);
    h.click_label("完成填写");
    h.wait_for(|t| !t.view.pdf.has_pending());
    assert!(h.tab().dirty());
    h.run(Command::Undo(false));
    assert!(document(&h).bytes()? == input);
    h.run(Command::Undo(true));
    assert!(h.app.save_to(0, src.clone(), false, None)?);
    let saved = std::fs::read(&src)?;
    let reopened = native::Pdf::read(&saved)?;
    let form = reopened.form_input()?.read()?;
    assert_eq!(
        form.fields()
            .iter()
            .map(|f| f.value.clone())
            .collect::<Vec<_>>(),
        [
            Text("林晓".into()),
            Selected(Some(0)),
            Selected(Some(1)),
            Selected(Some(1)),
            Text("第一行\n第二行".into())
        ]
    );
    begin(&mut h);
    h.text(&"超".repeat(41));
    assert!(h.app.save_to(0, src.clone(), false, None).is_err());
    assert!(h.tab().dirty());
    h.click_label("取消");
    h.click_label("放弃修改");
    assert!(!h.tab().dirty());
    assert_eq!(std::fs::read(&src)?, saved);
    Ok(())
}

#[test]
fn pdf_page_trim_drag_preview_save_undo_and_restore() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("裁边.pdf");
    let mut h = Harness::new();
    h.size = vec2(840., 628.);
    h.run(Command::Example(Kind::Pdf));
    let before = document(&h).bytes()?;
    let start_size = document(&h).pages[0].size();
    let other = document(&h).pages[1].render(240)?;
    let preview = |h: &mut Harness| {
        let start = Instant::now();
        loop {
            if let Some(r) = h.rendered().shapes.iter().find_map(|s| match &s.shape {
                Primitive::Picture(r, _) if s.order == Order::Dialog && r.height() > 90. => {
                    Some(*r)
                }
                _ => None,
            }) {
                h.idle();
                return r;
            }
            assert!(
                start.elapsed() < Duration::from_secs(6),
                "页面裁边没有实际预览"
            );
            std::thread::sleep(Duration::from_millis(12));
        }
    };
    h.click_label("页面");
    h.click_label("页面裁边…");
    h.idle();
    h.click_label("全部页");
    assert!(h.painted("已选 3 页", Rect::EVERYTHING).is_some());
    h.click_label("1-3");
    h.key(Key::A, Modifiers::COMMAND);
    h.text("1,3");
    assert!(h.painted("已选 2 页", Rect::EVERYTHING).is_some());
    let paper = preview(&mut h);
    let mouse = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    let a = paper.left_top() + vec2(4., 4.);
    let b = a + paper.size() * 0.17;
    h.frame(vec![Event::PointerMoved(a)]);
    h.frame(vec![mouse(a, true)]);
    h.frame(vec![Event::PointerMoved(b)]);
    h.frame(vec![mouse(b, false)]);
    h.idle();
    assert_eq!(document(&h).pages[0].size(), start_size);
    h.click_label("应用裁边");
    h.wait_for(|t| !t.view.pdf.has_pending());
    let cropped = document(&h).pages[0].size();
    assert!(cropped[0] < start_size[0] * 0.9 && cropped[1] < start_size[1] * 0.9);
    assert!(document(&h).pages[1].render(240)? == other);
    assert!(document(&h).pages[2].size()[0] < start_size[0]);
    h.run(Command::Undo(false));
    assert!(document(&h).bytes()? == before);
    h.run(Command::Undo(true));
    assert!(h.app.save_to(0, path.clone(), true, None)?);
    let reopened = native::Pdf::read(&std::fs::read(&path)?)?;
    assert_eq!(reopened.pages[0].size(), cropped);
    h.click_label("页面");
    h.click_label("页面裁边…");
    h.click_label("恢复原页");
    h.click_label("全部页");
    preview(&mut h);
    h.click_label("确认恢复");
    h.wait_for(|t| !t.view.pdf.has_pending());
    assert_eq!(document(&h).pages[0].size(), start_size);
    assert!(document(&h).pages[1].render(240)? == other);
    assert_eq!(document(&h).pages[2].size(), start_size);
    Ok(())
}

#[test]
fn pdf_watermark_numbering_preview_range_and_undo() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("页码.pdf");
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Pdf));
    let wait_preview = |h: &mut Harness| {
        let start = Instant::now();
        while !h.rendered().shapes.iter().any(|s| matches!(&s.shape,
            Primitive::Picture(r,_) if r.width()>105. && r.width()<300. && r.center().x>560. && r.height()<300.)) {
            assert!(start.elapsed()<Duration::from_secs(5),"缺少实际页面预览");
            std::thread::sleep(Duration::from_millis(15));
        }
        h.idle();
    };
    let original = document(&h).bytes()?;
    let page2 = document(&h).pages[1].render(320)?;
    h.click_label("页面");
    h.click_label("水印…");
    h.idle();
    h.text("待审核");
    h.click_label("当前");
    assert!(h.painted("已选 1 页，共 3 页", Rect::EVERYTHING).is_some());
    wait_preview(&mut h);
    let zoom = h.tab().view.zoom;
    h.frame(vec![
        Event::PointerMoved(pos2(627., 384.)),
        Event::Magnify {
            delta: 0.4,
            smart: false,
        },
        Event::ScrollBegan,
        Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(-120., 0.),
            modifiers: Modifiers::NONE,
        },
    ]);
    h.idle();
    assert_eq!(h.tab().view.zoom, zoom, "弹窗遮挡的文件不响应手势");
    assert_eq!(h.tab().view.index, 0);
    h.click_label("应用到所选页");
    h.wait_for(|t| !t.view.pdf.has_pending());
    assert!(h.tab().dirty());
    assert!(document(&h).pages[1].render(320)? == page2);
    h.run(Command::Undo(false));
    assert!(document(&h).bytes()? == original);
    h.run(Command::Undo(true));
    h.click_label("页面");
    h.click_label("页眉页脚与页码…");
    h.idle();
    h.click_label("1-3");
    h.key(Key::A, Modifiers::COMMAND);
    h.text("1,3");
    assert!(h.painted("已选 2 页，共 3 页", Rect::EVERYTHING).is_some());
    wait_preview(&mut h);
    h.click_label("应用到所选页");
    h.wait_for(|t| !t.view.pdf.has_pending());
    assert!(h.app.save_to(0, file.clone(), true, None)?);
    let pdf = native::Pdf::read(&std::fs::read(file)?)?;
    assert!(pdf.pages[1].render(320)? == page2);
    for i in [0, 2] {
        let text = pdf.pages[i].text().split_whitespace().collect::<String>();
        assert!(text.contains(&format!("第{}页/共3页", i + 1)));
        assert_eq!(text.contains("待审核"), i == 0);
    }
    Ok(())
}

#[test]
fn pdf_replacement_preview_keeps_photo_upright_and_is_cancellable() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("换图.pdf");
    let photo = dir.path().join("新图.png");
    let mut output = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(120, 80).write_to(&mut output, image::ImageFormat::Png)?;
    let source = qingban::export::images(&[Picture::from_bytes(output.into_inner())?])?;
    let mut rotated = native::Pdf::read(&source)?;
    rotated.pages[0].rotate();
    let original = rotated.bytes()?;
    std::fs::write(&path, &original)?;
    let image = image::RgbaImage::from_fn(30, 80, |x, y| {
        image::Rgba([(x * 7) as u8, (y * 3) as u8, 38, 255])
    });
    image.save(&photo)?;
    let mut h = Harness::new();
    h.size = vec2(830., 616.);
    h.run(Command::Path(path.clone()));
    h.wait_for(|t| matches!(t.body, Body::Pdf(_)));
    let id = document(&h)
        .items(0)?
        .iter()
        .find(|it| matches!(it.id, Id::OriginalImage(_)))
        .unwrap()
        .id;
    let wait = |h: &mut Harness| {
        let start = Instant::now();
        while !h.rendered().shapes.iter().any(
            |s| matches!(&s.shape,Primitive::Text(t) if t.paragraph.text().starts_with("替换后 ")),
        ) {
            assert!(start.elapsed() < Duration::from_secs(8), "未生成替换预览");
            std::thread::sleep(Duration::from_millis(12));
        }
        h.idle();
    };
    let revision = h.tab().at;
    for cancel in [true, false] {
        let tab = &mut h.app.tabs[0];
        let Body::Pdf(d) = &tab.body else {
            unreachable!()
        };
        pdf::focus_item(d, &mut tab.view, id);
        pdf::replacement_source(d, &mut tab.view, photo.clone())?;
        wait(&mut h);
        if cancel {
            h.click_label("居中裁切");
            wait(&mut h);
            h.click_label("取消");
            assert!(!h.tab().view.pdf.has_pending());
            assert_eq!(h.tab().at, revision);
            assert_eq!(document(&h).bytes()?, original);
        } else {
            h.click_label("应用换图");
        }
    }
    assert_eq!(h.tab().at, revision + 1);
    assert!(document(&h).crop_input(0, id)?.load()?.thumbnail() == image);
    assert_eq!(std::fs::read(&path)?, original);
    h.run(Command::Undo(false));
    assert_eq!(document(&h).bytes()?, original);
    h.run(Command::Undo(true));
    assert!(h.app.save_to(0, path.clone(), false, None)?);
    let saved = native::Pdf::read(&std::fs::read(path)?)?;
    assert!(saved.crop_input(0, id)?.load()?.thumbnail() == image);
    Ok(())
}

#[test]
fn pdf_crop_drag_keeps_only_selected_pixels_and_undo_restores_original() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("裁切.pdf");
    let img = image::RgbImage::from_fn(120, 80, |x, y| {
        image::Rgb([(x * 2) as u8, (y * 3) as u8, 100])
    });
    let mut output = std::io::Cursor::new(Vec::new());
    img.write_to(&mut output, image::ImageFormat::Png)?;
    let input = qingban::export::images(&[qingban::Picture::from_bytes(output.into_inner())?])?;
    std::fs::write(&path, &input)?;
    let mut h = Harness::new();
    h.size = vec2(840., 628.);
    h.run(Command::Path(path.clone()));
    h.wait_for(|t| matches!(t.body, Body::Pdf(_)));
    let id = document(&h)
        .items(0)?
        .iter()
        .find(|it| matches!(it.id, Id::OriginalImage(_)))
        .unwrap()
        .id;
    h.click_label("编辑 PDF");
    h.idle();
    let center = pdf_paper(&mut h).center();
    h.press(center, PointerButton::Primary);
    h.click_label("裁切图片…");
    let start = Instant::now();
    while h.painted("应用裁切", Rect::EVERYTHING).is_none() {
        assert!(start.elapsed() < Duration::from_secs(5), "未打开裁切窗口");
        std::thread::sleep(Duration::from_millis(15));
    }
    h.idle();
    let canvas = h
        .rendered()
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Primitive::Picture(r, _) if r.width() > 200. => Some((s.order, *r)),
            _ => None,
        })
        .max_by_key(|(order, _)| *order)
        .unwrap()
        .1;
    let mouse = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    let a = canvas.left_top();
    let b = a + canvas.size() * 0.25;
    h.frame(vec![Event::PointerMoved(a)]);
    h.frame(vec![mouse(a, true)]);
    h.frame(vec![Event::PointerMoved(b)]);
    h.frame(vec![mouse(b, false)]);
    h.idle();
    let hint = "保留 90 × 60 像素    拖动四角裁切，拖动框内移动，方向键微调";
    assert!(h.painted(hint, Rect::EVERYTHING).is_some());
    h.click_label("撤销");
    assert!(h.painted(hint, Rect::EVERYTHING).is_none());
    h.click_label("重做");
    assert!(h.painted(hint, Rect::EVERYTHING).is_some());
    h.click_label("右转");
    h.click_label("应用裁切");
    h.wait_for(|t| !t.view.pdf.has_pending());
    assert!(h.tab().dirty());
    let crop = document(&h).crop_input(0, id)?.load()?;
    assert_eq!(crop.dimensions(0), [60, 90]);
    h.run(Command::Undo(false));
    assert!(document(&h).bytes()? == input);
    h.run(Command::Undo(true));
    assert!(h.app.save_to(0, path.clone(), false, None)?);
    let pdf = native::Pdf::read(&std::fs::read(path)?)?;
    assert!(crop.thumbnail() == pdf.crop_input(0, id)?.load()?.thumbnail());
    Ok(())
}

#[test]
fn pdf_review_filter_locate_edit_undo_and_reopen() -> Result<()> {
    use qingban::pdf_edit::{ReviewKind, ReviewValue};
    fn reviews(d: &native::Pdf) -> Result<Vec<qingban::pdf_edit::Review>> {
        Ok(d.search_source()?
            .reviews(&std::sync::atomic::AtomicBool::new(false))?
            .entries)
    }
    let temp = tempfile::tempdir()?;
    let file = temp.path().join("批注原件.pdf");
    let mut d = native::Pdf::read(Kind::Pdf.example().1)?;
    for (page, kind, text) in [
        (0, ReviewKind::Note, "第一页提醒"),
        (1, ReviewKind::Text, "第二页建议"),
    ] {
        d.add_review(
            page,
            [120., 150.],
            kind,
            ReviewValue {
                text: text.to_string(),
                color: 0x133931,
                size: 14.,
            },
        )?;
    }
    std::fs::write(&file, d.bytes()?)?;
    let mut h = Harness::new();
    h.size = vec2(830., 555.);
    h.run(Command::Path(file));
    h.wait_for(|t| matches!(t.body, Body::Pdf(_)));
    h.press(pos2(480., 278.), PointerButton::Secondary);
    h.click_label("批注列表");
    h.wait_for(|t| t.view.pdf.reviews_loaded());
    let visible = |h: &mut Harness, name: &str| h.painted(name, Rect::EVERYTHING).is_some();
    assert!(visible(&mut h, "第一页提醒") && visible(&mut h, "第二页建议"));
    h.click_label("全部页面");
    h.click_label("当前页");
    assert!(visible(&mut h, "第一页提醒") && !visible(&mut h, "第二页建议"));
    h.click_label("当前页");
    h.click_label("全部页面");
    h.click_label("全部类型");
    h.click_label("文字批注");
    assert!(!visible(&mut h, "第一页提醒") && visible(&mut h, "第二页建议"));
    h.click_label("搜索批注内容或作者");
    h.text("未出现");
    assert!(!visible(&mut h, "第二页建议"));
    h.key(Key::A, Modifiers::COMMAND);
    h.text("建议");
    h.click_label("第二页建议");
    assert_eq!(h.tab().view.index, 1);
    h.click_label("第二页建议");
    h.key(Key::A, Modifiers::COMMAND);
    h.text("已确认建议");
    assert!(h.tab().view.pdf.has_pending());
    h.click_label("应用");
    h.wait_for(|t| t.view.pdf.reviews_loaded());
    h.click_label("已确认建议");
    h.click_label("删除批注");
    assert_eq!(reviews(document(&h))?.len(), 1);
    h.run(Command::Undo(false));
    assert_eq!(reviews(document(&h))?.len(), 2);
    let copy = temp.path().join("审阅.pdf");
    assert!(h.app.save_to(0, copy.clone(), true, None)?);
    let saved = native::Pdf::read(&std::fs::read(copy)?)?;
    let rows = reviews(&saved)?;
    assert_eq!(rows[0].value.text, "第一页提醒");
    assert_eq!(rows[1].value.text, "已确认建议");
    Ok(())
}
