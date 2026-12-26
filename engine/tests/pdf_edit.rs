//! Exercise the same native viewer, content editor and atomic save as desktop.
use anyhow::{Context, Result};
use qingban_engine::{
    Body, Kind,
    native::{Note, Pdf},
    pdf_edit::{Content, Id, Item},
};

fn text(s: &str) -> Item {
    Item {
        id: Id::New,
        rect: [60., 340., 280., 55.],
        size: 16.,
        style: Default::default(),
        color: 0x126954,
        content: Content::Text(s.into()),
    }
}
fn find(doc: &Pdf, page: usize, needle: &str) -> Result<Item> {
    doc.items(page)?
        .iter()
        .find(|it| matches!(&it.content,Content::Text(t) if t.contains(needle)))
        .cloned()
        .with_context(|| format!("缺少文字对象 {needle}"))
}

#[test]
fn change_real_text_and_new_text_across_native_reopens() -> Result<()> {
    let data = Kind::Pdf.example().1;
    let mut doc = Pdf::read(data)?;
    let old = doc.clone();
    let page2 = doc.pages[1].text().to_owned();
    let mut title = find(&doc, 0, "徒步手册")?;
    assert!(matches!(title.id, Id::Original(_)));
    assert_eq!(doc.bytes()?, data);
    title.content = Content::Text("旅行指南".into());
    doc.apply_item(0, Some(title.id), Some(title))?;
    assert!(doc.pages[0].text().contains("旅行指南"));
    assert!(!doc.pages[0].text().contains("徒步手册"));
    // The first character is missing from the source's Latin font.
    let mut latin = find(&doc, 0, "Q I N G S H I")?;
    latin.content = Content::Text("春日路线 Route".into());
    let id = doc.apply_item(0, Some(latin.id), Some(latin))?.unwrap();
    assert!(matches!(id, Id::Added(_)));
    assert!(!doc.pages[0].text().contains("Q I N G S H I"));
    assert!(doc.pages[0].text().contains("春日路线"));
    doc.apply_item(0, None, Some(text("补充说明\nMeeting 10:30")))?;
    assert_eq!(doc.pages[1].text(), page2);
    assert_eq!(old.bytes()?, data);
    assert!(old.pages[0].text().contains("徒步手册"));
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("edit.pdf");
    Body::Pdf(doc).save(&path)?;
    let Body::Pdf(mut doc) = Body::open(&path)? else {
        unreachable!()
    };
    let mut note = find(&doc, 0, "补充说明")?;
    note.content = Content::Text("NewTime 11:00".into());
    note.rect[1] += 35.;
    doc.apply_item(0, Some(note.id), Some(note))?;
    let before = doc.bytes()?;
    let mut invalid = find(&doc, 0, "NewTime")?;
    invalid.rect[2] = f32::INFINITY;
    assert!(doc.apply_item(0, Some(invalid.id), Some(invalid)).is_err());
    let mut empty = find(&doc, 0, "旅行指南")?;
    empty.content = Content::Text("   ".into());
    assert!(doc.apply_item(0, Some(empty.id), Some(empty)).is_err());
    assert_eq!(doc.bytes()?, before);
    doc.apply_item(0, Some(id), None)?;
    let check = Pdf::read(&doc.bytes()?)?;
    assert_eq!(check.pages.len(), 3);
    let text = check.pages[0].text();
    assert!(text.contains("NewTime"));
    assert!(!text.contains("春日路线") && !text.contains("Q I N G S H I"));
    assert!(text.contains("旅行指南"));
    Ok(())
}

#[test]
fn artwork_with_rotation_duplicate_page_notes_and_extraction() -> Result<()> {
    let mut doc = Pdf::read(Kind::Pdf.template())?;
    doc.pages.push(doc.pages[0].clone());
    doc.pages[1].rotate();
    doc.pages[1].notes.push(Note {
        x: 0.65,
        y: 0.8,
        inline: false,
        size: 14.,
        text: "备注".into(),
    });
    doc.apply_item(1, None, Some(text("Route 115")))?;
    assert!(doc.pages[0].text().is_empty());
    doc.apply_item(
        1,
        None,
        Some(Item {
            rect: [55., 310., 300., 95.],
            size: 2.,
            content: Content::Rectangle,
            ..text("")
        }),
    )?;
    let saved = Pdf::read(&doc.bytes()?)?;
    assert!(saved.items(0)?.is_empty());
    assert_eq!(saved.pages[1].size(), [842., 595.]);
    assert!(saved.pages[1].text().contains("Route"));
    assert_eq!(saved.pages[1].existing_notes(), &["备注"]);
    let ([w, h], rgba) = saved.pages[1].render(842)?;
    assert_eq!([w, h], [842, 595]);
    let has_ink = |x: usize, y: usize| rgba[(y * w + x) * 4] < 200;
    assert!((308..313).any(|y| has_ink(150, y)));
    let mut one = Pdf {
        pages: vec![saved.pages[1].clone()],
    };
    let id = find(&one, 0, "Route 115")?.id;
    one.apply_item(0, Some(id), None)?;
    let back = Pdf::read(&one.bytes()?)?;
    assert_eq!(back.pages.len(), 1);
    assert_eq!(back.items(0)?.len(), 1);
    assert!(!back.pages[0].text().contains("Route"));
    Ok(())
}

fn matches_in(
    doc: &Pdf,
    query: &str,
    sensitive: bool,
) -> Result<qingban_engine::pdf_edit::SearchResults> {
    doc.search_source()?
        .find(query, sensitive, &std::sync::atomic::AtomicBool::new(false))
}

#[test]
fn reflow_original_paragraph_and_replace_across_line_breaks() -> Result<()> {
    let bytes = include_bytes!("../../examples/PDF改稿练习.pdf");
    let original = Pdf::read(bytes)?;
    let first = find(&original, 0, "若遇小雨")?;
    let second = find(&original, 0, "防风外套")?;
    let block = original
        .paragraph(0, second.id)
        .context("缺少连续多行选区")?;
    assert_eq!(original.paragraph(0, first.id), Some(block));
    assert!(matches!(block.id, Id::Paragraph { .. }));
    assert_eq!(block.style.leading, 160);
    let Content::Text(source) = &block.content else {
        unreachable!()
    };
    assert!(source.contains("山上风大"));
    assert!(
        original
            .paragraph(0, find(&original, 0, "集合地点")?.id)
            .is_none()
    );
    let mut edited = block.clone();
    edited.content = Content::Text(source.replace("山上风大", "山顶气温低"));
    let preview = original.preview_source(0)?.render(edited.clone(), 595)?;
    assert!(original.bytes()? == bytes);
    let mut draft = original.clone();
    let written = draft.apply_item(0, Some(block.id), Some(edited))?.unwrap();
    let mut saved = Pdf::read(&draft.bytes()?)?;
    assert!(matches!(written, Id::Added(_)));
    assert_eq!(find(&saved, 0, "山顶气温低")?.id, written);
    assert!(saved.pages[0].render(595)?.1 == preview.rgba);
    assert!(saved.pages[1].render(440)?.1 == original.pages[1].render(440)?.1);
    assert_eq!(matches_in(&saved, "山上风大", true)?.hits.len(), 0);
    let hits = matches_in(&original, "山上风大", true)?;
    assert_eq!(hits.editable_count(None), 1);
    assert_eq!(hits.hits[0].object(), Some(block.id));
    assert_eq!(hits.hits[0].rects.len(), 2);
    let all = qingban_engine::pdf_edit::ReplaceScope::All;
    assert!(saved.replace_text(&hits, all, "过期改动").is_err());
    let mut replaced = original.clone();
    assert_eq!(replaced.replace_text(&hits, all, "山顶气温低")?.replaced, 1);
    let reread = Pdf::read(&replaced.bytes()?)?;
    assert!(reread.pages[0].render(595)?.1 == preview.rgba);
    Ok(())
}

#[test]
fn pdf_replace_occurrences_pages_and_shared_sources() -> Result<()> {
    use qingban_engine::pdf_edit::ReplaceScope::*;
    let mut doc = Pdf::read(Kind::Pdf.example().1)?;
    doc.pages.insert(1, doc.pages[0].clone());
    let found = matches_in(&doc, "徒步手册", true)?;
    assert_eq!(found.editable_count(None), 2);
    assert!(found.hits[0].rects[0][2] > 1.);
    assert_eq!(doc.replace_text(&found, Page(0), "出行指南")?.replaced, 1);
    assert!(doc.pages[0].text().contains("出行指南"));
    assert!(doc.pages[1].text().contains("徒步手册"));
    // Finalizing page duplication writes a fresh PDF trailer ID on macOS.
    // Reopen once so that byte-for-byte checks exercise the immutable source.
    let before = doc.bytes()?;
    let mut doc = Pdf::read(&before)?;
    assert!(doc.replace_text(&found, All, "不要覆盖").is_err());
    assert!(before == doc.bytes()?);
    for page in 0..2 {
        doc.apply_item(page, None, Some(text("路线 Cat CAT cat\n日期 2026")))?;
    }
    doc.pages[1].notes.push(Note {
        x: 0.1,
        y: 0.2,
        inline: false,
        size: 12.,
        text: "Cat".into(),
    });
    let found = matches_in(&doc, "cat", false)?;
    assert_eq!(found.editable_count(None), 6);
    assert!(found.hits[0].rects[0][0] < found.hits[1].rects[0][0]);
    assert!(found.hits[0].rects[0][2] < 35.);
    assert_eq!(matches_in(&doc, "CAT", true)?.editable_count(None), 2);
    assert_eq!(doc.replace_text(&found, One(1), "DOG")?.replaced, 1);
    assert!(doc.pages[0].text().contains("Cat DOG cat"));
    let found = matches_in(&doc, "cat", false)?;
    let report = doc.replace_text(&found, All, "山")?;
    assert_eq!(report.replaced, 5);
    assert_eq!(report.skipped, 1);
    assert_eq!(doc.pages[1].notes[0].text, "Cat");
    let saved = Pdf::read(&doc.bytes()?)?;
    assert_eq!(saved.pages.len(), 4);
    assert_eq!(matches_in(&saved, "cat", false)?.editable_count(None), 0);
    assert!(saved.pages[0].text().contains("DOG"));
    assert!(saved.pages[1].text().contains("日期"));
    Ok(())
}

#[test]
fn pdf_replace_rolls_back_when_last_page_would_cover_text() -> Result<()> {
    use qingban_engine::pdf_edit::ReplaceScope::*;
    let mut doc = Pdf::read(Kind::Pdf.example().1)?;
    doc.pages.insert(1, doc.pages[0].clone());
    for i in 0..2 {
        doc.apply_item(
            i,
            None,
            Some(Item {
                rect: [60., 340., 120., 22.],
                ..text("room")
            }),
        )?;
    }
    doc.apply_item(
        1,
        None,
        Some(Item {
            rect: [60., 362., 120., 22.],
            ..text("keep")
        }),
    )?;
    // Finalizing page duplication writes a fresh PDF trailer ID on macOS.
    // Reopen once so that byte-for-byte checks exercise the immutable source.
    let before = doc.bytes()?;
    let mut doc = Pdf::read(&before)?;
    let found = matches_in(&doc, "room", true)?;
    let error = doc
        .replace_text(&found, All, "room name with a second line")
        .unwrap_err();
    assert!(format!("{error:#}").contains("第 2 页"), "{error:#}");
    assert!(doc.bytes()? == before);
    assert_eq!(doc.replace_text(&found, All, "")?.replaced, 2);
    let reopened = Pdf::read(&doc.bytes()?)?;
    assert_eq!(matches_in(&reopened, "room", true)?.editable_count(None), 0);
    assert!(reopened.pages[1].text().contains("keep"));
    Ok(())
}
