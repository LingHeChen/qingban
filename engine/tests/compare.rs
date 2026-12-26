use anyhow::Result;
use qingban_engine::{
    Body, Kind,
    compare::{Change, Options, Report, Source},
    native::Pdf,
};
use std::sync::atomic::AtomicBool;

const ORIGINAL: &[u8] = include_bytes!("../../examples/PDF改稿练习.pdf");
const REVISION: &[u8] = include_bytes!("../../examples/春山漫步修订稿.docx");

#[cfg(target_os = "macos")]
#[test]
fn word_and_its_own_quartz_export_have_identical_text() -> Result<()> {
    let word = Body::read(Kind::Word, REVISION.to_vec())?;
    let pdf = Body::read(Kind::Pdf, qingban_engine::export::pdf(&word)?)?;
    let stop = AtomicBool::new(false);
    let report = Report::compare(
        [
            Source::capture(&word)?.read(&stop)?,
            Source::capture(&pdf)?.read(&stop)?,
        ],
        Options::default(),
        &stop,
    )?;
    assert!(
        report.edits.is_empty(),
        "{}",
        report.summary(["Word", "PDF"])
    );
    Ok(())
}

#[test]
fn cross_format_report_locates_the_same_words_without_editing_either_file() -> Result<()> {
    let original = Body::read(Kind::Pdf, ORIGINAL.to_vec())?;
    let revised = Body::read(Kind::Word, REVISION.to_vec())?;
    let saved = revised.bytes()?;
    let stop = AtomicBool::new(false);
    let mut report = Report::compare(
        [
            Source::capture(&original)?.read(&stop)?,
            Source::capture(&revised)?.read(&stop)?,
        ],
        Options::default(),
        &stop,
    )?;
    assert!(!report.coarse && report.warning().is_empty());
    let summary = report.summary(["原稿.pdf", "修订稿.docx"]);
    assert!(
        summary.contains("共 9 处文字差异（修改 7，新增 1，删除 1）"),
        "{summary}"
    );
    assert!(summary.contains("青石公园【北】门") && summary.contains("青石公园【东】门"));
    assert!(summary.contains("第 13 段") && summary.contains("【请自备雨具。】"));
    let [a, b] = &report.documents;
    let first = &report.edits[0];
    assert_eq!(a.location(&first.before).part, 0);
    assert_eq!(b.location(&first.after).part, 4);
    let Body::Pdf(pdf) = &original else {
        unreachable!()
    };
    let marks = a.pdf_marks(pdf, &first.before);
    assert_eq!(marks.len(), 1);
    let [x, y, w, h] = marks[0];
    assert!(
        (x - 111.).abs() < 4. && (y - 275.).abs() < 6. && (8.0..22.).contains(&w) && h > 8.,
        "{marks:?}"
    );
    let add = &report.edits[3];
    assert_eq!(add.change(), Change::Added);
    let (line, selection) = b.selection(&add.after);
    let Body::Word(doc) = &revised else {
        unreachable!()
    };
    let phrase = doc.lines[line]
        .text
        .chars()
        .skip(selection.start)
        .take(selection.len())
        .collect::<String>();
    assert_eq!(phrase, "请自备雨具。");
    assert_eq!(a.location(&report.edits[4].before).part, 1);
    report.swap();
    assert_eq!(report.edits[3].change(), Change::Removed);
    assert_eq!(report.edits[4].change(), Change::Added);
    assert!(original.bytes()? == ORIGINAL);
    assert!(revised.bytes()? == saved);
    Ok(())
}

#[test]
fn reflow_and_width_are_optional_and_significant_digits_are_preserved() -> Result<()> {
    let stop = AtomicBool::new(false);
    let compare = |old: &[&str], new: &[&str], options| {
        let read = |lines: &[&str]| {
            Source::Word(lines.iter().map(|s| s.to_string()).collect()).read(&stop)
        };
        Report::compare([read(old)?, read(new)?], options, &stop)
    };
    let a = ["金额 １２，", "Café\u{fffc}"];
    let b = ["金额12,Cafe\u{301}"];
    assert!(compare(&a, &b, Options::default())?.edits.is_empty());
    for opts in [
        Options {
            ignore_space: false,
            fold_width: true,
        },
        Options {
            ignore_space: true,
            fold_width: false,
        },
    ] {
        assert!(!compare(&a, &b, opts)?.edits.is_empty());
    }
    let changed = compare(&["① 付款 10 万"], &["1 付款 100 万"], Options::default())?;
    assert_eq!(changed.edits.len(), 2);
    assert!(
        Source::Word(vec!["未完成".into()])
            .read(&AtomicBool::new(true))
            .is_err()
    );
    Ok(())
}

#[test]
fn no_text_is_not_a_match_and_page_order_follows_the_open_pdf() -> Result<()> {
    let stop = AtomicBool::new(false);
    let mut blank = Pdf::read(Kind::Pdf.template())?;
    assert!(
        Source::capture(&Body::Pdf(blank.clone()))?
            .read(&stop)
            .unwrap_err()
            .to_string()
            .contains("OCR")
    );
    let mut pdf = Pdf::read(ORIGINAL)?;
    let a = Source::capture(&Body::Pdf(pdf.clone()))?.read(&stop)?;
    pdf.pages.insert(1, blank.pages.remove(0));
    pdf.pages.push(pdf.pages[0].clone());
    let b = Source::capture(&Body::Pdf(pdf))?.read(&stop)?;
    let r = Report::compare([a, b], Options::default(), &stop)?;
    assert!(r.warning().contains("修订稿有 1 页"));
    assert_eq!(r.edits.len(), 1);
    assert_eq!(r.edits[0].change(), Change::Added);
    assert_eq!(r.documents[1].location(&r.edits[0].after).last, 3);
    Ok(())
}
