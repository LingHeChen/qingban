use anyhow::Result;
use qingban::{
    Body, Kind,
    office::{
        Package,
        slides::{Deck, Media, MediaKind, MediaSource},
    },
};
use std::{
    io::{Cursor, Read, Write},
    sync::Arc,
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

fn deck(bytes: Vec<u8>) -> Result<Deck> {
    Deck::read(Package::new(bytes)?)
}
fn blank() -> Deck {
    let mut d = deck(Kind::Slides.template().to_vec()).unwrap();
    // The shipped template has text placeholders; this fixture needs a genuinely empty slide.
    d.slides[0].shapes.clear();
    d
}
fn rewrite(bytes: &[u8], edit: impl Fn(&str, Vec<u8>) -> Vec<u8>) -> Vec<u8> {
    let mut source = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..source.len() {
        let mut f = source.by_index(i).unwrap();
        let name = f.name().to_owned();
        let mut data = vec![];
        f.read_to_end(&mut data).unwrap();
        out.start_file(&name, SimpleFileOptions::default()).unwrap();
        out.write_all(&edit(&name, data)).unwrap();
    }
    out.finish().unwrap().into_inner()
}
fn inserted(ext: &str) -> Result<Deck> {
    let dir = tempfile::tempdir()?;
    // Use an XML-sensitive name on both systems. Windows reserves angle brackets.
    let stem = if cfg!(windows) {
        "测试 & 'media'"
    } else {
        "test<&>"
    };
    let p = dir.path().join(format!("{stem}.{ext}"));
    std::fs::write(&p, b"test-media-bytes")?;
    let mut d = blank();
    d.insert_media(0, &p)?;
    Ok(d)
}
#[test]
fn media_insert_roundtrip_and_shared_undo() -> Result<()> {
    for (ext, kind) in [
        ("mp4", MediaKind::Video),
        ("mp3", MediaKind::Audio),
        ("wav", MediaKind::Audio),
    ] {
        let d = inserted(ext)?;
        let m = d.slides[0].shapes[0].media.as_ref().unwrap();
        assert_eq!(m.kind, kind);
        let copy = d.clone();
        if let (MediaSource::Inserted { bytes: a, .. }, MediaSource::Inserted { bytes: b, .. }) = (
            &m.source,
            &copy.slides[0].shapes[0].media.as_ref().unwrap().source,
        ) {
            assert!(Arc::ptr_eq(a, b));
        } else {
            panic!("not inserted");
        }
        let data = d.bytes()?;
        let loaded = deck(data.clone())?;
        let m = loaded.slides[0].shapes[0].media.as_ref().unwrap();
        assert_eq!(m.kind, kind);
        assert!(!loaded.slides[0].shapes[0].editable);
        assert_eq!(
            std::fs::read(loaded.media_file(m)?.path())?,
            b"test-media-bytes"
        );
        assert_eq!(loaded.bytes()?, data);
    }
    Ok(())
}
#[test]
fn move_duplicate_and_delete_preserve_media() -> Result<()> {
    let data = inserted("mp4")?.bytes()?;
    let data = rewrite(&data, |name, data| {
        if name.starts_with("ppt/slides/slide") && name.ends_with(".xml") {
            String::from_utf8(data)
                .unwrap()
                .replace("<a:xfrm>", "<a:xfrm rot=\"600000\" flipH=\"1\">")
                .into_bytes()
        } else {
            data
        }
    });
    let mut d = deck(data)?;
    d.slides[0].shapes[0].x = 123.;
    d.slides.push(d.slides[0].duplicate());
    let bytes = d.bytes()?;
    let loaded = deck(bytes.clone())?;
    assert_eq!(loaded.slides.len(), 2);
    assert_eq!(loaded.slides[0].shapes[0].x, 123.);
    for s in &loaded.slides {
        let m = s.shapes[0].media.as_ref().unwrap();
        assert_eq!(
            std::fs::read(loaded.media_file(m)?.path())?,
            b"test-media-bytes"
        );
    }
    let mut zip = ZipArchive::new(Cursor::new(bytes))?;
    let mut xml = String::new();
    zip.by_name("ppt/slides/slide1.xml")?
        .read_to_string(&mut xml)?;
    assert!(xml.contains("rot=\"600000\""));
    assert!(xml.contains("flipH=\"1\""));
    d.slides[0].shapes.clear();
    let loaded = deck(d.bytes()?)?;
    assert!(loaded.slides[0].shapes.is_empty());
    assert!(loaded.slides[1].shapes[0].media.is_some());
    Ok(())
}
#[test]
fn external_and_missing_are_never_dereferenced() -> Result<()> {
    let data = inserted("mp4")?.bytes()?;
    let external = rewrite(&data, |name, data| {
        if name.starts_with("ppt/slides/_rels/") {
            String::from_utf8(data)
                .unwrap()
                .replace(
                    "Target=\"../media/",
                    "TargetMode=\"External\" Target=\"https://example.invalid/",
                )
                .into_bytes()
        } else {
            data
        }
    });
    let d = deck(external.clone())?;
    let m = d.slides[0].shapes[0].media.as_ref().unwrap();
    assert!(matches!(m.source, MediaSource::External(_)));
    assert!(d.media_file(m).is_err());
    assert_eq!(d.bytes()?, external);
    let missing = rewrite(&data, |name, data| {
        if name.starts_with("ppt/slides/_rels/") {
            String::from_utf8(data)
                .unwrap()
                .replace("Id=\"rIdQBM", "Id=\"lost")
                .into_bytes()
        } else {
            data
        }
    });
    let d = deck(missing)?;
    let m = d.slides[0].shapes[0].media.as_ref().unwrap();
    assert!(matches!(m.source, MediaSource::Missing));
    assert!(d.media_file(m).is_err());
    for p in [
        "../../etc/passwd",
        "ppt/../../etc/passwd",
        "ppt/media\\evil",
        "ppt/media/absent.mp4",
    ] {
        let m = Media {
            kind: MediaKind::Video,
            source: MediaSource::Embedded(p.into()),
            name: "bad".into(),
            playback: Default::default(),
        };
        assert!(d.media_file(&m).is_err());
    }
    Ok(())
}
#[test]
fn rejects_empty_oversize_and_wrong_extension() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let p = dir.path().join("empty.mp4");
    std::fs::write(&p, [])?;
    let mut d = blank();
    assert!(d.insert_media(0, &p).is_err());
    std::fs::File::create(&p)?.set_len(256 * 1024 * 1024 + 1)?;
    assert!(d.insert_media(0, &p).is_err());
    let p = dir.path().join("script.sh");
    std::fs::write(&p, b"not media")?;
    assert!(d.insert_media(0, &p).is_err());
    assert!(d.slides[0].shapes.is_empty());
    Ok(())
}
#[test]
fn deletion_cleans_media_timing_but_keeps_other_behaviors() -> Result<()> {
    let data = inserted("mp4")?.bytes()?;
    let data = rewrite(&data, |name, data| {
        if name == "ppt/slides/slide1.xml" {
            let xml = String::from_utf8(data).unwrap();
            let doc = roxmltree::Document::parse(&xml).unwrap();
            let id = doc
                .descendants()
                .find(|n| n.tag_name().name() == "pic")
                .unwrap()
                .descendants()
                .find(|n| n.tag_name().name() == "cNvPr")
                .unwrap()
                .attribute("id")
                .unwrap();
            let timing = format!(
                r#"<p:timing><p:tnLst><p:par><p:cTn id="1"><p:childTnLst><p:video><p:cMediaNode><p:cTn id="2"/><p:tgtEl><p:spTgt spid="{id}"/></p:tgtEl></p:cMediaNode></p:video><p:cmd type="call" cmd="other"><p:cBhvr><p:cTn id="3"/><p:tgtEl><p:spTgt spid="999"/></p:tgtEl></p:cBhvr></p:cmd></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>"#
            );
            let existing = doc
                .descendants()
                .find(|n| n.tag_name().name() == "timing")
                .unwrap()
                .range();
            let mut xml = xml.clone();
            xml.replace_range(existing, &timing);
            xml.into_bytes()
        } else {
            data
        }
    });
    let mut d = deck(data.clone())?;
    assert_eq!(d.bytes()?, data);
    d.slides[0].shapes.clear();
    let bytes = d.bytes()?;
    let mut zip = ZipArchive::new(Cursor::new(bytes))?;
    let mut xml = String::new();
    zip.by_name("ppt/slides/slide1.xml")?
        .read_to_string(&mut xml)?;
    assert!(!xml.contains("<p:video>"));
    assert!(xml.contains("cmd=\"other\""));
    Ok(())
}

#[test]
fn plain_pptx_and_pdf_export_still_work() -> Result<()> {
    let data = Kind::Slides.example().1;
    assert_eq!(deck(data.to_vec())?.bytes()?, data);
    let d = inserted("mp4")?;
    let pdf = qingban::export::pdf(&Body::Slides(d))?;
    assert!(pdf.starts_with(b"%PDF"));
    Ok(())
}

#[test]
fn playback_settings_roundtrip_edit_duplicate_and_delete() -> Result<()> {
    use qingban::office::slides::{MediaStart, PlaybackSettings};
    for start in [
        MediaStart::OnClick,
        MediaStart::Automatic,
        MediaStart::OnPageClick,
    ] {
        for looping in [false, true] {
            let mut d = inserted("mp4")?;
            let expected = PlaybackSettings { start, looping };
            d.slides[0].shapes[0].media.as_mut().unwrap().playback = expected;
            let bytes = d.bytes()?;
            let mut d = deck(bytes.clone())?;
            assert_eq!(
                d.slides[0].shapes[0].media.as_ref().unwrap().playback,
                expected
            );
            assert_eq!(d.bytes()?, bytes);
            d.slides[0].shapes[0].media.as_mut().unwrap().playback = PlaybackSettings {
                start: if start == MediaStart::Automatic {
                    MediaStart::OnClick
                } else {
                    MediaStart::Automatic
                },
                looping: !looping,
            };
            let expected = d.slides[0].shapes[0].media.as_ref().unwrap().playback;
            d.slides.push(d.slides[0].duplicate());
            let bytes = d.bytes()?;
            let loaded = deck(bytes.clone())?;
            for slide in &loaded.slides {
                assert_eq!(slide.shapes[0].media.as_ref().unwrap().playback, expected);
            }
            let mut archive = ZipArchive::new(Cursor::new(bytes))?;
            for i in 0..archive.len() {
                let mut f = archive.by_index(i)?;
                if f.name().starts_with("ppt/slides/slide") && f.name().ends_with(".xml") {
                    let mut xml = String::new();
                    f.read_to_string(&mut xml)?;
                    let doc = roxmltree::Document::parse(&xml)?;
                    assert_eq!(
                        doc.descendants()
                            .filter(|n| n.tag_name().name() == "video")
                            .count(),
                        1
                    );
                    let ids: Vec<_> = doc
                        .descendants()
                        .filter(|n| n.tag_name().name() == "cTn")
                        .filter_map(|n| n.attribute("id"))
                        .collect();
                    assert_eq!(
                        ids.len(),
                        ids.iter().collect::<std::collections::HashSet<_>>().len()
                    );
                }
            }
            d.slides[0].shapes.clear();
            let d = deck(d.bytes()?)?;
            assert!(d.slides[0].shapes.is_empty());
        }
    }
    Ok(())
}

#[test]
fn multiple_media_keep_independent_start_rules_when_one_changes() -> Result<()> {
    use qingban::office::slides::MediaStart;
    let mut d = inserted("mp4")?;
    let mut other = d.slides[0].shapes[0].clone();
    other.media.as_mut().unwrap().kind = MediaKind::Audio;
    other.media.as_mut().unwrap().playback.start = MediaStart::Automatic;
    other.media.as_mut().unwrap().playback.looping = true;
    d.slides[0].shapes.push(other);
    let mut d = deck(d.bytes()?)?;
    assert_eq!(
        d.slides[0].shapes[0].media.as_ref().unwrap().playback.start,
        MediaStart::OnClick
    );
    assert_eq!(
        d.slides[0].shapes[1].media.as_ref().unwrap().playback.start,
        MediaStart::Automatic
    );
    d.slides[0].shapes[0].media.as_mut().unwrap().playback.start = MediaStart::OnPageClick;
    let d = deck(d.bytes()?)?;
    assert_eq!(
        d.slides[0].shapes[0].media.as_ref().unwrap().playback.start,
        MediaStart::OnPageClick
    );
    assert_eq!(
        d.slides[0].shapes[1].media.as_ref().unwrap().playback.start,
        MediaStart::Automatic
    );
    assert!(
        d.slides[0].shapes[1]
            .media
            .as_ref()
            .unwrap()
            .playback
            .looping
    );
    Ok(())
}

#[test]
fn editing_media_timing_keeps_other_objects_and_rejects_complex_commands() -> Result<()> {
    use qingban::office::slides::MediaStart;
    let bytes = inserted("mp4")?.bytes()?;
    let bytes = rewrite(&bytes, |name, bytes| {
        if name == "ppt/slides/slide1.xml" {
            String::from_utf8(bytes).unwrap().replace("</p:childTnLst>",
                r#"<p:cmd type="call" cmd="other"><p:cBhvr><p:cTn id="99"/><p:tgtEl><p:spTgt spid="999"/></p:tgtEl></p:cBhvr></p:cmd></p:childTnLst>"#).into_bytes()
        } else {
            bytes
        }
    });
    let mut d = deck(bytes)?;
    d.slides[0].shapes[0].media.as_mut().unwrap().playback.start = MediaStart::Automatic;
    let bytes = d.bytes()?;
    let mut archive = ZipArchive::new(Cursor::new(bytes.clone()))?;
    let mut xml = String::new();
    archive
        .by_name("ppt/slides/slide1.xml")?
        .read_to_string(&mut xml)?;
    assert!(xml.contains(r#"cmd="other""#));
    let doc = roxmltree::Document::parse(&xml)?;
    let id = doc
        .descendants()
        .find(|n| n.tag_name().name() == "pic")
        .unwrap()
        .descendants()
        .find(|n| n.tag_name().name() == "cNvPr")
        .unwrap()
        .attribute("id")
        .unwrap();
    let bad = xml.replace(r#"spid="999""#, &format!("spid=\"{id}\""));
    let bytes = rewrite(&bytes, |name, bytes| {
        if name == "ppt/slides/slide1.xml" {
            bad.as_bytes().to_vec()
        } else {
            bytes
        }
    });
    let mut d = deck(bytes.clone())?;
    assert_eq!(d.bytes()?, bytes);
    d.slides[0].shapes[0]
        .media
        .as_mut()
        .unwrap()
        .playback
        .looping = true;
    assert!(
        d.bytes().is_err(),
        "do not silently replace a complex command"
    );
    Ok(())
}
