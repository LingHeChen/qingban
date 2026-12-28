use super::*;
use lopdf::dictionary;
use std::sync::atomic::AtomicBool;

fn entries(doc: &Pdf) -> Result<Vec<Review>> {
    let index = doc.search_source()?.reviews(&AtomicBool::new(false))?;
    assert!(!index.partial);
    Ok(index.entries)
}
fn value(text: &str, color: u32) -> ReviewValue {
    ReviewValue {
        text: text.into(),
        color,
        size: 14.,
    }
}

#[test]
fn review_edit_keeps_foreign_comments_threads_and_pages() -> Result<()> {
    let mut src = Document::load_mem(crate::Kind::Pdf.example().1)?;
    let pages = src.get_pages();
    let first = pages[&1];
    let second = pages[&2];
    let contents = src.get_page_content(second);
    let comment = dictionary! {
        "Type"=>"Annot", "Subtype"=>"Text","P"=>first,
        "Rect"=>objects::nums([80.,310.,100.,330.]),"F"=>4,
        "Contents"=>lopdf::text_string("外部评语"),"T"=>lopdf::text_string("审阅人")
    };
    let id = src.add_object(comment.clone());
    let mut locked = comment.clone();
    locked.set("T", lopdf::text_string("轻办"));
    locked.set("QBReview", true);
    locked.set("F", 132);
    let lock = src.add_object(locked);
    let mut parent = comment.clone();
    parent.set("T", lopdf::text_string("轻办"));
    parent.set("QBReview", true);
    let parent_id = src.add_object(parent);
    let mut reply = comment.clone();
    reply.set("IRT", parent_id);
    let annots = src.add_object(vec![
        Object::Reference(id),
        lock.into(),
        parent_id.into(),
        reply.into(),
    ]);
    src.get_dictionary_mut(first)?.set("Annots", annots);
    let mut pdf = Pdf::read(&page::write(src)?)?;
    let rows = entries(&pdf)?;
    assert_eq!(rows.len(), 4);
    for r in &rows {
        assert!(!r.writable);
        assert!(pdf.edit_review(r, None).is_err());
    }
    let added = pdf.add_review(0, [111., 220.], ReviewKind::Note, value("要核对", 0x139578))?;
    let original = pdf.pages[0].render(480)?.1;
    let mut reopened = Pdf::read(&pdf.bytes()?)?;
    let saved = entries(&reopened)?.pop().unwrap();
    assert_eq!(saved, added);
    let changed = reopened
        .edit_review(&saved, Some(value("第一行\n第二行", 0xb52f2f)))?
        .unwrap();
    assert_ne!(reopened.pages[0].render(480)?.1, original);
    assert!(reopened.edit_review(&saved, None).is_err());
    let mut pdf = Pdf::read(&reopened.bytes()?)?;
    assert_eq!(entries(&pdf)?.last(), Some(&changed));
    pdf.edit_review(&changed, None)?;
    assert_eq!(entries(&pdf)?, rows);
    let doc = page::open(&pdf.bytes()?)?;
    assert_eq!(doc.get_dictionary(id)?, &comment);
    assert_eq!(doc.get_page_content(second), contents);
    Ok(())
}

#[test]
fn review_multiline_and_highlight_are_editable_after_rotation_and_reopen() -> Result<()> {
    let mut pdf = Pdf::read(crate::Kind::Pdf.example().1)?;
    let text = pdf.pages[0].selectable_text()?;
    pdf.mark_text(0, &text, 0..text.all().end.min(4), TextMark::Highlight)?;
    let mark = entries(&pdf)?.remove(0);
    let changed = pdf
        .edit_review(&mark, Some(value("请核对标题", 0xf6a5ea)))?
        .unwrap();
    assert_eq!(changed.rect, mark.rect);
    pdf.pages[1].rotate();
    let body = value("出发时间调整\n09:30", 0x3269cb);
    let note = pdf.add_review(1, [40., 90.], ReviewKind::Text, body.clone())?;
    assert_eq!(note.value, body);
    let mut doc = Pdf::read(&pdf.bytes()?)?;
    let rows = entries(&doc)?;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].value, changed.value);
    assert_eq!(rows[1].value, body);
    let before = doc.pages[1].render(600)?.1;
    let replacement = value("确认集合时间", 0x158978);
    doc.edit_review(&rows[1], Some(replacement.clone()))?;
    let saved = Pdf::read(&doc.bytes()?)?;
    assert_ne!(saved.pages[1].render(600)?.1, before);
    assert_eq!(entries(&saved)?[1].value, replacement);
    Ok(())
}

#[test]
fn review_legacy_notes_remain_editable() -> Result<()> {
    let mut pdf = Pdf::read(crate::Kind::Pdf.template())?;
    for inline in [false, true] {
        pdf.pages[0].notes.push(crate::native::Note {
            x: 0.4,
            y: if inline { 0.54 } else { 0.42 },
            text: "原批注".into(),
            size: 16.,
            inline,
        });
    }
    let mut reopened = Pdf::read(&pdf.bytes()?)?;
    let rows = entries(&reopened)?;
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert!(row.writable, "{row:?}");
        reopened.edit_review(&row, Some(value("沿用旧版批注", 0x098987)))?;
    }
    assert!(
        entries(&reopened)?
            .iter()
            .all(|r| r.value.text == "沿用旧版批注")
    );
    Ok(())
}
