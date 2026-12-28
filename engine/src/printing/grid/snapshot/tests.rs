use super::*;
use crate::office::sheet::Merge;

fn book() -> Result<Book> {
    let Body::Sheet(book) = Body::read(crate::Kind::Sheet, crate::Kind::Sheet.template().to_vec())?
    else {
        unreachable!()
    };
    Ok(book)
}

#[test]
fn snapshot_preserves_grid_geometry_merges_and_formula_warnings_in_view_order() -> Result<()> {
    let mut book = book()?;
    let sh = &mut book.sheets[0];
    sh.set((0, 0), "标题".into());
    sh.merge_cells((0, 0), (1, 1), Merge::Cells)?;
    sh.set((3, 0), "=1/0".into());
    sh.set((2, 0), "=1/0".into());
    sh.set((3, 2), "=1/0".into());
    for (at, color) in [((0, 0), 0x00dd00), ((3, 0), 0xee00ee)] {
        let mut style = sh.style(at);
        style.fill = Some(color);
        sh.set_style(at, style);
    }
    for col in 0..3 {
        sh.set_width(col, 80.);
    }
    sh.set_row_heights(0..4, Some(24.));
    sh.set_rows_hidden(2..3, true)?;
    sh.set_columns_hidden(2..3, true)?;
    let width = ((160. + sh.column_width(3)) * 2.) as u32;
    let view = SheetView {
        index: 0,
        selection: Some(((0, 0), (3, 3))),
        filtered: Some(Arc::new(vec![3, 2, 0, 1])),
    };
    let before = book.bytes()?;
    let stop = AtomicBool::new(false);
    let snap = sheet_snapshot(&book, &view, true, &stop)?;
    assert_eq!(snap.formulas.unavailable, 1);
    assert_eq!(snap.formulas.first.unwrap().at, (3, 0));
    assert_eq!((snap.width, snap.height), (width, 192));
    let image = image::load_from_memory(&snap.png)?.into_rgba8();
    assert_eq!(image.dimensions(), (width, 192));
    // The last explicitly selected column is blank but still part of the
    // picture. The hidden row and column are absent, including their errors.
    assert!(image.get_pixel(10, 10)[1] < 20);
    assert!(image.get_pixel(290, 160)[1] > 190 && image.get_pixel(290, 160)[0] < 20);
    assert_eq!(image.get_pixel(width - 18, 150).0, [255; 4]);
    let plain = sheet_snapshot(&book, &view, false, &stop)?;
    assert_ne!(plain.png, snap.png);
    assert_eq!(book.bytes()?, before);
    Ok(())
}

#[test]
fn snapshot_wraps_text_and_refuses_broken_ranges_before_rasterizing() -> Result<()> {
    let mut book = book()?;
    let sh = &mut book.sheets[0];
    sh.set((0, 0), "第一行\n第二行\n第三行".into());
    let mut style = sh.style((0, 0));
    style.wrap = true;
    sh.set_style((0, 0), style);
    sh.merge_cells((1, 0), (2, 1), Merge::Cells)?;
    let stop = AtomicBool::new(false);
    let mut view = SheetView {
        selection: Some(((0, 0), (0, 0))),
        ..Default::default()
    };
    let snap = sheet_snapshot(&book, &view, false, &stop)?;
    assert!(snap.height > 90);
    for last in [(ROWS - 1, COLS - 1), (1, 1), (0, 100)] {
        view.selection = Some(((0, 0), last));
        assert!(sheet_snapshot(&book, &view, true, &stop).is_err());
    }
    view.selection = Some(((0, 0), (1, 1)));
    view.filtered = Some(Arc::new(vec![2, 1]));
    assert!(sheet_snapshot(&book, &view, true, &stop).is_err());
    view.filtered = Some(Arc::new(vec![0, ROWS]));
    assert!(sheet_snapshot(&book, &view, true, &stop).is_err());
    stop.store(true, Relaxed);
    assert_eq!(
        sheet_snapshot(&book, &view, true, &stop)
            .err()
            .unwrap()
            .to_string(),
        "已取消"
    );
    Ok(())
}
