use anyhow::Result;
use qingban::{
    Body, Kind,
    office::{
        formula::Calc,
        sheet::{
            ROWS,
            query::{Aggregate, Pivot, PivotSort, Progress},
        },
    },
};

fn request() -> Pivot {
    Pivot {
        sheet: 0,
        range: ((0, 0), (ROWS - 1, 2)),
        header: true,
        group: 0,
        split: Some(1),
        value: 2,
        aggregate: Aggregate::Mean,
        sort: PivotSort::Descending,
        skip_blank: false,
        totals: true,
    }
}
#[test]
fn pivot_weights_totals_and_excludes_hidden_filtered_rows() -> Result<()> {
    let Body::Sheet(mut b) = Body::read(Kind::Sheet, Kind::Sheet.template().to_vec())? else {
        unreachable!()
    };
    let s = &mut b.sheets[0];
    s.paste((0,0),"部门\t季度\t金额\n甲\tQ1\t1\n甲\tQ2\t3\n乙\tQ2\t11\n乙\tQ2\t=2+3\n甲\tQ1\t200\n乙\tQ1\t500\n甲\tQ1\t=1/0\n乙\tQ2\t文字")?;
    s.set_rows_hidden(5..6, true)?;
    let mapped = [0, 8, 1, 2, 5, 4, 3];
    let p = b
        .clone()
        .pivot_report(request(), Some(&mapped), &Progress::default())?;
    assert_eq!(p.groups, 2);
    assert_eq!((p.records, p.non_numeric, p.separate), (5, 1, false));
    assert_eq!(p.total, Some(5.));
    assert_eq!(b.sheets.len() + 1, p.book.sheets.len());
    let Body::Sheet(saved) = Body::read(Kind::Sheet, p.book.bytes()?)? else {
        unreachable!()
    };
    assert_eq!(saved.sheets[0].input((4, 2)), "=2+3");
    assert!(saved.sheets[0].row_hidden(5));
    assert_eq!(saved.active, p.book.active);
    let output = saved.sheets.last().unwrap();
    assert_eq!(output.name, "透视汇总");
    assert_eq!(output.frozen_panes(), (1, 1));
    assert_eq!(output.input((1, 0)), "乙");
    assert_eq!(output.input((1, 2)), "8");
    assert!(output.input((1, 1)).is_empty());
    assert_eq!(output.input((3, 3)), "5");
    let mut c = Calc::new(output);
    assert_eq!(c.display((0, 1)), "Q1");
    assert_eq!(c.display((3, 0)), "总计");
    assert!(!output.is_literal((1, 2)));
    assert!(
        b.clone()
            .pivot_report(request(), None, &Progress::default())
            .is_err()
    );
    let stop = Progress::default();
    stop.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(b.pivot_report(request(), Some(&mapped), &stop).is_err());
    Ok(())
}

#[test]
fn pivot_csv_retains_literal_labels_in_a_separate_editable_sheet() -> Result<()> {
    let csv = "分类,季度,金额\n=1+2,Q1,7\n001,Q2,3\n001,Q1,2\n";
    let Body::Sheet(b) = Body::read(Kind::Csv, csv.as_bytes().to_vec())? else {
        unreachable!()
    };
    let spec = Pivot {
        aggregate: Aggregate::Sum,
        split: None,
        ..request()
    };
    let p = b.clone().pivot_report(spec, None, &Progress::default())?;
    assert!(p.separate);
    assert_eq!(p.total, Some(12.));
    let Body::Sheet(saved) = Body::read(Kind::Sheet, p.book.bytes()?)? else {
        unreachable!()
    };
    let sheet = &saved.sheets[0];
    assert_eq!(sheet.input((1, 0)), "=1+2");
    assert_eq!(sheet.input((2, 0)), "001");
    assert_eq!(sheet.input((2, 1)), "5");
    assert!(!sheet.is_formula((1, 0)));
    assert_eq!(b.bytes()?, csv.as_bytes());
    Ok(())
}

#[test]
fn pivot_refresh_roundtrips_grows_shrinks_and_protects_manual_changes() -> Result<()> {
    use qingban::office::sheet::Book;
    let prog = Progress::default();
    let mut b = Book::read_bytes(Kind::Sheet.template().to_vec(), &Default::default())?;
    b.sheets[0].paste((0, 0), "团队\t季度\t回款\n甲\tQ1\t5\n乙\tQ2\t9\n甲\tQ1\t3")?;
    let mut spec = request();
    spec.aggregate = Aggregate::Sum;
    let report = b.pivot_report(spec, None, &prog)?;
    let dst = report.book.active;
    let mut saved = Book::read_bytes(report.book.bytes()?, &Default::default())?;
    let link = saved.sheets[dst].pivot_link().expect("保存重开丢失关联");
    assert_eq!(link.spec, spec);
    assert_eq!(link.last, (3, 3));
    assert_eq!(saved.sheets[dst].input((3, 3)), "17");
    assert_eq!(saved.pivot_detail_rows(dst, (2, 1), &prog)?, vec![0, 1, 3]);
    assert_eq!(saved.pivot_detail_rows(dst, (3, 2), &prog)?, vec![0, 2]);
    assert_eq!(
        saved.pivot_detail_rows(dst, (3, 3), &prog)?,
        vec![0, 1, 2, 3]
    );
    assert!(saved.pivot_detail_rows(dst, (1, 1), &prog).is_err());
    saved.sheets[0].paste((4, 0), "丙\tQ3\t15")?;
    assert!(saved.pivot_detail_rows(dst, (2, 1), &prog).is_err());
    // Preserve data in the same worksheet but outside the generated area.
    assert!(saved.sheets[dst].set((10, 4), "=1+9".into()));
    assert!(saved.sheets[dst].set_width(0, 287.));
    let mut edited = saved.clone();
    edited.sheets[dst].set((1, 1), "手工添加".into());
    assert!(edited.refresh_pivot(dst, spec, &prog).is_err());
    let mut neighbour = saved.clone();
    neighbour.sheets[dst].set((4, 4), "保留".into());
    assert!(neighbour.refresh_pivot(dst, spec, &prog).is_err());
    let growth = saved.refresh_pivot(dst, spec, &prog)?;
    assert_eq!(growth.book.sheets.len(), dst + 1);
    let mut expanded = Book::read_bytes(growth.book.bytes()?, &Default::default())?;
    let summary = &expanded.sheets[dst];
    assert_eq!(summary.pivot_link().unwrap().last, (4, 4));
    assert_eq!(summary.input((4, 4)), "32");
    assert_eq!(summary.input((10, 4)), "=1+9");
    assert!((summary.column_width(0) - 287.).abs() < 2.);
    spec.split = None;
    spec.aggregate = Aggregate::Mean;
    expanded.sheets[0].set((4, 0), "甲".into());
    let smaller = expanded.refresh_pivot(dst, spec, &prog)?;
    let again = Book::read_bytes(smaller.book.bytes()?, &Default::default())?;
    let result = &again.sheets[dst];
    assert_eq!(result.pivot_link().unwrap().last, (3, 1));
    assert_eq!(result.input((3, 1)), "8");
    assert_eq!(result.input((4, 4)), "");
    assert_eq!(result.input((0, 2)), "");
    assert_eq!(result.input((10, 4)), "=1+9");
    let result = again.refresh_pivot(dst, spec, &prog)?;
    assert_eq!(result.total, Some(8.));
    Ok(())
}

#[test]
fn pivot_refresh_all_is_atomic_including_results_based_on_other_results() -> Result<()> {
    use qingban::office::sheet::Book;
    let p = Progress::default();
    let mut b = Book::read_bytes(Kind::Sheet.template().to_vec(), &Default::default())?;
    b.sheets[0].paste((0, 0), "班组\t月份\t数量\n甲\t3\t10\n乙\t2\t20")?;
    let mut spec = request();
    spec.split = None;
    spec.aggregate = Aggregate::Sum;
    spec.totals = false;
    let b = b.pivot_report(spec, None, &p)?.book;
    let first = b.active;
    spec.sheet = first;
    spec.value = 1;
    spec.totals = true;
    spec.range.1.1 = 1;
    let mut b = b.pivot_report(spec, None, &p)?.book;
    let second = b.active;
    b.active = 0;
    b.sheets[0].set((1, 2), "100".into());
    let mut collision = b.clone();
    collision.sheets[second].set((3, 1), "手工输入".into());
    assert!(collision.clone().refresh_all_pivots(&p).is_err());
    assert_eq!(collision.sheets[first].input((1, 1)), "20");
    let (next, n) = b.refresh_all_pivots(&p)?;
    assert_eq!(n, 2);
    assert_eq!(next.active, 0);
    assert_eq!(next.sheets[second].input((3, 1)), "120");
    Ok(())
}
