use super::*;

fn csv(text: &str) -> Result<Book> {
    Book::csv(text.as_bytes().to_vec(), &Default::default())
}

#[test]
fn compound_bills_preserve_boundaries_and_apply_exact_tolerance_without_rounding() -> Result<()> {
    let left = csv(
        "订单,货号,金额\n12,3,5.01\n1,23,2.9899\n1,002,3.005\n1,,5\n=Q,09,6\n7,X,10\n7,X,12\n",
    )?;
    let right = csv("商品,金额,单号\n23,3,1\n3,5,12\n002,3.01,1\n09,6,=Q\nX,10,7\n")?;
    let a = Side {
        value: Some(2),
        ..Side::default()
    };
    let b = Side {
        key: 2,
        value: Some(1),
        ..Side::default()
    };
    let mut options = Options {
        mode: Mode::Amount,
        extra_keys: vec![(1, 0)],
        tolerance: "0.01".into(),
    };
    let p = Progress::default();
    let r = left.reconcile_with(&right, a, b, &options, &p)?;
    assert_eq!(
        (r.matched, r.within, r.changed, r.blank, r.duplicate),
        (1, 2, 1, 1, 3)
    );
    assert_eq!(r.net.as_deref(), Some("-0.0051"));
    assert_eq!(r.count(Selection::Differences), 5);
    assert_eq!(r.samples(Some(Status::Within))[1].diff, "-0.005");
    let book = r.to_selected_book(Selection::Only(Status::Within), &p)?;
    let saved = Book::read(Package::workbook(book.bytes()?)?)?;
    let sh = &saved.sheets[0];
    assert_eq!(sh.extent(), (2, 7));
    assert_eq!(
        (sh.input((0, 1)), sh.input((0, 2))),
        ("订单".into(), "货号".into())
    );
    assert_eq!(sh.input((1, 4)), "3");
    assert_eq!(sh.input((2, 2)), "002");
    assert_eq!(sh.input((2, 7)), "-0.005");
    let all = r.to_book(false, &p)?;
    assert_eq!(all.sheets[0].input((5, 1)), "=Q");
    assert!(!all.sheets[0].is_formula((5, 1)));
    options.tolerance = "-0.1".into();
    assert!(left.reconcile_with(&right, a, b, &options, &p).is_err());
    options.tolerance.clear();
    options.extra_keys.push((0, 1));
    assert!(left.reconcile_with(&right, a, b, &options, &p).is_err());
    Ok(())
}

#[test]
fn physical_rows_exact_amounts_and_no_pairing_of_duplicates_survive_editable_export() -> Result<()>
{
    let left = csv(
        "账单\n编号,金额\n0007,10000000000000000.000001\n7,99\nsame,\"1,020.00\"\ndup,6\ndup,7\n,12\nbad,nope\n,\n=unsafe,5\nhidden,1\nfraction,9.997\nfailed,8\nformula,3.25",
    )?;
    let mut right = Book::read(Package::workbook(crate::Kind::Sheet.template().to_vec())?)?;
    let sh = &mut right.sheets[0];
    sh.paste((0,1), "金额\t编号\n1020\tsame\n10000000000000000.000000\t0007\n6\tdup\n4\tbad\n1\thidden\n10.004\tfraction\n=1/0\tfailed\n=13/4\tformula\n5\textra")?;
    sh.set_rows_hidden(5..6, true)?;
    let mut style = sh.style((6, 1));
    style.set_decimal_places(2);
    sh.set_style((6, 1), style);
    let right_before = right.bytes()?;
    let left_before = left.bytes()?;
    let a = Side {
        header: 1,
        key: 0,
        value: Some(1),
        sheet: 0,
    };
    let b = Side {
        header: 0,
        key: 2,
        value: Some(1),
        sheet: 0,
    };
    let progress = Progress::default();
    for paged in [false, true] {
        let mut source = Book::read_directory(
            Package::workbook(right_before.clone())?,
            &Default::default(),
        )?;
        Arc::get_mut(&mut source.sheets[0].base)
            .unwrap()
            .pending
            .as_mut()
            .unwrap()
            .paged = paged;
        let report = left.reconcile(&source, a, b, Mode::Amount, &progress)?;
        assert_eq!(source.sheets[0].data().paged.is_some(), paged);
        assert_eq!(
            (report.left_rows, report.right_rows, report.skipped),
            (12, 9, 1)
        );
        assert_eq!(progress.rows.load(Relaxed), 22);
        assert_eq!(
            (
                report.matched,
                report.changed,
                report.left_only,
                report.right_only
            ),
            (3, 2, 2, 1)
        );
        assert_eq!((report.duplicate, report.blank, report.invalid), (3, 1, 2));
        assert_eq!(report.net.as_deref(), Some("-0.006999"));
        assert_eq!(report.formulas.unavailable, 1);
        let first = &report.preview[0];
        assert_eq!(
            (&*first.key, first.left_row, first.right_row, &*first.diff),
            ("0007", Some(3), Some(3), "0.000001")
        );
        assert!(
            report
                .preview
                .iter()
                .any(|r| r.key == "fraction" && r.diff == "-0.007")
        );
        assert!(
            report
                .preview
                .iter()
                .filter(|r| r.key == "dup")
                .all(|r| r.status == Status::Duplicate
                    && r.left_row.is_none() != r.right_row.is_none())
        );
        let only = report.to_book(true, &progress)?;
        assert_eq!(only.sheets[0].extent(), (11, 6));
        let mut all = report.to_book(false, &progress)?;
        let out = &mut all.sheets[0];
        assert_eq!(out.extent(), (14, 6));
        assert_eq!(out.input((1, 1)), "0007");
        assert_eq!(out.input((1, 4)), "10000000000000000.000001");
        assert_eq!(out.input((1, 6)), "0.000001");
        assert_eq!(out.input((8, 1)), "=unsafe");
        assert!(!out.is_formula((8, 1)));
        assert_eq!(out.input((12, 5)), "3.25");
        assert!(!out.is_formula((12, 5)));
        assert!(out.set((1, 0), "已核实".into()));
        let saved = Book::read(Package::workbook(all.bytes()?)?)?;
        assert_eq!(saved.sheets[0].input((1, 0)), "已核实");
        assert_eq!(saved.sheets[0].input((1, 1)), "0007");
    }
    assert_eq!(left.bytes()?, left_before);
    assert_eq!(right.sheets[0].input((7, 1)), "=1/0");
    Ok(())
}

#[test]
fn text_mode_is_exact_and_different_sheets_keep_physical_keys_and_cancellation() -> Result<()> {
    let mut source = Book::read(Package::workbook(crate::Kind::Sheet.template().to_vec())?)?;
    source.sheets[0].paste((0, 0), "编号\t值\nA\t1\nB\t2\nC\t3")?;
    let mut second = Sheet {
        name: "第二张".to_owned(),
        ..Default::default()
    };
    second.paste((0, 0), "编号\t值\nA\t1.0\nB\t2\nC\t3")?;
    source.sheets.push(second);
    let a = Side {
        value: Some(1),
        ..Default::default()
    };
    let b = Side { sheet: 1, ..a };
    let progress = Progress::default();
    let report = source.reconcile(&source, a, b, Mode::Text, &progress)?;
    assert_eq!((report.matched, report.changed), (2, 1));
    assert!(report.net.is_none());
    assert_eq!(report.preview[0].key, "A");
    let by_key = source.reconcile(&source, a, b, Mode::Key, &progress)?;
    assert_eq!(by_key.matched, 3);
    assert!(by_key.to_book(true, &progress).is_err());
    assert!(
        source
            .reconcile(
                &source,
                a,
                Side {
                    value: Some(0),
                    ..b
                },
                Mode::Amount,
                &progress
            )
            .is_err()
    );
    progress.stop.store(true, Relaxed);
    assert!(
        source
            .reconcile(&source, a, b, Mode::Key, &progress)
            .is_err()
    );
    assert!(report.to_book(false, &progress).is_err());
    Ok(())
}

#[test]
fn decimal_alignment_rejects_ambiguous_grouping_and_never_rounds() {
    for (a, b, want) in [
        ("3779.080365", "3779.080673", "-0.000308"),
        ("1.00000000000000001", "1", "0.00000000000000001"),
        ("(1,234.5)", "-1.23e3", "-4.5"),
        ("0.3000", "3e-1", "0"),
    ] {
        assert_eq!(difference(a, b).unwrap().to_string(), want);
    }
    for bad in [
        "",
        "1,23",
        "9,12,000",
        "1.2.3",
        "1e999",
        "1e-39",
        "NaN",
        "-",
        "未核对",
    ] {
        assert!(difference("0", bad).is_none(), "{bad}");
    }
}
