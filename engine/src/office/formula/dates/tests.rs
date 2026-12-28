use super::*;
use Scalar::Number;

fn check(mut calc: Calc<'_>, cases: &[(&str, Eval)]) {
    for (formula, expected) in cases {
        assert_eq!(&calc.preview((9, 9), formula), expected, "{formula}");
    }
}

#[test]
fn clock_rollover_fractional_serial_and_text_input() {
    let mut sheet = Sheet::default();
    sheet.set((0, 0), "=DATE(2024,3,1)+TIME(23,59,59)".into());
    sheet.set((1, 0), "2024-03-01 6:05:12 PM".into());
    check(
        Calc::new(&sheet),
        &[
            ("=TIME(27,0,0)", Ok(Number(0.125))),
            ("=TIME(1,-30,0)", Ok(Number(1. / 48.))),
            ("=TIME(0,0,-1)", Err(Num)),
            ("=TIME(32768,0,0)", Err(Num)),
            ("=HOUR(A1)", Ok(Number(23.))),
            ("=MINUTE(A1)", Ok(Number(59.))),
            ("=SECOND(A1)", Ok(Number(59.))),
            ("=HOUR(A2)", Ok(Number(18.))),
            ("=SECOND(A2)", Ok(Number(12.))),
            (r#"=HOUR("12:15 am")"#, Ok(Number(0.))),
            (r#"=MINUTE("08:07:59.8")"#, Ok(Number(8.))),
            (r#"=SECOND("12:65")"#, Err(Value)),
            ("=SECOND(-0.01)", Err(Num)),
            ("=HOUR(2958466)", Err(Num)),
        ],
    );
}

#[test]
fn weeks_at_the_year_boundary_and_both_workbook_epochs() {
    let mut sheet = Sheet::default();
    check(
        Calc::new(&sheet),
        &[
            ("=ISOWEEKNUM(DATE(2021,1,1))", Ok(Number(53.))),
            ("=WEEKNUM(DATE(2021,1,1),21)", Ok(Number(53.))),
            ("=WEEKNUM(DATE(2021,1,1),2)", Ok(Number(1.))),
            ("=ISOWEEKNUM(DATE(2018,12,31))", Ok(Number(1.))),
            ("=WEEKNUM(DATE(2024,1,7))", Ok(Number(2.))),
            ("=WEEKNUM(DATE(2024,1,7),11)", Ok(Number(1.))),
            ("=WEEKNUM(DATE(2024,1,2),12)", Ok(Number(2.))),
            ("=WEEKNUM(2,3)", Err(Num)),
            ("=WEEKNUM(-1)", Err(Num)),
            ("=WORKDAY(59,1)", Ok(Number(60.))),
            ("=NETWORKDAYS(59,61)", Ok(Number(3.))),
            ("=WORKDAY(2958465,1)", Err(Num)),
            ("=WORKDAY(0,-1)", Err(Num)),
            ("=WORKDAY(0,2147483647)", Err(Num)),
        ],
    );
    sheet.date1904 = true;
    check(
        Calc::new(&sheet),
        &[
            ("=ISOWEEKNUM(0)", Ok(Number(53.))),
            ("=WORKDAY(0,1)", Ok(Number(3.))),
            ("=WORKDAY(3,-1)", Ok(Number(0.))),
            ("=NETWORKDAYS(0,3)", Ok(Number(2.))),
            ("=NETWORKDAYS(0,3,0)", Ok(Number(1.))),
            ("=WORKDAY(2957003,1)", Err(Num)),
        ],
    );
}

#[test]
fn workday_and_networkdays_exclude_holidays_once_and_obey_weekends() {
    let mut sheet = Sheet::default();
    sheet.set((0, 0), "=DATE(2024,1,5)".into());
    sheet.set((0, 1), "=DATE(2024,1,12)".into());
    sheet.set((0, 2), r#"="0000011""#.into());
    let mut holidays = Sheet::default();
    holidays.name = "假期".into();
    for (index, text) in ["=DATE(2024,1,8)", "45297", "45299.5", "2024-01-10"]
        .iter()
        .enumerate()
    {
        holidays.set((index, 0), text.to_string());
    }
    let others = [holidays];
    check(
        Calc::with_siblings(&sheet, &[], &others),
        &[
            ("=NETWORKDAYS(A1,B1,'假期'!A1:A5)", Ok(Number(4.))),
            ("=NETWORKDAYS(B1,A1,'假期'!A:A)", Ok(Number(-4.))),
            ("=NETWORKDAYS(A1,A1)", Ok(Number(1.))),
            ("=NETWORKDAYS(A1,A1,A1)", Ok(Number(0.))),
            ("=WORKDAY(A1,1.9,'假期'!A1:A5)", Ok(Number(45300.))),
            ("=WORKDAY(45300,-1,'假期'!A5:A1)", Ok(Number(45296.))),
            ("=WORKDAY.INTL(A1,1,,'假期'!A1)", Ok(Number(45300.))),
            ("=WORKDAY.INTL(45297.5,0)", Ok(Number(45297.))),
            ("=WORKDAY.INTL(DATE(2012,1,1),90,11)", Ok(Number(41013.))),
            ("=WORKDAY.INTL(A1,1,7)", Ok(Number(45298.))),
            (r#"=WORKDAY.INTL(A1,1,"0000000")"#, Ok(Number(45297.))),
            (r#"=NETWORKDAYS.INTL(A1,B1,"0000011")"#, Ok(Number(6.))),
            ("=NETWORKDAYS.INTL(A1,B1,C1,'假期'!A1:A5)", Ok(Number(4.))),
            (r#"=NETWORKDAYS.INTL(A1,B1,"1111111")"#, Ok(Number(0.))),
            (r#"=WORKDAY.INTL(A1,1,"1111111")"#, Err(Value)),
            (r#"=WORKDAY.INTL(A1,1,"10120")"#, Err(Value)),
            ("=WORKDAY.INTL(A1,1,0)", Err(Num)),
            ("=WORKDAY(A1,2,-1)", Err(Num)),
            ("=NETWORKDAYS(1,10,J9:J10)", Err(Cycle)),
            ("=NETWORKDAYS(A1,B1,1/0)", Err(Divide)),
        ],
    );
}

#[test]
fn long_workday_offsets_use_the_whole_holiday_range_and_respect_scope() {
    let mut sheet = Sheet::default();
    for row in 0..96 {
        sheet.set((row, 0), (45_293 + row).to_string());
    }
    check(
        Calc::new(&sheet),
        &[
            (
                r#"=WORKDAY.INTL(45292,70,"0000000",A1:A96)"#,
                Ok(Number(45458.)),
            ),
            (
                r#"=WORKDAY.INTL(45458,-70,"0000000",A1:A96)"#,
                Ok(Number(45292.)),
            ),
            (
                r#"=NETWORKDAYS.INTL(45293,45458,"0000000",A1:A96)"#,
                Ok(Number(70.)),
            ),
            ("=NETWORKDAYS(0,2958465)", Ok(Number(2113190.))),
            ("=WORKDAY(0,2113190)", Ok(Number(2958465.))),
        ],
    );
    #[cfg(feature = "mcp")]
    check(
        Calc::new(&sheet).restricted(CalcScope {
            lo: (0, 0),
            hi: (9, 9),
            rows: None,
            columns: None,
        }),
        &[("=IFERROR(WORKDAY(45292,1,A1:A96),0)", Err(Unsupported))],
    );
}
