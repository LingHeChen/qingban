use super::*;

fn source() -> Result<Book> {
    let mut source = Book::read(Package::workbook(crate::Kind::Sheet.template().to_vec())?)?;
    source.add_sheet();
    let left = &mut source.sheets[0];
    left.paste((1, 0), "编号\t内部\t金额\t备注\n0007\t不导出\t3\t文本")?;
    left.set((2, 3), "'=A1".into());
    // Between the two visible records: an empty row, a row with only
    // confidential (hidden) data, and a hidden row with visible columns.
    left.set((4, 1), "隐藏内容".into());
    left.paste((5, 0), "0008\t\t4\n0009\t\t5")?;
    left.set_rows_hidden(5..6, true)?;
    left.set_columns_hidden(1..2, true)?;
    let right = &mut source.sheets[1];
    right.paste((1, 0), "金额\t 编号 \t区域\n=4+5\t002\t北")?;
    let mut fmt = right.style((2, 0));
    fmt.set_decimal_places(2);
    right.set_style((2, 0), fmt);
    Ok(source)
}

fn options() -> Options {
    Options {
        sheets: vec![0, 1],
        header: 1,
        ..Default::default()
    }
}

#[test]
fn combine_matches_reordered_columns_keeps_values_and_reopens_independently() -> Result<()> {
    let book = source()?;
    let bytes = book.bytes()?;
    let progress = Progress::default();
    for paged in [false, true] {
        let mut source =
            Book::read_directory(Package::workbook(bytes.clone())?, &Default::default())?;
        for sh in &mut source.sheets {
            Arc::get_mut(&mut sh.base)
                .unwrap()
                .pending
                .as_mut()
                .unwrap()
                .paged = paged;
        }
        source.sheets[0].set((2, 2), "7.25".into());
        let before = source.bytes()?;
        let (out, report) = source.combine(&options(), &progress)?;
        assert!(!source.shares_archive(&out));
        assert_eq!(source.bytes()?, before);
        assert_eq!(
            report.headers,
            ["来源工作表", "原行号", "编号", "金额", "备注", "区域"]
        );
        assert_eq!(
            (report.rows, report.skipped_blank, report.skipped_hidden),
            (3, 2, 1)
        );
        assert_eq!(report.per_sheet[0].1, 2);
        assert_eq!(report.per_sheet[1].1, 1);
        assert_eq!(report.preview[0][2], "0007");
        assert_eq!(report.preview[1][1], "7");
        assert_eq!(report.preview[2][3], "9.00");
        assert!(!report.formulas.needs_review());
        assert_eq!(progress.rows.load(Relaxed), 6);
        assert_eq!(source.sheets[0].input((4, 1)), "隐藏内容");
        let reopened = Book::read(Package::workbook(out.bytes()?)?)?;
        let sh = &reopened.sheets[0];
        assert_eq!(sh.name, "合并结果");
        assert_eq!(sh.input((1, 0)), source.sheets[0].name);
        assert_eq!(sh.input((1, 2)), "0007");
        assert!(sh.is_literal((1, 2)));
        assert_eq!(sh.input((1, 3)), "7.25");
        assert!(!sh.is_literal((1, 3)));
        assert_eq!(sh.input((1, 4)), "=A1");
        assert!(!sh.is_formula((1, 4)));
        assert_eq!(sh.input((2, 1)), "7");
        assert_eq!(sh.input((2, 2)), "0009");
        assert_eq!(sh.input((2, 3)), "5");
        assert_eq!(sh.input((3, 2)), "002");
        assert_eq!(sh.input((3, 3)), "9");
        assert!(!sh.is_formula((3, 3)) && !sh.is_literal((3, 3)));
        assert_eq!(sh.style((3, 3)).num, source.sheets[1].style((2, 0)).num);
        assert_eq!(sh.input((3, 4)), "");
        assert_eq!(sh.input((3, 5)), "北");
        let (out, report) = source.combine(
            &Options {
                source: false,
                include_hidden: true,
                sheets: vec![1, 0],
                ..options()
            },
            &progress,
        )?;
        assert_eq!(report.headers, ["金额", "编号", "区域", "备注"]);
        assert_eq!(report.rows, 4);
        assert_eq!(out.sheets[0].input((3, 1)), "0008");
        assert_eq!(source.bytes()?, before);
    }
    Ok(())
}

#[test]
fn merged_long_identifiers_stay_distinct_and_numeric_caches_still_sum() -> Result<()> {
    let pkg = Package::workbook(source()?.bytes()?)?;
    let data = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>
        <row r="2"><c r="A2" t="str"><v>编号</v></c><c r="B2" t="str"><v>金额</v></c><c r="C2" t="str"><v>账号</v></c></row>
        <row r="3"><c r="A3"><v>10000000000000000</v></c><c r="B3"><f>UNSUPPORTED(A3)</f><v>12.50</v></c><c r="C3" t="str"><f>UNSUPPORTED(A3)</f><v>1221</v></c></row>
        <row r="4"><c r="A4" t="n"><v>10000000000000001</v></c><c r="B4"><v>0.15</v></c></row>
        </sheetData></worksheet>"#;
    let bytes = pkg.save(Changes::from([(
        "xl/worksheets/sheet1.xml".into(),
        data.as_bytes().to_vec(),
    )]))?;
    for paged in [false, true] {
        let mut src = Book::read_directory(Package::workbook(bytes.clone())?, &Default::default())?;
        Arc::get_mut(&mut src.sheets[0].base)
            .unwrap()
            .pending
            .as_mut()
            .unwrap()
            .paged = paged;
        let (out, report) = src.combine(&options(), &Progress::default())?;
        assert_eq!(report.formulas.cached, 2);
        let mut check = Book::read(Package::workbook(out.bytes()?)?)?;
        let sh = &mut check.sheets[0];
        for (i, id) in ["10000000000000000", "10000000000000001"]
            .iter()
            .enumerate()
        {
            assert_eq!(&report.preview[i][2], id);
            assert_eq!(sh.input((i + 1, 2)), *id);
            assert!(sh.is_literal((i + 1, 2)));
        }
        assert!(sh.is_literal((1, 4)));
        assert_eq!(sh.input((1, 4)), "1221");
        assert!(!sh.is_literal((1, 3)));
        sh.set((4, 3), "=SUM(D2:D3)".into());
        assert_eq!(Calc::workbook(&check, 0).display((4, 3)), "12.65");
    }
    Ok(())
}

#[test]
fn combine_rejects_ambiguous_or_unavailable_data_and_respects_cancel() -> Result<()> {
    let mut source = source()?;
    let progress = Progress::default();
    let reject = |source: &Book, expected: &str| {
        let before = source.bytes().unwrap();
        let err = source.combine(&options(), &progress).err().unwrap();
        assert!(err.to_string().contains(expected), "{err}");
        assert_eq!(source.bytes().unwrap(), before);
    };
    source.sheets[1].set((1, 0), "编号".into());
    reject(&source, "重复");
    source.sheets[1].set((1, 0), String::new());
    reject(&source, "A2");
    source.sheets[1].set((1, 0), "金额".into());
    source.sheets[1].set((2, 0), "=1/0".into());
    reject(&source, "A3");
    progress.stop.store(true, Relaxed);
    reject(&source, "取消");
    Ok(())
}
