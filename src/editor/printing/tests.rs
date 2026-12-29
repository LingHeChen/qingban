use super::*;

fn done(session: &mut Preview, app: &mut App, ctx: &CanvasContext) {
    let start = Instant::now();
    loop {
        session.poll(ctx, app);
        if session.job.is_none() && session.refresh.is_none() {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn exporting_a_selection_is_independent_and_cancellable() -> Result<()> {
    let ctx = CanvasContext::default();
    let mut app = App::new(&ctx);
    let mut body = Body::read(Kind::Word, Kind::Word.template().to_vec())?;
    let Body::Word(d) = &mut body else {
        unreachable!()
    };
    d.lines[0].text = "BeforeExampleAfter".to_owned();
    app.add("test.docx".to_owned(), None, body);
    app.tabs[0].view.word_range = Some((0, 6..13));
    let mut s = Preview::new(&app.tabs[0], true)?;
    s.selected_text = true;
    done(&mut s, &mut app, &ctx);
    assert!(s.ready(), "{:?}", s.error);
    let text = s.pdf_page().unwrap().text().trim();
    assert_eq!(text, "Example");
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("slice.pdf");
    s.output(&mut app, Target::File(path.clone(), None), s.selection()?)?;
    s.job.as_ref().unwrap().cancel();
    done(&mut s, &mut app, &ctx);
    assert!(!path.exists());
    s.output(&mut app, Target::File(path.clone(), None), s.selection()?)?;
    done(&mut s, &mut app, &ctx);
    let actual = native::Pdf::read(&std::fs::read(&path)?)?;
    assert_eq!(actual.pages[0].text().trim(), "Example");
    let Body::Word(d) = &app.tabs[0].body else {
        unreachable!()
    };
    assert_eq!(d.lines[0].text, "BeforeExampleAfter");
    Ok(())
}

#[test]
fn staged_output_waits_for_formula_review() -> Result<()> {
    let ctx = CanvasContext::default();
    let mut app = App::new(&ctx);
    let mut body = Body::read(Kind::Sheet, Kind::Sheet.template().to_vec())?;
    let Body::Sheet(book) = &mut body else {
        unreachable!()
    };
    book.sheets[0].set((0, 0), "=1/0".into());
    app.add("复核.xlsx".into(), None, body);
    let mut s = Preview::new(&app.tabs[0], true)?;
    done(&mut s, &mut app, &ctx);
    let folder = tempfile::tempdir()?;
    let path = folder.path().join("复核.pdf");
    s.output(&mut app, Target::File(path.clone(), None), s.selection()?)?;
    done(&mut s, &mut app, &ctx);
    assert!(!path.exists());
    let (target, data, report) = s.review.take().expect("error in exported formula");
    assert_eq!((report.cached, report.unavailable), (0, 1));
    assert_eq!(report.first.as_ref().unwrap().at, (0, 0));
    app.tabs[0].view.grid.select((1, 1));
    app.review_formula(0, &report);
    assert_eq!(app.tabs[0].view.grid.at, (0, 0));
    s.finish(&mut app, Ready::Output(target, data))?;
    assert!(
        native::Pdf::read(&std::fs::read(path)?)?.pages[0]
            .text()
            .contains("#DIV/0!")
    );
    Ok(())
}

#[test]
fn changed_destination_is_never_overwritten() -> Result<()> {
    let ctx = CanvasContext::default();
    let mut app = App::new(&ctx);
    let body = Body::read(Kind::Sheet, Kind::Sheet.example().1.to_vec())?;
    app.add("test.xlsx".to_owned(), None, body);
    let mut s = Preview::new(&app.tabs[0], true)?;
    done(&mut s, &mut app, &ctx);
    assert!(s.ready(), "{:?}", s.error);
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("report.pdf");
    s.output(&mut app, Target::File(path.clone(), None), s.selection()?)?;
    std::fs::write(&path, b"external change")?;
    done(&mut s, &mut app, &ctx);
    assert_eq!(std::fs::read(&path)?, b"external change");
    assert!(
        s.message
            .is_some_and(|(message, error)| error && message.contains("已改变"))
    );
    Ok(())
}

#[test]
fn pdf_whole_print_keeps_the_live_snapshot_until_the_dialog_closes() -> Result<()> {
    let ctx = CanvasContext::default();
    let mut app = App::new(&ctx);
    app.add(
        "原稿.pdf".into(),
        None,
        Body::read(Kind::Pdf, Kind::Pdf.example().1.to_vec())?,
    );
    let mut preview = Preview::new(&app.tabs[0], false)?;
    let retained = Rc::downgrade(preview.original.as_ref().unwrap());
    preview.submit(&mut app, Action::Print)?;
    drop(preview);
    let request = app.take_panel().context("未创建系统打印请求")?;
    assert!(retained.upgrade().is_some());
    // Dropping the request exercises the lifetime without opening a printer.
    drop(request);
    assert!(retained.upgrade().is_none());
    Ok(())
}

#[test]
fn pdf_subset_uses_original_order_size_and_edits() -> Result<()> {
    let ctx = CanvasContext::default();
    let mut app = App::new(&ctx);
    let mut body = Body::read(Kind::Pdf, Kind::Pdf.example().1.to_vec())?;
    let Body::Pdf(p) = &mut body else {
        unreachable!()
    };
    p.pages[1].rotate();
    app.add("edited.pdf".into(), None, body);
    let mut s = Preview::new(&app.tabs[0], false)?;
    s.go(1);
    s.choice = PageChoice::Current;
    let size = s.pdf_page().unwrap().size();
    assert!(size[0] > size[1]);
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("second.pdf");
    s.output(&mut app, Target::File(path.clone(), None), s.selection()?)?;
    let out = native::Pdf::read(&std::fs::read(path)?)?;
    assert_eq!(out.pages.len(), 1);
    assert_eq!(out.pages[0].size(), size);
    assert!(out.pages[0].text().contains("随身物品"));
    Ok(())
}

#[test]
fn giant_sheet_defaults_to_current_page_and_newer_options_win() -> Result<()> {
    let ctx = CanvasContext::default();
    let mut app = App::new(&ctx);
    let mut body = Body::read(Kind::Sheet, Kind::Sheet.template().to_vec())?;
    let Body::Sheet(b) = &mut body else {
        unreachable!()
    };
    b.sheets[0].set((800_000, 9), "End".into());
    app.add("large.xlsx".to_owned(), None, body);
    let mut s = Preview::new(&app.tabs[0], false)?;
    s.poll(&ctx, &mut app);
    s.settings.paper = Paper::A3;
    s.change(true);
    s.settings.paper = Paper::Letter;
    s.change(true);
    done(&mut s, &mut app, &ctx);
    assert!(s.total() > 1000);
    assert_eq!(s.choice, PageChoice::Current);
    assert_eq!(s.selection()?, vec![0]);
    assert_eq!(s.pdf_page().unwrap().size(), [792., 612.]);
    s.go(s.total() - 1);
    done(&mut s, &mut app, &ctx);
    assert_eq!(s.selection()?, vec![s.total() - 1]);
    assert!(s.pdf_page().unwrap().text().contains("End"));
    Ok(())
}

#[test]
fn print_images_keep_selected_sheet_pages_and_require_formula_review() -> Result<()> {
    let ctx = CanvasContext::default();
    let mut app = App::new(&ctx);
    let mut body = Body::read(Kind::Sheet, Kind::Sheet.template().to_vec())?;
    let Body::Sheet(book) = &mut body else {
        unreachable!()
    };
    let sh = &mut book.sheets[0];
    sh.set((0, 0), "First".into());
    sh.set((2, 1), "=1/0".into()); // omitted page
    sh.set((5, 0), "Unsaved".into());
    sh.set((5, 1), "=1/0".into());
    sh.set((5, 2), "=1/0".into()); // outside the selected cells
    app.add("账单.xlsx".into(), None, body);
    let grid = &mut app.tabs[0].view.grid;
    grid.select((0, 0));
    grid.at = (5, 1);
    let mut preview = Preview::new(&app.tabs[0], false)?;
    preview.settings.grid.scope = Scope::Selection;
    preview.settings.grid.repeat = 0;
    preview.settings.grid.breaks = "3,5".into();
    preview.settings.landscape = false;
    preview.choice = PageChoice::Custom;
    preview.range = "1,3".into();
    done(&mut preview, &mut app, &ctx);
    assert_eq!(preview.selection()?, vec![0, 2]);
    app.preview = Some(preview);

    let frame = |app: &mut App, events| {
        ctx.run(
            FrameInput {
                time: Some(ctx.frame_id() as f64 / 60.),
                screen_rect: Some(Rect::from_min_size(Location::ZERO, vec2(830., 552.))),
                events,
                ..Default::default()
            },
            |ctx| app.draw_print(ctx),
        )
    };
    let find = |app: &mut App, name: &str| {
        let start = Instant::now();
        loop {
            let view = frame(app, vec![]);
            if let Some(pos) = view.shapes.iter().find_map(|s| {
                let Primitive::Text(t) = &s.shape else {
                    return None;
                };
                let pos = t.visual_bounding_rect().center();
                (s.clip_rect.contains(pos) && t.paragraph.text().trim_end() == name).then_some(pos)
            }) {
                break pos;
            }
            assert!(start.elapsed() < Duration::from_secs(8), "找不到 {name}");
            std::thread::sleep(Duration::from_millis(4));
        }
    };
    let click = |app: &mut App, name: &str| {
        let pos = find(app, name);
        frame(app, vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(
                app,
                vec![Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                }],
            );
        }
        frame(app, vec![]);
    };
    assert!(find(&mut app, "导出 PDF").y > 480.);
    assert!(find(&mut app, "打印…").y > 480.);
    assert!(find(&mut app, "导出图片").x > 600.);
    click(&mut app, "导出图片");
    find(&mut app, "仍然导出图片");
    assert!(app.panel.is_none());
    let (_, data, report) = app.preview.as_ref().unwrap().review.as_ref().unwrap();
    assert_eq!(report.unavailable, 1);
    assert_eq!(report.first.as_ref().unwrap().at, (5, 1));
    let reviewed = native::Pdf::read(data)?;
    assert!(reviewed.pages[1].text().contains("Unsaved"));
    click(&mut app, "仍然导出图片");
    click(&mut app, "96 DPI");
    find(
        &mut app,
        "按原页码生成 2 张图片，存入新文件夹。重名自动编号，原件保持不变。",
    );
    click(&mut app, "选择输出目录…");
    let folder = tempfile::tempdir()?;
    let done = app
        .take_panel()
        .unwrap()
        .select_folder(folder.path().into());
    app.complete_panel(&ctx, done);
    assert!(app.io.saving() && !app.can_close());
    let until = Instant::now() + Duration::from_secs(15);
    while app.io.saving() {
        assert!(Instant::now() < until);
        frame(&mut app, vec![]);
        std::thread::sleep(Duration::from_millis(4));
    }
    let dir = folder.path().join("账单-图片");
    assert_eq!(std::fs::read_dir(folder.path())?.count(), 1);
    assert_eq!(std::fs::read_dir(&dir)?.count(), 2);
    assert!(dir.join("001.png").is_file());
    let last = image::open(dir.join("003.png"))?.into_rgb8();
    let width = (reviewed.pages[1].size()[0] * (96. / 72.)).round() as usize;
    let (size, rgba) = reviewed.pages[1].render(width)?;
    assert_eq!(
        (last.width(), last.height()),
        (size[0] as u32, size[1] as u32)
    );
    assert!(
        last.pixels()
            .zip(rgba.chunks_exact(4))
            .all(|(pixel, src)| pixel.0 == src[..3])
    );
    assert_eq!(app.tabs.len(), 1);
    assert_eq!(app.preview.unwrap().selection()?, vec![0, 2]);
    Ok(())
}
