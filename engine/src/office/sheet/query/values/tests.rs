use super::*;

#[test]
fn displayed_numbers_ids_and_formulas_share_one_filter_on_paged_and_loaded_sheets() -> Result<()> {
    let mut source = Book::read(Package::new(crate::Kind::Sheet.template().to_vec())?)?;
    let sheet = &mut source.sheets[0];
    sheet.paste(
        (0, 0),
        "编号\t比例\t日期\t组\n00042\t0.125\t45292\tX\n42\t=1/8\t=C2\tX\n007\t0.5\t45293\tY\n8\t1\t45294\tX\n9\t1\t45295\tX",
    )?;
    for r in 1..=5 {
        for (col, style) in [(1, NumberStyle::Percent), (2, NumberStyle::Date)] {
            let mut f = sheet.style((r, col));
            f.set_number_style(style);
            sheet.set_style((r, col), f);
        }
    }
    sheet.set_rows_hidden(4..5, true)?;
    let bytes = source.bytes()?;
    let progress = Progress::default();
    for paged in [false, true] {
        let mut book =
            Book::read_directory(Package::new(bytes.clone())?, &LoadProgress::default())?;
        Arc::get_mut(&mut book.sheets[0].base)
            .unwrap()
            .pending
            .as_mut()
            .unwrap()
            .paged = paged;
        let mut q = Query {
            rules: vec![Rule::default(), Rule::picked(3, vec!["X".into()], false)?],
            header: Some(0),
            sort: vec![(0, false)],
            total: Some(1),
        };
        let list = book.filter_values(0, 1, &q, "", &progress)?;
        assert_eq!(book.sheets[0].data().paged.is_some(), paged);
        assert_eq!((list.scanned, list.cached, list.unavailable), (4, false, 0));
        assert_eq!(
            list.items,
            [("100.00%".to_string(), 1), ("12.50%".to_string(), 2)]
        );
        q.rules[0] = Rule::picked(1, vec!["12.50%".into()], false)?;
        assert_eq!(
            book.filter_values(0, 2, &q, "", &progress)?.items,
            [("2024-01-01".to_string(), 2)]
        );
        q.rules
            .push(Rule::picked(2, vec!["2024-01-01".into()], false)?);
        let ids = book.filter_values(0, 0, &q, "42", &progress)?;
        assert_eq!(ids.items, [("00042".to_string(), 1), ("42".to_string(), 1)]);
        q.rules.push(Rule::picked(0, vec!["00042".into()], false)?);
        let result = book.project(0, &q, &progress)?;
        assert_eq!(result.rows.as_slice(), [0, 1]);
        assert_eq!(result.sum, 0.125);
        q.rules[3].op = Op::Except;
        assert_eq!(book.project(0, &q, &progress)?.rows.as_slice(), [0, 2]);
        book.sheets[0].set((2, 1), "=1/4".into());
        assert_eq!(book.project(0, &q, &progress)?.rows.as_slice(), [0]);
        assert!(
            book.filter_values(0, 3, &q, "", &progress)?
                .items
                .is_empty()
        );
    }
    Ok(())
}

#[test]
fn distinct_csv_list_stays_bounded_counts_late_repeats_and_searches_beyond_cap() -> Result<()> {
    use std::fmt::Write;
    let mut data = String::from("名,额\n,1\n\"A:B,\"\"测\n试\",2\n");
    for id in 0..=CHOICES {
        writeln!(data, "ID{id},3")?;
    }
    data.push_str("ID0,4\nid2000,5\n,6\n");
    let book = Book::csv(data.into_bytes(), &LoadProgress::default())?;
    let mut q = Query {
        header: Some(0),
        ..Default::default()
    };
    let progress = Progress::default();
    let list = book.filter_values(0, 0, &q, "", &progress)?;
    assert!(list.truncated);
    assert_eq!(list.items.len(), CHOICES);
    assert_eq!(list.items.last(), Some(&(String::new(), 2)));
    assert!(list.items.contains(&("ID0".to_string(), 2)));
    let later = book.filter_values(0, 0, &q, "Id2000", &progress)?;
    assert!(!later.truncated);
    assert_eq!(
        later.items,
        [("ID2000".to_string(), 1), ("id2000".to_string(), 1)]
    );
    let picks = vec![
        "".to_owned(),
        "A:B,\"测\n试".to_owned(),
        "id2000".to_owned(),
    ];
    let mut selected = picks.clone();
    selected.push(String::new());
    let rule = Rule::picked(0, selected, false)?;
    assert_eq!(rule.preview_picks(2)?, ["", "A:B,\"测\n试"]);
    assert_eq!(rule.picks()?, picks);
    q.rules.push(rule);
    assert_eq!(
        book.project(0, &q, &progress)?.rows.as_slice(),
        [0, 1, 2, CHOICES + 5, CHOICES + 6]
    );
    progress.stop.store(true, Relaxed);
    assert!(book.filter_values(0, 0, &q, "", &progress).is_err());
    assert!(book.project(0, &q, &progress).is_err());
    Ok(())
}

#[test]
fn invalid_or_oversized_picks_are_rejected_and_formula_warnings_survive_counts() -> Result<()> {
    let path = "xl/worksheets/sheet1.xml";
    let pkg = Package::new(crate::Kind::Sheet.template().to_vec())?;
    let rows = r#"<sheetData><row r="1"><c r="B1"><f>UNSUPPORTED(A1)</f><v>7</v></c></row><row r="2"><c r="B2"><f>1/0</f></c></row></sheetData>"#;
    let xml = pkg.xml(path)?.replace("<sheetData></sheetData>", rows);
    let book = Book::read(Package::new(
        pkg.save(Changes::from([(path.into(), xml.into_bytes())]))?,
    )?)?;
    let progress = Progress::default();
    let q = Query::default();
    let list = book.filter_values(0, 1, &q, "", &progress)?;
    assert!(list.cached);
    assert_eq!(list.unavailable, 1);
    assert!(list.items.contains(&("7".to_string(), 1)));
    let bad = Rule {
        col: 1,
        op: Op::OneOf,
        value: "1:中".into(),
    };
    assert!(bad.picks().is_err());
    assert!(
        book.project(
            0,
            &Query {
                rules: vec![bad],
                ..q
            },
            &progress
        )
        .is_err()
    );
    assert!(Rule::picked(0, (0..=PICKS).map(|i| i.to_string()).collect(), false).is_err());
    assert!(check_size(PICKS, PICK_BYTES + 1).is_err());
    let mut list = Choices {
        bytes: CHOICE_BYTES - 1,
        ..Default::default()
    };
    list.record("x");
    list.record("y");
    list.record("x");
    assert!(list.truncated);
    assert_eq!(list.counts["x"], 2);
    Ok(())
}
