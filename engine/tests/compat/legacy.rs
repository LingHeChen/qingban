use anyhow::Result;
use qingban::{
    Body, Kind,
    office::{
        legacy,
        sheet::{Book, LoadProgress},
    },
};
use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::PathBuf,
};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/legacy")
        .join(name)
}

#[test]
fn all_25_expressions_and_both_sheet_names_survive() -> Result<()> {
    let path = fixture("example.xls");
    let book = Book::open(&path, &LoadProgress::default())?;
    assert_eq!(book.sheets.len(), 2);
    assert!(!book.sheets[1].initialized());
    let Body::Sheet(expected) = Body::read(Kind::Sheet, Kind::Sheet.example().1.to_vec())? else {
        unreachable!()
    };
    let mut count = 0;
    for (actual, example) in book.sheets.iter().zip(&expected.sheets) {
        assert_eq!(actual.name, example.name);
        for r in 0..12 {
            for c in 0..6 {
                let input = actual.input((r, c));
                let original = example.input((r, c));
                assert_eq!(input, original, "{} R{}C{}", actual.name, r + 1, c + 1);
                count += usize::from(original.starts_with('='));
            }
        }
    }
    assert_eq!(count, 25);
    assert_eq!(book.sheets[0].cached((1, 3)).as_deref(), Some("1080"));
    Ok(())
}

#[test]
fn workbook_literals_dates_merges_and_edits_roundtrip() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let out = tmp.path().join("新副本.xlsx");
    let mut body = Body::open(&fixture("mixed.xls"))?;
    let Body::Sheet(book) = &mut body else {
        unreachable!()
    };
    let first = &mut book.sheets[0];
    assert!(first.is_literal((0, 0)));
    assert_eq!(first.literal_text((0, 0)), "=文字");
    assert_eq!(first.input((0, 1)), "0099");
    assert_eq!(first.input((2, 1)), "=SUM('支出'!A1:A2)");
    assert_eq!(first.input((3, 1)), r#"=IF(B3>0,"是","否")"#);
    assert_eq!(first.input((4, 1)), "=ROUND('支出'!A1*0.5,2)");
    assert_eq!(first.visible_span((5, 1)), (0, 1));
    assert!(first.style((5, 0)).bold);
    assert!(first.frozen_header());
    assert_eq!(first.input((6, 0)), "长文本AB".repeat(5000));
    assert!(first.set((7, 1), "新写入".into()));
    body.save(&out)?;
    let saved = Book::open(&out, &LoadProgress::default())?;
    assert_eq!(saved.sheets[0].input((7, 1)), "新写入");
    assert_eq!(saved.sheets[0].input((6, 0)), "长文本AB".repeat(5000));
    assert_eq!(saved.sheets[1].input((0, 0)), "-1234.56");
    assert_eq!(saved.sheets[0].input((2, 1)), "=SUM('支出'!A1:A2)");
    Ok(())
}

#[test]
fn word_text_runs_tables_and_inline_picture_roundtrip() -> Result<()> {
    let Body::Word(example) = Body::open(&fixture("example.doc"))? else {
        unreachable!()
    };
    assert_eq!(example.lines[1].text, "山野来信");
    assert!(example.lines[1].style.bold);
    assert_eq!(
        example.lines.iter().filter(|p| p.cell.is_some()).count(),
        12
    );
    let mut body = Body::open(&fixture("mixed.doc"))?;
    let Body::Word(word) = &mut body else {
        unreachable!()
    };
    assert_eq!(word.lines[0].text, "轻办兼容性测试");
    assert_eq!(
        word.lines[1].text,
        "一段中文和 café。加粗斜体下划线\t测试\n换行"
    );
    assert_eq!(word.lines[2].style.align, qingban::Align::Center);
    assert_eq!(word.lines[3].images.len(), 1);
    assert_eq!(word.lines[3].images[0].width, 144.);
    assert_eq!(word.lines.iter().filter(|p| p.cell.is_some()).count(), 4);
    word.lines[0].text = "新版标题".into();
    let Body::Word(saved) = Body::read(Kind::Word, body.bytes()?)? else {
        unreachable!()
    };
    assert_eq!(saved.lines[0].text, "新版标题");
    assert_eq!(saved.lines[3].images.len(), 1);
    assert_eq!(saved.lines.last().unwrap().text, "第二页");
    Ok(())
}

#[test]
fn presentation_page_order_canvas_and_image_position_roundtrip() -> Result<()> {
    let mut body = Body::open(&fixture("mixed.ppt"))?;
    let Body::Slides(deck) = &mut body else {
        unreachable!()
    };
    assert_eq!(deck.slides.len(), 2);
    assert_eq!(deck.slides[0].notes(), "第一张演讲备注\n补充说明");
    assert_eq!(deck.slides[1].notes(), "第二张测试");
    assert_eq!((deck.width, deck.height), (864., 486.));
    let s = &mut deck.slides[0];
    assert_eq!(s.shapes.len(), 2);
    let title = &mut s.shapes[0];
    assert_eq!(title.text, "轻办演示测试");
    assert!(title.editable && title.style.bold);
    assert_eq!(title.style.size, 36.);
    assert_eq!(title.style.color, 0x056469);
    title.text = "更新标题".into();
    let pic = &s.shapes[1];
    assert!(pic.image.is_some());
    assert_eq!([pic.x, pic.y, pic.w, pic.h], [54., 216., 288., 144.]);
    let Body::Slides(saved) = Body::read(Kind::Slides, body.bytes()?)? else {
        unreachable!()
    };
    assert_eq!(saved.slides[0].shapes[0].text, "更新标题");
    assert_eq!(saved.slides[1].notes(), "第二张测试");
    assert_eq!(saved.slides[1].shapes[0].text, "第二页\nEnglish & 123");
    Ok(())
}

#[test]
fn old_suffixes_are_input_only_and_import_can_be_cancelled() -> Result<()> {
    let root = tempfile::tempdir()?;
    for (ext, kind) in [
        ("doc", Kind::Word),
        ("xls", Kind::Sheet),
        ("ppt", Kind::Slides),
    ] {
        let bytes = fs::read(fixture(&format!("mixed.{ext}")))?;
        let path = root.path().join(format!("只读.{}", ext.to_uppercase()));
        fs::write(&path, &bytes)?;
        assert_eq!(legacy::target(&path), Some(kind));
        assert!(Kind::from_path(&path).is_none());
        let stop = LoadProgress::default();
        stop.cancel();
        assert!(legacy::import(&path, &stop).is_err());
        assert!(Body::open(&path)?.save(&path).is_err());
        assert_eq!(fs::read(&path)?, bytes);
        fs::write(&path, &bytes[..64])?;
        assert!(Body::open(&path).is_err());
        fs::write(&path, kind.template())?;
        assert!(Body::open(&path).is_err());
    }
    Ok(())
}

#[test]
fn encryption_and_mismatched_streams_are_rejected() -> Result<()> {
    let root = tempfile::tempdir()?;
    for (ext, stream, offset, flag) in [
        ("doc", "WordDocument", 11, 1),
        ("xls", "Workbook", 20, 0),
        ("ppt", "Current User", 12, 255),
    ] {
        let path = root.path().join(format!("locked.{ext}"));
        fs::copy(fixture(&format!("mixed.{ext}")), &path)?;
        {
            let mut ole = cfb::open_rw(&path)?;
            let mut s = ole.open_stream(stream)?;
            s.seek(SeekFrom::Start(offset))?;
            if ext == "xls" {
                s.write_all(&[0x2f, 0])?;
            } else {
                let mut byte = [0];
                s.read_exact(&mut byte)?;
                s.seek(SeekFrom::Start(offset))?;
                s.write_all(&[byte[0] ^ flag])?;
            }
            s.flush()?;
        }
        let err = legacy::import(&path, &Default::default())
            .err()
            .expect("should reject");
        assert!(err.to_string().contains("加密"), "{err:#}");
    }
    fs::copy(fixture("mixed.ppt"), root.path().join("wrong.doc"))?;
    assert!(Body::open(&root.path().join("wrong.doc")).is_err());
    Ok(())
}

#[test]
fn unsupported_shared_formula_preserves_last_values_and_warns() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("缓存.xls");
    fs::copy(fixture("example.xls"), &path)?;
    {
        let mut ole = cfb::open_rw(&path)?;
        ole.create_storage("VBA")?;
        let mut s = ole.open_stream("Workbook")?;
        let mut data = Vec::new();
        s.read_to_end(&mut data)?;
        let tokens = [0x4c, 0, 0, 0xfe, 0xc0, 0x4c, 0, 0, 0xff, 0xc0, 5];
        let pos = data
            .windows(tokens.len())
            .position(|w| w == tokens)
            .unwrap();
        s.seek(SeekFrom::Start(pos as u64))?;
        s.write_all(&[0x23])?; // unsupported defined name
        s.flush()?;
    }
    let converted = legacy::import(&path, &Default::default())?;
    assert!(converted.warning.contains("宏未导入"));
    assert!(converted.warning.contains("10 个公式仅保留上次计算结果"));
    let book = Book::read_bytes(converted.bytes, &Default::default())?;
    assert_eq!(book.sheets[0].input((1, 3)), "1080");
    assert_eq!(book.sheets[0].input((1, 5)), "=D2-E2");
    Ok(())
}

#[test]
fn protected_worksheets_remain_read_only() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("保护.xls");
    fs::copy(fixture("mixed.xls"), &path)?;
    {
        let mut ole = cfb::open_rw(&path)?;
        let mut s = ole.open_stream("Workbook")?;
        let mut b = Vec::new();
        s.read_to_end(&mut b)?;
        // Find the first worksheet's PROTECT flag, not the workbook flag.
        let header = [0x09, 0x08, 16, 0, 0, 6, 16, 0];
        let start = b.windows(8).position(|w| w == header).unwrap();
        let offset = b[start..]
            .windows(6)
            .position(|w| w == [18, 0, 2, 0, 0, 0])
            .unwrap();
        s.seek(SeekFrom::Start((start + offset + 4) as u64))?;
        s.write_all(&[1])?;
        s.flush()?;
    }
    let mut book = Book::open(&path, &Default::default())?;
    assert!(book.sheets[0].readonly());
    assert!(!book.sheets[0].set((0, 0), "改写".into()));
    assert!(!book.sheets[1].readonly());
    Ok(())
}

#[cfg(feature = "analysis")]
#[test]
fn legacy_workbook_uses_analysis_projection_and_cached_values() -> Result<()> {
    use qingban::analysis::source::{Source, read};
    let path = fixture("example.xls");
    let mut spec = Source::new("input".into());
    spec.columns = vec!["项目".into(), "预算（元）".into()];
    let (table, report) = read(&path, &spec, Some(2), None)?;
    assert_eq!(table.len(), 2);
    let report = serde_json::to_value(report)?;
    assert_eq!(report["columns"], 2);
    assert_eq!(report["cached_formulas"], 2);
    assert_eq!(report["missing_formula_values"], 0);
    Ok(())
}

#[test]
fn dual_format_uses_workbook_even_if_book_is_present() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let file = tmp.path().join("兼容双版本.xls");
    fs::copy(fixture("mixed.xls"), &file)?;
    {
        let mut ole = cfb::open_rw(&file)?;
        let mut old = ole.create_stream("Book")?;
        old.write_all(&[9, 8, 8, 0, 0, 5, 5, 0, 0, 0, 0, 0])?;
        old.flush()?;
    }
    let Body::Sheet(book) = Body::open(&file)? else {
        unreachable!()
    };
    assert_eq!(book.sheets[0].name, "总计");
    Ok(())
}

/// A small generated Word 97 story. The row terminators are PAPX runs at
/// physical file offsets; the header PLC is relative to the end of footnotes.
#[test]
fn doc_row_edges_and_header_story_survive_conversion() -> Result<()> {
    use qingban::office::word::PageContent;
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("form.doc");
    let mut doc = vec![0u8; 2048];
    let mut table = vec![];
    let body = "A\u{7}B\u{7}\u{7}C\u{7}\u{7}\r";
    let text = format!("{body}x\rLogo\r\r\r");
    let u32_at = |data: &mut [u8], pos: usize, value: usize| {
        data[pos..pos + 4].copy_from_slice(&(value as u32).to_le_bytes())
    };
    doc[0..4].copy_from_slice(&[0xec, 0xa5, 0xc1, 0]);
    doc[152] = 64;
    u32_at(&mut doc, 76, body.len());
    u32_at(&mut doc, 80, 2);
    u32_at(&mut doc, 84, 7);
    for (offset, ch) in text.encode_utf16().enumerate() {
        doc[1024 + 2 * offset..1026 + 2 * offset].copy_from_slice(&ch.to_le_bytes());
    }
    let mut pair = |id: usize, bytes: &[u8]| {
        u32_at(&mut doc, 154 + 8 * id, table.len());
        u32_at(&mut doc, 158 + 8 * id, bytes.len());
        table.extend_from_slice(bytes);
    };
    let mut clx = [0u8; 21];
    clx[0] = 2;
    u32_at(&mut clx, 1, 16);
    u32_at(&mut clx, 9, text.len());
    u32_at(&mut clx, 15, 1024);
    pair(33, &clx);
    let mut plc = [0u8; 56];
    for i in 8..=12 {
        u32_at(&mut plc, i * 4, 6);
    }
    u32_at(&mut plc, 52, 9);
    pair(11, &plc);
    let mut bte = [0u8; 12];
    for (i, v) in [1024, 1024 + text.len() * 2, 3].into_iter().enumerate() {
        u32_at(&mut bte, i * 4, v);
    }
    pair(13, &bte);
    let fkp = &mut doc[1536..];
    fkp[511] = 5;
    for (i, offset) in [0, 4, 5, 7, 8, text.len()].into_iter().enumerate() {
        u32_at(fkp, 4 * i, 1024 + offset * 2);
    }
    for (index, at, edges) in [(1, 200, &[0u16, 1600, 8000][..]), (3, 300, &[0, 8000][..])] {
        let mut props = vec![
            0,
            0,
            0x17,
            0x24,
            1,
            0x07,
            0x94,
            0x58,
            2,
            0x08,
            0xd6,
            (2 + edges.len() * 2) as u8,
            0,
            (edges.len() - 1) as u8,
        ];
        for edge in edges {
            props.extend_from_slice(&edge.to_le_bytes());
        }
        fkp[24 + 13 * index] = (at / 2) as u8;
        fkp[at + 1] = (props.len() / 2) as u8;
        fkp[at + 2..at + 2 + props.len()].copy_from_slice(&props);
    }
    {
        let mut ole = cfb::create(&path)?;
        ole.create_stream("WordDocument")?.write_all(&doc)?;
        ole.create_stream("0Table")?.write_all(&table)?;
    }
    let original = fs::read(&path)?;
    let imported = legacy::import(&path, &LoadProgress::default())?;
    let Body::Word(w) = Body::read(Kind::Word, imported.bytes)? else {
        unreachable!()
    };
    assert_eq!(
        w.lines.iter().map(|p| p.text.as_str()).collect::<String>(),
        "ABC"
    );
    let row = w.lines[0].table_row(500.).unwrap();
    assert_eq!(row.columns[0].width, 80.);
    assert_eq!(row.columns[1].width, 320.);
    assert_eq!(w.lines[2].table_row(500.).unwrap().columns[0].width, 400.);
    let layout = w.final_section.layout([595., 842.], [60.; 4]);
    assert!(matches!(&layout.items(0)[0].content,PageContent::Text(s,_) if s=="Logo"));
    assert_eq!(fs::read(&path)?, original);
    Ok(())
}

#[test]
fn chart_sheet_reopens_and_unsupported_substream_keeps_tab_order() -> Result<()> {
    use qingban::office::{
        Package,
        slides::{ChartKind, Graphic},
    };
    let root = tempfile::tempdir()?;
    let path = root.path().join("带图表页.xls");
    // Reuse the public fixture's workbook directory and first worksheet,
    // replace only the second tab by a BIFF chart with two cached values.
    for supported in [true, false] {
        fs::copy(fixture("mixed.xls"), &path)?;
        {
            let mut ole = cfb::open_rw(&path)?;
            let mut stream = ole.open_stream("Workbook")?;
            let mut body = Vec::new();
            stream.read_to_end(&mut body)?;
            let mut p = 0;
            let mut tabs = Vec::new();
            loop {
                let kind = u16::from_le_bytes(body[p..p + 2].try_into()?);
                let len = u16::from_le_bytes(body[p + 2..p + 4].try_into()?);
                if kind == 0xa {
                    break;
                }
                if kind == 0x85 {
                    tabs.push(p + 4);
                }
                p += 4 + len as usize;
            }
            let tab = tabs[1];
            body[tab + 5] = 2;
            let offset = u32::from_le_bytes(body[tab..tab + 4].try_into()?) as usize;
            let mut chart = Vec::new();
            let mut record = |id: u16, data: &[u8]| {
                chart.extend(id.to_le_bytes());
                chart.extend((data.len() as u16).to_le_bytes());
                chart.extend(data);
            };
            record(0x809, &[0, 6, 0x20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            if supported {
                record(0x1003, &[1, 0, 1, 0, 2, 0, 2, 0, 0, 0, 0, 0]);
                record(0x1018, &[0, 0]);
                record(0x1065, &[1, 0]);
                for (i, n) in [7_f64, -3.25].into_iter().enumerate() {
                    let mut cell = vec![i as u8, 0, 0, 0, 0, 0];
                    cell.extend(n.to_le_bytes());
                    record(0x203, &cell);
                }
            }
            record(0xa, &[]);
            body[offset..offset + chart.len()].copy_from_slice(&chart);
            stream.rewind()?;
            stream.write_all(&body)?;
            stream.flush()?;
        }
        let import = legacy::import(&path, &LoadProgress::default())?;
        let book = Book::read(Package::new(import.bytes)?)?;
        assert_eq!(book.sheets.len(), 2);
        let tab = &book.sheets[1];
        assert_eq!(tab.name, "支出");
        assert_eq!(tab.chart_sheet(), supported);
        if supported {
            let Graphic::Chart(c) = tab.drawings()[0].object.graphic() else {
                panic!("missing chart")
            };
            assert_eq!(c.kind, ChartKind::Line);
            assert_eq!(c.series[0].values, [Some(7.), Some(-3.25)]);
        } else {
            assert!(import.warning.contains("空白工作表"));
            assert!(tab.drawings().is_empty());
            assert!(tab.input((0, 0)).is_empty());
        }
    }
    Ok(())
}
