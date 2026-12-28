use super::*;
const PATH: &str = "xl/worksheets/sheet1.xml";
fn fixture(extra: &str, paged: bool) -> Result<Book> {
    let pkg = Package::new(include_bytes!("../../../../assets/blank.xlsx").to_vec())?;
    let data = r#"<sheetData><row r="1"><c r="A1"><v>4</v></c><c r="B1"><v>-5</v></c></row><row r="2"><c r="A2"><v>7</v></c><c r="B2"><v>5</v></c></row></sheetData>"#;
    let xml = pkg
        .xml(PATH)?
        .replace("<sheetData></sheetData>", &format!("{data}{extra}"));
    let pkg = Package::new(pkg.save(Changes::from([(PATH.into(), xml.into_bytes())]))?)?;
    let mut book = Book::read_directory(pkg, &LoadProgress::default())?;
    if paged {
        Arc::get_mut(&mut book.sheets[0].base)
            .unwrap()
            .pending
            .as_mut()
            .unwrap()
            .paged = true;
    }
    book.sheets[0].finish_index(&AtomicBool::new(false))?;
    assert_eq!(book.sheets[0].data().paged.is_some(), paged);
    Ok(book)
}
fn output(book: &Book, at: Coord) -> Result<ConditionalOutput> {
    let stats = book.conditional_statistics(0, &AtomicBool::new(false))?;
    Ok(book.sheets[0].conditional_output(at, &mut Calc::workbook(book, 0), &stats))
}
#[test]
fn conditional_threshold_preserves_foreign_rules_and_validation_in_both_writers() -> Result<()> {
    let custom = r#"<conditionalFormatting sqref="C1:C100"><cfRule type="expression" priority="9"><formula>LEN(C1)&gt;5</formula></cfRule></conditionalFormatting>"#;
    let validation = r#"<dataValidations count="1"><dataValidation type="whole" sqref="E1:E10"><formula1>1</formula1><formula2>20</formula2></dataValidation></dataValidations>"#;
    for paged in [false, true] {
        let mut b = fixture(&format!("{custom}{validation}"), paged)?;
        let s = &mut b.sheets[0];
        assert!(s.set_conditional(
            &[((0, 0), (ROWS - 1, 0))],
            Some((Condition::Value(Comparison::Greater, 5., 0.), Accent::Red))
        )?);
        assert!(s.set_conditional(&[((1, 0), (1, 2))], None).is_err());
        assert_eq!(s.edit_count(), 1);
        assert_eq!(output(&b, (0, 0))?.fill, None);
        assert_eq!(output(&b, (1, 0))?.fill, Some(Accent::Red.colors().0));
        let pkg = Package::new(b.bytes()?)?;
        let xml = pkg.xml(PATH)?;
        assert!(xml.contains(custom) && xml.contains(validation));
        assert!(xml.contains(r#"sqref="A1:A1048576""#));
        assert!(xml.find("greaterThan").unwrap() < xml.find("dataValidations").unwrap());
        assert!(xml.len() < 5000);
        let styles = pkg.xml(STYLE)?;
        let mut b = Book::read(pkg)?;
        assert_eq!(output(&b, (1, 0))?.fill, Some(Accent::Red.colors().0));
        let s = &mut b.sheets[0];
        assert!(s.set_conditional(&[((2, 0), (8, 0))], None)?);
        assert!(s.set_conditional(
            &[((0, 3), (2, 3))],
            Some((Condition::Duplicate, Accent::Red))
        )?);
        s.set((0, 0), "9".into());
        let pkg = Package::new(b.bytes()?)?;
        assert_eq!(pkg.xml(STYLE)?, styles, "reuse dxf");
        let xml = pkg.xml(PATH)?;
        assert!(xml.contains("A1:A2 A10:A1048576"), "{xml}");
        let b = Book::read(pkg)?;
        assert_eq!(output(&b, (0, 0))?.fill, Some(Accent::Red.colors().0));
        assert!(b.sheets[0].condition_label((3, 0)).is_none());
        assert!(b.sheets[0].condition_label((9, 0)).is_some());
    }
    Ok(())
}
#[test]
fn conditional_duplicate_data_bars_and_scale_follow_edits_and_formulas() -> Result<()> {
    let mut b = fixture("", false)?;
    let s = &mut b.sheets[0];
    s.set((2, 0), "=A1+3".into());
    s.set((0, 2), "Foo".into());
    s.set((1, 2), "foo".into());
    s.set((2, 2), "bar".into());
    s.set_conditional(
        &[((0, 0), (2, 0)), ((0, 2), (2, 2))],
        Some((Condition::Duplicate, Accent::Green)),
    )?;
    s.set_conditional(
        &[((0, 1), (1, 1))],
        Some((Condition::DataBar, Accent::Blue)),
    )?;
    s.set_conditional(
        &[((0, 3), (1, 3))],
        Some((Condition::ColorScale, Accent::Amber)),
    )?;
    s.set((0, 3), "0".into());
    s.set((1, 3), "45".into());
    let mut b = Book::read(Package::new(b.bytes()?)?)?;
    let green = Some(Accent::Green.colors().0);
    for (r, c, expected) in [
        (0, 0, None),
        (1, 0, green),
        (2, 0, green),
        (0, 2, green),
        (1, 2, green),
        (2, 2, None),
    ] {
        assert_eq!(output(&b, (r, c))?.fill, expected, "{r}, {c}");
    }
    assert_eq!(
        output(&b, (0, 1))?.bar,
        Some((Accent::Blue.colors().2, 0., 0.5))
    );
    assert_eq!(
        output(&b, (1, 1))?.bar,
        Some((Accent::Blue.colors().2, 0.5, 1.))
    );
    assert_eq!(output(&b, (0, 3))?.fill, Some(0xf5f9fc));
    assert_eq!(output(&b, (1, 3))?.fill, Some(Accent::Amber.colors().2));
    b.sheets[0].set((0, 0), "8".into());
    assert_eq!(output(&b, (1, 0))?.fill, None);
    assert!(b.conditional_statistics(0, &AtomicBool::new(true)).is_err());
    Ok(())
}

#[test]
fn conditional_paged_group_uses_saved_values_with_edit_overlay() -> Result<()> {
    let mut b = fixture("", true)?;
    let column = [((0, 0), (ROWS - 1, 0))];
    let s = &mut b.sheets[0];
    s.set((8500, 0), "4".into());
    s.set_conditional(&column, Some((Condition::Duplicate, Accent::Green)))?;
    assert_eq!(output(&b, (0, 0))?.fill, Some(Accent::Green.colors().0));
    b.sheets[0].set((0, 0), "8".into());
    assert_eq!(output(&b, (8500, 0))?.fill, None);
    b.sheets[0].set((1, 0), "8".into());
    assert_eq!(output(&b, (0, 0))?.fill, Some(Accent::Green.colors().0));
    Ok(())
}
