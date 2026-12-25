//! Optional local check. The filename and cell contents never enter test output.
use anyhow::{Context, Result};
use qingban::{Body, office::sheet::Book};
use std::time::Instant;
fn open_workbook() -> Result<Book> {
    let path = std::env::var_os("QINGBAN_TEST_XLSX").context("Set QINGBAN_TEST_XLSX")?;
    let start = Instant::now();
    let Body::Sheet(book) = Body::open(std::path::Path::new(&path))? else {
        anyhow::bail!("expected a workbook")
    };
    eprintln!(
        "opened directory of {} sheets and active sheet in {:.2?}",
        book.sheets.len(),
        start.elapsed()
    );
    Ok(book)
}
#[test]
#[ignore = "requires a local XLSX path in QINGBAN_TEST_XLSX"]
fn check_large_workbook() -> Result<()> {
    let book = open_workbook()?;
    for (i, sh) in book.sheets.iter().enumerate() {
        let (r, c) = sh.extent();
        eprintln!("sheet {}: {} rows, {} cols", i + 1, r + 1, c + 1);
        for row in [0, r / 2, r] {
            let count = (0..=c)
                .filter(|&col| !sh.input((row, col)).is_empty())
                .count();
            eprintln!("row {}: {} values", row + 1, count);
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires a local XLSX path in QINGBAN_TEST_XLSX"]
fn edit_and_reopen_large_sheet() -> Result<()> {
    use anyhow::ensure;
    let mut b = open_workbook()?;
    let i = b
        .sheets
        .iter()
        .rposition(|s| s.paged() && !s.readonly())
        .context("No editable large sheet")?;
    let sh = &mut b.sheets[i];
    let (r, c) = sh.extent();
    let sample = |sh: &qingban::office::sheet::Sheet| {
        [0, r / 2, r].map(|row| {
            (0..=c)
                .map(|col| sh.input((row, col)).into_owned())
                .collect::<Vec<_>>()
        })
    };
    let before = sample(sh);
    ensure!(
        sh.set((r, c), "轻办测试 <末格> ＆ &".into()),
        "Last cell uneditable"
    );
    ensure!(sh.set((r / 2, 0), "=5*4".into()), "Middle cell uneditable");
    let start = Instant::now();
    let temp = tempfile::tempdir()?;
    let path = std::env::var_os("QINGBAN_TEST_NEW_FILE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| temp.path().join("copy.xlsx"));
    let out = b.stage(&path)?;
    out.persist_noclobber(&path)?;
    eprintln!(
        "wrote {} bytes in {:.2?}",
        path.metadata()?.len(),
        start.elapsed()
    );
    drop(b);
    let Body::Sheet(mut reopened) = Body::open(&path)? else {
        unreachable!()
    };
    let check = &reopened.sheets[i];
    let mut expected = before;
    expected[2][c] = "轻办测试 <末格> ＆ &".into();
    expected[1][0] = "=5*4".into();
    ensure!(
        check.extent() == (r, c) && sample(check) == expected,
        "Row verification failed"
    );
    ensure!(
        check.cached((r / 2, 0)).as_deref() == Some("20"),
        "Formula cache not preserved"
    );
    // Exercise replace-in-place only on the private, disposable copy.
    // An older undo snapshot must remain seekable after Windows closes
    // the original file handle to allow atomic replacement.
    if path.parent() == Some(temp.path()) {
        let previous = reopened.clone();
        let value = "二次保存";
        ensure!(
            reopened.sheets[i].set((r, c), value.into()),
            "Reopened cell uneditable"
        );
        reopened.stage(&path)?.persist(&path)?;
        let Body::Sheet(latest) = Body::open(&path)? else {
            unreachable!()
        };
        ensure!(
            sample(&previous.sheets[i]) == expected,
            "Undo snapshot changed"
        );
        expected[2][c] = value.into();
        ensure!(
            sample(&latest.sheets[i]) == expected,
            "Overwrite check failed"
        );
        eprintln!("Checked in-place save and retained snapshot on temporary copy");
    }
    Ok(())
}

#[test]
#[ignore = "requires a local XLSX path in QINGBAN_TEST_XLSX"]
fn scan_large_workbook() -> Result<()> {
    use std::sync::atomic::AtomicBool;
    let b = open_workbook()?;
    let (i, sheet) = b
        .sheets
        .iter()
        .enumerate()
        .rfind(|(_, s)| s.paged() && !s.hidden)
        .context("no visible large sheet")?;
    let (r, c) = sheet.extent();
    // Pick a value from the last row without disclosing its contents.
    let pos = (0..=c)
        .map(|col| (r, col))
        .max_by_key(|&p| sheet.input(p).len())
        .unwrap();
    let query = sheet.input(pos);
    anyhow::ensure!(!query.is_empty(), "empty last row");
    let cancel = AtomicBool::new(false);
    let start = Instant::now();
    let mut hit = false;
    b.find_cells(&query, &cancel, |sheet, at| {
        hit |= sheet == i && at == pos;
        true
    })?;
    anyhow::ensure!(hit, "expected last-row hit");
    eprintln!("Reached final row with a match in {:.2?}", start.elapsed());
    let mut n = 0;
    let start = Instant::now();
    b.find_cells("0", &cancel, |_, _| {
        n += 1;
        n < 10_000
    })?;
    eprintln!("Emitted {n} common hits in {:.2?}", start.elapsed());
    Ok(())
}

#[test]
#[ignore = "requires a local XLSX path in QINGBAN_TEST_XLSX"]
fn virtual_loading() -> Result<()> {
    use std::sync::atomic::AtomicBool;
    let b = open_workbook()?;
    let (i, large) = b
        .sheets
        .iter()
        .enumerate()
        .rfind(|(_, s)| s.paged() && !s.hidden)
        .context("missing large sheet")?;
    let before = large.stats();
    eprintln!(
        "First view: {} initialized sheets, {} shared strings, {} large-sheet bytes",
        b.sheets.iter().filter(|s| s.initialized()).count(),
        before.shared_strings,
        before.decompressed_bytes
    );
    if i != b.active {
        assert!(!before.initialized);
        assert_eq!(before.decompressed_bytes, 0);
    }
    let stop = AtomicBool::new(false);
    let start = Instant::now();
    large.prepare(0..64, &stop)?;
    let page = large.stats();
    eprintln!(
        "First 64 rows in {:.2?}, {} plain bytes, {} shared strings",
        start.elapsed(),
        page.decompressed_bytes,
        page.shared_strings
    );
    assert!(large.ready(0));
    let bottom = large.view_extent().0;
    if bottom > 5000 {
        assert!(!page.complete);
        assert!(page.indexed_through < bottom);
        let start = Instant::now();
        large.prepare(bottom - 25..bottom + 1, &stop)?;
        eprintln!("Cold jump to row {} in {:.2?}", bottom + 1, start.elapsed());
        let start = Instant::now();
        large.prepare(bottom / 2..bottom / 2 + 26, &stop)?;
        eprintln!("Return to the middle in {:.2?}", start.elapsed());
        assert!(large.ready(bottom / 2));
    }
    Ok(())
}

#[test]
#[ignore = "requires a local XLSX path in QINGBAN_TEST_XLSX"]
fn filter_stage_timings() -> Result<()> {
    use qingban::office::sheet::query::{Op, Progress, Query, Rule};
    let book = open_workbook()?;
    let i = book.active;
    let sh = &book.sheets[i];
    let start = Instant::now();
    let columns = sh.populated_columns(&Progress::default().stop)?;
    let col = columns.iter().position(|&v| v).context("empty sheet")?;
    eprintln!("enable {:?}, width {}", start.elapsed(), columns.len());
    let start = Instant::now();
    let stats = book.project(i, &Query {
        header: Some(0), group: Some(col), stats_only: true, ..Default::default()
    }, &Progress::default())?;
    eprintln!("groups {:?}, rows {}, distinct {}", start.elapsed(), stats.scanned, stats.groups.items.len());
    let first = stats.groups.items.first().context("no data")?;
    let query = Query {
        header: Some(0),
        rules: vec![Rule { col, op: Op::AnyOf, values: vec![first.value.clone()], ..Default::default() }],
        ..Default::default()
    };
    let start = Instant::now();
    let result = stats.selection_index.as_ref().context("index unavailable")?
        .apply(&query, &Progress::default()).context("unexpected fallback")??;
    eprintln!("indexed apply {:?}", start.elapsed());
    let start = Instant::now();
    let full = book.project(i, &query, &Progress::default())?;
    eprintln!("full apply {:?}", start.elapsed());
    assert_eq!(result.rows, full.rows);
    assert!(result.rows.len() > first.count);
    let start = Instant::now();
    let index = book.preload_filter(i, &Progress::default())?;
    eprintln!("preload {:?}, width {}, buffers {:.2} MiB", start.elapsed(), index.width(),
        index.buffer_bytes() as f64 / 1048576.0);
    for c in [col, 1, 10, 35] {
        if c >= index.width() { continue; }
        let q = Query {
            header: Some(0), group: Some(c), stats_only: true,
            rules: if c == col { vec![] } else { query.rules.clone() },
            ..Default::default()
        };
        let start = Instant::now();
        let fast = book.project_indexed(i, &q, &Progress::default(), Some(&index))?;
        eprintln!("column {} groups {:?}", c + 1, start.elapsed());
        let reference = book.project(i, &q, &Progress::default())?;
        assert_eq!(fast.groups.total, reference.groups.total);
        assert!(fast.groups.items.iter().map(|g| (&g.value,g.count))
            .eq(reference.groups.items.iter().map(|g| (&g.value,g.count))));
    }
    Ok(())
}

#[test]
#[ignore = "requires a local XLSX path in QINGBAN_TEST_XLSX"]
fn large_sheet_filtered_projection() -> Result<()> {
    use qingban::office::sheet::query::{Op, Progress, Query, Rule};
    let book = open_workbook()?;
    let sh = book
        .sheets
        .iter()
        .find(|s| s.paged())
        .context("no paged sheet")?;
    let start = Instant::now();
    let query = Query {
        header: Some(0),
        rules: vec![Rule {
            col: 0,
            op: Op::NonEmpty,
            value: String::new(),
            ..Default::default()
        }],
        sort: Some((1, true)),
        total: Some(3),
        ..Default::default()
    };
    let projection = sh.project(&query, &Progress::default())?;
    let last = sh.extent().0;
    assert_eq!(projection.scanned, last);
    assert_eq!(projection.rows[0], 0);
    let mut unique = vec![false; last + 1];
    for &r in &*projection.rows {
        assert!(!unique[r]);
        unique[r] = true;
    }
    for &row in projection.rows.iter().skip(1).take(6) {
        assert!(!sh.input((row, 0)).is_empty());
    }
    eprintln!(
        "Projection scanned {} rows in {:.2?}",
        projection.scanned,
        start.elapsed()
    );
    Ok(())
}

#[test]
#[ignore = "requires a local XLSX path in QINGBAN_TEST_XLSX"]
fn preview_large_workbook() -> Result<()> {
    use qingban::{
        native::Pdf,
        printing::{Plan, Settings, SheetView, Source},
    };
    use std::sync::atomic::AtomicBool;
    let book = open_workbook()?;
    let last = book
        .sheets
        .iter()
        .rposition(|s| !s.hidden)
        .context("no visible sheets")?;
    let active = book.active;
    let body = Body::Sheet(book);
    let Body::Sheet(book) = &body else {
        unreachable!()
    };
    let stop = AtomicBool::new(false);
    for index in [active, last] {
        let before = book.sheets[last].stats();
        let now = Instant::now();
        let src = Source::capture(
            &body,
            None,
            SheetView {
                index,
                ..Default::default()
            },
        )?;
        let plan = Plan::create(src, Settings::for_body(&body), String::new(), &stop)?;
        let elapsed = now.elapsed();
        let bytes = plan.render(&[0], &stop, |_| {})?;
        let p = Pdf::read(&bytes)?;
        assert_eq!(p.pages.len(), 1);
        assert!(!p.pages[0].text().is_empty());
        let after = book.sheets[last].stats();
        eprintln!(
            "sheet {}: {} pages, plan {:.2?}, with first page {:.2?}, last sheet indexed through {}, bytes decompressed {}",
            index + 1,
            plan.pages(),
            elapsed,
            now.elapsed(),
            after.indexed_through,
            after.decompressed_bytes
        );
        if index != last && !before.initialized {
            assert!(!after.initialized, "unrelated details sheet loaded")
        }
        if index == last && plan.pages() > 100 && !before.complete {
            assert!(!after.complete, "first page consumed whole sheet");
            assert!(
                plan.validate_output(&(0..plan.pages().min(1001)).collect::<Vec<_>>())
                    .is_err()
            );
        }
    }
    Ok(())
}
#[test]
#[ignore = "read-only seek to the last printed page, requires QINGBAN_TEST_XLSX"]
fn print_last_page_and_narrow_range() -> Result<()> {
    use qingban::{
        native::Pdf,
        printing::{Plan, Scope, Settings, SheetView, Source},
    };
    use std::sync::atomic::AtomicBool;
    let book = open_workbook()?;
    let index = book
        .sheets
        .iter()
        .rposition(|s| !s.hidden)
        .context("no visible sheet")?;
    let body = Body::Sheet(book);
    let stop = AtomicBool::new(false);
    let source = Source::capture(
        &body,
        None,
        SheetView {
            index,
            ..Default::default()
        },
    )?;
    let mut settings = Settings::for_body(&body);
    settings.grid.repeat = 1;
    let p = Plan::create(source.clone(), settings.clone(), String::new(), &stop)?;
    let now = Instant::now();
    let last = p.pages() - 1;
    let data = p.render(&[last], &stop, |_| {})?;
    let out = Pdf::read(&data)?;
    let Body::Sheet(book) = &body else {
        unreachable!()
    };
    let end = book.sheets[index].view_extent().0 + 1;
    assert_eq!(out.pages.len(), 1);
    assert!(!out.pages[0].text().trim().is_empty());
    assert!(p.describe(last).contains(&end.to_string()));
    eprintln!("last page of {} rows: {:.2?}", end, now.elapsed());
    let now = Instant::now();
    settings.grid.scope = Scope::Area;
    settings.grid.area = format!("B{}:F{}", end.saturating_sub(9).max(1), end);
    settings.grid.repeat = 0;
    let focused = Plan::create(source, settings, String::new(), &stop)?;
    let bytes = focused.render(&[0], &stop, |_| {})?;
    let out = Pdf::read(&bytes)?;
    assert!(!out.pages[0].text().trim().is_empty());
    eprintln!("next narrow page: {:.2?}", now.elapsed());
    Ok(())
}
