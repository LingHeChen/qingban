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
