use super::*;
use Scalar::{Bool, Number, Text};

fn check(sheet: &Sheet, cases: &[(&str, Eval)]) {
    let mut calc = Calc::new(sheet);
    for (expression, expected) in cases {
        assert_eq!(&calc.preview((9, 9), expression), expected, "{expression}");
    }
}

#[test]
fn draft_uses_no_old_results_and_leaves_the_workbook_unchanged() {
    let mut sheet = Sheet::default();
    sheet.set((0, 0), "9".into());
    sheet.set((0, 1), "=A1+1".into());
    let mut c = Calc::new(&sheet);
    assert_eq!(c.value((0, 1)), Ok(Number(10.)));
    assert_eq!(c.preview((0, 0), "=B1"), Err(Cycle));
    assert_eq!(c.preview((90, 0), "=SUM(A:A)"), Err(Cycle));
    assert_eq!(c.preview((0, 0), "=IFERROR(A1,0)"), Err(Cycle));
    assert_eq!(c.preview((0, 0), "=IF(TRUE,3,A1)"), Ok(Number(3.)));
    assert_eq!(c.preview((0, 0), "1+1"), Err(Unsupported));
    assert_eq!(c.value((0, 1)), Ok(Number(10.)));
    assert_eq!(sheet.input((0, 0)), "9");
    assert_eq!(sheet.input((0, 1)), "=A1+1");
}

#[cfg(feature = "mcp")]
#[test]
fn new_functions_cannot_bypass_the_authorized_selection() {
    let mut sheet = Sheet::default();
    sheet.paste((0, 0), "1\tsecret\n2\tsecret").unwrap();
    sheet.set((2, 2), "=B1".to_owned());
    let mut c = Calc::new(&sheet);
    assert_eq!(c.value((2, 2)), Ok(Text("secret".into())));
    let mut c = c.restricted(CalcScope {
        lo: (0, 0),
        hi: (2, 2),
        rows: None,
        columns: Some(&[0, 2]),
    });
    assert_eq!(c.value((2, 2)), Err(Unsupported));
    for expr in [
        "=IFERROR(SUM(B1:B3),0)",
        "=IFERROR(SUMSQ(B1:B3),0)",
        r#"=TEXT(B1,"00000")"#,
        "=ISERROR(B1)",
        "=ROWS(B1:B2)",
        "=COUNTBLANK(B:B)",
        r#"=TEXTJOIN("",TRUE,B1:B3)"#,
        "=COUNTA(UNIQUE(B1:B3))",
        "=XLOOKUP(1,A1:A3,B1:B3)",
        "=MEDIAN(B1:B3)",
        "=IFERROR(SUBTOTAL(107,B1:B3),0)",
        "=RANK.EQ(1,B1:B2)",
        "=CORREL(A1:A2,B1:B2)",
        "=IFNA(XMATCH(2,B1:B3),0)",
        "=MAXIFS(B1:B3,A1:A3,1)",
    ] {
        assert_eq!(c.preview((0, 2), expr), Err(Unsupported), "{expr}");
    }
    assert_eq!(c.preview((0, 1), "=1"), Err(Unsupported));
    assert_eq!(c.preview((0, 2), "=SUM(A1:A2)"), Ok(Number(3.)));
}

#[test]
fn subtotal_spread_skips_nested_totals() {
    let mut sheet = Sheet::default();
    sheet.paste((0, 0), "2\n=SUBTOTAL(9,A1)\n4\n6").unwrap();
    check(
        &sheet,
        &[
            ("=SUBTOTAL(7,A1:A4)", Ok(Number(2.))),
            ("=SUBTOTAL(108,A1:A3)", Ok(Number(1.))),
            ("=SUBTOTAL(110,A1:A4)", Ok(Number(4.))),
            ("=SUBTOTAL(11,A1:A3)", Ok(Number(1.))),
            ("=SUBTOTAL(107,A1:A2)", Err(Divide)),
        ],
    );
}

#[test]
fn viewport_and_cancellation_limits_survive_error_handlers() {
    let sheet = Sheet::default();
    let stop = std::sync::atomic::AtomicBool::new(true);
    assert_eq!(
        Calc::new(&sheet)
            .cancellable(&stop)
            .preview((0, 1), "=ISERROR(MAXIFS(A1:A5000,A1:A5000,1))"),
        Err(Pending)
    );
    assert_eq!(
        Calc::for_view(&sheet).preview((0, 1), "=IFERROR(MEDIAN(A1:A5000),0)"),
        Err(Pending)
    );
}

#[test]
fn conditional_totals_distinct_counts_and_order_statistics() {
    let mut sheet = Sheet::default();
    sheet
        .paste((0, 0), "北京\t50\n上海\t-10\n北京\t20\n上海\t\n北京\t100")
        .unwrap();
    sheet.set((5, 1), r#"="""#.into());
    check(
        &sheet,
        &[
            (r#"=AVERAGEIF(A1:A5,"北*",B1:B5)"#, Ok(Number(170. / 3.))),
            (
                r#"=AVERAGEIFS(B1:B5,A1:A5,"北京",B1:B5,">20")"#,
                Ok(Number(75.)),
            ),
            (r#"=AVERAGEIF(A1:A5,"广州",B1:B5)"#, Err(Divide)),
            (r#"=MAXIFS(B1:B5,A1:A5,"上海")"#, Ok(Number(-10.))),
            (r#"=_xlfn.MINIFS(B1:B5,A1:A5,"北京")"#, Ok(Number(20.))),
            ("=COUNTBLANK(B1:B6)", Ok(Number(2.))),
            ("=COUNTBLANK(B:B)", Ok(Number(1048572.))),
            (r#"=COUNTIF(B:B,"")"#, Ok(Number(1048572.))),
            (r#"=COUNTIFS(B:B,"",A:A,"")"#, Ok(Number(1048571.))),
            (r#"=TEXTJOIN(",",FALSE,B:B)"#, Err(Value)),
            ("=ROWS(_xlfn.UNIQUE(A1:A5))", Ok(Number(2.))),
            ("=COUNTA(UNIQUE(A1:A3,,TRUE))", Ok(Number(1.))),
            ("=COLUMNS(UNIQUE(A1:B1,TRUE))", Ok(Number(2.))),
            ("=ROWS(A:A)", Ok(Number(1048576.))),
            ("=COLUMNS(A1:B5)", Ok(Number(2.))),
            ("=LARGE(B1:B5,2)", Ok(Number(50.))),
            ("=SMALL(B1:B5,1)", Ok(Number(-10.))),
            ("=SMALL(B1:B5,5)", Err(Num)),
            ("=MEDIAN(B1:B5)", Ok(Number(35.))),
        ],
    );
}

#[test]
fn whole_columns_match_by_declared_length_across_sheets() {
    let mut local = Sheet::default();
    local.paste((0, 0), "1\n2\n3").unwrap();
    let mut other = Sheet::default();
    other.name = "明细".into();
    other.paste((0, 0), "100\n200").unwrap();
    let siblings = [other];
    let mut calc = Calc::with_siblings(&local, &[], &siblings);
    for (expr, expected) in [
        ("=XLOOKUP(2,A:A,明细!A:A)", 200.),
        ("=INDEX(明细!A:A,3)", 0.),
        (r#"=SUMIFS(A:A,明细!A:A,"")"#, 3.),
        (r#"=AVERAGEIFS(A:A,明细!A:A,">0")"#, 1.5),
        ("=SUMPRODUCT(A:A,明细!A:A)", 500.),
    ] {
        assert_eq!(calc.preview((0, 1), expr), Ok(Number(expected)), "{expr}");
    }
    assert_eq!(
        calc.preview((0, 1), "=SUMIFS(A1:A3,明细!A:A,1)"),
        Err(Value)
    );
}

#[test]
fn lookup_modes_and_fallbacks() {
    let mut sheet = Sheet::default();
    sheet
        .paste((0, 0), "10\tCat\t30\n20\tCar\t20\n30\tCat\t10")
        .unwrap();
    check(
        &sheet,
        &[
            ("=HLOOKUP(30,A1:C3,3,FALSE)", Ok(Number(10.))),
            ("=VLOOKUP(22,A1:B3,2)", Ok(Text("Car".into()))),
            (r#"=HLOOKUP("C?t",A1:C3,2,0)"#, Ok(Text("Car".into()))),
            ("=XLOOKUP(22,A1:A3,B1:B3,,-1)", Ok(Text("Car".into()))),
            ("=XLOOKUP(22,A1:A3,B1:B3,,1,2)", Ok(Text("Cat".into()))),
            (r#"=XLOOKUP("CA*",B1:B3,A1:A3,,2,-1)"#, Ok(Number(30.))),
            ("=XLOOKUP(20,A1:A3,C1:C3,1/0)", Ok(Number(20.))),
            ("=XLOOKUP(21,A1:A3,C1:C3,0)", Ok(Number(0.))),
            ("=XMATCH(21,A1:A3)", Err(Empty)),
            ("=XMATCH(22,C1:C3,-1,-2)", Ok(Number(2.))),
            ("=_xlfn.XMATCH(21,A1:A3,1,2)", Ok(Number(3.))),
            (r#"=XMATCH("cat",B1:B3,0,-1)"#, Ok(Number(3.))),
        ],
    );
}

#[test]
fn clean_join_and_search_unicode_text() {
    let mut sheet = Sheet::default();
    sheet.paste((0, 0), "一\t\t三").unwrap();
    check(
        &sheet,
        &[
            (r#"=LEN("中文🙂")"#, Ok(Number(3.))),
            (r#"=LEFT("中文🙂",2)"#, Ok(Text("中文".into()))),
            (r#"=RIGHT("中文🙂")"#, Ok(Text("🙂".into()))),
            (r#"=MID("中文🙂",2,2)"#, Ok(Text("文🙂".into()))),
            (
                r#"=SUBSTITUTE("a-a-a","a","b",2)"#,
                Ok(Text("a-b-a".into())),
            ),
            (
                r#"=REPLACE("采购编号",3,2,"数量")"#,
                Ok(Text("采购数量".into())),
            ),
            (r#"=SEARCH("a?c","中文ABC")"#, Ok(Number(3.))),
            (r#"=SEARCH("~*","A*B")"#, Ok(Number(2.))),
            (r#"=FIND("ab","AB")"#, Err(Value)),
            (r#"=TEXTJOIN("、",TRUE,A1:C1)"#, Ok(Text("一、三".into()))),
            (
                r#"=TEXTJOIN("、",FALSE,A1:C1)"#,
                Ok(Text("一、、三".into())),
            ),
            (
                r#"=CONCAT(A1:C1,CONCATENATE("x",1))"#,
                Ok(Text("一三x1".into())),
            ),
            ("=TRIM(CLEAN(\" a  b\t \"))", Ok(Text("a b".into()))),
            (r#"=EXACT(LOWER("ABC"),UPPER("abc"))"#, Ok(Bool(false))),
            (r#"=VALUE("￥1,234.50")"#, Ok(Number(1234.5))),
            (r#"=VALUE("(20%)")"#, Ok(Number(-0.2))),
        ],
    );
    sheet.set((0, 0), "a".repeat(20_000));
    check(&sheet, &[("=CONCAT(A1,A1)", Err(Value))]);
}

#[test]
fn numeric_errors_and_logical_branching() {
    check(
        &Sheet::default(),
        &[
            ("=INT(-1.2)", Ok(Number(-2.))),
            ("=MOD(7,-3)", Ok(Number(-2.))),
            ("=TRUNC(-1.2)", Ok(Number(-1.))),
            ("=ROUND(1.005,2)", Ok(Number(1.01))),
            ("=ROUNDUP(-1.21,1)", Ok(Number(-1.3))),
            ("=ROUNDDOWN(0.29,2)", Ok(Number(0.29))),
            ("=POWER(2,5)", Ok(Number(32.))),
            ("=SQRT(-1)", Err(Num)),
            ("=IFERROR(0^0,9)", Ok(Number(9.))),
            ("=IFS(FALSE,1/0,TRUE,20,FALSE,2/0)", Ok(Number(20.))),
            (
                "=AND(ISERROR(#NUM!),ISNA(#N/A),ISNUMBER(1),ISBLANK(A1))",
                Ok(Bool(true)),
            ),
            (r#"=NOT(ISTEXT("42"))"#, Ok(Bool(false))),
        ],
    );
}

#[test]
fn date_boundaries_and_workbook_epochs() {
    let mut sheet = Sheet::default();
    check(
        &sheet,
        &[
            ("=DATE(1970,1,1)", Ok(Number(25569.))),
            ("=DATE(1900,2,29)", Ok(Number(60.))),
            ("=DAY(60)", Ok(Number(29.))),
            ("=YEAR(DATE(2023,13,1))", Ok(Number(2024.))),
            ("=MONTH(DATE(2024,3,0))", Ok(Number(2.))),
            ("=DAY(EDATE(DATE(2024,1,31),1))", Ok(Number(29.))),
            ("=DAY(EOMONTH(DATE(2024,3,1),-1))", Ok(Number(29.))),
            ("=WEEKDAY(DATE(2024,1,1),2)", Ok(Number(1.))),
            (r#"=DAYS("2024-03-01","2024-02-28")"#, Ok(Number(2.))),
            (r#"=YEAR("2024年02月30日")"#, Err(Value)),
        ],
    );
    sheet.date1904 = true;
    check(
        &sheet,
        &[
            ("=DATE(1904,1,1)", Ok(Number(0.))),
            ("=YEAR(0)", Ok(Number(1904.))),
            ("=WEEKDAY(0)", Ok(Number(6.))),
        ],
    );
}

#[test]
fn office_text_masks_round_numbers_and_preserve_calendar_epochs() {
    let mut sheet = Sheet::default();
    sheet.set((0, 0), "0.00%".into());
    check(
        &sheet,
        &[
            (r#"=TEXT(1.005,"0.00")"#, Ok(Text("1.01".into()))),
            (
                r##"=TEXT(-12345.5,"#,##0.00")"##,
                Ok(Text("-12,345.50".into())),
            ),
            (r#"=TEXT(0.12345,A1)"#, Ok(Text("12.35%".into()))),
            (r#"=TEXT(0.1235,"0.0%")"#, Ok(Text("12.4%".into()))),
            (r#"=TEXT(0.125,"0%")"#, Ok(Text("13%".into()))),
            (r#"=TEXT(123,"00000")"#, Ok(Text("00123".into()))),
            (r#"=TEXT(60,"yyyy-mm-dd")"#, Ok(Text("1900-02-29".into()))),
            (
                r#"=TEXT(TIME(9,7,5),"hh:mm:ss")"#,
                Ok(Text("09:07:05".into())),
            ),
            (
                r#"=TEXT(DATE(2024,2,29)+TIME(23,59,45),"yyyy/mm/dd hh:mm")"#,
                Ok(Text("2024/03/01 00:00".into())),
            ),
            (r#"=TEXT(7,"0.00.0")"#, Err(Value)),
            (r#"=TEXT(7,"nonsense")"#, Err(Value)),
        ],
    );
    sheet.date1904 = true;
    check(
        &sheet,
        &[
            (
                r#"=TEXT(0,"yyyy年m月d日")"#,
                Ok(Text("1904年1月1日".into())),
            ),
            (r#"=DATEVALUE("1904/01/01")"#, Ok(Number(0.))),
            (r#"=DATEVALUE("1900-12-30")"#, Err(Value)),
        ],
    );
}

#[test]
fn office_intervals_multiples_and_sum_of_squares() {
    let mut sheet = Sheet::default();
    sheet.paste((0, 0), "3\n4\n标签").unwrap();
    check(
        &sheet,
        &[
            (r#"=DATEVALUE("8/22/2011")"#, Ok(Number(40777.))),
            (r#"=DATEVALUE("2011年8月22日 21:05")"#, Ok(Number(40777.))),
            (r#"=DATEVALUE("2023-02-29")"#, Err(Value)),
            (r#"=TIMEVALUE("22-Aug-2011 6:00 PM")"#, Ok(Number(0.75))),
            (r#"=TIMEVALUE("25:00")"#, Err(Value)),
            (r#"=DATEDIF("2024-02-29","2025-02-28","Y")"#, Ok(Number(0.))),
            (
                r#"=DATEDIF("2024-02-29","2025-02-28","M")"#,
                Ok(Number(11.)),
            ),
            (r#"=DATEDIF("2024-02-28","2024-03-01","D")"#, Ok(Number(2.))),
            (
                r#"=DATEDIF("2001-06-01","2002-08-15","YD")"#,
                Ok(Number(75.)),
            ),
            (
                r#"=DATEDIF("2001-06-01","2002-08-15","ym")"#,
                Ok(Number(2.)),
            ),
            (
                r#"=DATEDIF("2001-06-01","2002-08-15","MD")"#,
                Ok(Number(14.)),
            ),
            (r#"=DATEDIF(3,2,"M")"#, Err(Num)),
            ("=CEILING(-2.5,-2)", Ok(Number(-4.))),
            ("=CEILING(-2.5,2)", Ok(Number(-2.))),
            ("=CEILING(0.3,0.1)", Ok(Number(0.3))),
            ("=FLOOR(-2.5,-2)", Ok(Number(-2.))),
            ("=FLOOR(-2.5,2)", Ok(Number(-4.))),
            ("=FLOOR(2.5,-2)", Err(Num)),
            ("=FLOOR(1,0)", Err(Divide)),
            ("=MROUND(-10,-3)", Ok(Number(-9.))),
            ("=MROUND(1.3,0.2)", Ok(Number(1.4))),
            ("=MROUND(5,-2)", Err(Num)),
            ("=ODD(-2)", Ok(Number(-3.))),
            ("=ODD(0)", Ok(Number(1.))),
            ("=EVEN(-1.5)", Ok(Number(-2.))),
            (r#"=SUMSQ(A1:A4,"5",TRUE)"#, Ok(Number(51.))),
        ],
    );
}

#[test]
fn extended_formula_and_error_cache_roundtrip() -> anyhow::Result<()> {
    use crate::{Body, Kind};
    let Body::Sheet(mut book) = Body::read(Kind::Sheet, Kind::Sheet.template().to_vec())? else {
        panic!()
    };
    let cases = [
        (r#"=_xlfn.TEXTJOIN("-",TRUE,"甲","乙")"#, "甲-乙"),
        ("=SQRT(-1)", "#NUM!"),
        ("=IFERROR(A2,100)", "100"),
        ("=YEAR(DATE(2024,2,29))", "2024"),
        ("=_xlfn.XMATCH(100,A3:A4)", "1"),
        ("=RANK.EQ(100,A3:A4)", "2"),
        ("=QUARTILE.INC(A3:A4,0)", "100"),
        ("=NETWORKDAYS.INTL(DATE(2026,12,1),DATE(2026,12,7),1)", "5"),
        ("=ISOWEEKNUM(DATE(2026,1,1))", "1"),
        (r#"=TEXT(123,"00000")"#, "00123"),
        (
            r#"=TEXT(EOMONTH(DATEVALUE("2024-02-10"),0)+TIMEVALUE("09:05"),"yyyy-mm-dd hh:mm")"#,
            "2024-02-29 09:05",
        ),
        (r#"=DATEDIF(DATE(2024,1,1),DATE(2025,4,2),"M")"#, "15"),
        (
            "=SUMSQ(MROUND(9,3),FLOOR(3.7,2),CEILING(2.5,1),ODD(2),EVEN(-1))",
            "107",
        ),
    ];
    for (row, (expr, _)) in cases.iter().enumerate() {
        book.sheets[0].set((row, 0), (*expr).into());
    }
    let bytes = book.bytes()?;
    let xml = crate::office::Package::new(bytes.clone())?.xml("xl/worksheets/sheet1.xml")?;
    let document = roxmltree::Document::parse(&xml)?;
    let formulas: Vec<_> = document
        .descendants()
        .filter(|n| n.has_tag_name("f"))
        .map(|n| n.text().unwrap_or(""))
        .collect();
    let Body::Sheet(saved) = Body::read(Kind::Sheet, bytes)? else {
        panic!()
    };
    for (row, (expr, result)) in cases.iter().enumerate() {
        // Verify the actual stored spelling including modern function
        // prefixes, and the formula a user sees in the editor separately.
        let expected = match row {
            5 => "_xlfn.RANK.EQ(100,A3:A4)",
            6 => "_xlfn.QUARTILE.INC(A3:A4,0)",
            8 => "_xlfn.ISOWEEKNUM(DATE(2026,1,1))",
            _ => &expr[1..],
        };
        assert_eq!(formulas[row], expected);
        assert_eq!(
            saved.sheets[0].input((row, 0)),
            expr.replace("=_xlfn.", "=")
        );
        assert_eq!(saved.sheets[0].cached((row, 0)).as_deref(), Some(*result));
    }
    Ok(())
}
