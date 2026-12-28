use super::*;
fn blank() -> Result<Book> {
    Book::read(Package::new(crate::Kind::Sheet.template().to_vec())?)
}

#[test]
fn move_overlap_retargets_formulas_and_keeps_native_styles() -> Result<()> {
    let stop = AtomicBool::new(false);
    let mut source = blank()?;
    let linked = source.add_sheet();
    let sheet = &mut source.sheets[0];
    sheet.paste((0, 0), "7\t=$A$1+A1\t=\"\"")?;
    let mut style = sheet.style((0, 1));
    style.bold = true;
    style.fill = Some(0x106a28);
    sheet.set_style((0, 1), style);
    let name = sheet.name.clone();
    source.sheets[linked].set((0, 0), format!("=SUM('{name}'!$A$1:B1)"));
    let raw = source.bytes()?;
    for paged in [false, true] {
        let mut book = Book::read_directory(Package::new(raw.clone())?, &LoadProgress::default())?;
        Arc::get_mut(&mut book.sheets[0].base)
            .unwrap()
            .pending
            .as_mut()
            .unwrap()
            .paged = paged;
        let (sheets, changed, end, count) = CellBlock::dragged(
            book.sheets.clone(),
            0,
            ((0, 1), (0, 0)),
            (0, 1),
            false,
            &stop,
        )?;
        assert!(changed && sheets[0].complete());
        assert_eq!(sheets[0].data().paged.is_some(), paged);
        assert_eq!((end, count), ((0, 2), 1));
        assert_eq!(book.sheets[0].input((0, 0)), "7");
        book.sheets = sheets;
        let reopened = Book::read(Package::new(book.bytes()?)?)?;
        let saved = &reopened.sheets[0];
        assert_eq!(saved.input((0, 0)), "");
        assert_eq!(saved.input((0, 1)), "7");
        assert_eq!(saved.input((0, 2)), "=$B$1+B1");
        assert_eq!(saved.style((0, 2)), style);
        assert_eq!(
            reopened.sheets[linked].input((0, 0)),
            format!("=SUM('{name}'!$B$1:C1)")
        );
    }
    Ok(())
}

#[test]
fn copy_counts_only_changed_contents_including_overlapping_formulas() -> Result<()> {
    let mut book = blank()?;
    let stop = AtomicBool::new(false);
    book.sheets[0].paste((0, 0), "001\t=A1+$B$1\t=B1+$B$1\t=A1")?;
    let (sheets, changed, end, count) = CellBlock::dragged(
        book.sheets.clone(),
        0,
        ((0, 0), (0, 1)),
        (0, 1),
        true,
        &stop,
    )?;
    assert_eq!((changed, end, count), (true, (0, 2), 1));
    assert_eq!(book.sheets[0].input((0, 1)), "=A1+$B$1");
    book.sheets = sheets;
    let reopened = Book::read(Package::new(book.bytes()?)?)?;
    let sheet = &reopened.sheets[0];
    assert_eq!(sheet.literal_text((0, 0)), "001");
    assert_eq!(sheet.literal_text((0, 1)), "001");
    assert_eq!(sheet.input((0, 2)), "=B1+$B$1");
    assert_eq!(sheet.input((0, 3)), "=A1");
    Ok(())
}

#[test]
fn drag_aborts_for_unavailable_destinations_and_sparse_csv_growth() -> Result<()> {
    let mut sh = Sheet::default();
    sh.set((0, 0), "12".into());
    sh.set_rows_hidden(1..2, true)?;
    sh.set_columns_hidden(1..2, true)?;
    sh.merge_cells((2, 2), (2, 3), Merge::Cells)?;
    sh.set_validation(
        &[((3, 2), (3, 2))],
        Some(Validation::new(ValidationKind::Whole(1., 4.))),
    )?;
    let stop = AtomicBool::new(false);
    let drag =
        |last, to, copy| CellBlock::dragged(vec![sh.clone()], 0, ((0, 0), last), to, copy, &stop);
    for copy in [false, true] {
        for at in [(1, 0), (0, 1), (2, 2), (3, 2), (0, COLS), (ROWS, 0)] {
            assert!(drag((0, 0), at, copy).is_err(), "{at:?}");
        }
        assert!(drag((100_000, 0), (0, 2), copy).is_err());
        assert!(drag((0, 1), (0, 2), copy).is_err());
        assert!(!drag((0, 0), (0, 0), copy)?.1);
    }
    stop.store(true, Relaxed);
    assert!(drag((0, 0), (0, 3), false).is_err());
    assert_eq!(sh.input((0, 0)), "12");
    stop.store(false, Relaxed);
    let csv = Book::csv("x\n".repeat(4097).into_bytes(), &LoadProgress::default())?;
    let err = CellBlock::dragged(
        csv.sheets,
        0,
        ((0, 0), (4096, 0)),
        (0, COLS - 1),
        true,
        &stop,
    )
    .err()
    .unwrap();
    assert!(err.to_string().contains("索引"));
    Ok(())
}

#[test]
fn drag_protects_plain_cached_cells_inside_array_outputs() -> Result<()> {
    let path = "xl/worksheets/sheet1.xml";
    let pkg = Package::new(crate::Kind::Sheet.template().to_vec())?;
    let xml = pkg.xml(path)?.replace("<sheetData></sheetData>",
        r#"<sheetData><row r="1"><c r="A1"><f t="array" ref="A1:B1">1+1</f><v>2</v></c><c r="B1"><v>2</v></c><c r="C1"><v>4</v></c></row></sheetData>"#);
    let source = pkg.save(Changes::from([(path.into(), xml.into_bytes())]))?;
    let stop = AtomicBool::new(false);
    for paged in [true, false] {
        let mut b = Book::read_directory(Package::new(source.clone())?, &LoadProgress::default())?;
        Arc::get_mut(&mut b.sheets[0].base)
            .unwrap()
            .pending
            .as_mut()
            .unwrap()
            .paged = paged;
        let err = CellBlock::dragged(b.sheets.clone(), 0, ((0, 2), (0, 2)), (0, 1), true, &stop)
            .err()
            .unwrap();
        assert!(err.to_string().contains("A1:B1"));
        assert_eq!(b.sheets[0].input((0, 1)), "2");
    }
    Ok(())
}
