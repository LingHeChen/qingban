use qingban_engine::{
    Body, Kind,
    clean::{Delimiter, Fill, Operation, Request, Split},
    office::{
        Package,
        formula::Calc,
        sheet::{Book, COLS, Sheet},
    },
};
use std::sync::{Arc, atomic::AtomicBool};

fn csv(input: &str) -> Book {
    Book::csv(input.as_bytes().to_vec(), &Default::default()).unwrap()
}
fn xlsx() -> Book {
    let Body::Sheet(b) = Body::read(Kind::Sheet, Kind::Sheet.template().to_vec()).unwrap() else {
        panic!()
    };
    b
}
fn request(operation: Operation) -> Request {
    Request {
        sheet: 0,
        from: (0, 0),
        to: (99, 0),
        visible: None,
        through_end: true,
        include_hidden: false,
        header: true,
        trim: false,
        ignore_case: false,
        keys: vec![0],
        operation,
    }
}
fn dedup() -> Request {
    request(Operation::Deduplicate { keep_last: false })
}
fn split() -> Request {
    request(Operation::Split(Split::default()))
}
fn values(s: &Sheet, row: usize, n: usize) -> Vec<String> {
    (0..n)
        .map(|c| s.literal_text((row, c)).into_owned())
        .collect()
}
fn reload(b: &Book) -> Book {
    Book::read(Package::new(b.bytes().unwrap()).unwrap()).unwrap()
}
fn off() -> AtomicBool {
    AtomicBool::new(false)
}

// Supply structures the editor deliberately cannot create, through the same
// OOXML import path used by files produced by other spreadsheet programs.
fn structured(a2_extra: &str, a3_extra: &str, tail: &str) -> Book {
    use std::io::{Cursor, Write};
    use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};
    let mut input = ZipArchive::new(Cursor::new(Kind::Sheet.template())).unwrap();
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..input.len() {
        let file = input.by_index(i).unwrap();
        if file.name() != "xl/worksheets/sheet1.xml" {
            out.raw_copy_file(file).unwrap();
            continue;
        }
        out.start_file(file.name(), SimpleFileOptions::default())
            .unwrap();
        write!(
            out,
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
            <dimension ref="A1:C4"/><sheetData>
            <row r="1"><c r="A1" t="str"><v>编号</v></c></row>
            <row r="2"><c r="A2" t="str"><v>001，甲</v></c>{a2_extra}</row>
            <row r="3"><c r="A3" t="str"><v>001，甲</v></c>{a3_extra}</row>
            <row r="4"><c r="A4" t="str"><v>002，乙</v></c></row>
            </sheetData>{tail}</worksheet>"#
        )
        .unwrap();
    }
    Book::read(Package::new(out.finish().unwrap().into_inner()).unwrap()).unwrap()
}

#[test]
fn protected_and_merged_cells_allow_read_only_highlights() {
    for tail in [
        r#"<sheetProtection sheet="1"/>"#,
        r#"<mergeCells count="1"><mergeCell ref="B2:B3"/></mergeCells>"#,
    ] {
        let book = structured("", "", tail);
        let check = request(Operation::Highlight { by_row: false });
        assert_eq!(check.prepare(book.clone(), &off()).unwrap().affected, 2);
        assert!(dedup().prepare(book.clone(), &off()).is_err());
        assert!(split().prepare(book.clone(), &off()).is_err());
        assert_eq!(book.sheets[0].input((2, 0)), "001，甲");
    }
}

#[test]
fn deleting_the_owner_or_splitting_into_an_array_or_shared_result_is_blocked() {
    for kind in ["array", "shared"] {
        let formula = format!(r#"<c r="B3"><f t="{kind}" ref="B3:B4">1+1</f><v>2</v></c>"#);
        let book = structured("", &formula, "");
        let error = dedup().prepare(book.clone(), &off()).err().unwrap();
        assert!(format!("{error:#}").contains("共享公式"));
        let mut row4 = split();
        row4.from = (3, 0);
        row4.header = false;
        let error = row4.prepare(book.clone(), &off()).err().unwrap();
        assert!(format!("{error:#}").contains("B3:B4"));
        let mut fill = request(Operation::Fill(Fill::Fixed {
            value: "0".into(),
            as_text: false,
        }));
        fill.from = (2, 1);
        fill.to.1 = 1;
        let error = fill.prepare(book.clone(), &off()).err().unwrap();
        assert!(format!("{error:#}").contains("B3:B4"));
        row4.operation = Operation::Split(Split {
            append: true,
            ..Default::default()
        });
        let output = row4.prepare(book, &off()).unwrap().output.unwrap();
        assert_eq!(reload(&output).sheets[0].input((3, 3)), "乙");
    }
}

#[test]
fn indirect_references_are_rejected_but_quoted_words_and_deleted_normal_formulas_are_safe() {
    for expr in [r#"INDIRECT("A3")"#, "oFfSeT (A2,1,0)"] {
        let formula = format!(r#"<c r="C2"><f>{expr}</f><v>2</v></c>"#);
        let error = dedup()
            .prepare(structured(&formula, "", ""), &off())
            .err()
            .unwrap();
        assert!(format!("{error:#}").contains("间接引用"));
    }
    let b = structured(
        r#"<c r="C2" t="str"><f>"OFFSET("</f><v>OFFSET(</v></c>"#,
        r#"<c r="B3"><f>A3</f><v>2</v></c>"#,
        "",
    );
    let out = dedup().prepare(b, &off()).unwrap().output.unwrap();
    assert_eq!(reload(&out).sheets[0].input((2, 0)), "002，乙");
}

#[test]
fn fill_only_real_blanks_with_values_and_preserve_types_after_reopen() {
    let mut b = xlsx();
    let s = &mut b.sheets[0];
    for (at, v) in [
        ((0, 0), "编号"),
        ((0, 1), "金额"),
        ((0, 2), "来源"),
        ((1, 1), "=2*3"),
        ((1, 2), "乙"),
        ((2, 0), "'0012"),
        ((2, 2), "丁"),
        ((3, 2), "己"),
        ((4, 1), "=\"\""),
        ((5, 2), "辛"),
    ] {
        assert!(s.set(at, v.into()));
    }
    s.set_rows_hidden(2..3, true).unwrap();
    let mut r = request(Operation::Fill(Fill::Above));
    r.to.1 = 1;
    let p = r.prepare(b.clone(), &off()).unwrap();
    assert_eq!(p.skipped_hidden, 1);
    assert_eq!(p.affected, 1);
    assert_eq!(p.examples[0].at, (3, 1));
    assert_eq!(p.examples[0].matches, Some((1, 1)));
    let out = reload(&p.output.unwrap());
    let s = &out.sheets[0];
    assert!(s.is_formula((1, 1)) && s.is_formula((4, 1)));
    assert_eq!(s.input((3, 1)), "6");
    assert!(!s.is_literal((3, 1)));
    assert_eq!(s.input((2, 1)), "");
    assert_eq!(s.input((5, 1)), "");
    assert!(b.sheets[0].input((3, 1)).is_empty());
    r.include_hidden = true;
    let p = r.prepare(b.clone(), &off()).unwrap();
    assert!(p.needs_confirmation());
    let out = reload(&p.output.unwrap());
    assert_eq!(out.sheets[0].literal_text((3, 0)), "0012");
    assert!(out.sheets[0].is_literal((3, 0)));
    r.operation = Operation::Fill(Fill::Fixed {
        value: "=1+1".into(),
        as_text: false,
    });
    let out = reload(&r.prepare(b, &off()).unwrap().output.unwrap());
    assert!(!out.sheets[0].is_formula((1, 0)));
    assert_eq!(out.sheets[0].literal_text((1, 0)), "=1+1");

    let mut req = request(Operation::Fill(Fill::Below));
    req.visible = Some(Arc::new(vec![0, 3, 1]));
    let b = csv("编号,序号\n001,1\n002,2\n,3\n,4\n");
    let p = req.prepare(b, &off()).unwrap();
    assert_eq!(p.affected, 1);
    assert_eq!(
        p.output.unwrap().bytes().unwrap(),
        "编号,序号\n001,1\n002,2\n001,3\n,4\n".as_bytes()
    );
}

#[test]
fn split_unicode_quotes_empty_fields_and_unmatched_rows() {
    let mut b = xlsx();
    let s = &mut b.sheets[0];
    s.set((0, 0), "城市,姓名".into());
    s.set(
        (1, 0),
        "0012,\"上海，浦东\",\"王\"\"平\",,=1+1、'原文,12345678901234567890,".into(),
    );
    s.set((2, 0), "不变".into());
    s.set((2, 1), "相邻原文".into());
    let p = split().prepare(b.clone(), &off()).unwrap();
    assert_eq!((p.affected, p.target, p.conflicts), (1, (0, 7), 0));
    assert_eq!(b.sheets[0].input((1, 1)), "");
    let b = p.output.unwrap();
    for current in [&b, &reload(&b)] {
        let s = &current.sheets[0];
        assert_eq!(values(s, 0, 1), ["城市,姓名"]);
        assert_eq!(
            values(s, 1, 8),
            [
                "0012",
                "上海，浦东",
                "王\"平",
                "",
                "=1+1",
                "'原文",
                "12345678901234567890",
                ""
            ]
        );
        assert!(s.is_literal((1, 0)) && !s.is_formula((1, 4)));
        assert_eq!(values(s, 2, 2), ["不变", "相邻原文"]);
    }
}
#[test]
fn split_does_not_touch_the_source_during_preview_or_after_an_error() {
    let mut b = xlsx();
    let s = &mut b.sheets[0];
    s.set((1, 0), "甲,乙,丙".into());
    s.set((1, 1), "1".into());
    s.set((1, 2), "=10+20".into());
    let out = split().prepare(b.clone(), &off()).unwrap();
    assert_eq!(
        (out.conflicts, out.formulas, out.first_conflict),
        (1, 1, Some((1, 1)))
    );
    assert!(out.needs_confirmation());
    assert_eq!(b.sheets[0].input((1, 2)), "=10+20");
    let r = request(Operation::Split(Split {
        append: true,
        ..Default::default()
    }));
    let p = r.prepare(b.clone(), &off()).unwrap();
    assert_eq!((p.target, p.conflicts), ((3, 5), 0));
    let b2 = reload(&p.output.unwrap());
    assert_eq!(
        values(&b2.sheets[0], 1, 6),
        ["甲,乙,丙", "1", "=10+20", "甲", "乙", "丙"]
    );
    b.sheets[0].set((2, 0), "不完整,\"引号".into());
    let err = split().prepare(b.clone(), &off()).err().unwrap();
    assert!(format!("{err:#}").contains("A3"));
    assert_eq!(b.sheets[0].input((1, 1)), "1");
    let mut req = split();
    req.from.1 = COLS - 1;
    req.to.1 = COLS - 1;
    b.sheets[0].set((1, COLS - 1), "甲,乙".into());
    assert!(req.prepare(b, &off()).is_err());
}
#[test]
fn split_delimiters_keep_original_csv_encoding_and_quoted_records() {
    for (d, field) in [
        (Delimiter::Custom("::".into()), " 甲::::乙::丙 "),
        (Delimiter::Semicolon, " 甲；;乙;丙 "),
        (Delimiter::Tab, " 甲\t\t乙\t丙 "),
        (Delimiter::Space, "甲  乙　丙"),
        (Delimiter::Newline, " 甲\r\n\r\n乙\n丙 "),
        (Delimiter::Pipe, " 甲||乙｜丙 "),
    ] {
        let mut req = request(Operation::Split(Split {
            delimiter: d,
            merge: true,
            ..Default::default()
        }));
        req.trim = true;
        let book = csv(&format!("\u{feff}信息,备注\r\n\"{field}\",\r\n"));
        let p = req.prepare(book, &off()).unwrap();
        assert_eq!(
            p.output.unwrap().bytes().unwrap(),
            "\u{feff}信息,备注\r\n甲,乙,丙\r\n".as_bytes()
        );
    }
    let bad = request(Operation::Split(Split {
        delimiter: Delimiter::Custom(String::new()),
        ..Default::default()
    }));
    assert!(bad.prepare(csv("表头\na,b\n"), &off()).is_err());
}
#[test]
fn csv_remove_full_records_keep_first_or_last_preserve_ragged_and_bom() {
    let mut b = csv(
        "\u{feff}编号;备注\r\n001;\"甲\r\n乙\"\r\n002;丙\r\n001;丁;另列\r\n;空\r\n;再空\r\n002;尾",
    );
    b.sheets[0].set_width(0, 160.);
    let p = dedup().prepare(b.clone(), &off()).unwrap();
    assert_eq!((p.groups, p.affected, p.skipped_blank), (2, 2, 2));
    let out = p.output.unwrap();
    assert_eq!(out.sheets[0].column_width(0), 160.);
    assert_eq!(
        out.bytes().unwrap(),
        "\u{feff}编号;备注\r\n001;\"甲\r\n乙\"\r\n002;丙\r\n;空\r\n;再空".as_bytes()
    );
    b.sheets[0].set((6, 1), "尾部;改动".into());
    let p = request(Operation::Deduplicate { keep_last: true })
        .prepare(b, &off())
        .unwrap();
    assert_eq!(
        p.output.unwrap().bytes().unwrap(),
        "\u{feff}编号;备注\r\n001;丁;另列\r\n;空\r\n;再空\r\n002;\"尾部;改动\"".as_bytes()
    );
}
#[test]
fn compound_key_preserves_field_boundaries_and_order() {
    let b = csv("键,地区,编号\nA|B,C,1\na,B|C,2\n A ,B|C,3\nA|B,C,4\n,,5\n,,6\n");
    let mut r = dedup();
    r.to.1 = 2;
    r.keys = vec![0, 1];
    r.ignore_case = true;
    r.trim = true;
    let p = r.prepare(b.clone(), &off()).unwrap();
    assert_eq!((p.groups, p.affected, p.skipped_blank), (2, 2, 2));
    assert_eq!(
        p.output.unwrap().bytes().unwrap(),
        "键,地区,编号\nA|B,C,1\na,B|C,2\n,,5\n,,6\n".as_bytes()
    );
    r.operation = Operation::Highlight { by_row: true };
    let p = r.prepare(b, &off()).unwrap();
    assert_eq!((p.groups, p.affected), (2, 4));
    assert!(p.marks.contains((1, 0)) && p.marks.contains((4, 2)));
    assert!(!p.marks.contains((0, 0)) && !p.marks.contains((1, 3)) && !p.marks.contains((5, 1)));
    assert!(p.output.is_none());
}
#[test]
fn projection_keeps_first_visible_record_and_hidden_rows_unchanged() {
    let b = csv("编号,地区\nX,甲\nX,乙\nX,丙\nY,甲\n");
    let mut r = dedup();
    r.visible = Some(Arc::new(vec![0, 3, 1, 4]));
    let result = r.prepare(b.clone(), &off()).unwrap().output.unwrap();
    assert_eq!(
        result.bytes().unwrap(),
        "编号,地区\nX,乙\nX,丙\nY,甲\n".as_bytes()
    );
    r.operation = Operation::Highlight { by_row: false };
    r.to.1 = 1;
    let p = r.prepare(b.clone(), &off()).unwrap();
    assert_eq!((p.affected, p.groups), (4, 2));
    assert!(p.marks.contains((3, 0)) && p.marks.contains((4, 1)) && !p.marks.contains((2, 0)));
    assert_eq!(p.marks.next_after((0, 0), None), Some((1, 0)));
    assert_eq!(p.marks.next_after((1, 0), None), Some((1, 1)));
    assert_eq!(p.marks.next_after((4, 1), None), Some((1, 0)));
    let visible = Some([0, 4, 3, 1].as_slice());
    assert_eq!(p.marks.next_after((0, 0), visible), Some((1, 1)));
    assert_eq!(p.marks.next_after((1, 1), visible), Some((2, 0)));
    assert_eq!(p.marks.next_after((3, 1), visible), Some((1, 1)));
    assert_eq!(p.marks.next_after((1, 0), Some(&[0, 2])), None);
    assert_eq!(p.marks.next_after((0, 0), Some(&[])), None);
    r.visible = Some(Arc::new(vec![0, 1, 1]));
    assert!(r.prepare(b, &off()).is_err());
}
#[test]
fn xlsx_updates_absolute_and_relative_refs_caches_styles_and_other_sheets() {
    let mut b = xlsx();
    let s = &mut b.sheets[0];
    for (r, key) in ["姓名", "王", "王", "李", "吴", "吴"]
        .into_iter()
        .enumerate()
    {
        s.set((r, 0), key.into());
        if r != 0 {
            s.set((r, 1), r.to_string());
        }
    }
    s.set((3, 2), "=B4*$B$2".into());
    s.set((6, 1), "=SUM($B$2:$B$6)".into());
    let mut style = s.style((3, 0));
    style.fill = Some(0xffdddd);
    style.bold = true;
    s.set_style((3, 0), style);
    let name = s.name.clone();
    let second = b.add_sheet();
    b.sheets[second].set((0, 0), format!("=SUM('{name}'!$B$2:B6)"));
    let mut r = dedup();
    r.through_end = false;
    r.to.0 = 5;
    let p = r.prepare(b.clone(), &off()).unwrap();
    assert_eq!(p.affected, 2);
    let out = reload(&p.output.unwrap());
    let s = &out.sheets[0];
    assert_eq!(s.extent(), (4, 2));
    assert_eq!(s.input((2, 0)), "李");
    assert_eq!(s.style((2, 0)).fill, style.fill);
    assert!(s.style((2, 0)).bold);
    assert_eq!(s.input((2, 2)), "=B3*$B$2");
    assert_eq!(s.input((4, 1)), "=SUM($B$2:$B$4)");
    assert_eq!(s.cached((4, 1)).unwrap(), "8");
    assert_eq!(
        out.sheets[second].input((0, 0)),
        format!("=SUM('{name}'!$B$2:B4)")
    );
    assert_eq!(out.sheets[second].cached((0, 0)).unwrap(), "8");
    assert_eq!(Calc::workbook(&out, 0).number((2, 2)).unwrap(), 3.);
    b.sheets[second].set((0, 1), format!("='{name}'!$B$3"));
    assert!(
        r.prepare(b.clone(), &off()).is_err(),
        "直接引用被删行必须阻止"
    );
    assert_eq!(b.sheets[0].input((2, 0)), "王");
}
#[test]
fn blank_no_match_cancel_and_formula_errors_never_commit() {
    let b = csv("头\n甲\n乙\n");
    assert!(dedup().prepare(b.clone(), &off()).unwrap().output.is_none());
    assert!(split().prepare(b.clone(), &off()).unwrap().output.is_none());
    assert!(dedup().prepare(b, &AtomicBool::new(true)).is_err());
    let mut b = xlsx();
    b.sheets[0].set((1, 0), "=1/0".into());
    b.sheets[0].set((2, 0), "=1/0".into());
    assert!(dedup().prepare(b, &off()).is_err());
}

#[test]
#[ignore = "requires QINGBAN_TEST_XLSX generated by check_large.py"]
fn paged_orders_remove_and_highlight_by_store_id() {
    use std::{path::PathBuf, time::Instant};
    let path = PathBuf::from(std::env::var_os("QINGBAN_TEST_XLSX").unwrap());
    let Body::Sheet(book) = Body::open(&path).unwrap() else {
        panic!()
    };
    let s = &book.sheets[0];
    assert!(s.paged());
    assert_eq!(s.input((0, 1)), "store_id");
    let mut r = request(Operation::Highlight { by_row: false });
    r.from.1 = 1;
    r.to.1 = 1;
    r.keys = vec![1];
    let start = Instant::now();
    let p = r.prepare(book.clone(), &off()).unwrap();
    let count = s.extent().0;
    assert!(count >= 50000);
    assert_eq!(p.groups, 19997);
    assert_eq!(p.affected, count);
    assert!(p.marks.contains((1, 1)) && p.marks.contains((count, 1)) && !p.marks.contains((0, 1)));
    let highlight = start.elapsed();
    r.operation = Operation::Deduplicate { keep_last: true };
    let start = Instant::now();
    let p = r.prepare(book.clone(), &off()).unwrap();
    let dedup = start.elapsed();
    assert_eq!(p.affected, count - 19997);
    let next = p.output.unwrap();
    let start = Instant::now();
    let out = reload(&next);
    let copied = start.elapsed();
    let sheet = &out.sheets[0];
    assert_eq!(sheet.extent(), (19997, 4));
    for r in 1..=19997 {
        let n = count - 19997 + r - 1;
        let expected = [
            (n + 1).to_string(),
            (n * 8831 % 19997).to_string(),
            if n % 5 == 0 {
                "ok".to_string()
            } else {
                "pending".to_string()
            },
            ((n * 127 + 3) % 90997).to_string(),
            (n % 31 + 1).to_string(),
        ];
        assert_eq!(values(sheet, r, 5), expected, "第 {r} 条保留记录");
    }
    assert_eq!(s.extent().0, count);
    eprintln!(
        "清理回归 {count} 行 · 全部高亮 {highlight:.2?} · 保留末条并整行去重 {dedup:.2?} · 序列化并重开 {copied:.2?}"
    );
}

#[test]
fn split_retains_ragged_csv_trailing_empty_fields_and_unchanged_numeric_cells() {
    let b = csv("来源,备注\n甲｜乙｜,\n丙｜丁｜｜\n");
    let mut r = split();
    r.operation = Operation::Split(Split {
        delimiter: Delimiter::Pipe,
        ..Default::default()
    });
    let p = r.prepare(b, &off()).unwrap();
    let b = p.output.unwrap();
    assert_eq!(
        b.bytes().unwrap(),
        "来源,备注\n甲,乙,\n丙,丁,,\n".as_bytes()
    );

    let mut b = xlsx();
    let s = &mut b.sheets[0];
    s.set((1, 0), "商品,7".into());
    s.set((1, 1), "7".into());
    s.set((2, 1), "=SUM(B2:B2)".into());
    let p = split().prepare(b, &off()).unwrap();
    assert!(!p.needs_confirmation());
    let b = reload(&p.output.unwrap());
    assert!(!b.sheets[0].is_literal((1, 1)));
    assert_eq!(Calc::workbook(&b, 0).number((2, 1)).unwrap(), 7.);
}

#[test]
fn split_large_previews_are_shareable_and_maintain_the_source_dialect() {
    verify_split(2100);
}

#[test]
#[ignore = "large split benchmark"]
fn split_50000_order_rows_to_two_text_columns() {
    verify_split(50_000);
}

fn verify_split(n: usize) {
    use std::{fmt::Write, time::Instant};
    let mut x = xlsx();
    x.sheets[0].set((0, 0), "订单".into());
    let mut s = String::from("\u{feff}订单\t备注\r\n");
    for row in 1..=n {
        let payload = format!("{row:06}，杭州{row}");
        x.sheets[0].set((row, 0), payload.clone());
        writeln!(s, "{payload}\t{row}\r").unwrap();
    }
    let mut req = split();
    req.operation = Operation::Split(Split {
        append: true,
        ..Default::default()
    });
    for source in [reload(&x), csv(&s)] {
        let is_csv = source.sheets[0].is_csv();
        let start = Instant::now();
        let p = req.prepare(source.clone(), &off()).unwrap();
        let prepared = start.elapsed();
        assert_eq!(p.affected, n);
        assert_eq!(source.sheets[0].extent().1, usize::from(is_csv));
        assert!(source.sheets[0].literal_text((n, 0)).contains('，'));
        let out = p.output.unwrap();
        assert_eq!(out.sheets[0].edit_count(), 0);
        let clone_start = Instant::now();
        let copy = out.clone();
        let cloned = clone_start.elapsed();
        let bytes = copy.bytes().unwrap();
        let saved = if is_csv {
            assert!(
                bytes.starts_with("\u{feff}订单\t备注\r\n".as_bytes()) && bytes.ends_with(b"\r\n")
            );
            Book::csv(bytes, &Default::default()).unwrap()
        } else {
            Book::read(Package::new(bytes).unwrap()).unwrap()
        };
        let sh = &saved.sheets[0];
        let c = p.target.0;
        assert_eq!(sh.extent(), (n, c + 1));
        for row in 1..=n {
            assert_eq!(sh.literal_text((row, c)), format!("{row:06}"));
            assert_eq!(sh.literal_text((row, c + 1)), format!("杭州{row}"));
        }
        eprintln!(
            "分列 {} 行 · {} · 预览和准备写入 {:.2?} · 快照复制 {:.2?}",
            n,
            if is_csv { "CSV" } else { "XLSX" },
            prepared,
            cloned
        );
    }
}
