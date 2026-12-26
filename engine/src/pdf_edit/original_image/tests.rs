use super::*;
use crate::pdf_edit::page;
use image::ImageEncoder;
use lopdf::{Stream, dictionary};

// Both pages inherit the same resource dictionary and share the very same
// array of streams. Even the two Do calls on one page use the same image.
fn fixture(body: &[u8]) -> (Document, ObjectId, ObjectId) {
    let mut doc = Document::with_version("1.6");
    let image = doc.add_object(Stream::new(
        dictionary! {
            "Type"=>"XObject", "Subtype"=>"Image", "Width"=>2, "Height"=>1,
            "ColorSpace"=>"DeviceRGB", "BitsPerComponent"=>8,
        },
        vec![170, 0, 0, 255, 255, 0],
    ));
    let x = doc.add_object(dictionary! { "Im"=>image });
    let r = doc.add_object(dictionary! { "XObject"=>x });
    let a = doc.add_object(Stream::new(
        dictionary! {},
        b"q 2 0 0 2 30 40 cm\n".to_vec(),
    ));
    let b = doc.add_object(Stream::new(dictionary! {}, body.to_vec()));
    let list = doc.add_object(Object::Array(vec![a.into(), b.into()]));
    let parent = doc.new_object_id();
    let page = dictionary! { "Type"=>"Page", "Parent"=>parent, "Contents"=>list };
    let first = doc.add_object(page.clone());
    let second = doc.add_object(page);
    doc.objects.insert(
        parent,
        dictionary! {
            "Type"=>"Pages", "Count"=>2, "Kids"=>vec![first.into(),second.into()],
            "Resources"=>r, "Rotate"=>90,
            "MediaBox"=>vec![0.into(),0.into(),600.into(),800.into()],
            "CropBox"=>vec![20.into(),30.into(),570.into(),790.into()],
        }
        .into(),
    );
    let root = doc.add_object(dictionary! {"Type"=>"Catalog", "Pages"=>parent});
    doc.trailer.set("Root", root);
    (doc, first, second)
}

#[test]
fn repeated_placement_moves_replaces_and_deletes_without_touching_shared_image() -> Result<()> {
    let (mut doc, a, b) =
        fixture(b"50 0 0 25 10 20 cm /Im Do 0 g 10 10 3 3 re f Q q 50 0 0 25 220 150 cm /Im Do Q");
    let space = Space::read(&doc, a, 0)?;
    let other = doc.get_page_content(b);
    let items = scan(&doc, a, space)?;
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].rect, [50., 30., 50., 100.]);
    let moved = Item {
        rect: [88., 60., 110., 190.],
        ..items[0].clone()
    };
    change(&mut doc, a, space, &items[0], Some(&moved))?;
    assert_eq!(scan(&doc, a, space)?, [moved.clone(), items[1].clone()]);
    assert!(change(&mut doc, a, space, &items[0], None).is_err());
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png).write_image(
        &[0, 255, 0, 127].repeat(3),
        3,
        1,
        image::ExtendedColorType::Rgba8,
    )?;
    let new = Item {
        content: Content::Image(png.into()),
        rect: [90., 68., 120., 212.],
        ..moved.clone()
    };
    change(&mut doc, a, space, &moved, Some(&new))?;
    let mut doc = page::open(&page::write(doc)?)?;
    let updated = scan(&doc, a, space)?;
    assert_eq!(updated[0].id, items[0].id);
    assert_eq!(updated[0].rect, new.rect);
    assert_eq!(
        updated[0].content,
        Content::EmbeddedImage {
            width: 3,
            height: 1
        }
    );
    assert_eq!(updated[1], items[1]);
    assert_eq!(scan(&doc, b, space)?, items);
    assert_eq!(doc.get_page_content(b), other);
    let data = doc.get_page_content(a);
    assert!(std::str::from_utf8(&data)?.contains("0 g 10 10 3 3 re f"));
    change(&mut doc, a, space, &updated[0], None)?;
    let doc = page::open(&page::write(doc)?)?;
    assert_eq!(scan(&doc, a, space)?, [items[1].clone()]);
    assert_eq!(scan(&doc, b, space)?, items);
    assert_eq!(doc.get_page_content(b), other);
    Ok(())
}

#[test]
fn rejects_edits_across_clips_and_skips_partially_visible_or_masked_placements() -> Result<()> {
    let (mut doc, a, _) = fixture(
        br#"Q
        q 50 60 120 100 re W n q 50 0 0 25 60 70 cm /Im Do Q Q
        q 50 60 20 10 re W n 50 0 0 25 60 70 cm /Im Do Q
        q 50 60 m 40 90 l 90 30 l h W* n 50 0 0 25 60 70 cm /Im Do Q
        q 50 0 0 25 60 70 cm /Stencil Do Q"#,
    );
    let mask = doc.add_object(Stream::new(
        dictionary! {
            "Subtype"=>"Image","Width"=>2,"Height"=>1,"ImageMask"=>true,
        },
        vec![128],
    ));
    let mut r = Resources::read(&doc, a)?.dict.unwrap().clone();
    let mut x = r.get_deref(b"XObject", &doc)?.as_dict()?.clone();
    x.set("Stencil", mask);
    r.set("XObject", x);
    doc.get_dictionary_mut(a)?.set("Resources", r);
    let space = Space::read(&doc, a, 1)?;
    let items = scan(&doc, a, space)?;
    assert_eq!(items.len(), 1);
    let data = doc.get_page_content(a);
    let moved = Item {
        rect: [40., 50., 50., 100.],
        ..items[0].clone()
    };
    assert!(change(&mut doc, a, space, &items[0], Some(&moved)).is_err());
    assert_eq!(doc.get_page_content(a), data);
    Ok(())
}

// Quartz (including our own image-to-PDF export) places just one picture in
// an isolated transparency Form. Exercise the actual platform writer/reader.
#[cfg(target_os = "macos")]
#[test]
fn quartz_picture_repeated_replacements_release_old_pixels_and_keep_position() -> Result<()> {
    use crate::{Picture, export, native::Pdf};
    let png = |w, h, rgb: &[u8]| -> Result<Vec<u8>> {
        let mut out = Vec::new();
        image::codecs::png::PngEncoder::new(&mut out).write_image(
            rgb,
            w,
            h,
            image::ExtendedColorType::Rgb8,
        )?;
        Ok(out)
    };
    let source = Picture::from_bytes(png(60, 30, &[200, 0, 0].repeat(60 * 30))?)?;
    let mut doc = page::open(&export::images(&[source])?)?;
    let id = doc.page_iter().next().unwrap();
    let space = Space::read(&doc, id, 0)?;
    let first = scan(&doc, id, space)?.remove(0);
    // Poorly compressible payload makes accidental retention measurable.
    let mut n = 1u32;
    let rgb: Vec<u8> = (0..240 * 150 * 3)
        .map(|_| {
            n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (n >> 24) as u8
        })
        .collect();
    let replacement = Item {
        content: Content::Image(png(240, 150, &rgb)?.into()),
        ..first.clone()
    };
    change(&mut doc, id, space, &first, Some(&replacement))?;
    doc.get_dictionary_mut(id)?
        .set("Annots", Vec::<Object>::new());
    let large = page::write(doc)?;
    let mut doc = page::open(&large)?;
    let item = scan(&doc, id, space)?.remove(0);
    let moved = Item {
        rect: [70., 120., 200., 100.],
        ..item.clone()
    };
    change(&mut doc, id, space, &item, Some(&moved))?;
    let mut doc = page::open(&page::write(doc)?)?;
    let now = scan(&doc, id, space)?;
    assert_eq!(now, std::slice::from_ref(&moved));
    let green = Item {
        content: Content::Image(png(3, 4, &[0, 255, 0].repeat(12))?.into()),
        ..moved.clone()
    };
    change(&mut doc, id, space, &moved, Some(&green))?;
    let small = page::write(doc)?;
    assert!(
        small.len() + 80_000 < large.len(),
        "{} -> {}",
        large.len(),
        small.len()
    );
    let saved = Pdf::read(&small)?;
    let ([width, _], pixels) = saved.pages[0].render(842)?;
    let pixel = |x: usize, y: usize| {
        let start = (y * width + x) * 4;
        &pixels[start..start + 3]
    };
    assert_eq!(pixel(520, 300), &[255, 255, 255]);
    assert!(pixel(120, 180)[0] < 50 && pixel(120, 180)[1] > 210 && pixel(120, 180)[2] < 50);
    let mut doc = page::open(&small)?;
    let images = scan(&doc, id, space)?;
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].id, first.id);
    change(&mut doc, id, space, &images[0], None)?;
    let deleted = page::write(doc)?;
    let empty = Pdf::read(&deleted)?;
    let (_, pixels) = empty.pages[0].render(842)?;
    assert!(pixels.chunks_exact(4).all(|p| p[..3] == [255, 255, 255]));
    Ok(())
}
