//! Round-trip the actual generated vector PDFs through the platform reader.
use anyhow::{Context, Result};
use qingban::{
    Body, Kind,
    native::Pdf,
    office::word::{Paragraph, TableCell},
    printing::*,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering::Relaxed},
};

fn plan(body: &Body, view: SheetView, settings: Settings) -> Result<Plan> {
    let source = Source::capture(body, None, view)?;
    Plan::create(source, settings, "Sample".into(), &AtomicBool::new(false))
}
fn csv(rows: usize) -> Result<Body> {
    let mut text = "Item,Amount,Tag\n".to_string();
    for i in 1..=rows {
        text.push_str(&format!("ID{i:04},{},TAG{i:04}\n", i * 17))
    }
    Body::read(Kind::Csv, text.into_bytes())
}
fn render(plan: &Plan, pages: &[usize]) -> Result<Pdf> {
    let mut progress = vec![];
    let bytes = plan.render(pages, &AtomicBool::new(false), |n| progress.push(n))?;
    assert_eq!(progress, (1..=pages.len()).collect::<Vec<_>>());
    let pdf = Pdf::read(&bytes)?;
    assert_eq!(pdf.pages.len(), pages.len());
    assert!(pdf.printable());
    for (page, &index) in pdf.pages.iter().zip(pages) {
        for (w, expected) in page.size().into_iter().zip(plan.page_size(index)) {
            assert!((w - expected).abs() < 1.1, "{w} vs {expected}")
        }
    }
    Ok(pdf)
}
fn first(plan: &Plan) -> Result<String> {
    Ok(render(plan, &[0])?.pages[0].text().to_owned())
}

#[test]
fn page_choices_are_bounded_and_unambiguous() -> Result<()> {
    use PageChoice::*;
    assert_eq!(page_numbers(All, 1, 3, "")?, vec![0, 1, 2]);
    assert_eq!(page_numbers(Current, 1, 200_000, "")?, vec![1]);
    assert_eq!(
        page_numbers(Custom, 0, 10, " 7，2–4 , 3、 9 至 10")?,
        vec![1, 2, 3, 6, 8, 9]
    );
    for spec in [
        "", "5-2", "0", "1,", "1--5", "中文", "2-9", "-", "1.5", "1-", "1 2", "-3", "01-09",
    ] {
        assert!(page_numbers(Custom, 0, 8, spec).is_err(), "{spec:?}");
    }
    assert!(page_numbers(All, 0, usize::MAX, "").is_err());
    assert!(page_numbers(Custom, 0, usize::MAX, "1-900000000000").is_err());
    assert!(page_numbers(Current, 4, 4, "").is_err());
    Ok(())
}

#[test]
fn sheet_breaks_headers_and_selected_page_numbers_are_stable() -> Result<()> {
    let body = csv(85)?;
    let mut options = Settings::for_body(&body);
    options.grid.repeat = 1;
    options.grid.breaks = "5，12".into();
    let p = plan(&body, SheetView::default(), options)?;
    assert!(p.pages() >= 4);
    assert!(p.describe(0).contains("A1:C4"));
    assert!(p.describe(1).contains("A5:C11"));
    let pages = render(&p, &(0..p.pages()).collect::<Vec<_>>())?;
    let mut text = String::new();
    for page in &pages.pages {
        assert_eq!(page.text().matches("Item").count(), 1);
        text.push_str(page.text());
    }
    for i in 1..=85 {
        assert_eq!(text.matches(&format!("ID{i:04}")).count(), 1, "row {i}");
    }
    let selected = render(&p, &[1, p.pages() - 1])?;
    assert_eq!(pages.pages[1].text(), selected.pages[0].text());
    assert_eq!(pages.pages.last().unwrap().text(), selected.pages[1].text());
    assert!(selected.pages[0].text().contains("ID0004"));
    assert!(selected.pages[1].text().contains("ID0085"));
    assert!(!selected.pages[0].text().contains("ID0003"));
    Ok(())
}

#[test]
fn selected_and_filtered_prints_follow_display_order_but_area_uses_physical_rows() -> Result<()> {
    let body = csv(10)?;
    let view = SheetView {
        index: 0,
        selection: Some(((1, 0), (2, 1))),
        filtered: Some(Arc::new(vec![0, 7, 2, 8])),
    };
    let mut s = Settings::for_body(&body);
    s.grid.scope = Scope::Selection;
    let text = first(&plan(&body, view.clone(), s.clone())?)?;
    assert!(text.find("ID0007").unwrap() < text.find("ID0002").unwrap());
    for unexpected in ["TAG", "Item", "ID0008", "ID0001"] {
        assert!(!text.contains(unexpected))
    }
    s.grid.scope = Scope::Filtered;
    let text = first(&plan(&body, view.clone(), s.clone())?)?;
    assert!(text.contains("Item") && text.contains("TAG0008") && !text.contains("ID0003"));
    s.grid.scope = Scope::Area;
    s.grid.area = "C4：B3".into();
    let p = plan(&body, view.clone(), s.clone())?;
    assert!(p.describe(0).contains("B3:C4"));
    let text = first(&p)?;
    assert!(text.contains("TAG0002") && text.contains("TAG0003") && !text.contains("ID0002"));
    for invalid in ["A0", "A1:B0", ":", "A2:", "C5:C6:X", "Z22:Z30", "XFE2"] {
        s.grid.area = invalid.into();
        assert!(
            plan(&body, view.clone(), s.clone()).is_err(),
            "area {invalid}"
        )
    }
    Ok(())
}

#[test]
fn workbook_omits_hidden_tabs_and_captures_unsaved_values() -> Result<()> {
    let mut body = Body::read(Kind::Sheet, Kind::Sheet.template().to_vec())?;
    let Body::Sheet(b) = &mut body else {
        unreachable!()
    };
    b.sheets.truncate(1);
    b.sheets[0].set((0, 0), "Alpha".into());
    let second = b.add_sheet();
    b.sheets[second].set((0, 0), "Beta".into());
    b.sheets[second].set((1, 0), "=6*7".into());
    let hidden = b.add_sheet();
    b.sheets[hidden].set((0, 0), "Private".into());
    b.sheets[hidden].hidden = true;
    let view = SheetView {
        index: second,
        ..Default::default()
    };
    let mut opts = Settings::for_body(&body);
    let p = plan(&body, view.clone(), opts.clone())?;
    assert_eq!(p.pages(), 1);
    let text = first(&p)?;
    assert!(text.contains("Beta") && text.contains("42") && !text.contains("Alpha"));
    opts.grid.scope = Scope::Workbook;
    let p = plan(&body, view, opts)?;
    assert_eq!(p.pages(), 2);
    let Body::Sheet(b) = &mut body else {
        unreachable!()
    };
    b.sheets[0].set((0, 0), "AfterCapture".into());
    let out = render(&p, &[0, 1])?;
    assert!(out.pages[0].text().contains("Alpha"));
    assert!(out.pages[1].text().contains("Beta"));
    for page in out.pages {
        assert!(!page.text().contains("Private"))
    }
    Ok(())
}

#[test]
fn scaling_paper_and_margins_change_the_actual_pdf() -> Result<()> {
    let mut text = String::new();
    for r in 0..22 {
        let row = (0..10).map(|c| format!("R{r}C{c}")).collect::<Vec<_>>();
        text.push_str(&row.join(","));
        text.push('\n');
    }
    let body = Body::read(Kind::Csv, text.into_bytes())?;
    let mut s = Settings::for_body(&body);
    s.landscape = false;
    s.paper = Paper::A5;
    s.grid.scale = Scale::Actual;
    let p = plan(&body, SheetView::default(), s.clone())?;
    assert!(p.pages() > 1);
    let tiled = render(&p, &(0..p.pages()).collect::<Vec<_>>())?;
    let items = tiled.pages.iter().map(|p| p.text()).collect::<String>();
    assert!(items.contains("R0C0") && items.contains("R21C9"));
    s.grid.scale = Scale::OnePage;
    let p = plan(&body, SheetView::default(), s.clone())?;
    assert_eq!(p.pages(), 1);
    let v = first(&p)?;
    assert!(v.contains("R0C0") && v.contains("R21C9"));
    s.grid.scale = Scale::Percent;
    s.grid.percent = 201;
    assert!(plan(&body, SheetView::default(), s.clone()).is_err());
    s.grid.percent = 120;
    s.paper = Paper::Letter;
    s.landscape = true;
    let p = plan(&body, SheetView::default(), s.clone())?;
    assert_eq!(p.size(), [792., 612.]);
    render(&p, &[0])?;
    s.margins = [130.; 4];
    assert!(plan(&body, SheetView::default(), s).is_err());
    Ok(())
}

#[test]
fn output_and_layout_cancel_without_writing_another_page() -> Result<()> {
    let body = csv(135)?;
    let s = Settings::for_body(&body);
    let source = Source::capture(&body, None, SheetView::default())?;
    let stop = AtomicBool::new(true);
    assert!(Plan::create(source.clone(), s.clone(), String::new(), &stop).is_err());
    stop.store(false, Relaxed);
    let p = Plan::create(source, s, String::new(), &stop)?;
    assert!(p.validate_output(&[]).is_err());
    assert!(p.validate_output(&[p.pages()]).is_err());
    let mut count = 0;
    assert!(
        p.render(&[0, 1, 2], &stop, |n| {
            count = n;
            stop.store(true, Relaxed)
        })
        .is_err()
    );
    assert_eq!(count, 1);
    Ok(())
}

fn para(text: &str) -> Paragraph {
    let mut p = Paragraph::default();
    p.text = text.to_string();
    p
}

#[test]
fn long_paragraph_and_tall_table_row_keep_all_text_across_pages() -> Result<()> {
    let source_text = |letter: char| {
        (0..145)
            .map(|n| format!("{letter}{n:04}"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let mut a = para(&source_text('P'));
    let mut b = para(&source_text('T'));
    let mut c = para("RIGHTCELL");
    a.style.size = 14.;
    b.cell = Some(TableCell {
        row: 1,
        col: 0,
        cols: 2,
    });
    c.cell = Some(TableCell {
        row: 1,
        col: 1,
        cols: 2,
    });
    let mut after = para("New-page-marker");
    after.page_break = true;
    let s = Settings {
        paper: Paper::A5,
        header: true,
        page_numbers: true,
        ..Default::default()
    };
    let p = Plan::create(
        Arc::new(Source::Text(vec![a, b, c, after])),
        s,
        "Document".into(),
        &AtomicBool::new(false),
    )?;
    assert!(p.pages() > 7);
    assert_eq!(p.start_page(3), p.pages() - 1);
    assert_eq!(p.start_page(1), p.start_page(2));
    let pdf = render(&p, &(0..p.pages()).collect::<Vec<_>>())?;
    let mut text = String::new();
    for page in &pdf.pages {
        assert!(page.text().contains("Document"));
        text.push_str(page.text());
    }
    assert!(pdf.pages.last().unwrap().text().contains("New-page-marker"));
    assert!(pdf.pages[p.start_page(2)].text().contains("RIGHTCELL"));
    for letter in ['P', 'T'] {
        for n in 0..145 {
            let id = format!("{letter}{n:04}");
            assert_eq!(text.matches(&id).count(), 1, "{id}");
        }
    }
    Ok(())
}

#[test]
fn word_original_page_and_chinese_end_of_line_are_preserved() -> Result<()> {
    let mut body = Body::read(Kind::Word, Kind::Word.example().1.to_vec())?;
    let Body::Word(doc) = &mut body else {
        unreachable!()
    };
    doc.page_size = Some([792., 612.]);
    doc.margins = Some([36., 72., 36., 72.]);
    let options = Settings::for_body(&body);
    assert!(options.landscape);
    assert_eq!(options.paper, Paper::Letter);
    assert_eq!(options.margins, [12.7, 25.4, 12.7, 25.4]);
    let p = plan(&body, SheetView::default(), options)?;
    let pdf = render(&p, &(0..p.pages()).collect::<Vec<_>>())?;
    let text = pdf
        .pages
        .iter()
        .map(|p| p.text())
        .collect::<String>()
        .replace(char::is_whitespace, "");
    assert!(text.contains("给未来的自己写一封信。"));
    assert!(text.contains("观景台。午餐后"));
    assert!(text.contains("下一位路过的人。"));
    Ok(())
}

#[test]
fn slide_handouts_markdown_and_original_pdf() -> Result<()> {
    let deck = Body::read(Kind::Slides, Kind::Slides.example().1.to_vec())?;
    let Body::Slides(d) = &deck else {
        unreachable!()
    };
    for n in [1, 2, 4, 6, 9] {
        let mut s = Settings::for_body(&deck);
        s.slides_per_page = n;
        let p = plan(&deck, SheetView::default(), s)?;
        assert_eq!(p.pages(), d.slides.len().div_ceil(n));
        assert_eq!(p.start_page(d.slides.len() - 1), p.pages() - 1);
        assert!(!first(&p)?.trim().is_empty());
    }
    let body = Body::read(
        Kind::Markdown,
        b"# Title\n\n| A | B |\n|---|---|\n| Hello | Print |".to_vec(),
    )?;
    let text = first(&plan(
        &body,
        SheetView::default(),
        Settings::for_body(&body),
    )?)?;
    assert!(text.contains("Title") && text.contains("Hello") && text.contains("Print"));
    let body = Body::read(Kind::Pdf, Kind::Pdf.example().1.to_vec())?;
    assert!(Source::capture(&body, None, SheetView::default()).is_err());
    let Body::Pdf(pdf) = &body else {
        unreachable!()
    };
    assert!(pdf.printable());
    assert_eq!(qingban::export::pdf(&body)?, Kind::Pdf.example().1);
    Ok(())
}

#[path = "../support/word_form.rs"]
mod word_form;

#[test]
fn word_grid_spans_header_and_footer_survive_edits() -> Result<()> {
    use qingban::office::word::PageContent;
    let mut document = Body::read(Kind::Word, word_form::form(30))?;
    let Body::Word(w) = &mut document else {
        unreachable!()
    };
    let bands = w
        .final_section
        .layout(w.page_size.unwrap(), w.margins.unwrap());
    assert_eq!(bands.margins, [57., 36., 45., 36.]);
    let items = bands.items(0);
    assert!(matches!(items[0].content, PageContent::Image(_)));
    assert_eq!(items[0].rect, [36., 30., 120., 24.]);
    assert!(matches!(items[1].content, PageContent::Rule(0)));
    assert_eq!(items[1].rect, [36., 56., 523.3, 1.]);
    let row = w.lines[1].table_row(523.3).unwrap();
    assert_eq!(
        row.columns
            .iter()
            .map(|c| (c.x, c.width))
            .collect::<Vec<_>>(),
        vec![(10., 90.), (100., 150.), (250., 210.)]
    );
    assert_eq!(w.lines[3].first_indent(), 20.);
    let merged = w.lines[4].table_row(523.3).unwrap();
    assert_eq!(merged.columns.len(), 1);
    assert_eq!(merged.columns[0].width, 450.);
    assert_eq!(w.lines[4].style.size, 10.);
    assert_eq!(w.lines[4].line_height(10.), 16.);
    w.lines[2].text = "V-001".into();
    let copy = Body::read(Kind::Word, document.bytes()?)?;
    let p = plan(&copy, SheetView::default(), Settings::for_body(&copy))?;
    assert_eq!(p.pages(), 1);
    let text = first(&p)?;
    assert!(text.contains("V-001") && text.contains("Sheet-1/1") && text.contains("Row029"));
    Ok(())
}

#[test]
fn word_tall_merged_cell_uses_space_on_the_first_page_and_keeps_all_lines() -> Result<()> {
    let body = Body::read(Kind::Word, word_form::form(55))?;
    let p = plan(&body, SheetView::default(), Settings::for_body(&body))?;
    assert_eq!(p.pages(), 2);
    assert_eq!(p.start_page(4), 0);
    assert_eq!(p.start_page(58), 1);
    let pdf = render(&p, &[0, 1])?;
    assert!(pdf.pages[0].text().contains("Sheet-1/2"));
    assert!(pdf.pages[1].text().contains("Sheet-2/2"));
    for page in &pdf.pages {
        assert_eq!(page.text().matches("Code").count(), 1);
    }
    let text = pdf.pages.iter().map(|p| p.text()).collect::<String>();
    for i in 0..55 {
        assert_eq!(text.matches(&format!("Row{i:03}")).count(), 1);
    }
    Ok(())
}

#[test]
fn word_section_paper_columns_and_linked_footers() -> Result<()> {
    let body = Body::read(Kind::Word, word_form::columns())?;
    let p = plan(&body, SheetView::default(), Settings::for_body(&body))?;
    assert_eq!(p.pages(), 2);
    assert_eq!(p.start_page(1), 1);
    let pdf = render(&p, &[1, 0])?;
    assert_eq!(pdf.pages[1].size(), [250., 300.]);
    assert_eq!(pdf.pages[0].size(), [300., 250.]);
    let text = pdf.pages[0].text();
    assert!(text.contains("Sheet-2/2") && text.contains("Closing"));
    for i in 0..20 {
        assert_eq!(text.matches(&format!("line{i:02}")).count(), 1);
    }
    assert!(pdf.pages[1].text().contains("Opening"));
    Ok(())
}

#[test]
fn word_numbering_and_character_styles_survive_paragraph_edits() -> Result<()> {
    use qingban::office::word::ListState;
    let entries = [(2,0),(2,1),(4,0),(2,1),(2,0),(2,1)].into_iter().map(|(id,level)|format!(
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{id}"/></w:numPr></w:pPr><w:r><w:t>List</w:t></w:r></w:p>"#
    )).collect::<String>();
    let body = word_form::package(format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
    {entries}
    <w:p><w:pPr><w:spacing w:line="310" w:lineRule="exact"/>
      <w:ind w:right="500" w:firstLineChars="150"/><w:jc w:val="both"/></w:pPr>
      <w:r><w:rPr><w:rStyle w:val="Em"/><w:b w:val="0"/></w:rPr><w:t>Style</w:t></w:r>
      <w:r><w:rPr><w:rStyle w:val="Base"/></w:rPr><w:t>tail</w:t></w:r></w:p>
    </w:body></w:document>"#
    ));
    let Body::Word(mut w) = Body::read(Kind::Word, body)? else {
        unreachable!()
    };
    let markers = |lines: &[Paragraph]| {
        let mut state = ListState::default();
        lines.iter().map(|p| state.advance(p)).collect::<Vec<_>>()
    };
    assert_eq!(
        markers(&w.lines),
        ["1)", "1.a)", "7)", "1.b)", "2)", "2.a)", ""]
    );
    assert_eq!((w.lines[0].inset(), w.lines[1].inset()), (18., 36.));
    w.lines[6].after = 8.;
    w.lines[6].indent = 14.;
    assert!(w.split(1, 2));
    let Body::Word(reopened) = Body::read(Kind::Word, w.bytes()?)? else {
        unreachable!()
    };
    assert_eq!(
        markers(&reopened.lines),
        ["1)", "1.a)", "1.b)", "7)", "1.c)", "2)", "2.a)", ""]
    );
    assert_eq!(reopened.lines[2].inset(), 36.);
    let p = &reopened.lines[7];
    assert!(p.justified());
    assert_eq!(p.line_height(10.), 15.5);
    assert_eq!(
        (p.indent, p.first_indent(), p.right_indent(), p.after),
        (14., 15., 25., 8.)
    );
    assert!(p.style_at(0).italic && !p.style_at(0).bold && p.style_at(6).bold);
    assert_eq!(p.style_at(0).color, 0x123456);
    Ok(())
}

#[test]
fn word_picture_cover_offsets_and_inline_alignment_survive_print_and_reopen() -> Result<()> {
    let mut body = Body::read(Kind::Word, word_form::picture_cover())?;
    let Body::Word(w) = &mut body else {
        unreachable!()
    };
    w.lines[3].style.align = qingban::Align::Center;
    let reopened = Body::read(Kind::Word, body.bytes()?)?;
    for doc in [&body, &reopened] {
        let Body::Word(w) = doc else { unreachable!() };
        for line in &w.lines[1..=2] {
            assert_eq!(line.floating.len(), 1);
            assert!(line.drawings.is_empty() && line.block_images().is_empty());
        }
        assert_eq!(w.lines[3].inline_alignment(), qingban::Align::Center);
        let p = plan(doc, SheetView::default(), Settings::for_body(doc))?;
        let pdf = render(&p, &[0])?;
        let ([width, _], rgba) = pdf.pages[0].render(600)?;
        // The synthetic image is solid black. Measure the two anchor rows
        // and the inline row in the rendered PDF at two pixels per point.
        for (y, x, w) in [(57, 100, 80), (78, 120, 60), (105, 120, 40)] {
            let mut dark = (0..width).filter(|i| rgba[(y * 2 * width + i) * 4] < 64);
            let start = dark.next().context("missing cover image")?;
            let end = dark.next_back().context("empty cover image")? + 1;
            assert!(
                start.abs_diff(x * 2) <= 2 && end.abs_diff((x + w) * 2) <= 2,
                "row {y}, got {start}..{end}"
            );
        }
    }
    Ok(())
}

#[test]
fn word_formula_anchor_and_continued_notes_survive_edits() -> Result<()> {
    use qingban::office::word::{Exclusions, Graphic};
    let mut doc = Body::read(Kind::Word, word_form::objects(42))?;
    let Body::Word(ref mut w) = doc else {
        unreachable!()
    };
    let p = &mut w.lines[0];
    assert_eq!(p.text, "LeftRight");
    assert!(matches!(p.drawings[0].content, Graphic::Equation(_)));
    assert_eq!((p.drawings[0].at, p.drawings[1].at), (4, 9));
    assert_eq!(p.replace_all("Left", "Prefix"), 1);
    assert_eq!((p.drawings[0].at, p.drawings[1].at), (6, 11));
    let image = w.lines[1].floating[0].place(36., 36., 228.);
    assert_eq!(image.rect, [120., 70., 60., 15.]);
    let cuts = Exclusions::new(&[image], 36., 36.);
    assert_eq!(cuts.slot(0., 35., 228., 11.), (0., 81., Some(147.)));
    assert_eq!(cuts.slot(147., 35., 228., 11.), (147., 228., None));
    let saved = Body::read(Kind::Word, doc.bytes()?)?;
    let Body::Word(ref w) = saved else {
        unreachable!()
    };
    assert_eq!(w.lines[0].drawings[0].at, 6);
    let p = plan(&saved, SheetView::default(), Settings::for_body(&saved))?;
    assert!(p.pages() >= 3 && p.pages() <= 6);
    let pdf = render(&p, &(0..p.pages()).collect::<Vec<_>>())?;
    let text = pdf.pages.iter().map(|p| p.text()).collect::<String>();
    for s in ["Prefix", "Right", "Num", "Den", "Conclusion", "EndRemark"] {
        assert_eq!(text.matches(s).count(), 1, "{s} in {text}");
    }
    for i in 0..42 {
        assert_eq!(text.matches(&format!("Foot{i:03}")).count(), 1);
    }
    Ok(())
}

#[test]
fn word_vertical_merge_shares_height_and_trailing_break_moves_next_paragraph() -> Result<()> {
    use qingban::office::word::TableRow;
    let bytes = word_form::merged_report();
    let body = Body::read(Kind::Word, bytes.clone())?;
    let Body::Word(w) = &body else { unreachable!() };
    let group = TableRow::group(&w.lines, 0, 378., 148., |_, _| 16.);
    assert_eq!(group.len(), 2);
    // Thirty points of height plus half of the shared half-point rule.
    assert_eq!(group[0].1.columns[0].extra, 30.25);
    assert!(group[1].1.columns[0].covered);
    // The horizontal rule belongs to the right column only.
    assert_eq!(group[0].1.columns[0].rules(30.).count(), 0);
    assert_eq!(group[0].1.columns[1].rules(30.).count(), 1);
    let index = &w.lines[6];
    assert!(index.break_after());
    assert_eq!(index.tabs.len(), 1);
    assert_eq!(index.tabs[0].leader, Some('.'));
    assert_eq!(index.tabs[0].target(12.), 328.);
    let p = plan(&body, SheetView::default(), Settings::for_body(&body))?;
    assert_eq!(p.pages(), 2);
    assert_eq!((p.start_page(6), p.start_page(7)), (0, 1));
    let pdf = render(&p, &[0, 1])?;
    for name in ["Alpha", "Beta", "Gamma", "Top", "Bottom", "Index", "45"] {
        assert_eq!(pdf.pages[0].text().matches(name).count(), 1, "{name}");
    }
    assert!(pdf.pages[1].text().contains("Next"));
    assert_eq!(body.bytes()?, bytes);
    Ok(())
}

#[test]
fn word_mixed_script_runs_keep_font_slots_and_theme_on_edit() -> Result<()> {
    let input = word_form::package(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:body><w:p><w:pPr><w:pStyle w:val="Bilingual"/></w:pPr>
          <w:r><w:t>ID中文é42</w:t></w:r>
          <w:r><w:rPr><w:rFonts w:ascii="Arial"/></w:rPr><w:t>名称ABC</w:t></w:r>
      </w:p></w:body></w:document>"#
            .into(),
    );
    let mut body = Body::read(Kind::Word, input.clone())?;
    assert_eq!(body.bytes()?, input);
    let chinese = if cfg!(windows) { "SimSun" } else { "Songti SC" };
    let verify = |p: &Paragraph| {
        for (i, family) in [
            (0, "Courier New"),
            (2, chinese),
            (4, "Georgia"),
            (5, "Courier New"),
            (7, chinese),
            (9, "Arial"),
        ] {
            assert_eq!(p.style_at(i).font, Some(family), "character {i}");
        }
    };
    let Body::Word(w) = &mut body else {
        unreachable!()
    };
    verify(&w.lines[0]);
    assert_eq!(w.lines[0].replace_all("ABC", "XYZ"), 1);
    let saved = Body::read(Kind::Word, body.bytes()?)?;
    let Body::Word(w) = &saved else {
        unreachable!()
    };
    assert_eq!(w.lines[0].text, "ID中文é42名称XYZ");
    verify(&w.lines[0]);
    let p = plan(&saved, SheetView::default(), Settings::for_body(&saved))?;
    let text = first(&p)?;
    for word in ["ID", "中文", "42", "名称", "XYZ"] {
        assert!(text.contains(word), "{word} in {text}");
    }
    Ok(())
}

#[test]
fn sheet_graphics_avoid_automatic_breaks_but_respect_manual_breaks() -> Result<()> {
    use qingban::office::slides::{ChartKind, Graphic, SmartArt, SmartLayout};
    let mut body = Body::read(Kind::Sheet, Kind::Sheet.template().to_vec())?;
    let Body::Sheet(b) = &mut body else {
        unreachable!()
    };
    let sh = &mut b.sheets[0];
    sh.paste((0, 0), "Head\tA\tB\nJan\t60\t40\nFeb\t80\t44\nMar\t90\t53")?;
    let c = sh.chart_from_range((0, 0), (3, 2), ChartKind::Combo)?;
    sh.insert_graphic((5, 1), Graphic::chart(c))?;
    let mut org = SmartArt::new(SmartLayout::Hierarchy);
    org.nodes[0].text = "Director".into();
    let i = sh.insert_graphic((22, 2), Graphic::SmartArt(org))?;
    sh.move_graphic(i, (22, 2), [3., 8.], [380., 210.])?;
    let mut opts = Settings::for_body(&body);
    let p = plan(&body, SheetView::default(), opts.clone())?;
    assert!(p.describe(1).contains("A23:"), "{}", p.describe(1));
    let first = first(&p)?;
    assert!(first.contains("Head") && !first.contains("Director"));
    assert!(render(&p, &[1])?.pages[0].text().contains("Director"));
    opts.grid.breaks = "25".into();
    let manual = plan(&body, SheetView::default(), opts)?;
    assert!(
        manual.describe(1).contains("A25:"),
        "{}",
        manual.describe(1)
    );
    Ok(())
}
