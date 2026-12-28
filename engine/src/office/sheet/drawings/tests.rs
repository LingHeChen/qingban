use super::*;

#[test]
fn chart_cross_sheet_formulas_follow_edits_and_keep_unavailable_points() -> Result<()> {
    let mut book = Book::read(Package::new(crate::Kind::Sheet.template().to_vec())?)?;
    let i = book.add_sheet();
    book.sheets[i].set((0, 0), "23".into());
    let sheet = &mut book.sheets[0];
    sheet.paste((0, 0), "城市\t收入\n杭州\t23\n北京\t52")?;
    let chart = sheet.chart_from_range((0, 0), (2, 1), ChartKind::Column)?;
    sheet.insert_graphic((0, 4), Graphic::chart(chart))?;
    let pkg = Package::new(book.bytes()?)?;
    let path = "xl/worksheets/sheet1.xml";
    let xml = pkg
        .xml(path)?
        .replace(
            "<v>23</v>",
            &format!("<f>'{}'!$A$1</f><v>23</v>", book.sheets[i].name),
        )
        .replace("<v>52</v>", "<f>UNSUPPORTED(A1)</f><v>52</v>");
    let mut book = Book::read_directory(
        Package::new(pkg.save(Changes::from([(path.into(), xml.into_bytes())]))?)?,
        &LoadProgress::default(),
    )?;
    let values = |items: &[SheetDrawing]| {
        let Graphic::Chart(chart) = items[0].object.graphic() else {
            panic!("chart missing")
        };
        chart.series[0].values.clone()
    };
    // The active sheet can be a dependency. Saving must still refresh a
    // chart on a sheet that was never opened in the editor.
    let mut cold = book.clone();
    cold.sheets[i].set((0, 0), "42".into());
    assert!(!cold.sheets[0].initialized());
    let saved = Book::read(Package::new(cold.bytes()?)?)?;
    assert_eq!(values(&saved.drawings(0)), [Some(42.), Some(52.)]);
    assert!(book.sheets[0].is_formula((2, 1)));
    book.sheets[0].set((5, 0), "收入".into());
    assert_eq!(
        values(&book.sheets[0].linked_drawings(&[], &book.sheets[1..])),
        [Some(23.), Some(52.)]
    );
    book.sheets[i].set((0, 0), "123".into());
    assert_eq!(
        values(&book.sheets[0].linked_drawings(&[], &book.sheets[1..])),
        [Some(123.), Some(52.)]
    );
    let moved = book.change_sheet(0, SheetAction::Position(1), &AtomicBool::new(false))?;
    let mut reopened = Book::read(Package::new(moved.bytes()?)?)?;
    assert_eq!(values(&reopened.drawings(1)), [Some(123.), Some(52.)]);
    reopened.sheets[1].set((2, 1), String::new());
    assert_eq!(values(&reopened.drawings(1)), [Some(123.), None]);
    Ok(())
}
