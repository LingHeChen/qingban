use anyhow::Result;
use qingban::{
    Body, Kind,
    markdown::{self, BlockKind},
    office::formula::Calc,
};
use std::sync::atomic::AtomicBool;
#[test]
fn csv_exact_roundtrip_edit_and_search() -> Result<()> {
    let input = "\u{feff}订单,金额,备注,尾列\r\n0003,2.00,\"北,南\",\r\n123456789012345678,0,\"换\r\n行 \"\"甲\"\"\",=3+7\r\n\r\n后,行";
    let mut body = Body::read(Kind::Csv, input.as_bytes().to_vec())?;
    assert_eq!(body.kind(), Kind::Csv);
    assert_eq!(body.bytes()?, input.as_bytes());
    let Body::Sheet(book) = &mut body else {
        panic!()
    };
    let sh = &mut book.sheets[0];
    assert_eq!(sh.extent(), (4, 3));
    assert_eq!(sh.input((2, 2)), "换\r\n行 \"甲\"");
    let mut c = Calc::new(sh);
    assert_eq!(c.display((1, 0)), "0003");
    assert_eq!(c.display((2, 0)), "123456789012345678");
    assert_eq!(c.display((2, 3)), "=3+7");
    assert!(sh.set((1, 2), "新, \"文本\"\n下一行".into()));
    let mut hits = Vec::new();
    book.find_cells("一行", &AtomicBool::new(false), |i, p| {
        hits.push((i, p));
        true
    })?;
    assert_eq!(hits, vec![(0, (1, 2))]);
    let want = input.replace("\"北,南\"", "\"新, \"\"文本\"\"\n下一行\"");
    assert_eq!(body.bytes()?, want.as_bytes());
    let folder = tempfile::tempdir()?;
    let p = folder.path().join("导出.CSV");
    body.save(&p)?;
    assert_eq!(Body::open(&p)?.bytes()?, want.as_bytes());
    Ok(())
}
#[test]
fn csv_dialects_encoding_and_empty_files() -> Result<()> {
    for (input, value) in [
        ("订单;名称;备注\n0004;中文;\"a,b\"", "中文"),
        ("a\tb\n3\t4\n", "4"),
        ("a,b,\r\n1,,\r\n", ""),
    ] {
        let encoded = encoding_rs::GBK.encode(input).0.into_owned();
        let Body::Sheet(mut b) = Body::read(Kind::Csv, encoded.clone())? else {
            panic!()
        };
        assert_eq!(b.sheets[0].input((1, 1)), value);
        assert_eq!(b.bytes()?, encoded);
        b.sheets[0].set((2, 2), "尾".into());
        let Body::Sheet(b2) = Body::read(Kind::Csv, b.bytes()?)? else {
            panic!()
        };
        assert_eq!(b2.sheets[0].input((2, 2)), "尾");
    }
    for k in [Kind::Markdown, Kind::Csv] {
        let dir = tempfile::tempdir()?;
        let p = dir.path().join(format!("blank.{}", k.ext()));
        let doc = Body::read(k, vec![])?;
        doc.save(&p)?;
        assert!(Body::open(&p)?.bytes()?.is_empty());
    }
    assert!(Body::read(Kind::Csv, b"a,\"b".to_vec()).is_err());
    Ok(())
}
#[test]
fn markdown_blocks_and_export() -> Result<()> {
    let data = Kind::Markdown.example().1;
    let b = Body::read(Kind::Markdown, data.to_vec())?;
    assert_eq!(b.bytes()?, data);
    let blocks = markdown::parse(std::str::from_utf8(data)?);
    assert!(blocks.windows(2).all(|w| w[0].start <= w[1].start));
    assert!(matches!(blocks[0].kind, BlockKind::Heading(1)));
    assert_eq!(blocks.iter().filter(|b| b.cells.len() == 4).count(), 5);
    assert_eq!(blocks.iter().filter(|b| b.task == Some(true)).count(), 2);
    assert!(blocks.iter().any(|b| matches!(b.kind, BlockKind::Code(_))));
    let pdf = qingban::native::Pdf::read(&qingban::export::pdf(&b)?)?;
    assert!(!pdf.pages.is_empty());
    assert!(pdf.pages[0].text().contains("山野"));
    Ok(())
}
#[test]
fn markdown_bom_alias_and_eol() -> Result<()> {
    let data = b"\xef\xbb\xbf# hi\r\n\r\ntext\r\n";
    let mut b = Body::read(Kind::Markdown, data.to_vec())?;
    let Body::Markdown(m) = &mut b else { panic!() };
    assert_eq!(m.text, "# hi\n\ntext\n");
    m.text.push_str("test\n");
    let folder = tempfile::tempdir()?;
    let p = folder.path().join("笔记.MARKDOWN");
    b.save(&p)?;
    assert_eq!(std::fs::read(&p)?, [data.as_slice(), b"test\r\n"].concat());
    assert!(markdown::local_file(Some(&p), "https://example.org/image.jpg").is_none());
    assert!(markdown::local_file(Some(&p), "../outside").is_none());
    Ok(())
}

#[test]
fn view_filter_sort_edit_and_export() -> Result<()> {
    use qingban::office::sheet::query::*;
    let Body::Sheet(mut b) = Body::read(Kind::Csv, Kind::Csv.example().1.to_vec())? else {
        panic!()
    };
    let sh = &mut b.sheets[0];
    let q = Query {
        header: Some(0),
        rules: vec![
            Rule {
                col: 6,
                op: Op::Equal,
                value: "待核对".into(),
                ..Default::default()
            },
            Rule {
                col: 5,
                op: Op::Greater,
                value: "10".into(),
                ..Default::default()
            },
        ],
        sort: Some((5, true)),
        total: Some(5),
        ..Default::default()
    };
    let result = sh.project(&q, &Progress::default())?;
    assert_eq!(result.rows.as_slice(), [0, 4, 6]);
    assert_eq!((result.numbers, result.sum), (2, 160.));
    assert!(
        !sh.paste_mapped((1, 6), "a\nb\nc", Some(&result.rows))
            .is_ok()
    );
    assert_eq!(sh.input((4, 6)), "待核对");
    sh.paste_mapped((1, 6), "重新核对\n已退款", Some(&result.rows))?;
    assert_eq!(sh.input((5, 6)), "已核对");
    assert_eq!(sh.input((6, 6)), "已退款");
    let q = Query {
        header: Some(0),
        sort: Some((5, false)),
        ..q
    };
    let view = sh.project(&Query { rules: vec![], ..q }, &Progress::default())?;
    let dir = tempfile::tempdir()?;
    let p = dir.path().join("明细.csv");
    sh.stage_csv(&p, Some(&view.rows))?.persist(&p)?;
    let Body::Sheet(copy) = Body::open(&p)? else {
        panic!()
    };
    assert_eq!(copy.sheets[0].input((7, 0)), "000004");
    assert_eq!(sh.input((7, 0)), "000007");
    assert_eq!(copy.sheets[0].input((6, 6)), "已退款");
    Ok(())
}
#[test]
fn adjust_fill_references() {
    use qingban::office::formula::translate;
    assert_eq!(
        translate("=SUMIF($A:$A,A2,'上月'!B:B)", (1, 1), (2, 2)).unwrap(),
        "=SUMIF($A:$A,B3,'上月'!C:C)"
    );
    assert_eq!(
        translate("=B3+LOG10(C5)", (1, 1), (0, 0)).unwrap(),
        "=A2+LOG10(B4)"
    );
    assert!(translate("=A1", (1, 1), (0, 0)).is_none());
    assert!(translate("=SUM(表1[收入])", (1, 1), (1, 2)).is_none());
    assert_eq!(
        translate(r#"=IF($A2="B3",'周一'!F$2,B2*$C$3)"#, (1, 1), (4, 3)).unwrap(),
        r#"=IF($A5="B3",'周一'!H$2,D5*$C$3)"#
    );
}

#[test]
fn reconcile_formulas_and_refresh_dependent_sheet() -> Result<()> {
    let Body::Sheet(mut b) = Body::read(Kind::Sheet, Kind::Sheet.template().to_vec())? else {
        panic!()
    };
    let n = b.add_sheet();
    b.sheets[n].name = "入账 明细".into();
    b.sheets[n].paste(
        (0, 0),
        "编号\t实付\t状态\n0001\t120\t已核对\n0002\t75.5\t待核对\n0003\t25\t待核对",
    )?;
    b.sheets[0].paste((0, 0), "0002\n0003")?;
    let cases = [
        (
            r#"=SUMIF('入账 明细'!C2:C4,"待核对",'入账 明细'!B2:B4)"#,
            "100.5",
        ),
        (r#"=COUNTIF('入账 明细'!C:C,"待*")"#, "2"),
        (r#"=VLOOKUP($A1,'入账 明细'!A2:C4,2,FALSE)"#, "75.5"),
        (
            r#"=XLOOKUP(A2,'入账 明细'!A:A,'入账 明细'!C:C,"未找到")"#,
            "待核对",
        ),
        (r#"=IF(B3>50,"待核对 & <50>","OK")"#, "待核对 & <50>"),
        (
            r#"=IFERROR(VLOOKUP("404",'入账 明细'!A:C,2,0),"无记录")"#,
            "无记录",
        ),
        (
            r#"=COUNTIFS('入账 明细'!B:B,">"&50,'入账 明细'!C:C,"待核对")"#,
            "1",
        ),
        (
            r#"=SUMIFS('入账 明细'!B2:B4,'入账 明细'!C2:C4,"待核对",'入账 明细'!B2:B4,"<50")"#,
            "25",
        ),
        (r#"=IF(AND(1<2,2<>3),42,1/0)"#, "42"),
    ];
    for (r, (expr, _)) in cases.iter().enumerate() {
        b.sheets[0].set((r, 1), expr.to_string());
    }
    let mut calc = Calc::workbook(&b, 0);
    for (r, (expr, expected)) in cases.iter().enumerate() {
        assert_eq!(calc.display((r, 1)), *expected, "{expr}");
    }
    let Body::Sheet(mut b) = Body::read(Kind::Sheet, b.bytes()?)? else {
        panic!()
    };
    for (r, (expr, expected)) in cases.iter().enumerate() {
        assert_eq!(
            b.sheets[0].cached((r, 1)).as_deref(),
            Some(*expected),
            "{expr}"
        );
    }
    b.sheets[n].set((2, 1), "25".into());
    std::fs::create_dir_all("target/check")?;
    std::fs::write("target/check/reconciled.xlsx", b.bytes()?)?;
    let Body::Sheet(saved) = Body::read(Kind::Sheet, b.bytes()?)? else {
        panic!()
    };
    assert_eq!(saved.sheets[0].cached((0, 1)).as_deref(), Some("50"));
    assert_eq!(saved.sheets[0].cached((4, 1)).as_deref(), Some("OK"));
    Ok(())
}

#[test]
fn shift_xlsx_rows_columns_and_cross_sheet_references() -> Result<()> {
    use qingban::office::sheet::Shift::*;
    let Body::Sheet(mut b) = Body::read(Kind::Sheet, Kind::Sheet.template().to_vec())? else {
        panic!()
    };
    let n = b.add_sheet();
    b.sheets[n].name = "账单 甲".into();
    b.sheets[n].paste((0,0),"编号\t实付\t备注\n0001\t120\t已核对\n0002\t75.5\t待核对\n0003\t25\t待核对\n合计\t=SUM($B2:B$4)")?;
    b.sheets[0].set(
        (0, 0),
        r#"=IF('账单 甲'!B3>0,SUM('账单 甲'!$B$2:$B$4),"B3")"#.into(),
    );
    let b2 = b.shifted(n, (2, 1), InsertRow)?;
    assert_eq!(b2.sheets[n].input((2, 1)), "");
    assert_eq!(b2.sheets[n].input((3, 1)), "75.5");
    assert_eq!(b2.sheets[n].input((5, 1)), "=SUM($B2:B$5)");
    assert_eq!(
        b2.sheets[0].input((0, 0)),
        r#"=IF('账单 甲'!B4>0,SUM('账单 甲'!$B$2:$B$5),"B3")"#
    );
    let b3 = b2.shifted(n, (2, 1), InsertCol)?;
    assert_eq!(b3.sheets[n].input((5, 2)), "=SUM($C2:C$5)");
    assert_eq!(
        b3.sheets[0].input((0, 0)),
        r#"=IF('账单 甲'!C4>0,SUM('账单 甲'!$C$2:$C$5),"B3")"#
    );
    assert!(b3.shifted(n, (2, 2), DeleteCol).is_err());
    let restored = b3
        .shifted(n, (2, 1), DeleteCol)?
        .shifted(n, (2, 1), DeleteRow)?;
    let Body::Sheet(saved) = Body::read(Kind::Sheet, restored.bytes()?)? else {
        panic!()
    };
    assert_eq!(saved.sheets[0].cached((0, 0)).as_deref(), Some("220.5"));
    assert_eq!(saved.sheets[0].input((0, 0)), b.sheets[0].input((0, 0)));
    assert_eq!(saved.sheets[n].input((4, 1)), b.sheets[n].input((4, 1)));
    assert_eq!(b.sheets[n].input((2, 1)), "75.5");
    Ok(())
}
#[test]
fn shifted_csv_keeps_raw_fields_and_pending_edits() -> Result<()> {
    use qingban::office::sheet::Shift::*;
    let data = "\u{feff}编号;说明;备注\r\n0002;\"含;分号\r\n多行\";\"a\"\"b\"\r\n0001;中文";
    let Body::Sheet(mut b) = Body::read(Kind::Csv, data.as_bytes().to_vec())? else {
        panic!()
    };
    b.sheets[0].set((2, 1), "改成;中文".into());
    let before = b.bytes()?;
    let b = b
        .shifted(0, (1, 1), InsertCol)?
        .shifted(0, (2, 0), InsertRow)?;
    assert_eq!(b.sheets[0].input((1, 2)), "含;分号\r\n多行");
    assert_eq!(b.sheets[0].input((3, 2)), "改成;中文");
    assert_eq!(b.sheets[0].input((2, 0)), "");
    assert_eq!(
        b.shifted(0, (2, 1), DeleteRow)?
            .shifted(0, (1, 1), DeleteCol)?
            .bytes()?,
        before
    );
    let stripped = b
        .shifted(0, (1, 0), DeleteCol)?
        .shifted(0, (1, 2), DeleteCol)?;
    assert_eq!(stripped.sheets[0].input((1, 1)), "含;分号\r\n多行");
    Ok(())
}
#[test]
fn text_encodings_and_failed_save_keep_the_original() -> Result<()> {
    for kind in [Kind::Markdown, Kind::Csv] {
        let s = "编号,金额\r\n0001,9\r\n";
        for le in [true, false] {
            let data: Vec<_> = "\u{feff}"
                .encode_utf16()
                .chain(s.encode_utf16())
                .flat_map(|u| if le { u.to_le_bytes() } else { u.to_be_bytes() })
                .collect();
            let b = Body::read(kind, data.clone())?;
            assert_eq!(b.bytes()?, data);
        }
        for bad in [&b"\xef\xbb\xbf\xff"[..], &b"a\0b"[..], &b"\xff\xfe\xff"[..]] {
            assert!(Body::read(kind, bad.to_vec()).is_err());
        }
    }
    let dir = tempfile::tempdir()?;
    let p = dir.path().join("原始.csv");
    let raw = encoding_rs::GBK
        .encode("编号,说明\r\n0001,中文")
        .0
        .into_owned();
    std::fs::write(&p, &raw)?;
    let mut doc = Body::open(&p)?;
    let Body::Sheet(b) = &mut doc else { panic!() };
    assert!(b.sheets[0].set((1, 1), "中文📝".into()));
    assert!(doc.save(&p).is_err());
    assert_eq!(std::fs::read(&p)?, raw);
    let Body::Sheet(b) = &mut doc else { panic!() };
    b.sheets[0].set_utf8();
    doc.save(&p)?;
    assert_eq!(
        std::fs::read(&p)?,
        "\u{feff}编号,说明\r\n0001,中文📝".as_bytes()
    );
    Ok(())
}

#[test]
fn compare_amounts_without_coercing_missing_data_or_identifiers() -> Result<()> {
    use qingban::office::sheet::query::*;
    let sample = "订单,应收,实收\n001,10,10.0\n002,6,2.5\n003,3.2,5.1\n004,0,\n005,001,1\n006,abc,ABC\n002,0,0\n007,,";
    let Body::Sheet(b) = Body::read(Kind::Csv, sample.as_bytes().to_vec())? else {
        panic!()
    };
    let q = Query {
        header: Some(0),
        rules: vec![Rule {
            col: 1,
            op: Op::Different(2),
            ..Default::default()
        }],
        ..Default::default()
    };
    let p = b.project(0, &q, &Progress::default())?;
    assert_eq!(p.rows.as_slice(), [0, 2, 3, 4, 5, 6]);
    let diff = p.difference.unwrap();
    assert_eq!(diff.numbers, 2);
    assert!((diff.sum - 1.6).abs() < 1e-9);
    let dup = Query {
        header: Some(0),
        rules: vec![Rule {
            col: 0,
            op: Op::Duplicate,
            ..Default::default()
        }],
        ..Default::default()
    };
    assert_eq!(
        b.project(0, &dup, &Progress::default())?.rows.as_slice(),
        [0, 2, 7]
    );
    let Body::Sheet(mut book) = Body::read(Kind::Sheet, Kind::Sheet.template().to_vec())? else {
        panic!()
    };
    book.sheets[0].paste(
        (0, 0),
        "订单\t应收\t实收\n001\t=0.1+0.2\t0.3\n002\t5.01\t5.00",
    )?;
    let p = book.project(0, &q, &Progress::default())?;
    assert_eq!(p.rows.as_slice(), [0, 2]);
    assert!((p.difference.unwrap().sum - 0.01).abs() < 1e-9);
    Ok(())
}

#[test]
fn csv_large_index_projection_and_save_to_temporary_copy() -> Result<()> {
    use qingban::office::sheet::query::*;
    use std::{fmt::Write, time::Instant};
    let mut text = String::from("订单号,应收,实收,状态\r\n");
    let n = 250_000;
    for i in 0..n {
        writeln!(
            text,
            "{i:09},100,{},\"记录,{}\"\r",
            if i % 10 == 0 { "97.56" } else { "100.00" },
            i
        )?;
    }
    let started = Instant::now();
    let Body::Sheet(mut b) = Body::read(Kind::Csv, text.into_bytes())? else {
        panic!()
    };
    let indexed = started.elapsed();
    assert!(b.is_large());
    assert_eq!(b.sheets[0].input((n, 0)), "000249999");
    let q = Query {
        header: Some(0),
        rules: vec![Rule {
            col: 1,
            op: Op::Different(2),
            ..Default::default()
        }],
        sort: Some((0, true)),
        total: None,
        ..Default::default()
    };
    let started = Instant::now();
    let p = b.project(0, &q, &Progress::default())?;
    let projected = started.elapsed();
    assert_eq!(p.rows.len(), 25_001);
    assert_eq!(p.rows[1], 249_991);
    assert!((p.difference.unwrap().sum - 61_000.).abs() < 1e-6);
    b.sheets[0].set((n, 3), "尾行\n已确认".into());
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("临时副本.csv");
    b.stage(&path)?.persist(&path)?;
    let Body::Sheet(saved) = Body::open(&path)? else {
        panic!()
    };
    assert_eq!(saved.sheets[0].input((n, 3)), "尾行\n已确认");
    assert_eq!(saved.sheets[0].input((n - 1, 3)), "记录,249998");
    eprintln!("CSV {n} records indexed {indexed:?}, compared and sorted {projected:?}");
    Ok(())
}

#[test]
fn clipboard_tsv_keeps_quoted_multiline_and_tab_fields() -> Result<()> {
    let data =
        "单号,备注,脚注\r\n00001,\"原文含\n多行\",\"甲\t乙\"\r\n00002,\"\"\"打引号\"\"\",末尾";
    let Body::Sheet(b) = Body::read(Kind::Csv, data.as_bytes().to_vec())? else {
        panic!()
    };
    let source = &b.sheets[0];
    let tsv = source.tsv((0, 0), (2, 2));
    let Body::Sheet(mut to) = Body::read(Kind::Csv, vec![])? else {
        panic!()
    };
    to.sheets[0].paste((0, 0), &tsv)?;
    let Body::Sheet(saved) = Body::read(Kind::Csv, to.bytes()?)? else {
        panic!()
    };
    for r in 0..=2 {
        for c in 0..=2 {
            assert_eq!(source.input((r, c)), saved.sheets[0].input((r, c)));
        }
    }
    let Body::Sheet(mut one) = Body::read(Kind::Csv, "最初\n收尾".as_bytes().to_vec())? else {
        panic!()
    };
    one.sheets[0].set((0, 0), "单列;不应分隔".into());
    one.sheets[0].set((1, 0), String::new());
    let Body::Sheet(one) = Body::read(Kind::Csv, one.bytes()?)? else {
        panic!()
    };
    assert_eq!(one.sheets[0].input((0, 0)), "单列;不应分隔");
    assert_eq!(one.sheets[0].extent(), (1, 0));
    Ok(())
}

#[test]
fn deep_formula_chain_stops_at_limit_and_keeps_other_cells_usable() -> Result<()> {
    use qingban::office::formula::CalcError;
    let Body::Sheet(mut b) = Body::read(Kind::Sheet, Kind::Sheet.template().to_vec())? else {
        panic!()
    };
    let s = &mut b.sheets[0];
    for i in 0..30 {
        s.set(
            (i, 0),
            format!("={}A{}{}", "ABS(".repeat(9), i + 2, ")".repeat(9)),
        );
    }
    s.set((30, 0), "1".into());
    s.set((0, 1), "=SUM(A31,2)".into());
    let mut c = Calc::new(s);
    assert_eq!(c.number((0, 0)), Err(CalcError::Limit));
    assert_eq!(c.number((0, 1)), Ok(3.));
    Ok(())
}

#[test]
fn report_header_excludes_title_and_preamble_from_filters_and_exports() -> Result<()> {
    use qingban::office::sheet::query::*;
    let original = "仅出现在说明和正文各一次,,\n示例对账,,\n,,\n总体对比,,\n项目,上游,本地\n甲,5,3\n仅出现在说明和正文各一次,1,1\n甲,7,8\n乙,8,2\n";
    let Body::Sheet(b) = Body::read(Kind::Csv, original.as_bytes().to_vec())? else {
        panic!()
    };
    let sh = &b.sheets[0];
    let q = Query {
        header: Some(4),
        rules: vec![
            Rule {
                col: 0,
                op: Op::Duplicate,
                ..Default::default()
            },
            Rule {
                col: 1,
                op: Op::Different(2),
                ..Default::default()
            },
        ],
        sort: Some((1, true)),
        total: Some(1),
        ..Default::default()
    };
    let projected = sh.project(&q, &Progress::default())?;
    assert_eq!(projected.rows.as_slice(), [4, 7, 5]);
    assert_eq!(projected.scanned, 4);
    assert_eq!(projected.sum, 12.);
    assert_eq!(projected.difference.unwrap().sum, 1.);
    let dup = sh.project(
        &Query {
            rules: vec![q.rules[0].clone()],
            ..q
        },
        &Progress::default(),
    )?;
    assert_eq!(dup.rows.as_slice(), [4, 7, 5]);
    let dir = tempfile::tempdir()?;
    let p = dir.path().join("已核对.csv");
    sh.stage_csv(&p, Some(&projected.rows))?.persist(&p)?;
    let Body::Sheet(copy) = Body::open(&p)? else {
        panic!()
    };
    assert_eq!(copy.sheets[0].extent(), (2, 2));
    assert_eq!(copy.sheets[0].input((0, 0)), "项目");
    assert_eq!(copy.sheets[0].input((1, 1)), "7");
    assert_eq!(copy.sheets[0].input((2, 1)), "5");
    assert_eq!(b.bytes()?, original.as_bytes());
    Ok(())
}

#[test]
fn value_set_rules_and_group_counts() -> Result<()> {
    use qingban::office::sheet::query::*;
    let sample = "类别,金额,编号\nA,10,001\nB,20,002\nA,30,003\n,5,004\nB,,005\na,7,006";
    let Body::Sheet(b) = Body::read(Kind::Csv, sample.as_bytes().to_vec())? else {
        panic!()
    };
    let sh = &b.sheets[0];
    let group = Query {
        header: Some(0),
        rules: vec![Rule {
            col: 0,
            op: Op::AnyOf,
            values: vec!["A".into()],
            ..Default::default()
        }],
        group: Some(0),
        ..Default::default()
    };
    let p = sh.project(&group, &Progress::default())?;
    assert_eq!(p.rows.as_slice(), [0, 1, 3, 6]);
    assert_eq!(p.groups.total, 6);
    let counts: Vec<_> = p
        .groups
        .items
        .iter()
        .map(|g| (g.value.as_str(), g.count))
        .collect();
    assert_eq!(counts, [("A", 3), ("B", 2), ("", 1)]);
    let excluded = Query {
        rules: vec![Rule {
            col: 0,
            op: Op::NotAnyOf,
            values: vec!["A".into()],
            ..Default::default()
        }],
        ..group.clone()
    };
    let p = sh.project(&excluded, &Progress::default())?;
    assert_eq!(p.rows.as_slice(), [0, 2, 4, 5]);
    let blank = Query {
        header: Some(0),
        rules: vec![Rule {
            col: 0,
            op: Op::AnyOf,
            values: vec![String::new()],
            ..Default::default()
        }],
        group: None,
        ..Default::default()
    };
    assert_eq!(
        sh.project(&blank, &Progress::default())?.rows.as_slice(),
        [0, 4]
    );
    let padded = Query {
        header: Some(0),
        rules: vec![Rule {
            col: 2,
            op: Op::AnyOf,
            values: vec!["001".into()],
            ..Default::default()
        }],
        group: None,
        ..Default::default()
    };
    assert_eq!(
        sh.project(&padded, &Progress::default())?.rows.as_slice(),
        [0, 1]
    );
    let combined = Query {
        header: Some(0),
        rules: vec![
            Rule {
                col: 0,
                op: Op::AnyOf,
                values: vec!["B".into()],
                ..Default::default()
            },
            Rule {
                col: 1,
                op: Op::Greater,
                value: "15".into(),
                ..Default::default()
            },
        ],
        group: Some(0),
        ..Default::default()
    };
    let p = sh.project(&combined, &Progress::default())?;
    assert_eq!(p.rows.as_slice(), [0, 2]);
    assert_eq!(p.groups.total, 2);
    let counts: Vec<_> = p
        .groups
        .items
        .iter()
        .map(|g| (g.value.as_str(), g.count))
        .collect();
    assert_eq!(counts, [("A", 1), ("B", 1)]);
    let snapshot = b.preload_filter(0, &Progress::default())?;
    assert_eq!(snapshot.width(), 3);
    let cancelled = Progress::default();
    cancelled.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(b.preload_filter(0, &cancelled).is_err());
    for q in [group, excluded, blank, padded, combined] {
        let mut apply = Query { group: None, ..q };
        let stats = Query {
            group: Some(apply.rules[0].col),
            stats_only: true,
            ..apply.clone()
        };
        let progress = Progress::default();
        let fast = b.project_indexed(0, &stats, &progress, Some(&snapshot))?;
        let full = sh.project(&stats, &progress)?;
        assert_eq!(fast.groups.total, full.groups.total);
        assert!(fast.groups.items.iter().map(|g| (&g.value, g.count))
            .eq(full.groups.items.iter().map(|g| (&g.value, g.count))));
        let index = sh.project(&stats, &progress)?.selection_index.unwrap();
        for selection in [apply.rules[0].values.clone(), vec![]] {
            apply.rules[0].values = selection;
            let indexed = index.apply(&apply, &progress).unwrap()?;
            assert_eq!(indexed.rows, sh.project(&apply, &progress)?.rows);
        }
        apply.sort = Some((0, false));
        assert_eq!(b.project_indexed(0, &apply, &progress, Some(&snapshot))?.rows,
            sh.project(&apply, &progress)?.rows);
        assert!(index.apply(&apply, &progress).is_none());
        apply.sort = None;
        apply.header = None;
        assert!(index.apply(&apply, &progress).is_none());
    }
    Ok(())
}
