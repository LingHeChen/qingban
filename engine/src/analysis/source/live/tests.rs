use super::*;
use crate::office::Package;
use std::io::{Cursor, Write};

// A sparse paged sheet with both fast-path rows and general XML (formulas).
fn paged() -> Sheet {
    let mut template = zip::ZipArchive::new(Cursor::new(
        include_bytes!("../../../../assets/example.xlsx").as_slice(),
    ))
    .unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..template.len() {
        let orig = template.by_index(i).unwrap();
        if orig.name() != "xl/worksheets/sheet1.xml" {
            out.raw_copy_file(orig).unwrap();
            continue;
        }
        out.start_file(orig.name(), zip::write::SimpleFileOptions::default())
            .unwrap();
        let xml = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><dimension ref="A1:D2400"/><sheetData>
<row r="1"><c r="A1" t="inlineStr"><is><t>key</t></is></c><c r="B1" t="inlineStr"><is><t>val</t></is></c><c r="C1" t="inlineStr"><is><t>misc</t></is></c><c r="D1" t="inlineStr"><is><t>hide</t></is></c></row>
<row r="2"><c r="A2"><v>1</v></c><c r="B2"><v>20</v></c><c r="C2"><f>2+2</f><v>4</v></c></row>
<row r="3"><c r="A3"><v>2</v></c><c r="B3"><f>6*7</f><v>42</v></c><c r="D3"><v>100</v></c></row>
<row r="4"><c r="B4"><v>9</v></c><c r="C4"><f>2+8</f></c></row>
<row r="2400"><c r="A2400"><v>3</v></c><c r="B2400"><v>80</v></c></row>
"#;
        out.write_all(xml.as_bytes()).unwrap();
        out.write_all(&vec![b' '; 6 * 1024 * 1024]).unwrap();
        out.write_all(b"</sheetData></worksheet>").unwrap();
    }
    let buf = out.finish().unwrap().into_inner();
    let sh = Book::read(Package::new(buf).unwrap())
        .unwrap()
        .sheets
        .remove(0);
    assert!(sh.paged());
    sh.finish_index(&AtomicBool::default()).unwrap();
    sh
}

fn updated() -> Sheet {
    let mut sh = paged();
    for (at, s) in [
        ((0, 1), "revenue"), // header
        ((1, 1), "300"),     // overwrite
        ((2, 1), ""),        // clear a cached formula
        ((3, 0), "'0007"),   // previously absent cell
        ((4, 1), "=A2+1"),   // new formula has no cached value
        ((4, 2), "'=A2+1"),  // literal
        ((5, 2), "="),
        ((37, 1), "600"), // missing physical row
        ((2399, 1), "900"),
        ((2401, 1), "1200"),         // beyond stored XML
        ((2404, 3), "not selected"), // still extends the visible workbook
    ] {
        assert!(sh.set(at, s.into()), "edit {at:?} failed");
    }
    sh
}

fn read(sh: &Sheet, s: &Source, w: Option<Window<'_>>) -> (Table, Load) {
    read_views(
        &[ViewInput {
            sheet: sh,
            source: s,
            window: w,
        }],
        None,
        &AtomicBool::default(),
        &mut (512 * 1024 * 1024),
    )
    .unwrap()
    .pop()
    .unwrap()
}

#[test]
fn paged_stream_overlays_edits_before_type_conversion() {
    let sh = updated();
    let mut src = Source::new("data".into());
    src.columns = vec!["key".into(), "revenue".into(), "misc".into()];
    src.types.insert("revenue".into(), "int".into());
    let (t, stats) = read(&sh, &src, None);
    assert_eq!(t.len(), 2404);
    assert_eq!(
        (
            stats.cached_formulas,
            stats.recalculated_formulas,
            stats.missing_formula_values
        ),
        (0, 3, 0)
    );
    assert_eq!(t.columns[0].data.at(2), Value::Text("0007"));
    assert_eq!(t.columns[1].data.at(0), Value::Int(300));
    assert_eq!(t.columns[1].data.at(1), Value::Null);
    assert_eq!(t.columns[1].data.at(3), Value::Int(2));
    assert_eq!(t.columns[1].data.at(36), Value::Int(600));
    assert_eq!(t.columns[1].data.at(2398), Value::Int(900));
    assert_eq!(t.columns[1].data.at(2400), Value::Int(1200));
    assert_eq!(t.columns[1].data.at(2403), Value::Null);
    assert_eq!(t.columns[2].data.at(0), Value::Text("4"));
    assert_eq!(t.columns[2].data.at(2), Value::Text("10"));
    assert_eq!(t.columns[2].data.at(3), Value::Text("=A2+1"));
    assert_eq!(t.columns[2].data.at(4), Value::Text("="));
    // The offline, stored-only entry must never silently discard patches.
    assert!(
        sh.visit_saved_columns(0..8, &[0], |_, _, _| Ok(()))
            .is_err()
    );
}

#[test]
fn edited_visible_order_and_disjoint_columns_agree_with_cell_reads() {
    let mut sh = updated();
    assert!(sh.set((50, 1), "bad number outside visible rows".into()));
    let rows = (1..2405).rev().filter(|&r| r != 50).collect::<Vec<_>>();
    let window = Window {
        lo: (0, 0),
        hi: (rows.len() - 1, 2),
        visible: Some(&rows),
        columns: Some(&[0, 2]),
    };
    let mut src = Source::new("selection".into());
    src.types.insert("A".into(), "text".into());
    src.types.insert("C".into(), "text".into());
    let (t, _) = read(&sh, &src, Some(window));
    assert_eq!(t.len(), rows.len());
    assert_eq!(t.columns.len(), 2);
    for (i, &r) in rows.iter().enumerate() {
        for (col, physical) in [0, 2].into_iter().enumerate() {
            let actual = t.columns[col].data.at(t.id(i) as usize);
            let (s, _) = cell_value(&sh, (r, physical));
            assert_eq!(
                actual,
                if s.is_empty() {
                    Value::Null
                } else {
                    Value::Text(&s)
                }
            );
        }
    }
    let mut src = Source::new("orange".into());
    src.types.insert("B".into(), "int".into());
    let (t, _) = read(
        &sh,
        &src,
        Some(Window {
            lo: (0, 1),
            hi: (rows.len() - 1, 1),
            columns: None,
            ..window
        }),
    );
    assert_eq!(
        t.columns[0].data.at(t.id(rows.len() - 1) as usize),
        Value::Int(300)
    );
}

#[test]
fn style_and_width_edits_leave_saved_formula_results_intact() {
    let mut sh = paged();
    assert!(sh.set_width(0, 200.));
    let mut style = sh.style((1, 1));
    style.bold = !style.bold;
    assert!(sh.set_style((1, 1), style));
    let mut src = Source::new("data".into());
    src.columns = vec!["val".into()];
    let (t, info) = read(&sh, &src, None);
    assert_eq!(t.len(), 2399);
    assert_eq!(info.cached_formulas, 1);
    assert_eq!(t.columns[0].data.at(1), Value::Int(42));
}

use super::memory::{CacheReport, ColumnCache};
use std::sync::Arc;
fn cached(
    cache: &ColumnCache,
    owner: &Arc<AtomicBool>,
    sh: &Sheet,
    src: &Source,
    w: Option<Window<'_>>,
    budget: &mut usize,
) -> Result<(Table, Load, CacheReport)> {
    let mut query = cache.query(owner, std::slice::from_ref(sh));
    let (t, info) = query
        .read_views(
            &[ViewInput {
                sheet: sh,
                source: src,
                window: w,
            }],
            budget,
        )?
        .pop()
        .unwrap();
    Ok((t, info, query.commit()?))
}

#[test]
fn formula_reads_and_cached_columns_stay_inside_each_grant() {
    let mut sh = updated();
    sh.set((1, 0), "20".into());
    sh.set((1, 1), "=A2*2".into());
    sh.set((1, 2), "=SUMPRODUCT(A2:A3,B2:B3)".into());
    let owner = Arc::default();
    let cache = ColumnCache::default();
    let mut spec = Source::new("selection".into());
    spec.columns = vec!["B".into(), "C".into()];
    let all = Window {
        lo: (1, 0),
        hi: (2401, 2),
        visible: None,
        columns: None,
    };
    let narrow = Window {
        columns: Some(&[1, 2]),
        ..all
    };
    let mut budget = 1_000_000;
    let (t, stats, _) = cached(&cache, &owner, &sh, &spec, Some(all), &mut budget).unwrap();
    assert_eq!(stats.missing_formula_values, 0);
    assert_eq!(t.columns[0].data.at(0), Value::Int(40));
    assert_eq!(t.columns[1].data.at(0), Value::Text("800"));
    let (restricted, info, hits) =
        cached(&cache, &owner, &sh, &spec, Some(narrow), &mut budget).unwrap();
    assert_eq!(hits.hit_columns, 0);
    assert_eq!(restricted.columns[0].data.at(0), Value::Null);
    assert_eq!(restricted.columns[1].data.at(0), Value::Null);
    assert!(info.missing_formula_values >= 2 && !info.import_warning.is_empty());
    let stop = AtomicBool::default();
    let mut reader = LiveValues::selection(
        &sh,
        Window {
            lo: (0, 0),
            hi: (1, 2),
            visible: Some(&[4, 3]),
            columns: None,
        },
        &stop,
    )
    .unwrap();
    assert!(reader.get((1, 0)).is_err());
    assert_eq!(reader.get((4, 1)).unwrap().state, FormulaState::Unavailable);
}
#[test]
fn cache_misses_hits_partial_projection_and_raw_input_budget() {
    let sh = updated();
    let cache = ColumnCache::default();
    let owner = Arc::default();
    let mut s = Source::new("data".into());
    s.columns = vec!["revenue".into(), "misc".into()];
    let mut cold = 1_000_000;
    let (a, sa, first) = cached(&cache, &owner, &sh, &s, None, &mut cold).unwrap();
    assert_eq!(
        (
            first.hit_columns,
            first.miss_columns,
            first.inserted_columns
        ),
        (0, 2, 2)
    );
    let mut warm = 1_000_000;
    let (b, sb, second) = cached(&cache, &owner, &sh, &s, None, &mut warm).unwrap();
    assert_eq!(
        (
            second.hit_columns,
            second.miss_columns,
            second.inserted_columns
        ),
        (2, 0, 0)
    );
    assert_eq!(warm, cold);
    assert_eq!(
        (sa.cached_formulas, sa.missing_formula_values),
        (sb.cached_formulas, sb.missing_formula_values)
    );
    assert_eq!((sa.column_bytes, sa.rows), (sb.column_bytes, sb.rows));
    assert!(Arc::ptr_eq(&a.columns[0].data, &b.columns[0].data));
    let mut too_small = 1_000_000 - warm - 1;
    assert!(cached(&cache, &owner, &sh, &s, None, &mut too_small).is_err());

    s.columns = vec!["key".into(), "revenue".into()];
    s.types.insert("key".into(), "text".into());
    let mut available = 1_000_000;
    let (mixed, _, partial) = cached(&cache, &owner, &sh, &s, None, &mut available).unwrap();
    assert_eq!((partial.hit_columns, partial.inserted_columns), (1, 1));
    let (uncached, _) = read(&sh, &s, None);
    for (lhs, rhs) in mixed.columns.iter().zip(uncached.columns) {
        assert_eq!(lhs.name, rhs.name);
        for i in 0..a.len() {
            assert_eq!(lhs.data.at(i), rhs.data.at(i));
        }
    }
    s.types.insert("revenue".into(), "decimal:2".into());
    let (money, _, changed) = cached(&cache, &owner, &sh, &s, None, &mut available).unwrap();
    assert_eq!((changed.hit_columns, changed.miss_columns), (1, 1));
    assert_eq!(money.columns[1].data.at(0), Value::Int(30000));
    let (_, _, independent) =
        cached(&cache, &Arc::default(), &sh, &s, None, &mut available).unwrap();
    assert_eq!(independent.hit_columns, 0);
}

#[test]
fn cached_projected_columns_keep_view_order_and_scope() {
    let sh = updated();
    let cache = ColumnCache::default();
    let owner = Arc::default();
    let rows = (1..2405).rev().filter(|r| *r != 2).collect::<Vec<_>>();
    let w = Window {
        lo: (0, 0),
        hi: (rows.len() - 1, 2),
        visible: Some(&rows),
        columns: Some(&[0, 2]),
    };
    let mut s = Source::new("selection".into());
    let mut budget = 1_000_000;
    s.columns = vec!["C".into()];
    let (first, _, _) = cached(&cache, &owner, &sh, &s, Some(w), &mut budget).unwrap();
    s.columns.push("A".into());
    let (mixed, _, partial) = cached(&cache, &owner, &sh, &s, Some(w), &mut budget).unwrap();
    assert_eq!(partial.hit_columns, 1);
    let (both, _, hot) = cached(&cache, &owner, &sh, &s, Some(w), &mut budget).unwrap();
    assert_eq!(hot.hit_columns, 2);
    for i in 0..rows.len() {
        let val = first.columns[0].data.at(first.id(i) as usize);
        assert_eq!(val, both.columns[0].data.at(both.id(i) as usize));
        assert_eq!(val, mixed.columns[0].data.at(mixed.id(i) as usize));
        assert_eq!(
            both.columns[1].data.at(both.id(i) as usize),
            mixed.columns[1].data.at(mixed.id(i) as usize)
        );
    }
    let shorter = Window { lo: (1, 0), ..w };
    let (short, _, cold) = cached(&cache, &owner, &sh, &s, Some(shorter), &mut budget).unwrap();
    assert_eq!(cold.hit_columns, 0);
    assert_eq!(short.len(), both.len() - 1);
    let other = Window {
        columns: Some(&[0]),
        hi: (w.hi.0, 0),
        ..w
    };
    assert!(cached(&cache, &owner, &sh, &s, Some(other), &mut budget).is_err());
}

#[test]
fn cache_does_not_publish_partial_or_revoked_imports() {
    let sh = updated();
    let cache = ColumnCache::default();
    let owner = Arc::default();
    let mut s = Source::new("data".into());
    s.columns = vec!["revenue".into()];
    let mut budget = 1_000_000;
    let stage = || {
        let mut q = cache.query(&owner, std::slice::from_ref(&sh));
        q.read_views(
            &[ViewInput {
                sheet: &sh,
                source: &s,
                window: None,
            }],
            &mut 100_000,
        )
        .unwrap();
        q
    };
    drop(stage());
    let (_, _, first) = cached(&cache, &owner, &sh, &s, None, &mut budget).unwrap();
    assert_eq!(first.hit_columns, 0);
    let old = stage();
    cache.revoke(&owner);
    assert!(old.commit().is_err());
    assert!(cached(&cache, &owner, &sh, &s, None, &mut budget).is_err());
    let (_, _, fresh) = cached(&cache, &Arc::default(), &sh, &s, None, &mut budget).unwrap();
    assert_eq!(fresh.hit_columns, 0);
}

#[test]
fn cache_bound_is_shared_lru_and_revoke_does_not_evict_other_grants() {
    let sh = updated();
    let a = Arc::default();
    let b = Arc::default();
    let mut s = Source::new("data".into());
    s.columns = vec!["revenue".into()];
    let run = |c: &ColumnCache, who: &Arc<AtomicBool>| {
        cached(c, who, &sh, &s, None, &mut 1_000_000).unwrap().2
    };
    let size = run(&ColumnCache::default(), &a).retained_bytes;
    let too_small = ColumnCache::with_capacity(size - 1);
    let skipped = run(&too_small, &a);
    assert_eq!((skipped.inserted_columns, skipped.retained_bytes), (0, 0));
    assert_eq!(run(&too_small, &a).hit_columns, 0);
    let pool = ColumnCache::with_capacity(2 * size);
    let c = Arc::default();
    assert_eq!(run(&pool, &a).retained_bytes, size);
    assert_eq!(run(&pool, &b).retained_bytes, size);
    assert_eq!(run(&pool, &a).hit_columns, 1); // b is now least recent
    assert_eq!(run(&pool, &c).inserted_columns, 1);
    assert_eq!(run(&pool, &a).hit_columns, 1);
    assert_eq!(run(&pool, &b).hit_columns, 0);
    pool.revoke(&a);
    assert_eq!(run(&pool, &c).inserted_columns, 1);
    assert_eq!(run(&pool, &b).hit_columns, 1);
}

#[test]
fn cache_keys_isolate_sheets_headers_and_count_only_views() {
    let mut second = updated();
    assert!(second.set((1, 1), "777".into()));
    let sheets = [updated(), second];
    let cache = ColumnCache::default();
    let owner = Arc::default();
    let mut src = Source::new("data".into());
    src.columns = vec!["revenue".into()];
    let read = |index: usize, source: &Source| {
        let mut query = cache.query(&owner, &sheets);
        let (t, _) = query
            .read_views(
                &[ViewInput {
                    sheet: &sheets[index],
                    source,
                    window: None,
                }],
                &mut 1_000_000,
            )
            .unwrap()
            .pop()
            .unwrap();
        (t, query.commit().unwrap())
    };
    assert_eq!(read(0, &src).1.miss_columns, 1);
    let (right, r) = read(1, &src);
    assert_eq!(r.miss_columns, 1);
    assert_eq!(right.columns[0].data.at(0), Value::Int(777));
    let (left, l) = read(0, &src);
    assert_eq!(l.hit_columns, 1);
    assert_eq!(left.columns[0].data.at(0), Value::Int(300));
    src.header = 2;
    src.columns = vec!["300".into()];
    assert_eq!(read(0, &src).1.miss_columns, 1);
    src.columns.clear();
    src.count_only = true;
    let (t, counts) = read(0, &src);
    assert_eq!(t.len(), 2403);
    assert_eq!((counts.hit_columns, counts.miss_columns), (0, 0));
    assert_eq!(read(0, &Source { header: 1, ..src }).0.len(), 2404);
}
