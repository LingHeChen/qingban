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
fn signature_marker_keeps_native_rotation_and_notes_read_only() -> Result<()> {
    use lopdf::{Document, Object, dictionary};
    let mut src = Document::load_mem(Kind::Pdf.example().1)?;
    let sig = src.add_object(dictionary! {
        "Type"=>"Sig",
        "ByteRange"=>vec![Object::from(0),0.into(),1.into(),1.into()],
        "Contents"=>Object::string_literal("placeholder")
    });
    src.catalog_mut()?.set("Perms", dictionary! {"DocMDP"=>sig});
    let mut source = Vec::new();
    src.save_to(&mut source)?;
    let mut pdf = Pdf::read(&source)?;
    assert!(!pdf.editable());
    assert!(qingban_engine::pdf_edit::MergeDocument::read(source.clone()).is_err());
    assert_eq!(pdf.bytes()?, source);
    pdf.pages[0].rotate();
    assert!(pdf.bytes().is_err());
    Ok(())
}

#[test]
fn pdf_merge_ranges_keep_catalog_links_and_undoable_source_protection() -> Result<()> {
    use lopdf::{Document, Object, dictionary};
    use qingban_engine::pdf_edit::MergeDocument;
    let bytes = Kind::Pdf.example().1;
    let stop = std::sync::atomic::AtomicBool::new(false);
    let mut base = Pdf::read(bytes)?;
    base.pages.swap(0, 2);
    base.pages[1].rotate();
    let rotated = base.pages[1].size();
    base.pages[1].notes.push(Note {
        x: 0.33,
        y: 0.22,
        text: "目标原批注".to_owned(),
        size: 12.,
        inline: false,
    });
    let mut source = Document::load_mem(bytes)?;
    let ids = source.page_iter().collect::<Vec<_>>();
    source.catalog_mut()?.set(
        "Dests",
        dictionary! {
            "end" => vec![Object::Reference(ids[2]), Object::Name(b"Fit".to_vec())]
        },
    );
    let link = source.add_object(dictionary! {
        "Type"=>"Annot", "Subtype"=>"Link", "Rect"=>vec![1.into(),1.into(),50.into(),16.into()],
        "A"=>dictionary!{"S"=>"GoTo", "D"=>Object::Name(b"end".to_vec())}, "P"=>ids[0]
    });
    source
        .get_dictionary_mut(ids[0])?
        .set("Annots", vec![Object::Reference(link)]);
    source
        .get_dictionary_mut(ids[1])?
        .set("Omitted", Object::string_literal("private-page-payload"));
    let mut buf = Vec::new();
    source.save_to(&mut buf)?;
    let input = MergeDocument::read(buf)?;
    let original = base.search_source()?.outline(&stop)?.bookmarks;
    assert!(
        base.merge_input()?
            .prepare(1, vec![(input.clone(), vec![0])], &stop)
            .is_err()
    );
    assert_eq!(base.pages.len(), 3);
    let second = MergeDocument::read(bytes.to_vec())?;
    let result =
        base.merge_input()?
            .prepare(1, vec![(input, vec![0, 2]), (second, vec![1])], &stop)?;
    assert_eq!(result.apply(&mut base)?, 1..4);
    assert!(base.needs_copy() && base.complete_source());
    assert_eq!(base.pages[4].size(), rotated);
    assert_eq!(base.pages[4].notes[0].text, "目标原批注");
    base.apply_item(1, None, Some(text("合并后可编辑")))?;
    assert!(base.needs_copy());
    let data = base.bytes()?;
    let pdf = Pdf::read(&data)?;
    assert_eq!(pdf.pages.len(), 6);
    assert!(!pdf.needs_copy());
    assert!(pdf.pages[1].text().contains("合并后可编辑"));
    assert!(
        pdf.pages[4]
            .existing_notes()
            .iter()
            .any(|s| s.contains("目标原批注"))
    );
    let marks = pdf.search_source()?.outline(&stop)?.bookmarks;
    assert_eq!(marks.len(), original.len() + 3);
    for (before, after) in original.iter().zip(&marks) {
        assert_eq!(before.title, after.title);
        assert_eq!(
            before.page.map(|i| if i == 0 { i } else { i + 3 }),
            after.page
        );
    }
    assert_eq!(marks[original.len()].page, Some(1));
    assert_eq!(marks[original.len() + 1].page, Some(2));
    assert_eq!(marks[original.len() + 2].page, Some(3));
    let file = Document::load_mem(&data)?;
    assert!(
        !file
            .objects
            .values()
            .any(|o| o.as_dict().is_ok_and(|x| x.has(b"Omitted")))
    );
    let pages = file.page_iter().collect::<Vec<_>>();
    let links = file
        .get_dictionary(pages[1])?
        .get_deref(b"Annots", &file)?
        .as_array()?;
    let dest = file
        .dereference(&links[0])?
        .1
        .as_dict()?
        .get(b"Dest")?
        .as_array()?;
    assert_eq!(dest[0].as_reference()?, pages[2]);
    Ok(())
}

#[test]
fn partial_copies_retarget_local_links_without_importing_omitted_pages() -> Result<()> {
    use lopdf::{Document, Object, dictionary};
    use qingban_engine::pdf_edit::LinkTarget;
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    let mut src = Document::load_mem(Kind::Pdf.example().1)?;
    let ids = src.page_iter().collect::<Vec<_>>();
    let direct = src.add_object(dictionary! {
        "Type"=>"Annot", "Subtype"=>"Link", "Rect"=>vec![1.into(),1.into(),50.into(),16.into()],
        "Dest"=>vec![Object::Reference(ids[2]), Object::Name(b"Fit".to_vec())], "P"=>ids[1]
    });
    src.catalog_mut()?.set("Dests", dictionary! {
        "end"=>vec![Object::Reference(ids[2]), Object::Name(b"XYZ".to_vec()), 4.into(), 86.into(), Object::Null]
    });
    let named = src.add_object(dictionary! {
        "Type"=>"Annot", "Subtype"=>"Link", "Rect"=>vec![70.into(),1.into(),120.into(),16.into()],
        "A"=>dictionary! {"S"=>"GoTo", "D"=>Object::Name(b"end".to_vec())}
    });
    let web = src.add_object(dictionary! {
        "Type"=>"Annot", "Subtype"=>"Link", "Rect"=>vec![140.into(),1.into(),200.into(),16.into()],
        "A"=>dictionary! {"S"=>"URI", "URI"=>Object::string_literal("https://example.org/notes")}
    });
    src.get_dictionary_mut(ids[1])?.set(
        "Annots",
        [direct, named, web].map(Object::Reference).to_vec(),
    );
    src.get_dictionary_mut(ids[2])?
        .set("Omitted", Object::string_literal("private-page-payload"));
    let mut data = vec![];
    src.save_to(&mut data)?;
    let original = Pdf::read(&data)?;
    let dir = tempfile::tempdir()?;
    let extract = |indices: &[usize]| -> Result<Vec<u8>> {
        let output = original
            .extract_source(indices)?
            .stage_pdf(&dir.path().join("copy.pdf"))?;
        Ok(std::fs::read(output.path())?)
    };
    let mut deleted = original.clone();
    deleted.pages.remove(0);
    assert!(deleted.needs_copy());
    for bytes in [extract(&[1, 2])?, deleted.bytes()?] {
        let reopened = Pdf::read(&bytes)?;
        let links = reopened.page_links(0);
        assert_eq!(links.len(), 3, "{links:?}");
        assert_eq!(
            links
                .iter()
                .filter(|(_, v)| matches!(v, LinkTarget::Page(1, _)))
                .count(),
            2
        );
        assert!(
            links
                .iter()
                .any(|(_, v)| matches!(v, LinkTarget::Page(1, Some([4., 86.]))))
        );
    }
    let split = original
        .search_source()?
        .stage_split(
            dir.path(),
            &[1, 2, 3],
            &AtomicBool::new(false),
            &AtomicUsize::new(0),
        )?
        .publish("pages.pdf")?;
    for bytes in [extract(&[1])?, std::fs::read(split.join("002.pdf"))?] {
        let single = Pdf::read(&bytes)?;
        assert_eq!(single.pages.len(), 1);
        assert!(
            matches!(single.page_links(0).as_slice(), [(_, LinkTarget::Web(url))] if url == "https://example.org/notes")
        );
        let output = Document::load_mem(&bytes)?;
        assert!(
            !output
                .objects
                .values()
                .any(|o| o.as_dict().is_ok_and(|d| d.has(b"Omitted")))
        );
    }
    assert_eq!(original.bytes()?, data);
    Ok(())
}

#[test]
fn reordered_pages_keep_document_graph_and_original_destinations() -> Result<()> {
    use lopdf::{Document, Object, Stream, dictionary};
    let mut src = Document::load_mem(Kind::Pdf.example().1)?;
    let ids = src.page_iter().collect::<Vec<_>>();
    let root = src.catalog()?.get(b"Pages")?.as_reference()?;
    let nested = src.add_object(dictionary! {
        "Type"=>"Pages", "Parent"=>root, "Count"=>1,
        "Kids"=>vec![Object::Reference(ids[0])], "Rotate"=>90
    });
    let first = src.get_dictionary_mut(ids[0])?;
    first.set("Parent", nested);
    first.remove(b"Rotate");
    let mut kids = ids
        .iter()
        .copied()
        .map(Object::Reference)
        .collect::<Vec<_>>();
    kids[0] = Object::Reference(nested);
    src.get_dictionary_mut(root)?.set("Kids", kids);
    let outlines = src.new_object_id();
    let dest = vec![Object::Reference(ids[0]), Object::Name(b"Fit".to_vec())];
    let mark = src.add_object(dictionary! {
        "Title"=>Object::string_literal("Review intro"), "Parent"=>outlines, "Dest"=>dest.clone()
    });
    src.set_object(
        outlines,
        dictionary! {"Type"=>"Outlines","First"=>mark,"Last"=>mark,"Count"=>1},
    );
    let link = src.add_object(dictionary! {
        "Type"=>"Annot", "Subtype"=>"Link", "Rect"=>vec![1.into(),1.into(),50.into(),16.into()],
        "Dest"=>dest, "P"=>ids[1]
    });
    let mut annots = vec![Object::Reference(link)];
    for (x, url) in [
        (80, "https://example.org/notes"),
        (180, "file:///private/hidden"),
    ] {
        let a=src.add_object(dictionary! {
            "Type"=>"Annot", "Subtype"=>"Link", "Rect"=>vec![x.into(),1.into(),(x+50).into(),16.into()],
            "A"=>dictionary! {"S"=>"URI","URI"=>Object::string_literal(url)}, "P"=>ids[1]
        });
        annots.push(Object::Reference(a));
    }
    src.get_dictionary_mut(ids[1])?.set("Annots", annots);
    let attachment = src.add_object(Stream::new(
        dictionary! {"Type"=>"EmbeddedFile"},
        b"sample contents".to_vec(),
    ));
    let name = Object::string_literal("sample.txt");
    let file = src.add_object(
        dictionary! {"Type"=>"Filespec","F"=>name.clone(),"EF"=>dictionary!{"F"=>attachment}},
    );
    let files = src.add_object(dictionary! {"Names"=>vec![name,Object::Reference(file)]});
    src.catalog_mut()?
        .set("Names", dictionary! {"EmbeddedFiles"=>files});
    src.catalog_mut()?.set("Outlines", outlines);
    let info = src.add_object(dictionary! {"Author"=>Object::string_literal("Review team")});
    src.trailer.set("Info", info);
    let mut bytes = vec![];
    src.save_to(&mut bytes)?;
    let mut pdf = Pdf::read(&bytes)?;
    let title = pdf.pages[0].text().to_owned();
    let size = pdf.pages[0].size();
    pdf.pages.swap(0, 1);
    let stop = std::sync::atomic::AtomicBool::new(false);
    let marks = pdf.search_source()?.outline(&stop)?;
    assert_eq!(marks.bookmarks[0].title, "Review intro");
    assert_eq!(marks.bookmarks[0].page, Some(1));
    pdf.pages[0].rotate();
    use qingban_engine::pdf_edit::LinkTarget;
    let links = pdf.page_links(0);
    assert_eq!(links.len(), 2, "{links:?}");
    assert!(
        links.iter().any(
            |(_, dest)| matches!(dest,LinkTarget::Web(url) if url=="https://example.org/notes")
        )
    );
    assert!(
        links
            .iter()
            .any(|(r, dest)| matches!(dest, LinkTarget::Page(1, _)) && r[3] > r[2])
    );
    assert!(pdf.complete_source());
    let saved = pdf.bytes()?;
    let reopened = Pdf::read(&saved)?;
    assert_eq!(
        reopened.search_source()?.outline(&stop)?.bookmarks[0].page,
        Some(1)
    );
    assert_eq!(reopened.pages[1].text(), title);
    assert_eq!(reopened.page_links(0), links);
    assert_eq!(reopened.pages[1].size(), size);
    let doc = Document::load_mem(&saved)?;
    let page = doc.page_iter().nth(1).unwrap();
    assert_eq!(page, ids[0]);
    for id in [link, mark] {
        assert_eq!(
            doc.get_dictionary(id)?.get(b"Dest")?.as_array()?[0].as_reference()?,
            page
        );
    }
    assert_eq!(doc.catalog()?.get(b"Outlines")?.as_reference()?, outlines);
    assert_eq!(
        doc.catalog()?
            .get(b"Names")?
            .as_dict()?
            .get(b"EmbeddedFiles")?
            .as_reference()?,
        files
    );
    assert_eq!(
        doc.get_object(attachment)?.as_stream()?.content,
        b"sample contents"
    );
    assert_eq!(doc.trailer.get(b"Info")?.as_reference()?, info);
    assert_eq!(
        doc.get_dictionary(info)?.get(b"Author")?.as_str()?,
        b"Review team"
    );
    // FreeText requires a full PDFKit export. Its generated catalog has
    // historically omitted the entire attachment name tree.
    for reorder in [false, true] {
        let mut annotated = Pdf::read(&bytes)?;
        annotated.pages[0].notes.push(Note {
            x: 0.1,
            y: 0.5,
            size: 12.,
            inline: true,
            text: "new comment".into(),
        });
        if reorder {
            annotated.pages.swap(0, 1);
        }
        let saved = annotated.bytes()?;
        let reopened = Pdf::read(&saved)?;
        let page = usize::from(reorder);
        assert!(
            reopened.pages[page]
                .existing_notes()
                .iter()
                .any(|n| n == "new comment")
        );
        assert_eq!(
            reopened.search_source()?.outline(&stop)?.bookmarks[0].page,
            Some(page)
        );
        assert!(
            reopened
                .page_links(1 - page)
                .iter()
                .any(|(_, dest)| { matches!(dest, LinkTarget::Page(idx, _) if *idx == page) })
        );
        let output = Document::load_mem(&saved)?;
        let names = output.catalog()?.get_deref(b"Names", &output)?.as_dict()?;
        assert_eq!(names.get(b"EmbeddedFiles")?.as_reference()?, files);
        assert_eq!(
            output
                .get_object(attachment)?
                .as_stream()?
                .get_plain_content()?,
            b"sample contents"
        );
        assert_eq!(output.trailer.get(b"Info")?.as_reference()?, info);
    }
    use qingban_engine::pdf_edit::BookmarkChange;
    let show = |d: &Pdf| d.search_source()?.outline(&stop);
    let mut edited = pdf.clone();
    let first = show(&edited)?.bookmarks[0].clone();
    let rename = edited
        .bookmark_input(BookmarkChange::Rename {
            bookmark: first.clone(),
            title: "第一章".to_owned(),
        })?
        .prepare()?;
    edited
        .bookmark_input(BookmarkChange::Add {
            title: "第二章".into(),
            page: 0,
            parent: None,
            point: None,
        })?
        .prepare()?
        .apply(&mut edited)?;
    let prior = edited.bytes()?;
    assert!(rename.apply(&mut edited).is_err());
    assert_eq!(show(&edited)?.bookmarks.len(), 2);
    edited
        .bookmark_input(BookmarkChange::Add {
            title: "第一节".into(),
            page: 1,
            parent: Some(first.clone()),
            point: Some([36., 91.]),
        })?
        .prepare()?
        .apply(&mut edited)?;
    let nested = show(&Pdf::read(&edited.bytes()?)?)?;
    let child = &nested.bookmarks[1];
    assert_eq!(
        (child.title.as_str(), child.level, child.page),
        ("第一节", 2, Some(1))
    );
    let [x, y] = edited.pages[1]
        .destination_point(child.point.unwrap())
        .unwrap();
    assert!((x - 36.).abs() < 1. && (y - 91.).abs() < 1.);
    assert!(
        edited
            .bookmark_input(BookmarkChange::Remove(first.clone()))?
            .prepare()
            .is_err()
    );
    edited
        .bookmark_input(BookmarkChange::Remove(child.clone()))?
        .prepare()?
        .apply(&mut edited)?;
    edited
        .bookmark_input(BookmarkChange::Rename {
            bookmark: first,
            title: "第一章".into(),
        })?
        .prepare()?
        .apply(&mut edited)?;
    let last = show(&edited)?.bookmarks[1].clone();
    edited
        .bookmark_input(BookmarkChange::Retarget {
            bookmark: last,
            page: 1,
        })?
        .prepare()?
        .apply(&mut edited)?;
    let after = show(&edited)?;
    assert_eq!(after.bookmarks[1].page, Some(1));
    edited
        .bookmark_input(BookmarkChange::Remove(after.bookmarks[1].clone()))?
        .prepare()?
        .apply(&mut edited)?;
    let bytes = edited.bytes()?;
    assert!(bytes != prior);
    let reopened = Pdf::read(&bytes)?;
    let outline = show(&reopened)?;
    assert_eq!(outline.bookmarks.len(), 1);
    assert_eq!(outline.bookmarks[0].title, "第一章");
    assert_eq!(outline.bookmarks[0].page, Some(1));
    assert_eq!(reopened.page_links(0), links);
    assert_eq!(reopened.pages[1].text(), title);
    let doc = Document::load_mem(&bytes)?;
    assert_eq!(
        doc.get_object(attachment)?.as_stream()?.content,
        b"sample contents"
    );
    pdf.pages[1] = pdf.pages[0].clone();
    assert!(!pdf.complete_source());
    assert!(
        pdf.bookmark_input(BookmarkChange::Add {
            title: "不能改变原件".into(),
            page: 0,
            parent: None,
            point: None,
        })
        .is_err()
    );
    Ok(())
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
    assert_eq!(found.hits[1].context().unwrap().1, "CAT");
    let mut checked = doc.clone();
    let mut mask = found.hits.iter().map(|_| false).collect::<Vec<_>>();
    assert!(checked.replace_text(&found, Checked(&mask), "DOG").is_err());
    mask[1] = true;
    mask[5] = true;
    let readonly = found.hits.iter().position(|h| !h.editable()).unwrap();
    mask[readonly] = true;
    assert!(checked.replace_text(&found, Checked(&mask), "DOG").is_err());
    mask[readonly] = false;
    assert_eq!(
        checked
            .replace_text(&found, Checked(&mask), "DOG")?
            .replaced,
        2
    );
    let saved = Pdf::read(&checked.bytes()?)?;
    assert!(saved.pages[0].text().contains("Cat DOG cat"));
    assert!(saved.pages[1].text().contains("Cat CAT DOG"));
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
    assert_eq!(
        error
            .downcast_ref::<qingban_engine::pdf_edit::EditPage>()
            .unwrap()
            .0,
        1
    );
    let issue = error
        .downcast_ref::<qingban_engine::pdf_edit::LayoutIssue>()
        .unwrap();
    assert_eq!(Some(issue.source), found.hits[1].object());
    assert!(issue.conflict.is_some_and(|r| r[1] >= 362. && r[1] < 384.));
    assert!(doc.bytes()? == before);
    assert_eq!(doc.replace_text(&found, All, "")?.replaced, 2);
    let reopened = Pdf::read(&doc.bytes()?)?;
    assert_eq!(matches_in(&reopened, "room", true)?.editable_count(None), 0);
    assert!(reopened.pages[1].text().contains("keep"));
    Ok(())
}

#[test]
fn selected_text_markups_survive_rotation_save_and_removal() -> Result<()> {
    use qingban_engine::pdf_edit::TextMark;
    use unicode_segmentation::UnicodeSegmentation;
    let mut source = Pdf::read(Kind::Pdf.template())?;
    source.apply_item(0, None, Some(text("First line\n第二行ABC")))?;
    let base = source.bytes()?;
    for (turns, kind) in [
        (0, TextMark::Highlight),
        (1, TextMark::Underline),
        (2, TextMark::Strike),
        (3, TextMark::Highlight),
    ] {
        let mut pdf = Pdf::read(&base)?;
        for _ in 0..turns {
            pdf.pages[0].rotate();
        }
        let map = pdf.pages[0].selectable_text()?;
        let raw = map.text(map.all());
        let start = raw
            .graphemes(true)
            .position(|s| s == "s")
            .context("missing first line")?;
        let last = raw
            .graphemes(true)
            .position(|s| s == "行")
            .context("missing second line")?;
        let span = start..last + 1;
        let selected = map.text(span.clone());
        assert_eq!(selected.replace("\r\n", "\n"), "st line\n第二行");
        assert_eq!(map.rects(span.clone()).len(), 2);
        assert!(map.nearest([0., 0.], false).is_none());
        let point = |i| -> Result<[f32; 2]> {
            let rects = map.rects(i..i + 1);
            let &[x, y, w, h] = rects.first().context("missing character bounds")?;
            Ok([x + w * 0.5, y + h * 0.5])
        };
        let a = point(start)?;
        let b = point(last)?;
        assert_eq!(map.nearest(a, false), Some(start));
        assert_eq!(map.nearest(b, false), Some(last));
        assert_eq!(map.text(map.word_at(a).context("word")?), "First");
        assert_eq!(map.text(map.line(start)), "First line");
        assert_eq!(map.text(map.line(last)), "第二行ABC");
        assert_eq!(
            map.text(map.word_at(point(last + 3)?).context("last word")?),
            "ABC"
        );
        let before = pdf.pages[0].render(500)?.1;
        pdf.mark_text(0, &map, span.clone(), kind)?;
        assert!(pdf.mark_text(0, &map, span, kind).is_err());
        let saved = pdf.bytes()?;
        let doc = lopdf::Document::load_mem(&saved)?;
        let page = doc.get_dictionary(doc.page_iter().next().unwrap())?;
        let annots = doc.dereference(page.get(b"Annots")?)?.1.as_array()?;
        assert_eq!(annots.len(), 1);
        let markup = doc.dereference(&annots[0])?.1.as_dict()?;
        assert_eq!(markup.get(b"QuadPoints")?.as_array()?.len(), 16);
        let mut reopened = Pdf::read(&saved)?;
        assert_eq!(reopened.pages[0].text(), source.pages[0].text());
        assert!(
            reopened.pages[0].render(500)?.1 != before,
            "invisible mark at rotation {turns}"
        );
        assert!(reopened.pages[0].has_text_mark(a));
        assert!(reopened.pages[0].has_text_mark(b));
        reopened.remove_text_mark(0, b)?;
        assert!(!reopened.pages[0].has_text_mark(a));
        assert!(reopened.pages[0].render(500)?.1 == before);
    }
    Ok(())
}

#[test]
fn range_extract_verifies_marks_notes_and_preserves_original() -> Result<()> {
    use qingban_engine::pdf_edit::TextMark;
    let mut source = Pdf::read(Kind::Pdf.example().1)?;
    assert!(source.pages.len() >= 2);
    let map = source.pages[0].selectable_text()?;
    source.mark_text(0, &map, 0..4, TextMark::Highlight)?;
    source.pages[0].rotate();
    source.pages[0].notes.push(Note {
        x: 0.33,
        y: 0.6,
        text: "待复核".into(),
        inline: false,
        size: 12.,
    });
    let before = source.bytes()?;
    let assembled = Pdf {
        pages: vec![source.pages[0].clone()],
    };
    assert_eq!(
        Pdf::read(&assembled.bytes()?)?.pages[0].text(),
        source.pages[0].text()
    );
    assert_eq!(
        Pdf::read(&before)?.pages[0].text(),
        source.pages[0].text(),
        "save must preserve every character"
    );
    let dir = tempfile::tempdir()?;
    let target = dir.path().join("指定页.pdf");
    std::fs::write(&target, b"old destination")?;
    assert!(source.extract_source(&[]).is_err());
    assert!(source.extract_source(&[1, 1]).is_err());
    let file = source.extract_source(&[0])?.stage_pdf(&target)?;
    assert_eq!(std::fs::read(&target)?, b"old destination");
    let selected = Pdf::read(&std::fs::read(file.path())?)?;
    assert_eq!(selected.pages.len(), 1);
    assert_eq!(source.pages[0].size(), selected.pages[0].size());
    assert!(
        selected.pages[0]
            .existing_notes()
            .iter()
            .any(|s| s == "待复核")
    );
    assert!(!before.is_empty() && source.pages.len() >= 2);
    Ok(())
}

#[path = "../src/pdf_edit/forms/fixture.rs"]
mod form_fixture;

#[test]
fn pdf_image_export_renders_current_edits_and_checks_joined_output() -> Result<()> {
    use qingban_engine::pdf_edit::{ImageExport, PageTrim};
    use std::{
        fs,
        sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    };
    let mut source = Pdf::read(Kind::Pdf.example().1)?;
    source
        .page_trim_input()?
        .prepare(&[0], PageTrim::Margins([10., 20., 30., 40.]))?
        .apply(&mut source)?;
    source.apply_item(0, None, Some(text("转图片前尚未保存")))?;
    source.pages[2].rotate();
    source.pages[2].notes.push(Note {
        x: 0.3,
        y: 0.35,
        text: "保留批注".into(),
        inline: false,
        size: 12.,
    });
    let dir = tempfile::tempdir()?;
    let old = dir.path().join("原件-图片");
    fs::create_dir(&old)?;
    fs::write(old.join("001.png"), b"existing")?;
    let stop = AtomicBool::new(false);
    let count = AtomicUsize::new(0);
    let renderer = source.search_source()?.image_renderer(&stop)?;
    let mut plan = ImageExport {
        pages: vec![0, 2],
        joined: false,
        dpi: 72,
        jpeg: None,
        grayscale: false,
    };
    let stage = |p: &ImageExport| renderer.stage(dir.path(), p, &stop, &count);
    let first = stage(&plan)?.publish("原件.pdf")?;
    assert_eq!(fs::read(old.join("001.png"))?, b"existing");
    assert_eq!(count.load(Ordering::Relaxed), 2);
    assert_eq!(fs::read_dir(&first)?.count(), 2);
    let (mut width, mut height) = (0, 0);
    for (offset, &index) in plan.pages.iter().enumerate() {
        let page = &source.pages[index];
        let (size, rgba) = page.render(page.size()[0].round() as usize)?;
        let preview = renderer.preview(&plan, offset, &stop)?;
        assert_eq!(preview.output_size, size);
        assert_eq!(preview.tiles.len(), 1);
        let file = first.join(format!("{:03}.png", index + 1));
        let image = image::open(&file)?.into_rgb8();
        assert_eq!(image.dimensions(), (size[0] as u32, size[1] as u32));
        assert!(
            image
                .pixels()
                .zip(rgba.chunks_exact(4))
                .all(|(pixel, src)| pixel.0 == src[..3])
        );
        width = width.max(size[0]);
        height += size[1];
    }
    plan.joined = true;
    plan.grayscale = true;
    plan.jpeg = Some(85);
    let joined = renderer.preview(&plan, 0, &stop)?;
    assert_eq!(joined.tiles.len(), 2);
    assert_eq!(joined.output_size, [width, height]);
    assert!(
        joined
            .tiles
            .iter()
            .all(|t| t.rgba.chunks_exact(4).all(|p| p[0] == p[1] && p[0] == p[2]))
    );
    let last = stage(&plan)?.publish("原件.pdf")?;
    let image = image::open(last.join("长图.jpg"))?;
    assert_eq!(
        (image.width(), image.height()),
        (width as u32, height as u32)
    );
    assert_eq!(image.color(), image::ColorType::L8);
    stop.store(true, Ordering::Relaxed);
    assert!(stage(&plan).is_err());
    stop.store(false, Ordering::Relaxed);
    plan.pages = vec![1, 1];
    assert!(stage(&plan).is_err());
    assert_eq!(fs::read_dir(dir.path())?.count(), 3);
    // Oversized long images are rejected before rasterization, even in preview.
    source.pages.resize(64, source.pages[0].clone());
    plan.pages = (0..64).collect();
    plan.dpi = 300;
    let error = source
        .search_source()?
        .image_renderer(&stop)?
        .preview(&plan, 0, &stop);
    assert!(
        error
            .err()
            .context("unexpected large strip")?
            .to_string()
            .contains("长图过大")
    );
    Ok(())
}

#[test]
fn split_pdf_is_verified_and_never_replaces_an_existing_directory() -> Result<()> {
    use std::{
        fs,
        sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    };
    let mut source = Pdf::read(Kind::Pdf.example().1)?;
    assert_eq!(source.pages.len(), 3);
    source.pages[0].rotate();
    source.pages[2].notes.push(Note {
        x: 0.3,
        y: 0.35,
        text: "保留末页批注".into(),
        inline: false,
        size: 12.,
    });
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let old = root.join("文档-拆分");
    fs::create_dir(&old)?;
    fs::write(old.join("001.pdf"), b"existing")?;
    let stop = AtomicBool::new(true);
    let count = AtomicUsize::new(0);
    let stage = |ends: &[usize]| {
        source
            .search_source()?
            .stage_split(root, ends, &stop, &count)
    };
    assert!(stage(&[1, 3]).is_err());
    stop.store(false, Ordering::Relaxed);
    assert!(stage(&[1, 1, 3]).is_err());
    assert!(stage(&[1, 2]).is_err());
    let mut form = Pdf::read(&form_fixture::bytes())?;
    form.pages.push(form.pages[0].clone());
    let form_end = form.pages.len();
    assert!(
        form.search_source()?
            .stage_split(root, &[1, form_end], &stop, &count)
            .is_err()
    );
    // The first part has already been staged when the next page reveals
    // a reference to an omitted page. No partial exports may survive.
    let mut linked = lopdf::Document::load_mem(Kind::Pdf.example().1)?;
    let ids: Vec<_> = linked.page_iter().collect();
    linked
        .get_dictionary_mut(ids[1])?
        .set("PreviousPage", ids[0]);
    let mut data = vec![];
    linked.save_to(&mut data)?;
    let blocked = Pdf::read(&data)?
        .search_source()?
        .stage_split(root, &[1, 3], &stop, &count);
    assert!(blocked.is_err());
    assert_eq!(count.load(Ordering::Relaxed), 1);
    assert_eq!(fs::read_dir(root)?.count(), 1, "partial output leaked");
    drop(stage(&[1, 3])?);
    assert_eq!(count.load(Ordering::Relaxed), 2);
    assert_eq!(fs::read_dir(root)?.count(), 1, "cancelled output leaked");
    let dest = stage(&[1, 3])?.publish("文档.pdf")?;
    assert_eq!(dest, root.join("文档-拆分 (2)"));
    assert_eq!(fs::read(old.join("001.pdf"))?, b"existing");
    assert_eq!(fs::read_dir(root)?.count(), 2);
    assert_eq!(fs::read_dir(&dest)?.count(), 2);
    let first = Pdf::read(&fs::read(dest.join("001.pdf"))?)?;
    let tail = Pdf::read(&fs::read(dest.join("002-003.pdf"))?)?;
    assert_eq!(first.pages.len(), 1);
    assert_eq!(tail.pages.len(), 2);
    assert_eq!(first.pages[0].size(), source.pages[0].size());
    assert_eq!(tail.pages[0].text(), source.pages[1].text());
    assert!(
        tail.pages[1]
            .existing_notes()
            .iter()
            .any(|s| s == "保留末页批注")
    );
    Ok(())
}

#[test]
fn acroform_preserves_interactive_widgets_and_rejects_active_forms() -> Result<()> {
    use lopdf::{Document, Object, dictionary};
    use qingban_engine::pdf_edit::FormValue::{Selected, Text};
    let bytes = form_fixture::bytes();
    let mut pdf = Pdf::read(&bytes)?;
    assert!(pdf.merge_input().is_err());
    assert!(qingban_engine::pdf_edit::MergeDocument::read(bytes.clone()).is_err());
    let form = pdf.form_input()?.read()?;
    assert!(pdf.has_form_hint());
    let before = pdf.pages[0].render(400)?.1;
    assert_eq!(form.widgets().len(), 6);
    assert_eq!(form.skipped(), 2);
    let values = vec![
        Text("林静 Alice".into()),
        Selected(Some(0)),
        Selected(Some(1)),
        Selected(Some(1)),
        Text("第一行\n第二行".into()),
    ];
    let mut invalid = values.clone();
    invalid[0] = Text("A".repeat(45));
    assert!(form.prepare(&invalid).is_err());
    assert_eq!(pdf.bytes()?, bytes);
    let first = form.prepare(&values)?;
    let stale = form.prepare(&values)?;
    first.apply(&mut pdf)?;
    assert!(stale.apply(&mut pdf).is_err());
    let written = pdf.bytes()?;
    let mut second = Pdf::read(&written)?;
    let after = second.pages[0].render(400)?.1;
    for (name, x, y, w, h) in [
        ("text", 48, 68, 270, 32),
        ("check", 48, 130, 20, 20),
        ("radio", 110, 180, 20, 20),
    ] {
        assert!(
            (y..y + h).any(|row| {
                let start = (row * 400 + x) * 4;
                let end = start + w * 4;
                before[start..end] != after[start..end]
            }),
            "missing visible {name} appearance"
        );
    }
    let reopened = second.form_input()?.read()?;
    assert_eq!(
        reopened
            .fields()
            .iter()
            .map(|f| f.value.clone())
            .collect::<Vec<_>>(),
        values
    );
    let parsed = Document::load_mem(&written)?;
    let old = Document::load_mem(&bytes)?;
    assert_eq!(
        parsed.get_page_content((3, 0)),
        old.get_page_content((3, 0))
    );
    for i in [12, 18] {
        assert_eq!(parsed.get_dictionary((i, 0))?, old.get_dictionary((i, 0))?);
    }
    let name = parsed.get_dictionary((6, 0))?;
    let ap = name
        .get_deref(b"AP", &parsed)?
        .as_dict()?
        .get_deref(b"N", &parsed)?
        .as_stream()?;
    assert!(ap.dict.get(b"Resources")?.as_dict()?.has(b"Font"));
    for (id, key, want) in [(7, b"V", b"Confirmed".as_slice()), (8, b"V", b"B")] {
        assert_eq!(parsed.get_dictionary((id, 0))?.get(key)?.as_name()?, want);
    }
    assert_eq!(
        parsed.get_dictionary((9, 0))?.get(b"AS")?.as_name()?,
        b"Off"
    );
    assert_eq!(parsed.get_dictionary((10, 0))?.get(b"AS")?.as_name()?, b"B");
    assert_eq!(parsed.get_dictionary((11, 0))?.get(b"V")?.as_str()?, b"SH");
    let mut changed = values;
    changed[0] = Text("填表后再编辑".into());
    changed[1] = Selected(None);
    reopened.prepare(&changed)?.apply(&mut second)?;
    assert_eq!(second.form_input()?.read()?.fields()[0].value, changed[0]);
    for inline in [None, Some(false), Some(true)] {
        let mut rotated = second.clone();
        rotated.pages[0].rotate();
        if let Some(inline) = inline {
            rotated.pages[0].notes.push(Note {
                x: 0.9,
                y: 0.8,
                text: "复核".into(),
                inline,
                size: 10.,
            });
        }
        let reopened = Pdf::read(&rotated.bytes()?)?;
        let fields = reopened.form_input()?.read()?;
        assert_eq!(
            fields.skipped(),
            2,
            "incompatible field change after notes {inline:?}"
        );
        assert_eq!(
            fields
                .fields()
                .iter()
                .map(|f| f.value.clone())
                .collect::<Vec<_>>(),
            changed,
            "lost values after notes {inline:?}"
        );
        assert_eq!(fields.widgets(), rotated.form_input()?.read()?.widgets());
        if inline.is_some() {
            assert!(
                reopened.pages[0]
                    .existing_notes()
                    .iter()
                    .any(|s| s == "复核")
            );
        }
    }
    for unsafe_key in ["XFA", "AA", "OpenAction"] {
        let mut source = Document::load_mem(&bytes)?;
        if unsafe_key == "AA" {
            source.get_dictionary_mut((6, 0))?.set(
                "AA",
                dictionary! {"K"=>dictionary!{"S"=>"JavaScript","JS"=>Object::string_literal("")}},
            );
        } else if unsafe_key == "OpenAction" {
            source.get_dictionary_mut((1, 0))?.set(
                "OpenAction",
                dictionary! {"S"=>"JavaScript","JS"=>Object::string_literal("")},
            );
        } else {
            source
                .get_dictionary_mut((5, 0))?
                .set("XFA", Object::string_literal("<xfa/>"));
        }
        let mut raw = vec![];
        source.save_to(&mut raw)?;
        let restricted = Pdf::read(&raw)?;
        assert!(restricted.form_input()?.read().is_err());
        assert_eq!(restricted.bytes()?, raw);
    }
    Ok(())
}

#[test]
fn page_decorations_share_fonts_keep_fields_and_reopen_in_place() -> Result<()> {
    use qingban_engine::pdf_edit::{DecorationKind, FormValue, PageDecoration};
    let original = form_fixture::bytes();
    let mut pdf = Pdf::read(&original)?;
    pdf.pages[0].rotate();
    let fields = pdf.form_input()?.read()?;
    let before = pdf.pages[0].render(410)?;
    let page2 = pdf.pages[1].render(410)?;
    let mut mark = PageDecoration::new(DecorationKind::Watermark);
    let source = pdf.decoration_input()?;
    let expected = source.preview(0, &mark, 410)?;
    assert!(before.1 != expected.1, "watermark invisible");
    let first = source.prepare(&[0], &mark)?;
    assert!(source.prepare(&[0, 2], &mark).is_err());
    let stale = source.prepare(&[0], &mark)?;
    first.apply(&mut pdf)?;
    assert!(stale.apply(&mut pdf).is_err());
    assert!(pdf.pages[0].render(410)? == expected);
    assert!(pdf.pages[1].render(410)? == page2);
    mark.text = "复核稿".into();
    mark.angle = -30;
    pdf.decoration_input()?
        .prepare(&[0], &mark)?
        .apply(&mut pdf)?;
    assert!(pdf.pages[0].render(410)? != expected);
    let mut pdf = Pdf::read(&pdf.bytes()?)?;
    mark.remove = true;
    pdf.decoration_input()?
        .prepare(&[0, 1], &mark)?
        .apply(&mut pdf)?;
    assert!(
        pdf.pages[0].render(410)? == before,
        "old watermark pixels remain"
    );
    assert!(pdf.decoration_input()?.prepare(&[0], &mark).is_err());
    let foot = PageDecoration::new(DecorationKind::Footer);
    pdf.decoration_input()?
        .prepare(&[0, 1], &foot)?
        .apply(&mut pdf)?;
    let mut head = PageDecoration::new(DecorationKind::Header);
    head.text = "申请资料".into();
    pdf.decoration_input()?
        .prepare(&[0], &head)?
        .apply(&mut pdf)?;
    let mut saved = Pdf::read(&pdf.bytes()?)?;
    let reopened = saved.form_input()?.read()?;
    assert_eq!(fields.widgets(), reopened.widgets());
    assert_eq!(fields.fields(), reopened.fields());
    let mut values: Vec<_> = reopened.fields().iter().map(|f| f.value.clone()).collect();
    values[0] = FormValue::Text("王玲".into());
    reopened.prepare(&values)?.apply(&mut saved)?;
    let saved = Pdf::read(&saved.bytes()?)?;
    assert_eq!(saved.form_input()?.read()?.fields()[0].value, values[0]);
    for (i, page) in saved.pages.iter().enumerate() {
        let text = page.text().split_whitespace().collect::<String>();
        assert!(
            text.contains(&format!("第{}页/共2页", i + 1)),
            "page number {i}: {text}"
        );
        assert_eq!(text.contains("申请资料"), i == 0);
    }
    Ok(())
}

#[test]
fn crop_one_embedded_occurrence_respects_page_rotation_and_alpha() -> Result<()> {
    use image::{ImageFormat, Rgba, RgbaImage, imageops};
    use qingban_engine::{Picture, export};
    let source = RgbaImage::from_fn(120, 80, |x, y| {
        Rgba([
            (x * 2) as u8,
            (y * 3) as u8,
            31,
            if y < 42 { 128 } else { 255 },
        ])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    source.write_to(&mut out, ImageFormat::Png)?;
    let encoded = out.into_inner();
    let pic = Picture::from_bytes(encoded.clone())?;
    let bytes = export::images(&[pic.clone(), pic])?;
    let mut d = Pdf::read(&bytes)?;
    let id = d
        .items(0)?
        .iter()
        .find(|i| matches!(i.id, Id::OriginalImage(_)))
        .context("missing image")?
        .id;
    let added = d
        .apply_item(
            0,
            None,
            Some(Item {
                id: Id::New,
                rect: [50., 52., 180., 120.],
                content: Content::Image(encoded.into()),
                size: 1.,
                color: 0,
                style: Default::default(),
            }),
        )?
        .unwrap();
    for target in [id, added] {
        for turns in 0..4 {
            let mut pdf = d.clone();
            for _ in 0..turns {
                pdf.pages[0].rotate();
            }
            let before = pdf.pages[1].render(250)?;
            let prepared = pdf.crop_input(0, target)?.load()?;
            let preview = prepared.thumbnail();
            let transformed = match turns {
                0 => preview,
                1 => imageops::rotate90(&preview),
                2 => imageops::rotate180(&preview),
                _ => imageops::rotate270(&preview),
            };
            let expected = imageops::crop_imm(&transformed, 9, 7, 53, 47).to_image();
            let crop = prepared.prepare(turns, [9, 7, 62, 54])?;
            assert_eq!(crop.apply(&mut pdf)?, target);
            let opened = Pdf::read(&pdf.bytes()?)?;
            let after = opened.crop_input(0, target)?.load()?.thumbnail();
            assert!(
                after == expected,
                "cropped pixels differ, {target:?}, {turns}"
            );
            assert!(before == opened.pages[1].render(250)?);
        }
    }
    Ok(())
}
