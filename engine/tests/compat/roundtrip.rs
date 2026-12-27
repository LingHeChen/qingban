use anyhow::Result;
use qingban::{
    native::{Note, Pdf},
    office::{
        formula::{Calc, CalcError},
        sheet::*,
        slides::*,
    },
    *,
};
fn sample(k: Kind) -> Body {
    Body::read(k, k.example().1.to_vec()).unwrap()
}
fn output(name: &str, data: &[u8]) {
    let dir = std::path::Path::new("target/check");
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(name), data).unwrap();
}
#[test]
fn untouched() -> Result<()> {
    for k in Kind::ALL {
        for src in [k.template(), k.example().1] {
            let data = Body::read(k, src.to_vec())?.bytes()?;
            assert_eq!(src.len(), data.len(), "{:?}", k);
            assert!(src == data);
        }
    }
    Ok(())
}
#[test]
fn word_edit() -> Result<()> {
    let Body::Word(mut d) = sample(Kind::Word) else {
        unreachable!()
    };
    assert!(d.lines.len() > 18);
    d.lines[1].text = "测试 <2026> & 计划".into();
    d.lines[1].style.underline = true;
    d.lines[1].style.align = Align::Center;
    d.split(3, 7);
    d.lines.iter_mut().find(|p| p.cell.is_some()).unwrap().text = "表格测试".into();
    let bytes = d.bytes()?;
    output("edited.docx", &bytes);
    let Body::Word(x) = Body::read(Kind::Word, bytes)? else {
        unreachable!()
    };
    assert_eq!(d.lines.len(), x.lines.len());
    for (a, b) in x.lines.iter().zip(d.lines.iter()) {
        assert_eq!(a.text, b.text);
        assert_eq!(a.style, b.style)
    }
    Ok(())
}
#[test]
fn slides_edit() -> Result<()> {
    let Body::Slides(mut d) = sample(Kind::Slides) else {
        unreachable!()
    };
    assert_eq!(d.slides.len(), 3);
    d.slides.swap(0, 1);
    d.slides[0].shapes[0].text = "Hello <世界> & 朋友".into();
    d.slides[0].shapes[0].x = 172.;
    d.slides[0].shapes[0].style.bold = false;
    d.slides[0].background = 0xcceedd;
    d.slides.push(d.slides[0].duplicate());
    d.slides.remove(2);
    let mut slide = Slide::blank();
    slide
        .shapes
        .push(Shape::textbox(30., 20., 400., 80., "多行\n测试"));
    d.slides.push(slide);
    let data = d.bytes()?;
    output("edited.pptx", &data);
    let Body::Slides(x) = Body::read(Kind::Slides, data)? else {
        unreachable!()
    };
    assert_eq!(x.slides.len(), 4);
    for (a, b) in x.slides.iter().zip(d.slides.iter()) {
        assert_eq!(a.background, b.background);
        assert_eq!(a.shapes.len(), b.shapes.len());
        for (a, b) in a.shapes.iter().zip(b.shapes.iter()) {
            assert_eq!(a.text, b.text);
            assert_eq!(a.style, b.style);
            assert_eq!(a.x, b.x)
        }
    }
    Ok(())
}
#[test]
fn cells() -> Result<()> {
    let Body::Sheet(mut book) = sample(Kind::Sheet) else {
        unreachable!()
    };
    assert_eq!(book.sheets.len(), 2);
    let sh = &mut book.sheets[0];
    assert_eq!(Calc::new(sh).display((1, 3)), "1080");
    sh.set((1, 1), "10".into());
    assert!(sh.set_width(0, 213.));
    sh.set((15, 27), "03001234".into());
    sh.paste((22, 2), "1\t2\t3\n4\t5\t6")?;
    sh.set((24, 2), "=SUM(C23:E24)".into());
    let mut fmt = sh.style((24, 2));
    fmt.bold = true;
    fmt.fill = Some(0xffcc00);
    fmt.align = Some(Align::Right);
    sh.set_style((24, 2), fmt);
    let outline = Border {
        style: BorderStyle::Double,
        color: 0x146850,
    };
    // Include blank cells in the last column, and a formula with its own format.
    let range = [((22, 2), (24, 5))];
    assert!(sh.apply_borders(&range, None, BorderPlacement::Outside, outline)?);
    assert!(!sh.apply_borders(&range, None, BorderPlacement::Outside, outline)?);
    fmt.borders.left = Some(outline);
    fmt.borders.bottom = Some(outline);
    let n = book.add_sheet();
    book.sheets[n].set((3, 0), "新表格 <>&".into());
    book.sheets[n].set_width(2, 132.);
    let data = book.bytes()?;
    output("edited.xlsx", &data);
    let Body::Sheet(b) = Body::read(Kind::Sheet, data)? else {
        unreachable!()
    };
    let s = &b.sheets[0];
    let mut calc = Calc::new(s);
    assert_eq!(calc.display((1, 3)), "240");
    assert_eq!(calc.display((24, 2)), "21");
    assert_eq!(calc.display((15, 27)), "03001234");
    assert_eq!(s.style((24, 2)), fmt);
    assert_eq!(s.style((22, 5)).borders.right, Some(outline));
    assert_eq!(s.style((22, 5)).borders.top, Some(outline));
    assert_eq!(s.style((23, 5)).borders.right, Some(outline));
    assert_eq!(s.style((23, 3)).borders, Default::default());
    assert!((s.column_width(0) - 213.).abs() < 0.001);
    assert!((b.sheets[n].column_width(2) - 132.).abs() < 0.001);
    assert_eq!(b.sheets[n].input((3, 0)), "新表格 <>&");
    Ok(())
}
#[test]
fn formulas() {
    let mut s = Sheet::default();
    for (expr, result) in [
        ("=2+3*4", Ok(14.)),
        ("=ROUND(100*12.3456%,2)", Ok(12.35)),
        ("=AVERAGE(1,2,3)", Ok(2.)),
        ("=SUM(A1:A3)", Err(CalcError::Cycle)),
        ("=1/0", Err(CalcError::Divide)),
        ("=FOO(A2)", Err(CalcError::Unsupported)),
    ] {
        s.set((0, 0), expr.into());
        assert_eq!(Calc::new(&s).number((0, 0)), result);
    }
    for at in [(0, 0), (1, 25), (4, 26), (999, 701), (ROWS - 1, COLS - 1)] {
        assert_eq!(parse_address(&address(at)), Some(at))
    }
}
#[test]
fn pdf_edit() -> Result<()> {
    let Body::Pdf(mut d) = sample(Kind::Pdf) else {
        unreachable!()
    };
    assert_eq!(d.pages.len(), 3);
    let p = &mut d.pages[0];
    p.rotate();
    p.notes.push(Note {
        x: 0.6,
        y: 0.4,
        text: "旋转批注".into(),
        inline: false,
        size: 14.,
    });
    let ([w, h], pixels) = p.render(500)?;
    assert!(w > h);
    assert!(pixels.iter().any(|&b| b < 100));
    d.pages.swap(0, 2);
    d.pages.remove(1);
    d.pages.extend(Pdf::read(Kind::Pdf.template())?.pages);
    let data = d.bytes()?;
    output("edited.pdf", &data);
    let x = Pdf::read(&data)?;
    assert_eq!(x.pages.len(), 3);
    assert_eq!(x.pages[1].existing_notes(), &["旋转批注"]);
    let [w, h] = x.pages[1].size();
    assert!(w > h);
    Ok(())
}
#[test]
fn export_pdf() -> Result<()> {
    for k in [Kind::Word, Kind::Sheet, Kind::Slides] {
        let bytes = export::pdf(&sample(k))?;
        output(&format!("from-{}.pdf", k.ext()), &bytes);
        let d = Pdf::read(&bytes)?;
        assert!(!d.pages[0].text().trim().is_empty(), "{k:?}");
    }
    Ok(())
}
fn modify_xml(bytes: &[u8], part: &str, edit: impl FnOnce(&str) -> String) -> Result<Vec<u8>> {
    use std::io::{Cursor, Read, Write};
    let mut input = zip::ZipArchive::new(Cursor::new(bytes))?;
    let mut out = zip::ZipWriter::new(Cursor::new(vec![]));
    let mut transform = Some(edit);
    for n in 0..input.len() {
        let mut file = input.by_index(n)?;
        if file.name() == part {
            let mut xml = String::new();
            file.read_to_string(&mut xml)?;
            let text = transform.take().unwrap()(&xml);
            out.start_file(part, zip::write::SimpleFileOptions::default())?;
            out.write_all(text.as_bytes())?
        } else {
            out.raw_copy_file(file)?
        }
    }
    assert!(transform.is_none());
    Ok(out.finish()?.into_inner())
}
fn png() -> Result<Picture> {
    let mut pix = image::RgbImage::new(110, 60);
    for (x, y, c) in pix.enumerate_pixels_mut() {
        c.0 = if x + y < 85 {
            [0, 126, 108]
        } else {
            [110, 220, 188]
        };
    }
    let mut buf = std::io::Cursor::new(vec![]);
    pix.write_to(&mut buf, image::ImageFormat::Png)?;
    Picture::from_bytes(buf.into_inner())
}
#[test]
fn images_and_new_documents() -> Result<()> {
    let pic = png()?;
    let Body::Word(mut w) = Body::read(Kind::Word, Kind::Word.template().to_vec())? else {
        unreachable!()
    };
    w.lines[0].text = "图文示例   &  正文\n第二行\t测试".into();
    w.lines[0].style.bold = true;
    w.lines[0].style.align = Align::Center;
    w.insert_image(0, pic.clone())?;
    w.lines[2].text = "注释".into();
    let data = w.bytes()?;
    output("image.docx", &data);
    let Body::Word(mut w2) = Body::read(Kind::Word, data)? else {
        unreachable!()
    };
    assert_eq!(w2.lines[0].text, w.lines[0].text);
    assert_eq!(w2.lines[1].images[0].bytes, pic.bytes);
    w2.lines[0].text = "新段落".into();
    w2.lines[0].style.italic = true;
    w2.insert_image(2, pic.clone())?;
    let Body::Word(w3) = Body::read(Kind::Word, w2.bytes()?)? else {
        unreachable!()
    };
    assert_eq!(w3.lines[3].images[0].bytes, pic.bytes);
    assert_eq!(w3.lines[1].images[0].bytes, pic.bytes);
    let Body::Slides(mut deck) = Body::read(Kind::Slides, Kind::Slides.template().to_vec())? else {
        unreachable!()
    };
    deck.slides[0]
        .shapes
        .push(Shape::image(pic.clone(), deck.width, deck.height));
    deck.slides.push(deck.slides[0].duplicate());
    let bytes = deck.bytes()?;
    output("image.pptx", &bytes);
    let Body::Slides(d) = Body::read(Kind::Slides, bytes)? else {
        unreachable!()
    };
    for slide in &d.slides {
        assert_eq!(
            slide.shapes.last().unwrap().image.as_ref().unwrap().bytes,
            pic.bytes
        )
    }
    let bytes = export::images(&[pic.clone(), pic])?;
    output("images.pdf", &bytes);
    let pdf = Pdf::read(&bytes)?;
    assert_eq!(pdf.pages.len(), 2);
    let (_, px) = pdf.pages[0].render(400)?;
    assert!(px.chunks_exact(4).any(|p| p[1] > 100 && p[0] < 20));
    Ok(())
}
#[test]
fn word_preserves_unedited_runs_and_parts() -> Result<()> {
    let data = modify_xml(Kind::Word.template(), "word/document.xml", |s| {
        s.replace("<w:p/>",r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>标题</w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>这是文字</w:t></w:r></w:p>"#)
    })?;
    let Body::Word(mut d) = Body::read(Kind::Word, data)? else {
        unreachable!()
    };
    assert_eq!(d.lines[0].text, "标题这是文字");
    d.lines[0].text = "标题这是新文字".into();
    let bytes = d.bytes()?;
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(&bytes))?;
    let mut text = String::new();
    std::io::Read::read_to_string(&mut z.by_name("word/document.xml")?, &mut text)?;
    assert!(text.contains("<w:b/>"));
    assert!(text.contains("<w:i/>"));
    assert!(text.contains("这是新文字"));
    assert!(text.contains("<w:t>标题</w:t>"));
    output("rich.docx", &bytes);
    Ok(())
}
#[test]
fn corruption_and_conflicting_extension() -> Result<()> {
    for kind in [Kind::Word, Kind::Sheet, Kind::Slides] {
        assert!(Body::read(kind, b"not a package".to_vec()).is_err())
    }
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("原文件.xlsx");
    std::fs::write(&file, "keep me")?;
    assert!(sample(Kind::Word).save(&file).is_err());
    assert_eq!(std::fs::read_to_string(&file)?, "keep me");
    let file = dir.path().join("中文 文件.DOCX");
    sample(Kind::Word).save(&file)?;
    assert_eq!(Body::open(&file)?.kind(), Kind::Word);
    Ok(())
}
#[test]
fn unsupported_formula_cache_and_literals() -> Result<()> {
    let data = modify_xml(Kind::Sheet.example().1, "xl/worksheets/sheet1.xml", |s| {
        s.replace("<f>B2*C2</f><v></v>", "<f>IF(B2&gt;0,123,0)</f><v>123</v>")
            .replace("<t>&#39033;&#30446;</t>", "<t>=1+2</t>")
    })?;
    let Body::Sheet(mut d) = Body::read(Kind::Sheet, data)? else {
        unreachable!()
    };
    let sh = &mut d.sheets[0];
    sh.set((1, 1), "2".into());
    let data = d.bytes()?;
    let Body::Sheet(d) = Body::read(Kind::Sheet, data)? else {
        unreachable!()
    };
    let sh = &d.sheets[0];
    let mut calc = Calc::new(sh);
    assert_eq!(sh.input((1, 3)), "=IF(B2>0,123,0)");
    assert_eq!(calc.display((1, 3)), "123");
    assert_eq!(calc.display((0, 0)), "=1+2");
    Ok(())
}
#[test]
fn pdf_text_annotation() -> Result<()> {
    let mut d = Pdf::read(Kind::Pdf.template())?;
    d.pages[0].notes.push(Note {
        x: 0.12,
        y: 0.1,
        text: "轻办 · 文字批注 2026\n第二行".into(),
        inline: true,
        size: 20.,
    });
    let (_, p) = d.pages[0].render(500)?;
    assert!(p.iter().any(|v| *v < 90));
    let data = d.bytes()?;
    output("text.pdf", &data);
    let read = Pdf::read(&data)?;
    assert_eq!(
        read.pages[0].existing_notes(),
        &["轻办 · 文字批注 2026\n第二行"]
    );
    let (_, px) = read.pages[0].render(500)?;
    assert!(px.iter().any(|v| *v < 90));
    Ok(())
}

#[test]
fn pdf_annotations_retained_without_mutating_source() -> Result<()> {
    let mut doc = Pdf::read(Kind::Pdf.example().1)?;
    let original = doc.clone();
    doc.pages[1].rotate();
    doc.pages[2].notes.push(Note {
        x: 0.4,
        y: 0.6,
        text: "第三页便签".into(),
        inline: false,
        size: 16.,
    });
    let _preview = doc.pages[2].render(200)?;
    for _ in 0..2 {
        let bytes = doc.bytes()?;
        output("annotated.pdf", &bytes);
        let checked = Pdf::read(&bytes)?;
        assert_eq!(checked.pages[2].existing_notes(), &["第三页便签"]);
        assert_eq!(checked.pages[1].size(), [842., 595.]);
    }
    assert!(original.pages[2].existing_notes().is_empty());
    assert_eq!(original.bytes()?, Kind::Pdf.example().1);
    Ok(())
}

#[test]
fn resizing_preserves_neighboring_column_ranges() -> Result<()> {
    let data = modify_xml(Kind::Sheet.template(), "xl/worksheets/sheet1.xml", |s| {
        s.replace("<sheetData",r#"<cols><col min="1" max="7" width="20" customWidth="1" outlineLevel="1"/></cols><sheetData"#)
    })?;
    let Body::Sheet(mut book) = Body::read(Kind::Sheet, data)? else {
        unreachable!()
    };
    // Normal is 11pt Calibri, whose widest digit is 7px at 96 dpi.
    assert_eq!(book.sheets[0].column_width(2), 140.);
    book.sheets[0].set_width(2, 180.);
    book.sheets[0].set_width(4, 92.);
    let data = book.bytes()?;
    let Body::Sheet(check) = Body::read(Kind::Sheet, data)? else {
        unreachable!()
    };
    for (i, w) in [140., 140., 180., 140., 92., 140., 140.]
        .into_iter()
        .enumerate()
    {
        assert!((check.sheets[0].column_width(i) - w).abs() < 0.001)
    }
    Ok(())
}

#[test]
fn formula_cache_errors_and_numeric_text_are_stable() -> Result<()> {
    let Body::Sheet(mut book) = Body::read(Kind::Sheet, Kind::Sheet.template().to_vec())? else {
        unreachable!()
    };
    let sh = &mut book.sheets[0];
    sh.paste(
        (0, 0),
        "001\t'12\t42\t=SUM(A1:C1)\t=COUNT(A1,B1,C1)\t=42/C1\t=",
    )?;
    let mut calc = Calc::new(sh);
    assert_eq!(calc.display((0, 3)), "42");
    assert_eq!(calc.display((0, 4)), "1");
    assert_eq!(calc.display((0, 1)), "12");
    assert_eq!(calc.display((0, 6)), "=");
    let Body::Sheet(mut saved) = Body::read(Kind::Sheet, book.bytes()?)? else {
        unreachable!()
    };
    assert_eq!(saved.sheets[0].cached((0, 5)).as_deref(), Some("1"));
    saved.sheets[0].set((0, 2), "0".into());
    let bytes = saved.bytes()?;
    output("numbers.xlsx", &bytes);
    let Body::Sheet(mut zero) = Body::read(Kind::Sheet, bytes)? else {
        unreachable!()
    };
    let sh = &mut zero.sheets[0];
    assert_eq!(sh.cached((0, 5)).as_deref(), Some("#DIV/0!"));
    assert_eq!(sh.cached((0, 3)).as_deref(), Some("0"));
    sh.set((0, 2), "7".into());
    let Body::Sheet(ok) = Body::read(Kind::Sheet, zero.bytes()?)? else {
        unreachable!()
    };
    assert_eq!(ok.sheets[0].cached((0, 5)).as_deref(), Some("6"));
    Ok(())
}

#[test]
fn paged_column_sum_reuses_numeric_input_without_churning_rows() -> Result<()> {
    use std::{fmt::Write as _, sync::atomic::AtomicBool, time::Instant};
    let bytes = modify_xml(Kind::Sheet.template(), "xl/worksheets/sheet1.xml", |_| {
        let mut xml = String::from(
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#,
        );
        for r in 1..=62823 {
            write!(xml, r#"<row r="{r}"><c r="A{r}"><v>100.1</v></c><c r="B{r}"><v>0</v></c><c r="C{r}"><v>89.7</v></c><c r="D{r}"><v>13</v></c></row>"#).unwrap();
        }
        xml.push_str("</sheetData></worksheet>");
        xml
    })?;
    let Body::Sheet(mut book) = Body::read(Kind::Sheet, bytes)? else {
        unreachable!()
    };
    let sh = &mut book.sheets[0];
    let stop = AtomicBool::new(false);
    sh.finish_index(&stop)?;
    assert!(sh.paged());
    assert!(sh.set((62823, 0), "=SUM(A1:A62823)".into()));
    assert!(sh.set((62824, 1), "=SUM(B1:B62823)".into()));
    for (at, expected) in [
        ((62823, 0), 6288582.3),
        ((62824, 1), 0.),
        ((62823, 0), 6288582.3),
    ] {
        let start = Instant::now();
        let (value, deps) = Calc::new(sh).cancellable(&stop).tracked_value(at);
        eprintln!("{at:?} {:?} {value:?}", start.elapsed());
        assert_eq!(
            value,
            Ok(qingban::office::formula::Scalar::Number(expected))
        );
        assert!(deps.affected((123, at.1)));
        assert!(!deps.affected((123, 3)));
    }
    assert!(
        !sh.ready(62821),
        "aggregate should not fill the viewport cache"
    );
    assert!(sh.set((0, 0), "12".into()));
    assert!(sh.set((1, 0), "'42".into()));
    assert_eq!(
        Calc::new(sh).cancellable(&stop).display((62823, 0)),
        "6288394.1"
    );
    assert!(sh.set((1, 0), "=D2+1".into()));
    let (v, deps) = Calc::new(sh).cancellable(&stop).tracked_value((62823, 0));
    assert!(deps.affected((1, 3)));
    assert_eq!(v, Ok(qingban::office::formula::Scalar::Number(6288408.1)));
    Ok(())
}

#[test]
fn paged_sheet_preserves_sparse_layout_and_edits() -> Result<()> {
    use std::fmt::Write as _;
    use std::sync::atomic::{AtomicBool, Ordering};
    let input = modify_xml(Kind::Sheet.template(), "xl/worksheets/sheet1.xml", |_| {
        let mut xml = String::from("\u{feff}");
        xml.push_str(r#"<?xml version="1.0" encoding="utf-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:custom="urn:fixture">
        <dimension ref="A1:D900001"/><sheetViews><sheetView workbookViewId="0"><pane ySplit="1" state="frozen"/></sheetView></sheetViews>
        <sheetFormatPr defaultRowHeight="15"/>
        <sheetData>
          <row r="1" custom:id="1"><c r="A1" t="inlineStr"><is><t>合并说明</t></is></c></row>
          <row r="2" ht="55" customHeight="1"><c r="A2"><v>20</v></c><c r="B2" t="inlineStr"><is><t>项目&#10;说明</t></is></c></row>
          <row r="3"/>
          <row r="4"><c r="C4"><f>A800000+3</f><v>3</v></c><c r="D4"><f>A2*2</f><v>40</v></c></row>
        "#);
        let text = "行".repeat(355);
        for r in 5..6005 {
            writeln!(xml, r#"<row r="{r}" custom:id="{r}"><c r="B{r}" t="inlineStr"><is><t>{text}{r}</t></is></c></row>"#).unwrap();
        }
        xml.push_str(r#"
            <row r="900001" ht="90" customHeight="1"><c r="D900001" t="inlineStr"><is><t>End&amp;Final</t></is></c></row>
          </sheetData><autoFilter ref="A1:D900001"/><mergeCells count="2"><mergeCell ref="A1:C1"/><mergeCell ref="B2:C3"/></mergeCells>
          </worksheet>"#);
        xml
    })?;
    let Body::Sheet(mut b) = Body::read(Kind::Sheet, input.clone())? else {
        unreachable!()
    };
    assert!(b.is_large());
    // Painting a formula whose input lies beyond the index uses its saved value.
    let mut view = Calc::for_view(&b.sheets[0]);
    assert_eq!(view.number((3, 2)), Err(CalcError::Pending));
    assert_eq!(view.display((3, 2)), "3");
    assert_eq!(view.display((3, 3)), "40");
    let before = b.sheets[0].stats();
    assert!(!before.complete);
    assert_eq!(before.indexed_through, 64);
    assert!(before.decompressed_bytes <= 256 * 1024);
    assert!(b.bytes()? == input);
    let mut hits = Vec::new();
    b.find_cells("合并说明", &AtomicBool::new(false), |_, pos| {
        hits.push(pos);
        false
    })?;
    assert_eq!(hits, [(0, 0)]);
    assert_eq!(b.sheets[0].stats().indexed_through, 64);
    let sh = &mut b.sheets[0];
    assert!(sh.frozen_header());
    assert_eq!(sh.column_span((0, 2)), (0, 2));
    assert!(!sh.set((0, 2), "覆盖".into()));
    assert_eq!(sh.merged_bounds((2, 2)), ((1, 1), (2, 2)));
    assert!(!sh.set((2, 2), "覆盖".into()));
    assert_eq!(sh.row_top(3, 15.), 85.);
    let mut anchor = sh.style((1, 1));
    anchor.wrap = true;
    assert!(sh.set_style((1, 1), anchor));
    assert_eq!(sh.extent(), (900_000, 3));
    assert_eq!(sh.input((900_000, 3)), "End&Final");
    sh.prioritize_rows([0, 900_000].into_iter());
    assert!(sh.ready(900_000));
    for i in 5..6005 {
        assert!(sh.input((i - 1, 1)).ends_with(&i.to_string()));
    }
    assert!(sh.ready(900_000), "scanning evicted the visible row");
    assert!(!sh.ready(50), "non-visible rows must still be evicted");
    assert_eq!(sh.input((0, 0)), "合并说明");
    assert!(sh.set((1, 0), "21".into()));
    assert!(sh.set((2, 0), "new".into()));
    assert!(sh.set((750_000, 4), "End & 改".into()));
    assert!(sh.set((900_002, 5), "END final".into()));
    assert!(sh.set_width(4, 203.));
    let mut fmt = sh.style((5, 1));
    fmt.bold = true;
    assert!(sh.set_style((5, 1), fmt));
    let mut results = Vec::new();
    let stop = AtomicBool::new(false);
    b.find_cells("eNd", &stop, |_, at| {
        results.push(at);
        true
    })?;
    assert_eq!(results, [(750_000, 4), (900_000, 3), (900_002, 5)]);
    stop.store(true, Ordering::Relaxed);
    b.find_cells("行", &stop, |_, _| panic!("cancelled scan ran"))?;
    let path = tempfile::tempdir()?;
    let saved = path.path().join("paged.xlsx");
    b.stage(&saved)?.persist_noclobber(&saved)?;
    let Body::Sheet(again) = Body::open(&saved)? else {
        unreachable!()
    };
    let sh = &again.sheets[0];
    assert_eq!(sh.extent(), (900_002, 5));
    assert!(sh.frozen_header());
    assert_eq!(sh.input((2, 0)), "new");
    assert_eq!(sh.cached((3, 3)).as_deref(), Some("42"));
    assert_eq!(sh.input((750_000, 4)), "End & 改");
    assert_eq!(sh.input((900_000, 3)), "End&Final");
    assert_eq!(sh.input((900_002, 5)), "END final");
    assert_eq!(sh.input((1, 1)), "项目\n说明");
    assert!(sh.style((1, 1)).wrap);
    assert_eq!(sh.merged_bounds((2, 1)), ((1, 1), (2, 2)));
    assert_eq!(sh.custom_row_height(900_000), Some(90.));
    assert_eq!(sh.row_top(900_001, 15.), 900_001. * 15. + 115.);
    assert!((sh.column_width(4) - 203.).abs() < 0.001);
    assert!(sh.style((5, 1)).bold);
    let mut z = zip::ZipArchive::new(std::fs::File::open(saved)?)?;
    let mut sheet = String::new();
    std::io::Read::read_to_string(&mut z.by_name("xl/worksheets/sheet1.xml")?, &mut sheet)?;
    assert!(sheet.contains(r#"<autoFilter ref="A1:D900001"/>"#));
    assert!(sheet.contains(r#"custom:id="100""#));
    Ok(())
}

#[test]
fn opening_the_active_sheet_defers_errors_in_other_sheets() -> Result<()> {
    let bytes = modify_xml(Kind::Sheet.example().1, "xl/workbook.xml", |xml| {
        xml.replace(r#"activeTab="0""#, r#"activeTab="1""#)
    })?;
    let bytes = modify_xml(&bytes, "xl/worksheets/sheet1.xml", |_| {
        "<worksheet/>".to_string()
    })?;
    let Body::Sheet(book) = Body::read(Kind::Sheet, bytes)? else {
        unreachable!()
    };
    assert_eq!(book.active, 1);
    let bad = &book.sheets[0];
    assert!(!bad.initialized());
    assert!(bad.load_error().is_none());
    assert!(book.sheets[1].ready(0));
    assert!(
        bad.prepare(0..64, &std::sync::atomic::AtomicBool::new(false))
            .is_err()
    );
    assert!(
        bad.load_error()
            .is_some_and(|msg| msg.contains("缺少工作表数据区"))
    );
    assert!(bad.readonly());
    assert!(book.sheets[1].ready(0));
    Ok(())
}

#[test]
fn file_backed_workbook_keeps_its_snapshot_and_defers_other_sheets() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("source.xlsx");
    let source = Kind::Sheet.example().1;
    std::fs::write(&path, source)?;
    let Body::Sheet(mut book) = Body::open(&path)? else {
        unreachable!()
    };
    assert_eq!(book.sheets.iter().filter(|s| s.initialized()).count(), 1);
    let active = book.active;
    let other = book
        .sheets
        .iter()
        .enumerate()
        .find(|(i, _)| *i != active)
        .unwrap()
        .0;
    let before = book.sheets[active].input((0, 0)).into_owned();
    assert!(book.sheets[active].set((0, 0), "updated".into()));
    book.stage(&path)?.persist(&path)?;
    assert!(!book.sheets[other].initialized());
    assert!(book.sheets[active].set((0, 0), before));
    assert_eq!(book.sheets[active].edit_count(), 0);
    assert!(book.bytes()? == source);
    let Body::Sheet(changed) = Body::open(&path)? else {
        unreachable!()
    };
    assert_eq!(changed.sheets[active].input((0, 0)), "updated");
    assert_eq!(
        changed.sheets[other].input((0, 0)),
        book.sheets[other].input((0, 0))
    );
    std::fs::write(&path, b"external in-place change")?;
    assert!(changed.stage(&path).is_err());
    assert_eq!(std::fs::read(path)?, b"external in-place change");
    Ok(())
}

#[cfg(windows)]
#[test]
fn windows_annotations_survive_all_page_rotations() -> Result<()> {
    let mut combined = Pdf { pages: vec![] };
    for turns in 0..4 {
        let mut doc = Pdf::read(Kind::Pdf.template())?;
        let p = &mut doc.pages[0];
        for _ in 0..turns {
            p.rotate();
        }
        p.notes.push(Note {
            x: 0.2,
            y: 0.3,
            text: "轻办 Win 2026".into(),
            inline: true,
            size: 20.,
        });
        let saved = doc.bytes()?;
        let reread = Pdf::read(&saved)?;
        assert_eq!(reread.pages[0].existing_notes(), &["轻办 Win 2026"]);
        for page in [&doc.pages[0], &reread.pages[0]] {
            let ([w, h], px) = page.render(600)?;
            let mut ink = 0;
            for (i, pixel) in px.chunks_exact(4).enumerate() {
                if pixel[0] < 100 {
                    let (x, y) = ((i % w) as f32 / w as f32, (i / w) as f32 / h as f32);
                    assert!(
                        (0.19..0.56).contains(&x) && (0.29..0.37).contains(&y),
                        "rotation {turns}: {x} {y}"
                    );
                    ink += 1;
                }
            }
            assert!(ink > 60, "missing annotation for rotation {turns}");
        }
        combined.pages.extend(doc.pages);
    }
    output("rotated-notes.pdf", &combined.bytes()?);
    Ok(())
}

#[test]
fn localized_runs_lists_and_table_changes() -> Result<()> {
    use qingban::office::word::{List, TableAction::*};
    let Body::Word(mut w) = Body::read(Kind::Word, Kind::Word.template().to_vec())? else {
        panic!()
    };
    let p = &mut w.lines[0];
    p.text = "春日核对明细完成".into();
    let normal = p.style;
    p.format(
        2..6,
        normal,
        Style {
            bold: true,
            color: 0x087a68,
            ..normal
        },
    );
    p.format(
        4..6,
        p.style_at(4),
        Style {
            italic: true,
            ..p.style_at(4)
        },
    );
    assert!(!p.style_at(1).bold);
    assert!(p.style_at(3).bold && !p.style_at(3).italic);
    assert!(p.style_at(5).bold && p.style_at(5).italic);
    assert!(!p.style_at(6).bold);
    p.indent = 18.;
    p.line_spacing = 1.5;
    p.before = 3.;
    p.after = 6.;
    p.list = Some(List::Number);
    assert!(w.split(0, 8));
    w.lines[1].text = "汇总项目".into();
    let first = w.table(1, Insert { rows: 2, cols: 3 })?;
    w.lines[first].text = "订单号".into();
    w.lines[first + 1].text = "金额".into();
    w.lines[first + 3].text = "00001".into();
    w.lines[first + 4].text = "18.00".into();
    let col = w.table(first, AddColumn)?;
    assert_eq!(w.lines[col].cell.unwrap().col, 1);
    assert_eq!(w.lines[col + 1].text, "金额");
    w.table(col, DeleteColumn)?;
    let row = w.table(first, AddRow)?;
    assert_eq!(w.lines[row + 3].text, "00001");
    w.table(row, DeleteRow)?;
    let bytes = w.bytes()?;
    output("formatted.docx", &bytes);
    let Body::Word(mut w) = Body::read(Kind::Word, bytes)? else {
        panic!()
    };
    let p = &w.lines[0];
    assert_eq!(p.text, "春日核对明细完成");
    assert_eq!(p.list, Some(List::Number));
    assert_eq!(w.lines[1].list, Some(List::Number));
    assert_eq!(
        (p.indent, p.line_spacing, p.before, p.after),
        (18., 1.5, 3., 6.)
    );
    assert!(p.style_at(2).bold && p.style_at(5).italic && !p.style_at(6).bold);
    assert_eq!(w.lines[first + 4].text, "18.00");
    assert_eq!(w.lines[first + 4].cell.unwrap().cols, 3);
    w.table(first, Remove)?;
    assert!(w.lines.iter().all(|l| l.cell.is_none()));
    Ok(())
}
#[test]
fn rich_split_join_and_replace_keep_character_formats() -> Result<()> {
    let Body::Word(mut w) = Body::read(Kind::Word, Kind::Word.template().to_vec())? else {
        panic!()
    };
    let p = &mut w.lines[0];
    p.text = "甲乙丙丁戊己".into();
    let old = p.style;
    p.format(
        1..4,
        old,
        Style {
            underline: true,
            ..old
        },
    );
    assert!(w.split(0, 2));
    assert!(w.lines[1].style_at(1).underline);
    assert!(!w.lines[1].style_at(2).underline);
    assert_eq!(w.join(1), Some(2));
    assert_eq!(w.lines[0].replace_all("丙", "春秋"), 1);
    let Body::Word(x) = Body::read(Kind::Word, w.bytes()?)? else {
        panic!()
    };
    assert_eq!(x.lines[0].text, "甲乙春秋丁戊己");
    assert!(!x.lines[0].style_at(0).underline);
    assert!(x.lines[0].style_at(4).underline);
    assert!(!x.lines[0].style_at(5).underline);
    Ok(())
}

#[test]
fn word_page_breaks_and_paper_survive_edits_and_reopen() -> Result<()> {
    use qingban::printing::{Paper, Settings};
    let bytes = modify_xml(Kind::Word.template(), "word/document.xml", |xml| {
        let head = xml.split_once("<w:body>").unwrap().0;
        format!(
            r#"{head}<w:body>
        <w:p><w:r><w:t>Before</w:t><w:br w:type="page"/><w:t>After</w:t></w:r></w:p>
        <w:sectPr><w:pgSz w:w="12240" w:h="15840" w:orient="landscape"/><w:pgMar w:top="720" w:left="1440" w:bottom="720" w:right="1440"/></w:sectPr>
        </w:body></w:document>"#
        )
    })?;
    let mut body = Body::read(Kind::Word, bytes)?;
    let opt = Settings::for_body(&body);
    assert_eq!(opt.paper, Paper::Letter);
    assert_eq!(opt.margins, [12.7, 25.4, 12.7, 25.4]);
    assert!(opt.landscape);
    let Body::Word(doc) = &mut body else {
        unreachable!()
    };
    let line = &mut doc.lines[0];
    let before = line.text.clone();
    line.text.insert(0, '先');
    line.reflow(&before);
    line.replace_all("Before", "Earlier");
    let old = line.style;
    line.format(1..8, old, Style { bold: true, ..old });
    let part = line.print_excerpt(1..8).unwrap();
    assert_eq!(part.text, "Earlier");
    assert!(part.style_at(1).bold);
    assert!(doc.split(0, 1));
    assert!(doc.join(1).is_some());
    for other in [&body, &Body::read(Kind::Word, body.bytes()?)?] {
        let pdf = Pdf::read(&export::pdf(other)?)?;
        assert_eq!(pdf.pages.len(), 2);
        assert!(pdf.pages[0].text().contains("Earlier"));
        assert!(pdf.pages[1].text().contains("After"));
        assert!(!pdf.pages[0].text().contains("After"));
    }
    Ok(())
}

#[test]
fn excel_saved_print_area_titles_and_page_setup() -> Result<()> {
    use qingban::printing::{Paper, Plan, Scope, Settings, SheetView, Source};
    use std::sync::atomic::AtomicBool;
    let xml = modify_xml(Kind::Sheet.template(), "xl/workbook.xml", |doc| {
        doc.replace(
            "<definedNames/>",
            r#"<definedNames>
    <definedName name="_xlnm.Print_Area" localSheetId="0">'工作表 1'!$B$2:$C$9</definedName>
    <definedName name="_xlnm.Print_Titles" localSheetId="0">'工作表 1'!$2:$3</definedName>
    </definedNames>"#,
        )
    })?;
    let bytes = modify_xml(&xml, "xl/worksheets/sheet1.xml", |_| {
        let rows = [
            "Skip", "Title", "Subtitle", "First", "Second", "Third", "Fourth", "Fifth", "End",
        ]
        .into_iter()
        .enumerate()
        .map(|(i, t)| {
            format!(
                r#"<row r="{n}"><c r="B{n}" t="inlineStr"><is><t>{t}</t></is></c></row>"#,
                n = i + 1
            )
        })
        .collect::<String>();
        format!(
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><dimension ref="A1:C9"/><sheetData>{rows}</sheetData><pageMargins left="0.5" right="0.5" top="1" bottom="1"/><pageSetup orientation="portrait" paperSize="11"/><rowBreaks><brk id="5" man="1"/></rowBreaks></worksheet>"#
        )
    })?;
    let body = Body::read(Kind::Sheet, bytes.clone())?;
    let Body::Sheet(b) = &body else {
        unreachable!()
    };
    let s = Settings::for_sheet(&b.sheets[0]);
    assert_eq!(s.paper, Paper::A5);
    assert!(!s.landscape);
    assert_eq!(s.margins, [25.4, 12.7, 25.4, 12.7]);
    assert_eq!(s.grid.repeat, 1);
    assert_eq!(s.grid.repeat_rows, 2);
    assert_eq!(s.grid.breaks, "5");
    assert_eq!(s.grid.scope, Scope::Area);
    assert_eq!(s.grid.area, "B2:C9");
    let stop = AtomicBool::new(false);
    let source = Source::capture(&body, None, SheetView::default())?;
    let p = Plan::create(source, s, String::new(), &stop)?;
    assert_eq!(p.pages(), 2);
    let pdf = Pdf::read(&p.render(&[0, 1], &stop, |_| {})?)?;
    assert!(pdf.pages[0].text().contains("Second"));
    assert!(!pdf.pages[0].text().contains("Third"));
    assert!(pdf.pages[1].text().contains("Third"));
    for page in pdf.pages {
        let text = page.text();
        assert!(text.contains("Title") && text.contains("Subtitle") && !text.contains("Skip"));
    }
    assert_eq!(body.bytes()?, bytes);
    Ok(())
}

#[test]
fn docx_repeats_table_headings_only_inside_the_same_table() -> Result<()> {
    let data = modify_xml(Kind::Word.template(), "word/document.xml", |doc| {
        let head = doc.split_once("<w:body>").unwrap().0;
        let rows=(0..72).map(|i|format!(
            "<w:tr><w:tc><w:p><w:r><w:t>Key{i:03}</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Details</w:t></w:r></w:p></w:tc></w:tr>"
        )).collect::<String>();
        format!(
            r#"{head}<w:body><w:tbl>
        <w:tblGrid><w:gridCol w:w="1800"/><w:gridCol w:w="7200"/></w:tblGrid>
        <w:tr><w:trPr><w:tblHeader/></w:trPr>
        <w:tc><w:p><w:r><w:t>Item</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>Description</w:t></w:r></w:p></w:tc></w:tr>
        {rows}</w:tbl><w:tbl><w:tr><w:tc><w:p><w:pPr><w:pageBreakBefore/></w:pPr><w:r><w:t>Other</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:body></w:document>"#
        )
    })?;
    let pdf = Pdf::read(&export::pdf(&Body::read(Kind::Word, data)?)?)?;
    assert!(pdf.pages.len() >= 4);
    let mut text = String::new();
    for page in &pdf.pages[..pdf.pages.len() - 1] {
        assert_eq!(page.text().matches("Description").count(), 1);
        text.push_str(page.text());
    }
    for i in 0..72 {
        assert_eq!(text.matches(&format!("Key{i:03}")).count(), 1)
    }
    let last = pdf.pages.last().unwrap().text();
    assert!(last.contains("Other") && !last.contains("Description"));
    Ok(())
}
