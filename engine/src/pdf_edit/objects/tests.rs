use super::*;
use crate::pdf_edit::TextAlign;
use crate::{Kind as FileKind, native::Pdf};
use image::ImageEncoder;

fn save(doc: &mut Document) -> Result<Vec<u8>> {
    doc.prune_objects();
    let mut data = Vec::new();
    doc.save_to(&mut data)?;
    Ok(data)
}

#[test]
fn standard_pdf_objects_are_visible_searchable_and_remain_editable() -> Result<()> {
    let mut doc = Document::load_mem(FileKind::Pdf.template())?;
    let page = doc.page_iter().next().unwrap();
    let space = Space::read(&doc, page, 0)?;
    let rgba = [255, 0, 0, 128, 0, 255, 0, 0];
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png).write_image(
        &rgba,
        2,
        1,
        image::ExtendedColorType::Rgba8,
    )?;
    let all = [
        Content::Text("轻办：编辑\nTest 2026".into()),
        Content::Image(png.into()),
        Content::Highlight,
        Content::Underline,
        Content::Strike,
        Content::Rectangle,
        Content::Arrow([[1., 0.], [0., 1.]]),
        Content::Ink(vec![[0., 0.], [1., 0.5], [0.5, 1.]]),
    ];
    for (i, content) in all.into_iter().enumerate() {
        let item = Item {
            id: Id::Added(i as u64 + 1),
            rect: [30., 30. + i as f32 * 70., 170., 60.],
            content,
            color: 0x0011ff,
            size: if i == 0 { 20. } else { 3. },
            style: Default::default(),
        };
        change(&mut doc, page, space, None, Some(&item))?;
    }
    let bytes = save(&mut doc)?;
    let native = Pdf::read(&bytes)?;
    let text = native.pages[0].text();
    // The macOS copy path normalizes full-width punctuation via NFKC.
    assert!(
        text.replace('：', ":").contains("轻办:编辑") && text.contains("Test 2026"),
        "{text}"
    );
    let ([width, _], bitmap) = native.pages[0].render(595)?;
    // Unmodified PDFKit/PDFium must paint all eight objects, not just our UI.
    for i in 0..8 {
        let top = 30 + i * 70;
        assert!(
            bitmap[4 * width * top..4 * width * (top + 62)]
                .chunks_exact(4)
                .any(|pixel| pixel[0] < 210 || pixel[1] < 210),
            "missing object {i}"
        );
    }
    let mut reloaded = Document::load_mem(&bytes)?;
    let old = scan(&reloaded, page, space)?;
    assert_eq!(old.len(), 8);
    assert_eq!(last_id(&reloaded, page)?, 8);
    assert_eq!(scan_text(&reloaded, page, space)?, old[..1]);
    assert_eq!(
        old[0].content,
        Content::Text("轻办：编辑\nTest 2026".into())
    );
    let Content::Image(image) = &old[1].content else {
        panic!()
    };
    assert_eq!(image::load_from_memory(image)?.into_rgba8().as_raw(), &rgba);
    let mut replacement = old[0].clone();
    replacement.content = Content::Text("改写成功".to_owned());
    replacement.color = 0x993333;
    replacement.rect[0] += 7.;
    change_many(
        &mut reloaded,
        page,
        space,
        &[(Some(&old[0]), Some(&replacement)), (Some(&old[1]), None)],
    )?;
    let bytes = save(&mut reloaded)?;
    let doc = Document::load_mem(&bytes)?;
    let now = scan(&doc, page, space)?;
    assert_eq!(now.len(), 7);
    assert_eq!(now[0], replacement);
    let native = Pdf::read(&bytes)?;
    assert!(native.pages[0].text().contains("改写成功"));
    assert!(!native.pages[0].text().contains("Test 2026"));
    Ok(())
}

#[test]
fn isolate_shared_resources_and_keep_positions_on_rotated_cropped_pages() -> Result<()> {
    let mut doc = Document::load_mem(FileKind::Pdf.template())?;
    let page = doc.page_iter().next().unwrap();
    let parent = doc.get_dictionary(page)?.get(b"Parent")?.as_reference()?;
    let original = doc.get_dictionary_mut(page)?.remove(b"Resources").unwrap();
    let shared = doc.add_object(original.clone());
    doc.get_dictionary_mut(parent)?.set("Resources", shared);
    doc.get_dictionary_mut(page)?
        .set("CropBox", nums([10., 20., 510., 720.]));
    let item = Item {
        id: Id::Added(1),
        rect: [50., 60., 100., 20.],
        size: 2.,
        color: 0x009944,
        content: Content::Highlight,
        style: Default::default(),
    };
    for angle in [0, 90, 180, 270] {
        doc.get_dictionary_mut(page)?.set("Rotate", angle);
        let space = Space::read(&doc, page, 0)?;
        change(&mut doc, page, space, None, Some(&item))?;
        let native = Pdf::read(&save(&mut doc)?)?;
        let ([w, _], px) = native.pages[0].render(space.size()[0] as usize)?;
        let index = (w * 70 + 100) * 4;
        assert!(px[index] < 210, "rotation {angle}");
        let mut moved = item.clone();
        moved.rect[0] = 29.;
        change(&mut doc, page, space, Some(&item), Some(&moved))?;
        let turned = Space::read(&doc, page, 1)?;
        let items = scan(&doc, page, turned)?;
        assert_eq!(items[0].rect, [space.size()[1] - 80., 29., 20., 100.]);
        change(&mut doc, page, turned, Some(&items[0]), None)?;
        assert!(scan(&doc, page, turned)?.is_empty());
    }
    assert_eq!(doc.get_object(shared)?, &original);
    assert_eq!(doc.get_page_contents(page).len(), 3);
    Ok(())
}

#[test]
fn legacy_text_can_be_restyled_without_losing_search_or_alignment() -> Result<()> {
    let mut doc = Document::load_mem(FileKind::Pdf.template())?;
    let page = doc.page_iter().next().unwrap();
    let space = Space::read(&doc, page, 0)?;
    let text = "轻办\nOffice";
    let mut item = Item {
        id: Id::Added(1),
        rect: [40., 60., 200., 80.],
        content: Content::Text(text.into()),
        color: 0x224466,
        size: 20.,
        style: TextStyle::default(),
    };
    change(&mut doc, page, space, None, Some(&item))?;
    // Simulate an existing file with the pre-style record schema.
    let layer = Layer::find(&doc, page)?.unwrap();
    let form = doc.get_object_mut(layer.entries[0].1)?.as_stream_mut()?;
    form.dict.remove(b"QBIsText");
    form.dict.remove(b"QBWordWrap");
    let id = form.dict.get(b"QBEdit")?.as_reference()?;
    let mut record: serde_json::Value =
        serde_json::from_slice(&doc.get_object(id)?.as_stream()?.get_plain_content()?)?;
    record.as_object_mut().unwrap().remove("style");
    doc.set_object(
        id,
        Stream::new(Dictionary::new(), serde_json::to_vec(&record)?),
    );
    let original = scan_text(&doc, page, space)?.remove(0);
    assert_eq!(original, item);
    item.rect[0] += 3.;
    change(&mut doc, page, space, Some(&original), Some(&item))?;
    assert!(scan_text_with_layout(&doc, page, space)?[0].1);
    let original = item.clone();
    item.style = TextStyle {
        face: Typeface::Serif,
        bold: true,
        italic: true,
        align: TextAlign::Right,
        leading: 150,
        width_per_mille: 997,
    };
    change(&mut doc, page, space, Some(&original), Some(&item))?;
    let bytes = save(&mut doc)?;
    let restored = Document::load_mem(&bytes)?;
    assert_eq!(scan(&restored, page, space)?, vec![item.clone()]);
    assert!(!scan_text_with_layout(&restored, page, space)?[0].1);
    let expected = text_lines(text, item.size, item.rect[2], item.style)?;
    assert_eq!(expected.len(), 2);
    let layer = Layer::find(&restored, page)?.unwrap();
    let stream = restored.get_object(layer.entries[0].1)?.as_stream()?;
    let ops = lopdf::content::Content::decode(&stream.get_plain_content()?)?;
    let matrices: Vec<_> = ops
        .operations
        .iter()
        .filter(|op| op.operator == "Tm")
        .collect();
    assert_eq!(matrices.len(), 2);
    for (matrix, (_, line_width)) in matrices.iter().zip(expected) {
        let x = matrix.operands[4].as_float()?;
        assert!((item.rect[2] - line_width - x).abs() < 0.01);
    }
    let dy = matrices[0].operands[5].as_float()? - matrices[1].operands[5].as_float()?;
    assert!((dy - 30.).abs() < 0.01);
    let native = Pdf::read(&bytes)?;
    let extracted = native.pages[0].text();
    assert!(
        extracted.contains("轻办") && extracted.contains("Office"),
        "{extracted}"
    );
    Ok(())
}

#[test]
fn line_ranges_follow_utf8_wrap_and_explicit_breaks() -> Result<()> {
    let style = TextStyle {
        face: Typeface::Mono,
        align: TextAlign::Center,
        ..Default::default()
    };
    let text = "轻办\r\n\nW\ti";
    let lines = text_lines(text, 12., 200., style)?;
    let slices: Vec<_> = lines
        .iter()
        .map(|(range, _)| &text[range.clone()])
        .collect();
    assert_eq!(slices, ["轻办", "", "W\ti"]);
    assert_eq!(lines[1].1, 0.);
    let offsets = text_advances(text, 12., 200., style, false)?;
    assert_eq!(offsets[0].2.len(), 2);
    assert!(offsets[1].2.is_empty());
    assert_eq!(offsets[2].2.len(), 3);
    assert_eq!(offsets[2].2[2], lines[2].1);
    let dims = text_size_with_style(text, 12., 200., style)?;
    assert_eq!(dims[1], 45.);
    let narrow = text_lines("轻办", 12., lines[0].1 * 0.75, style)?;
    assert_eq!(narrow.len(), 2);
    assert_eq!(narrow[0].0, 0..3);
    assert_eq!(narrow[1].0, 3..6);
    Ok(())
}

#[test]
fn word_wrap_preserves_words_numbers_and_cjk_stops() -> Result<()> {
    let style = TextStyle::default();
    for (prefix, word) in [("办", "Office"), ("合计", "1,234.56"), ("前", "文。")] {
        let text = format!("{prefix}{word}");
        let width = text_size_with_style(word, 12., 300., style)?[0];
        let lines = text_lines(&text, 12., width, style)?;
        assert_eq!(&text[lines[1].0.clone()], word);
        let legacy = text_advances(&text, 12., width, style, true)?;
        assert!(legacy[0].0.end > lines[0].0.end);
    }
    Ok(())
}
