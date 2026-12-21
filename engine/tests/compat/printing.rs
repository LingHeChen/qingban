//! Round-trip the actual generated vector PDFs through the platform reader.
use anyhow::Result;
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
    for page in &pdf.pages {
        for (w, expected) in page.size().into_iter().zip(plan.size()) {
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
