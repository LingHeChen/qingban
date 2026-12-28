use super::*;
use lopdf::{Object, Stream};

fn fixture() -> Result<Vec<u8>> {
    let mut doc = Document::with_version("1.6");
    let pages = doc.new_object_id();
    let contents = doc.add_object(Stream::new(
        dictionary! {},
        b"q 1 0 0 rg 25 35 170 150 re f Q".to_vec(),
    ));
    let foreign = doc.add_object(dictionary! {
        "Type"=>"Annot", "Subtype"=>"Text", "Contents"=>lopdf::text_string("保留"),
        "Rect"=>objects::nums([190.,350.,210.,370.]), "T"=>lopdf::text_string("审阅人"),
    });
    let page = dictionary! {"Type"=>"Page", "Parent"=>pages, "Contents"=>contents};
    let first = doc.add_object(page.clone());
    doc.get_dictionary_mut(first)?
        .set("Annots", vec![Object::Reference(foreign)]);
    let second = doc.add_object(page.clone());
    let third = doc.add_object(page);
    doc.get_dictionary_mut(third)?.set("Rotate", 180);
    doc.objects.insert(
        pages,
        dictionary! {
            "Type"=>"Pages", "Count"=>3, "Kids"=>vec![first.into(),second.into(),third.into()],
            "Resources"=>dictionary! {}, "Rotate"=>90, "MediaBox"=>objects::nums([0.,0.,600.,800.]),
            "CropBox"=>objects::nums([20.,30.,570.,790.]),
        }
        .into(),
    );
    let outline = doc.new_object_id();
    let link = doc.add_object(dictionary! {
        "Title"=>lopdf::text_string("第一章"), "Parent"=>outline,
        "Dest"=>vec![Object::Reference(first),Object::Name(b"Fit".to_vec())],
    });
    doc.objects.insert(
        outline,
        dictionary! {
            "Type"=>"Outlines","First"=>link,"Last"=>link,"Count"=>1,
        }
        .into(),
    );
    let root = doc.add_object(dictionary! {"Type"=>"Catalog", "Pages"=>pages,"Outlines"=>outline});
    doc.trailer.set("Root", root);
    page::write(doc)
}

#[test]
fn page_trim_inherited_and_rotated_boxes_round_trip_without_flattening() -> Result<()> {
    let bytes = fixture()?;
    let original = page::open(&bytes)?;
    let mut pdf = Pdf::read(&bytes)?;
    pdf.pages[2].rotate();
    let unchanged = pdf.pages[1].render(240)?;
    let input = pdf.page_trim_input()?;
    let clip = PageTrim::Margins([10., 20., 30., 40.]);
    assert_eq!(input.prepare(&[0, 2], clip)?.apply(&mut pdf)?, 2);
    let saved = pdf.bytes()?;
    let check = page::open(&saved)?;
    let ids = check.get_pages();
    assert_eq!(
        Space::read(&check, ids[&1], 0)?.crop,
        [40., 40., 530., 760.]
    );
    assert_eq!(
        Space::read(&check, ids[&3], 0)?.crop,
        [60., 60., 550., 780.]
    );
    let first = original.get_pages()[&1];
    assert_eq!(
        check.get_page_content(ids[&1]),
        original.get_page_content(first)
    );
    assert_eq!(
        check.catalog()?.get_deref(b"Outlines", &check)?,
        original.catalog()?.get_deref(b"Outlines", &original)?
    );
    let mut reopened = Pdf::read(&saved)?;
    assert!(reopened.pages[1].render(240)? == unchanged);
    assert_eq!(reopened.pages[0].size(), [720., 490.]);
    assert_eq!(reopened.pages[2].size(), [720., 490.]);
    assert!(
        reopened.pages[0]
            .existing_notes()
            .iter()
            .any(|s| s.contains("保留"))
    );
    reopened
        .page_trim_input()?
        .prepare(&[0], clip)?
        .apply(&mut reopened)?;
    let input = reopened.page_trim_input()?;
    let restored = input.preview(0, true, 215)?;
    assert!(restored.restorable);
    assert_eq!(restored.points, [760., 550.]);
    assert_eq!(
        input
            .prepare(&[0, 1, 2], PageTrim::Restore)?
            .apply(&mut reopened)?,
        2
    );
    let reopened = Pdf::read(&reopened.bytes()?)?;
    assert_eq!(reopened.pages[0].size(), [760., 550.]);
    assert_eq!(reopened.pages[2].size(), [760., 550.]);
    assert!(
        reopened
            .page_trim_input()?
            .prepare(&[0], PageTrim::Restore)
            .is_err()
    );
    Ok(())
}

#[test]
fn page_trim_is_atomic_with_pending_notes_and_invalid_targets() -> Result<()> {
    let mut pdf = Pdf::read(&fixture()?)?;
    let clip = PageTrim::Margins([12., 10., 40., 25.]);
    let source = pdf.page_trim_input()?;
    assert!(
        source
            .prepare(&[0, 2], PageTrim::Margins([600., 0., 0., 0.]))
            .is_err()
    );
    assert_eq!(pdf.pages[0].size(), [760., 550.]);
    let stale = source.prepare(&[0], clip)?;
    pdf.pages[0].notes.push(Note {
        x: 0.6,
        y: 0.5,
        inline: false,
        size: 12.,
        text: "保留未保存批注".into(),
    });
    assert!(stale.apply(&mut pdf).is_err());
    assert_eq!(pdf.pages[0].notes.len(), 1);
    pdf.page_trim_input()?
        .prepare(&[0], clip)?
        .apply(&mut pdf)?;
    assert!(pdf.pages[0].notes.is_empty());
    let reopened = Pdf::read(&pdf.bytes()?)?;
    assert!(
        reopened.pages[0]
            .existing_notes()
            .iter()
            .any(|n| n.contains("保留未保存批注"))
    );
    assert_eq!(reopened.pages[0].size(), [708., 515.]);
    Ok(())
}
