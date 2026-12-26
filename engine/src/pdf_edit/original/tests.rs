use super::*;
use lopdf::{Stream, dictionary};

fn run<'a>(items: &'a [Item], text: &str) -> &'a Item {
    items
        .iter()
        .find(|item| matches!(&item.content,Content::Text(t) if t==text))
        .unwrap_or_else(|| panic!("missing {text:?} in {items:?}"))
}
fn with(item: &Item, text: &str) -> Item {
    Item {
        content: Content::Text(text.into()),
        ..item.clone()
    }
}

#[test]
fn original_chinese_title_replaces_glyphs_and_keeps_other_pages() -> Result<()> {
    let mut doc = Document::load_mem(crate::Kind::Pdf.example().1)?;
    let pages = doc.get_pages();
    let page = pages[&1];
    let space = Space::read(&doc, page, 0)?;
    let other = doc.get_page_content(pages[&2]);
    let items = scan(&doc, page, space)?;
    let title = run(&items, "徒步手册");
    assert_eq!(title.color, 0xffffff);
    assert_eq!(title.size, 68.);
    assert_eq!(title.rect[0], 44.);
    assert_eq!(title.rect[2], 272.);
    assert!(
        items
            .iter()
            .any(|item| matches!(&item.content,Content::Text(t) if t.starts_with("Q I N")))
    );
    assert!(change(
        &mut doc,
        page,
        space,
        title,
        Some(&with(title, "徒步指南"))
    )?);
    doc.prune_objects();
    let mut bytes = vec![];
    doc.save_to(&mut bytes)?;
    let doc = Document::load_mem(&bytes)?;
    let found = scan(&doc, page, space)?;
    assert_eq!(run(&found, "徒步指南"), &with(title, "徒步指南"));
    let actual = doc.extract_text(&[1])?;
    assert!(actual.contains("徒步指南") && !actual.contains("徒步手册"));
    assert_eq!(other, doc.get_page_content(pages[&2]));
    Ok(())
}

fn fixture(doc: &mut Document, font: ObjectId, body: &[u8]) -> (ObjectId, ObjectId) {
    let res = doc.add_object(dictionary! {
        "Font"=>dictionary!{"F"=>font},
        "ExtGState"=>dictionary!{"Hidden"=>dictionary!{"ca"=>0}},
        "Properties"=>dictionary!{"Spoken"=>dictionary!{"ActualText"=>Object::string_literal("alias")}},
    });
    let parent=doc.add_object(dictionary!{"Type"=>"Pages", "Resources"=>res, "Rotate"=>90, "MediaBox"=>vec![0.into(),0.into(),600.into(),800.into()], "CropBox"=>vec![20.into(),30.into(),570.into(),790.into()]});
    let prefix = doc.add_object(Stream::new(
        dictionary! {},
        b"q 2 0 0 2 30 40 cm BT /F 10 Tf 12 TL\n".to_vec(),
    ));
    let text = doc.add_object(Stream::new(dictionary! {}, body.to_vec()));
    let list = doc.add_object(Object::Array(vec![prefix.into(), text.into()]));
    let page = dictionary! {"Type"=>"Page", "Parent"=>parent, "Contents"=>list};
    (doc.add_object(page.clone()), doc.add_object(page))
}

#[test]
fn shared_tj_compensates_advances_and_preserves_surrounding_bytes() -> Result<()> {
    let mut doc = Document::new();
    let font=doc.add_object(dictionary!{"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding"});
    let (a, b) = fixture(
        &mut doc,
        font,
        br#"12 130 Td 0.1 Tc 0.2 Tw 80 Tz % (untouched) Tj
        [(a) -35 <6263>]TJ(follow) Tj T* (new line) Tj ET
        q /Hidden gs BT /F 10 Tf 12 50 Td (invisible) Tj ET Q
        /Span /Spoken BDC BT /F 10 Tf 12 60 Td (tagged) Tj ET EMC Q"#,
    );
    let original = doc.get_page_content(b);
    let space = Space::read(&doc, a, 0)?;
    let items = scan(&doc, a, space)?;
    let first = run(&items, "abc");
    assert_eq!(space.rotation, 90);
    assert!((first.rect[1] - 34.).abs() < 0.01);
    assert!((first.rect[0] - 265.86).abs() < 0.01);
    let second = run(&items, "follow");
    let third = run(&items, "new line");
    assert!((third.rect[0] - first.rect[0] + 24.).abs() < 0.01);
    assert!(change(&mut doc, a, space, first, Some(&with(first, "X")))?);
    assert_eq!(doc.get_page_content(b), original);
    let result = scan(&doc, a, space)?;
    assert_eq!(second, run(&result, "follow"));
    assert_eq!(third, run(&result, "new line"));
    let once = doc.get_page_content(a);
    assert!(std::str::from_utf8(&once)?.contains("% (untouched) Tj"));
    assert!(change(&mut doc, a, space, first, None).is_err());
    assert_eq!(doc.get_page_content(a), once);
    assert!(change(&mut doc, a, space, run(&result, "X"), None)?);
    let result = scan(&doc, a, space)?;
    assert_eq!(second, run(&result, "follow"));
    assert_eq!(third, run(&result, "new line"));
    assert_eq!(result.len(), 2);
    assert_eq!(doc.get_page_content(b), original);
    Ok(())
}

#[test]
fn subset_identity_font_roundtrips_known_codes_and_removes_before_fallback() -> Result<()> {
    let mut doc = Document::new();
    let cmap = doc.add_object(Stream::new(
        dictionary! {},
        br#"/CIDInit /ProcSet findresource begin
12 dict begin
begincmap
/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def
/CMapName /Test def
/CMapType 2 def
1 begincodespacerange
<0000> <FFFF>
endcodespacerange
2 beginbfchar
<0001> <7532>
<0002> <4E59>
endbfchar
endcmap
CMapName currentdict /CMap defineresource pop
end
end"#
            .to_vec(),
    ));
    let desc=doc.add_object(dictionary!{"Type"=>"Font","Subtype"=>"CIDFontType2","W"=>vec![1.into(),2.into(),800.into()]});
    let font=doc.add_object(dictionary!{"Type"=>"Font","Subtype"=>"Type0","Encoding"=>"Identity-H","BaseFont"=>"ABCXYZ+Test","DescendantFonts"=>vec![desc.into()],"ToUnicode"=>cmap});
    let (a, _) = fixture(&mut doc, font, b"1 0 0 1 25 50 Tm <00010002> Tj ET Q");
    let space = Space::read(&doc, a, 3)?;
    let items = scan(&doc, a, space)?;
    let title = run(&items, "甲乙");
    assert_eq!(title.rect[2], 32.);
    let changed = with(title, "乙甲");
    assert!(change(&mut doc, a, space, title, Some(&changed))?);
    assert_eq!(run(&scan(&doc, a, space)?, "乙甲"), &changed);
    assert!(!change(
        &mut doc,
        a,
        space,
        &changed,
        Some(&with(title, "丙"))
    )?);
    assert!(scan(&doc, a, space)?.is_empty());
    Ok(())
}

#[test]
fn editing_both_sides_of_an_unmapped_glyph_preserves_its_code_and_following_positions() -> Result<()>
{
    let mut doc = Document::new();
    let cmap = doc.add_object(Stream::new(
        dictionary! {},
        b"/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Test def\n/CMapType 2 def\n1 begincodespacerange\n<00> <FF>\nendcodespacerange\n2 beginbfchar\n<41> <7532>\n<43> <4E59>\nendbfchar\nendcmap\nCMapName currentdict /CMap defineresource pop\nend\nend".to_vec(),
    ));
    let font = doc.add_object(dictionary!{
        "Type"=>"Font", "Subtype"=>"Type1", "BaseFont"=>"ABCDEF+Subset",
        "FirstChar"=>65, "LastChar"=>67, "Widths"=>vec![900.into(),500.into(),900.into()],
        "Encoding"=>dictionary!{"Differences"=>vec![65.into(),Object::Name(b"gid11".to_vec()),Object::Name(b"gid12".to_vec()),Object::Name(b"gid13".to_vec())]},
        "ToUnicode"=>cmap
    });
    let (a, b) = fixture(
        &mut doc,
        font,
        b"1 0 0 1 20 140 Tm [<4142> -30 <43>] TJ <42> Tj <4143> Tj ET Q",
    );
    let original = doc.get_page_content(b);
    let space = Space::read(&doc, a, 3)?;
    let before = scan(&doc, a, space)?;
    let first = run(&before, "甲");
    let second = run(&before, "乙");
    let tail = run(&before, "甲乙");
    let left = with(first, "乙");
    let right = with(second, "甲");
    let changes = HashMap::from([
        (first.id, (first, Some(&left))),
        (second.id, (second, Some(&right))),
    ]);
    assert!(change_many(&mut doc, a, space, &changes, &before)?.is_empty());
    let after = scan(&doc, a, space)?;
    assert_eq!(after, vec![left, right, tail.clone()]);
    let saved = doc.get_page_content(a);
    assert_eq!(std::str::from_utf8(&saved)?.matches("<42>").count(), 2);
    assert_eq!(doc.get_page_content(b), original);
    Ok(())
}

#[test]
fn adjacent_positioned_words_edit_as_one_without_joining_columns() -> Result<()> {
    let mut doc = Document::new();
    let font=doc.add_object(dictionary!{"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding"});
    let (a, _) = fixture(
        &mut doc,
        font,
        br#"1 0 0 1 20 150 Tm (Mon) Tj (day) Tj
        1 0 0 1 58.5 150 Tm (plan) Tj 1 0 0 1 172 150 Tm (Room B) Tj ET Q"#,
    );
    let space = Space::read(&doc, a, 3)?;
    let before = scan(&doc, a, space)?;
    let title = run(&before, "Monday plan");
    let room = run(&before, "Room B");
    assert_eq!(before.len(), 2);
    assert!(change(
        &mut doc,
        a,
        space,
        title,
        Some(&with(title, "Friday plan"))
    )?);
    let after = scan(&doc, a, space)?;
    assert_eq!(run(&after, "Room B"), room);
    assert_eq!(run(&after, "Friday plan").id, title.id);
    Ok(())
}
