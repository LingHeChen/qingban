//! Tiny, deterministic fixtures complement the opt-in public corpus. These
//! parts deliberately use non-numerical layout, master and theme file names.
use anyhow::Result;
use qingban_engine::office::{Package, slides::*};
use roxmltree::Document;
use std::io::{Cursor, Read, Write};
use std::sync::Arc;
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PAGE: &str = "ppt/slides/my-page.xml";
const MASTER: &str = "ppt/slideMasters/custom.xml";
const NOTE: &str = "ppt/notesSlides/original.xml";
const NS: &str = r#"xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;
const NOTE_TEXT: &str = "仅讲者可见的备注";
fn rels(entries: &[(&str, &str)]) -> String {
    let mut x =
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#
            .to_string();
    for (i, (kind, target)) in entries.iter().enumerate() {
        x.push_str(&format!(
            r#"<Relationship Id="rId{}" Type="{REL}/{kind}" Target="{target}"/>"#,
            i + 1
        ));
    }
    x + "</Relationships>"
}
fn sp(id: u32, label: &str, x: i32) -> String {
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="obj{id}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="{x}" y="127000"/><a:ext cx="2540000" cy="762000"/></a:xfrm><a:prstGeom prst="rect"/><a:solidFill><a:schemeClr val="accent1"/></a:solidFill></p:spPr><p:txBody><a:bodyPr anchor="ctr"/><a:lstStyle/><a:p><a:r><a:rPr b="1" lang="zh-CN"/><a:t>{label}</a:t></a:r><a:r><a:rPr i="1" sz="1200"><a:solidFill><a:srgbClr val="0011FF"/></a:solidFill></a:rPr><a:t>结尾</a:t></a:r></a:p></p:txBody></p:sp>"#
    )
}
fn scene(kind: &str, props: &str, tree: &str, extra: &str) -> String {
    format!(
        r#"<p:{kind} {NS} {props}><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/></p:nvGrpSpPr><p:grpSpPr/>{tree}</p:spTree></p:cSld>{extra}</p:{kind}>"#
    )
}
fn fixture(page: &str) -> Vec<u8> {
    let mut z = ZipWriter::new(Cursor::new(Vec::new()));
    let mut write = |name: &str, s: &str| {
        z.start_file(name, SimpleFileOptions::default()).unwrap();
        z.write_all(s.as_bytes()).unwrap();
    };
    write(
        "[Content_Types].xml",
        &format!(
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/{PAGE}" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/><Override PartName="/{NOTE}" ContentType="application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml"/></Types>"#
        ),
    );
    write(
        "ppt/presentation.xml",
        &format!(
            r#"<p:presentation {NS}><p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst><p:sldSz cx="9144000" cy="6858000"/></p:presentation>"#
        ),
    );
    write(
        "ppt/_rels/presentation.xml.rels",
        &rels(&[("slide", "slides/my-page.xml")]),
    );
    write(PAGE, page);
    write(
        "ppt/slides/_rels/my-page.xml.rels",
        &rels(&[
            ("slideLayout", "../slideLayouts/layout-alt.xml"),
            ("notesSlide", "../notesSlides/original.xml"),
        ]),
    );
    write(NOTE, &scene("notes", "", &sp(8, NOTE_TEXT, 0), ""));
    write(
        "ppt/notesSlides/_rels/original.xml.rels",
        &rels(&[("slide", "../slides/my-page.xml")]),
    );
    let layout = sp(55, "版式", 127000).replace(
        "<p:nvPr/>",
        r#"<p:nvPr><p:ph type="title" idx="2"/></p:nvPr>"#,
    );
    write(
        "ppt/slideLayouts/layout-alt.xml",
        &scene("sldLayout", "", &(sp(20, "版式装饰", 0) + &layout), ""),
    );
    write(
        "ppt/slideLayouts/_rels/layout-alt.xml.rels",
        &rels(&[("slideMaster", "../slideMasters/custom.xml")]),
    );
    write(
        MASTER,
        &scene(
            "sldMaster",
            "",
            &sp(20, "母版装饰", 0),
            r#"<p:txStyles><p:titleStyle><a:lvl1pPr algn="ctr"><a:defRPr sz="3600"><a:solidFill><a:schemeClr val="accent1"/></a:solidFill></a:defRPr></a:lvl1pPr></p:titleStyle></p:txStyles>"#,
        ),
    );
    write(
        "ppt/slideMasters/_rels/custom.xml.rels",
        &rels(&[("theme", "../theme/brand.xml")]),
    );
    write(
        "ppt/theme/brand.xml",
        &format!(
            r#"<a:theme {NS}><a:themeElements><a:clrScheme name="品牌"><a:accent1><a:srgbClr val="147F6C"/></a:accent1></a:clrScheme></a:themeElements></a:theme>"#
        ),
    );
    z.finish().unwrap().into_inner()
}
fn read(data: &[u8]) -> Result<Deck> {
    Deck::read(Package::new(data.to_vec())?)
}
fn xml(data: &[u8], name: &str) -> String {
    let mut out = String::new();
    ZipArchive::new(Cursor::new(data))
        .unwrap()
        .by_name(name)
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    out
}

#[test]
fn inherits_geometry_font_and_color_without_inserting_master_content() -> Result<()> {
    let title = r#"<p:sp><p:nvSpPr><p:cNvPr id="24" name="标题"/><p:nvPr><p:ph type="title" idx="2"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:p><a:r><a:t>真实标题</a:t></a:r></a:p></p:txBody></p:sp>"#;
    for (settings, n) in [("", 2), (r#"showMasterSp="0""#, 0)] {
        let data = fixture(&scene("sld", settings, title, ""));
        let mut deck = read(&data)?;
        let slide = &deck.slides[0];
        assert_eq!(slide.scene.underlay.len(), n);
        assert_eq!(slide.scene.master.as_deref(), Some(MASTER));
        assert_eq!(slide.shapes.len(), 1);
        let s = &slide.shapes[0];
        assert_eq!(
            (s.x, s.w, s.style.size, s.style.color),
            (10., 200., 36., 0x147f6c)
        );
        assert_eq!(s.text, "真实标题");
        assert_eq!(deck.bytes()?, data);
        deck.slides[0].shapes[0].x = 42.;
        let saved = deck.bytes()?;
        assert_eq!(xml(&saved, MASTER), xml(&data, MASTER));
        assert!(!xml(&saved, PAGE).contains("装饰"));
        assert_eq!(read(&saved)?.slides[0].shapes[0].x, 42.);
    }
    Ok(())
}

#[test]
fn group_copy_move_and_order_keep_child_space_and_run_styles() -> Result<()> {
    let group = format!(
        r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="5" name="组合"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm rot="900000" flipH="1"><a:off x="254000" y="127000"/><a:ext cx="2540000" cy="762000"/><a:chOff x="10240" y="200"/><a:chExt cx="1270000" cy="381000"/></a:xfrm></p:grpSpPr>{}</p:grpSp>"#,
        sp(6, "内部", 0)
    );
    let data = fixture(&scene("sld", "", &(sp(2, "开头", 0) + &group), ""));
    let mut deck = read(&data)?;
    let page = &mut deck.slides[0];
    let s = &mut page.shapes[0];
    s.text = "开头与 🏔 <&> 结尾".into();
    s.style.size = 21.;
    s.sync_text();
    assert_eq!(
        s.rich_text().unwrap().paragraphs[0].runs[1].style.color,
        0x0011ff
    );
    page.shapes[1].x = 155.;
    page.shapes[1].h = 110.;
    let src = page.shapes[1].design.group.as_ref().unwrap().space;
    assert_eq!(page.duplicate_objects(&[1], [17., 0.])?, vec![2]);
    page.shapes.swap(0, 1);
    let saved = deck.bytes()?;
    let raw = xml(&saved, PAGE);
    let doc = Document::parse(&raw)?;
    let ids = doc
        .descendants()
        .filter(|n| n.tag_name().name() == "cNvPr")
        .map(|n| n.attribute("id").unwrap())
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(ids.len(), 6);
    assert_eq!(raw.matches("<a:chOff").count(), 2);
    assert!(raw.contains(r#"lang="zh-CN""#));
    let reopened = read(&saved)?;
    let objects = &reopened.slides[0].shapes;
    assert_eq!(objects.len(), 3);
    for (i, x) in [(0, 155.), (2, 172.)] {
        let o = &objects[i];
        assert_eq!((o.x, o.h), (x, 110.));
        assert_eq!(o.design.group.as_ref().unwrap().space, src);
        assert!(o.design.flip_x);
        assert_eq!(o.design.rotation, 15.);
    }
    let s = &objects[1];
    assert_eq!(s.text, "开头与 🏔 <&> 结尾");
    let runs = &s.rich_text().unwrap().paragraphs[0].runs;
    assert_eq!(&s.text[runs[1].range.clone()], "结尾");
    assert!(runs[0].style.bold && runs[1].style.italic);
    assert_eq!(runs[1].style.color, 0x0011ff);
    assert_eq!(runs[0].style.size, 21.);
    Ok(())
}

#[test]
fn deleting_a_shape_keeps_other_effects_and_copies_private_notes() -> Result<()> {
    let fx = |id| {
        format!(
            r#"<p:par><p:cTn presetClass="entr" presetID="10" nodeType="clickEffect"><p:childTnLst><p:animEffect transition="in" filter="fade"><p:cBhvr><p:cTn dur="400"/><p:tgtEl><p:spTgt spid="{id}"/></p:tgtEl></p:cBhvr></p:animEffect></p:childTnLst></p:cTn></p:par>"#
        )
    };
    let extra = format!(
        r#"<p:transition advTm="2400" advClick="0"><p:push dir="u"/></p:transition><p:timing><p:tnLst>{}{}</p:tnLst><p:bldLst><p:bldP spid="2"/><p:bldP spid="3"/></p:bldLst></p:timing>"#,
        fx(2),
        fx(3)
    );
    let data = fixture(&scene(
        "sld",
        "",
        &(sp(2, "甲", 0) + &sp(3, "乙", 127000)),
        &extra,
    ));
    let mut d = read(&data)?;
    assert_eq!(d.slides[0].scene.animation.clicks(), 2);
    assert_eq!(d.slides[0].scene.transition.kind, TransitionKind::Push);
    assert_eq!(d.slides[0].scene.transition.after, Some(2.4));
    d.slides[0].shapes.remove(0);
    d.slides[0].refresh_animation();
    assert_eq!(d.slides[0].scene.animation.clicks(), 1);
    d.slides.push(d.slides[0].duplicate());
    let saved = d.bytes()?;
    let raw = xml(&saved, PAGE);
    assert!(!raw.contains(r#"spid="2""#));
    assert_eq!(raw.matches(r#"spid="3""#).count(), 2);
    let mut copy = read(&saved)?;
    assert_eq!(copy.slides.len(), 2);
    for p in &copy.slides {
        assert!(p.notes().contains(NOTE_TEXT));
        assert_eq!(p.scene.animation.clicks(), 1);
    }
    assert!(
        xml(&saved, "ppt/notesSlides/_rels/notesSlide1000.xml.rels")
            .contains("/ppt/slides/slide1000.xml")
    );
    copy.slides.remove(0);
    let only = copy.bytes()?;
    assert!(read(&only)?.slides[0].notes().contains(NOTE_TEXT));
    assert!(ZipArchive::new(Cursor::new(&only))?.by_name(NOTE).is_err());
    Ok(())
}

#[test]
fn builds_and_settings_survive_two_edits_without_rewriting_imported_branches() -> Result<()> {
    let imported = r#"<p:par><p:cTn id="8" fill="hold"><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst><p:childTnLst><p:par><p:cTn id="11" nodeType="clickEffect" presetClass="entr" presetID="10"><p:childTnLst><p:animEffect filter="fade" transition="in"><p:cBhvr><p:cTn id="30" dur="600"/><p:tgtEl><p:spTgt spid="2"/></p:tgtEl></p:cBhvr></p:animEffect></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par>"#;
    let timing = format!(
        r#"<p:transition><p:wipe dir="r"/><p:sndAc><p:endSnd/></p:sndAc></p:transition><p:timing><p:tnLst><p:par><p:cTn id="3" nodeType="tmRoot"><p:childTnLst><p:seq><p:cTn id="4" nodeType="mainSeq"><p:childTnLst>{imported}</p:childTnLst></p:cTn></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst><p:bldLst><p:bldP spid="2" grpId="0"/></p:bldLst></p:timing>"#
    );
    let data = fixture(&scene(
        "sld",
        "",
        &(sp(2, "原有", 0) + &sp(3, "新对象", 900000)),
        &timing,
    ));
    let mut d = read(&data)?;
    let s = &mut d.slides[0];
    assert!(s.can_append_build());
    assert!(s.builds().is_empty());
    s.set_hidden(true);
    let t = s.transition_mut();
    t.set_kind(TransitionKind::Morph);
    t.duration = 1.35;
    t.after = Some(4.5);
    t.on_click = false;
    s.add_build(1, BuildKind::Wipe, 750)?;
    s.add_build(0, BuildKind::FadeOut, 300)?;
    s.shapes.push(Shape::textbox(0., 0., 120., 80., "新增文字"));
    s.add_build(2, BuildKind::Fly, 450)?;
    assert_eq!(s.scene.animation.clicks(), 4);
    let saved = d.bytes()?;
    let page = xml(&saved, PAGE);
    assert!(
        page.contains(imported) && page.contains("<p:endSnd/>") && page.contains("mc:Fallback")
    );
    let mut d = read(&saved)?;
    assert_eq!(d.bytes()?, saved);
    let s = &mut d.slides[0];
    assert_eq!(s.builds().len(), 3);
    assert!(s.scene.hidden);
    assert_eq!(s.scene.transition.kind, TransitionKind::Morph);
    assert_eq!(s.scene.transition.duration, 1.35);
    assert_eq!(s.scene.transition.after, Some(4.5));
    assert!(!s.scene.transition.on_click);
    assert_eq!(s.scene.animation.clicks(), 4);
    assert_eq!(s.scene.animation.steps[2].duration, 0.75);
    assert_eq!(s.builds()[2].target, s.shapes[2].shape_id());
    s.move_build(2, 0)?;
    s.revise_build(0, BuildKind::Appear, 100)?;
    s.remove_build(2)?;
    s.transition_mut().set_kind(TransitionKind::Push);
    s.transition_mut().direction = Direction::Up;
    s.set_hidden(false);
    let saved = d.bytes()?;
    let text = xml(&saved, PAGE);
    assert!(text.contains(imported));
    assert!(!text.contains("p159:morph") && !text.contains("presetClass=\"exit\""));
    let doc = Document::parse(&text)?;
    let ids: Vec<_> = doc
        .descendants()
        .filter(|n| n.tag_name().name() == "cTn")
        .filter_map(|v| v.attribute("id"))
        .collect();
    assert_eq!(
        ids.len(),
        ids.iter().collect::<std::collections::HashSet<_>>().len()
    );
    let mut d = read(&saved)?;
    let s = &mut d.slides[0];
    assert_eq!(s.builds().len(), 2);
    assert_eq!(s.builds()[0].kind, BuildKind::Appear);
    assert_eq!(s.scene.animation.clicks(), 3);
    assert_eq!(s.scene.transition.kind, TransitionKind::Push);
    assert_eq!(s.scene.transition.direction, Direction::Up);
    assert!(!s.scene.hidden);
    s.shapes.remove(1);
    s.refresh_animation();
    assert_eq!(s.builds().len(), 1);
    let out = d.bytes()?;
    assert!(xml(&out, PAGE).contains(imported));
    assert_eq!(read(&out)?.slides[0].scene.animation.clicks(), 2);
    Ok(())
}

#[test]
fn notes_body_copies_and_first_notes_master_do_not_change_the_audience_page() -> Result<()> {
    let source = fixture(&scene("sld", "", &sp(3, "投影", 50000), ""));
    let mut d = read(&source)?;
    d.slides.push(d.slides[0].duplicate());
    d.slides.push(Slide::blank());
    for (i, s) in d.slides.iter_mut().enumerate() {
        *s.notes_mut().unwrap() = format!("第 {} 页 & 私有正文\n<只给讲者> 🎤", i + 1);
    }
    let out = d.bytes()?;
    assert_eq!(xml(&source, PAGE), xml(&out, PAGE));
    assert_eq!(xml(&source, MASTER), xml(&out, MASTER));
    let mut reopened = read(&out)?;
    for (a, b) in d.slides.iter().zip(&reopened.slides) {
        assert_eq!(a.notes(), b.notes());
        assert!(!b.scene.notes_read_only);
    }
    assert_eq!(reopened.bytes()?, out);
    reopened.slides[0].notes_mut().unwrap().clear();
    reopened.slides[2].notes_mut().unwrap().push_str(" 新版");
    let out = reopened.bytes()?;
    let final_deck = read(&out)?;
    assert_eq!(final_deck.slides[0].notes(), "");
    assert_eq!(final_deck.slides[1].notes(), d.slides[1].notes());
    assert!(final_deck.slides[2].notes().ends_with(" 新版"));
    let rels = xml(&out, "ppt/_rels/presentation.xml.rels");
    assert_eq!(rels.matches("/notesMaster\"").count(), 1);
    assert_eq!(
        xml(&out, "ppt/presentation.xml")
            .matches("<p:notesMasterId ")
            .count(),
        1
    );
    Ok(())
}

#[test]
fn inserting_pages_uses_active_layout_and_renumbers_fields_without_flattening_them() -> Result<()> {
    let field=sp(3, "第",0).replace(r#"</a:r><a:r>"#, r#"</a:r><a:fld type="slidenum" id="{D7E282B6-3F98-441C-AA14-921284DA1DE3}"><a:t>99</a:t></a:fld><a:r>"#);
    let page = scene(
        "sld",
        r#"show="0" showMasterSp="0""#,
        &field,
        r#"<p:transition><p:wipe/></p:transition>"#,
    );
    let mut d = read(&fixture(&page))?;
    assert_eq!(d.slides[0].shapes[0].text, "第1结尾");
    assert!(d.slides[0].scene.underlay.is_empty());
    let blank = d.blank_after(0)?;
    assert!(blank.shapes.is_empty() && !blank.scene.hidden && blank.notes().is_empty());
    assert_eq!(blank.scene.master.as_deref(), Some(MASTER));
    assert_eq!(blank.scene.underlay.len(), 2);
    assert_eq!(blank.scene.transition.kind, TransitionKind::Cut);
    let mut another = d.slides[0].duplicate();
    another.set_hidden(false);
    d.slides.insert(0, blank);
    for _ in 1..10 {
        d.slides.push(another.duplicate());
    }
    d.refresh_numbers(0..d.slides.len());
    assert_eq!(d.slides[1].shapes[0].text, "第2结尾");
    assert_eq!(d.slides[10].shapes[0].text, "第11结尾");
    let bytes = d.bytes()?;
    assert_eq!(xml(&bytes, PAGE), page);
    let check = read(&bytes)?;
    assert_eq!(check.slides[0].scene.layout, check.slides[1].scene.layout);
    assert_eq!(check.slides[0].scene.underlay.len(), 2);
    assert_eq!(check.slides[10].shapes[0].text, "第11结尾");
    let r = check.slides[10].shapes[0].rich_text().unwrap();
    assert_eq!(r.paragraphs[0].runs[1].field.as_deref(), Some("slidenum"));
    assert!(r.paragraphs[0].runs[2].style.italic);
    Ok(())
}

#[test]
fn retiming_keeps_unknown_effects_sounds_fallback_and_morph_options() -> Result<()> {
    for custom in [
        r#"<vendor:airplane dir="r"/>"#,
        r#"<vendor:morph option="byWord"/>"#,
    ] {
        let effect = format!(
            r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:vendor="urn:vendor" xmlns:x14="http://schemas.microsoft.com/office/powerpoint/2010/main"><mc:Choice Requires="vendor"><p:transition advTm="1200" x14:dur="3100">{custom}<p:sndAc><p:endSnd/></p:sndAc></p:transition></mc:Choice><mc:Fallback><p:transition advTm="1200" spd="fast"><p:fade/></p:transition></mc:Fallback></mc:AlternateContent>"#
        );
        let mut d = read(&fixture(&scene("sld", "", "", &effect)))?;
        let old = d.slides[0].scene.transition.clone();
        let t = d.slides[0].transition_mut();
        t.duration = 1.37;
        t.on_click = false;
        t.after = None;
        let out = d.bytes()?;
        let saved = xml(&out, PAGE);
        assert!(
            saved.contains(custom)
                && saved.contains("<p:endSnd/>")
                && saved.contains("<p:fade/>")
                && !saved.contains("advTm=")
        );
        assert!(saved.contains(r#"x14:dur="1370""#));
        assert_eq!(saved.matches("advClick=\"0\"").count(), 2);
        let next = read(&out)?;
        let t = &next.slides[0].scene.transition;
        assert_eq!(t.substitute, old.substitute);
        assert_eq!(t.kind, old.kind);
        assert!(!t.on_click && t.after.is_none());
        assert!((t.duration - 1.37).abs() < 1e-5);
    }
    let mut d = read(&fixture(&scene(
        "sld",
        "",
        "",
        r#"<p:transition><p:newsflash/></p:transition>"#,
    )))?;
    d.slides[0].transition_mut().duration = 1.5;
    let bytes = d.bytes()?;
    assert!(xml(&bytes, PAGE).contains("<p:newsflash/>"));
    let next = read(&bytes)?;
    assert_eq!(next.slides[0].scene.transition.duration, 1.5);
    Ok(())
}

#[test]
fn angled_edit_preserves_run_styles_and_axis_direction() -> Result<()> {
    let mut d = read(&fixture(&scene("sld", "", &sp(2, "倾斜", 0), "")))?;
    let shape = &mut d.slides[0].shapes[0];
    std::sync::Arc::make_mut(&mut shape.design).rotation = 37.5;
    let bytes = d.bytes()?;
    assert!(xml(&bytes, PAGE).contains("rot=\"2250000\""));
    let saved = read(&bytes)?;
    let item = &saved.slides[0].shapes[0];
    assert!((item.design.rotation - 37.5).abs() < 0.001);
    assert_eq!(item.rich_text().unwrap().paragraphs[0].runs.len(), 2);
    let label = TextPiece {
        text: "轻办",
        family: "",
        rect: [-72., -17., 56., 34.],
        size: 26.,
        bold: true,
        italic: false,
        underline: true,
        strike: false,
        rgba: 0xe02222ee,
        background: 0,
    };
    let bitmap = raster_text([180, 180], 90., &[label]).unwrap();
    let mut ink = 0;
    let mut x = 0;
    let mut y = 0;
    for (i, px) in bitmap.chunks_exact(4).enumerate() {
        if px[3] > 32 {
            assert!(px[0] > px[1] * 2);
            ink += 1;
            x += i % 180;
            y += i / 180;
        }
    }
    assert!(
        ink > 120 && (x / ink).abs_diff(90) < 16 && y / ink < 75,
        "ink={ink} at ({x},{y})"
    );
    assert!(raster_text([3000, 3000], 37.5, &[]).is_none());
    Ok(())
}

#[test]
fn airplane_has_2013_choice_legacy_fade_and_stable_first_build() -> Result<()> {
    use BuildKind::*;
    use BuildStart::*;
    let mut d = read(&fixture(&scene("sld", "", &sp(2, "试飞", 12000), "")))?;
    let p = &mut d.slides[0];
    p.transition_mut().set_kind(TransitionKind::Airplane);
    p.add_build(0, Fade, 500)?;
    p.add_timed_build(0, Spin, 800, After, 200)?;
    p.remove_build(0)?;
    assert_eq!(p.builds()[0].start, With);
    let bytes = d.bytes()?;
    let saved = xml(&bytes, PAGE);
    assert!(saved.contains(r#"Requires="p15""#) && saved.contains("<p:fade/>"));
    let next = read(&bytes)?;
    assert_eq!(
        next.slides[0].scene.transition,
        d.slides[0].scene.transition
    );
    assert_eq!(next.slides[0].builds(), d.slides[0].builds());
    assert_eq!(
        next.slides[0].scene.animation.steps[0].effects[0].delay,
        0.2
    );
    Ok(())
}

#[test]
fn editable_parallel_sequential_and_delayed_builds_roundtrip_as_native_groups() -> Result<()> {
    use BuildKind::*;
    use BuildStart::*;
    let mut d = read(&fixture(&scene(
        "sld",
        "",
        &(sp(2, "数字", 10000) + &sp(3, "结论", 100000)),
        "",
    )))?;
    let p = &mut d.slides[0];
    for (index, kind, start, delay, ms) in [
        (0, Fade, With, 300, 600),
        (1, Fly, After, 100, 500),
        (0, Spin, Click, 200, 800),
        (1, FadeOut, With, 100, 250),
        (1, Zoom, After, 100, 400),
        (1, Disappear, Click, 250, 0),
    ] {
        p.add_timed_build(index, kind, ms, start, delay)?;
    }
    let expected = p.builds().to_vec();
    for _ in 0..2 {
        assert_eq!(d.slides[0].builds(), expected);
        let anim = &d.slides[0].scene.animation;
        assert_eq!(anim.clicks(), 2);
        let steps = anim
            .steps
            .iter()
            .map(|s| {
                s.effects
                    .iter()
                    .map(|e| {
                        (
                            (e.delay * 1000.).round() as u32,
                            (e.end() * 1000.).round() as u32,
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        assert_eq!(
            steps,
            vec![
                vec![(300, 900), (1000, 1500)],
                vec![(200, 1000), (300, 550), (650, 1050)],
                vec![(250, 250)]
            ]
        );
        assert!(matches!(
            anim.steps[1].effects[0].change,
            Change::Transform { rotation: 360., .. }
        ));
        assert!(matches!(
            anim.steps[1].effects[2].change,
            Change::Transform {
                scale: [0., 0.],
                ..
            }
        ));
        let bytes = d.bytes()?;
        let text = xml(&bytes, PAGE);
        let doc = Document::parse(&text)?;
        let ids = doc
            .descendants()
            .filter(|e| e.tag_name().name() == "cTn")
            .filter_map(|n| n.attribute("id"))
            .collect::<Vec<_>>();
        assert_eq!(
            ids.len(),
            ids.iter().collect::<std::collections::HashSet<_>>().len()
        );
        let main = doc
            .descendants()
            .find(|n| n.attribute("nodeType") == Some("mainSeq"))
            .unwrap();
        assert_eq!(
            main.attribute("id"),
            main.descendants()
                .find(|n| n.tag_name().name() == "tn")
                .unwrap()
                .attribute("val")
        );
        d = read(&bytes)?;
    }
    let p = &mut d.slides[0];
    p.retime_build(1, Fade, 400, Click, 0)?;
    p.remove_build(3)?;
    p.move_build(4, 3)?;
    let changed = read(&d.bytes()?)?;
    assert_eq!(changed.slides[0].builds(), d.slides[0].builds());
    assert_eq!(changed.slides[0].scene.animation.clicks(), 3);
    assert_eq!(changed.slides[0].scene.animation.steps[3].effects.len(), 2);
    Ok(())
}
#[test]
fn editable_presets_keep_names_fill_and_animation_and_do_not_rewrite_master() -> Result<()> {
    let empty = r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="old"/><p:cNvSpPr/><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:spPr/></p:sp>"#;
    let data = fixture(&scene("sld", "", empty, ""));
    let mut d = read(&data)?;
    let p = &mut d.slides[0];
    p.shapes[0].x += 32.;
    p.shapes[0].set_fill(Some(0xf0ede2));
    Arc::make_mut(&mut p.shapes[0].design).name = "!!标题 & A".into();
    let mut item = Shape::solid(BasicShape::Ellipse, [64., 72., 30., 30.], 0x087a68);
    Arc::make_mut(&mut item.design).name = "!!圆".into();
    p.shapes.push(item);
    p.add_build(1, BuildKind::Zoom, 600)?;
    let ids = p.duplicate_objects(&[1], [48., 0.])?;
    p.shapes[ids[0]].set_fill(Some(0xfab123));
    let out = d.bytes()?;
    assert_eq!(xml(&out, MASTER), xml(&data, MASTER));
    let mut reopened = read(&out)?;
    let p = &mut reopened.slides[0];
    assert_eq!(p.shapes[0].object_name(), "!!标题 & A");
    assert_eq!(p.shapes[0].fill, Some(0xf0ede2));
    assert_eq!(p.shapes[0].x, d.slides[0].shapes[0].x);
    assert_eq!(p.shapes[1].object_name(), "!!圆");
    assert_eq!(p.shapes[1].geom, Geometry::Ellipse);
    assert_eq!(p.shapes[1].fill, Some(0x087a68));
    assert_eq!(p.shapes[2].fill, Some(0xfab123));
    assert_ne!(p.shapes[1].shape_id(), p.shapes[2].shape_id());
    assert_eq!(p.builds()[0].target, p.shapes[1].shape_id());
    p.shapes[0].set_fill(None);
    p.shapes[1].set_fill(Some(0x103643));
    let copy = p.duplicate_objects(&[1], [20., 0.])?[0];
    Arc::make_mut(&mut p.shapes[copy].design).name = "副本 <2>".into();
    let edited = read(&reopened.bytes()?)?;
    assert!(edited.slides[0].shapes[0].fill.is_none());
    assert_eq!(edited.slides[0].shapes[1].fill, Some(0x103643));
    assert_eq!(edited.slides[0].shapes[copy].object_name(), "副本 <2>");
    Ok(())
}
#[test]
fn explicit_shape_font_ref_overrides_master_but_keeps_list_and_run_overrides() -> Result<()> {
    let preset = sp(22, "应为白色", 12700)
        .replace("<p:nvPr/>", r#"<p:nvPr><p:ph type="title" idx="2"/></p:nvPr>"#)
        .replace("<p:txBody>",r#"<p:style><a:fontRef idx="minor"><a:srgbClr val="FFFFFF"/></a:fontRef></p:style><p:txBody>"#);
    for (tree, expected) in [
        (preset.clone(), 0xffffff),
        (preset.replace("<a:lstStyle/>", r#"<a:lstStyle><a:lvl1pPr><a:defRPr><a:solidFill><a:srgbClr val="CC5500"/></a:solidFill></a:defRPr></a:lvl1pPr></a:lstStyle>"#),0xcc5500),
    ]{
        let d=read(&fixture(&scene("sld","",&tree,"")))?;
        let s=&d.slides[0].shapes[0];
        let runs=&s.rich_text().unwrap().paragraphs[0].runs;
        assert_eq!(runs[0].style.color,expected);
        assert_eq!(runs[0].style.size,36.);
        assert_eq!(runs[1].style.color,0x0011ff);
    }
    Ok(())
}

#[test]
fn list_styles_display_caps_and_breaks_leave_the_original_utf8_intact() -> Result<()> {
    let body = r#"<p:sp><p:nvSpPr><p:cNvPr id="8" name="标题"/><p:nvPr><p:ph type="title" idx="4294967295"/></p:nvPr></p:nvSpPr>
      <p:spPr><a:xfrm><a:off x="127000" y="127000"/><a:ext cx="2540000" cy="762000"/></a:xfrm></p:spPr>
      <p:txBody><a:bodyPr/><a:lstStyle>
        <a:lvl1pPr marL="254000" indent="-127000"><a:buClr><a:schemeClr val="accent1"/></a:buClr>
        <a:buSzPct val="68000"/><a:buFont typeface="Wingdings 3"/><a:buChar char="&#xf07d;"/><a:defRPr sz="2000" cap="all"/></a:lvl1pPr>
      </a:lstStyle>
      <a:p><a:r><a:t>straße</a:t></a:r><a:r><a:rPr cap="none"/><a:t>今天 a</a:t></a:r>
        <a:br><a:rPr sz="3600"/></a:br></a:p>
      <a:p><a:pPr><a:buClrTx/><a:buSzPts val="800"/><a:buFont typeface="Wingdings"/><a:buChar char="v"/></a:pPr>
        <a:r><a:rPr><a:ln><a:solidFill><a:srgbClr val="D72587"/></a:solidFill></a:ln><a:noFill/></a:rPr><a:t>描边</a:t></a:r></a:p>
      <a:p><a:pPr><a:buSzTx/><a:buNone/></a:pPr><a:r><a:rPr><a:noFill/></a:rPr><a:t>隐藏</a:t></a:r></a:p>
      </p:txBody></p:sp>"#;
    let data = fixture(&scene("sld", "", body, ""));
    let mut deck = read(&data)?;
    let shape = &deck.slides[0].shapes[0];
    let text = shape.text.clone();
    let p = &shape.rich_text().unwrap().paragraphs;
    assert_eq!(p[0].align, qingban_engine::Align::Left);
    assert_eq!((p[0].left, p[0].indent, p[0].font_size), (20., -10., 20.));
    assert_eq!(p[0].bullet.as_deref(), Some("▸"));
    assert_eq!(p[0].bullet_color, Some(0x147f6c));
    assert_eq!(p[0].bullet_scale, 0.68);
    let shown = p[0]
        .runs
        .iter()
        .map(|r| r.display(&text[r.range.clone()]))
        .collect::<String>();
    assert_eq!(shown, "STRASSE今天 a\n");
    assert_eq!(p[1].bullet.as_deref(), Some("❖"));
    assert_eq!(p[1].bullet_color, None);
    assert_eq!(p[1].bullet_scale, 0.4);
    assert_eq!(p[1].runs[0].style.color, 0xd72587);
    assert_eq!(p[1].runs[0].alpha, 1.);
    assert_eq!(p[2].runs[0].alpha, 0.);
    assert_eq!(p[2].bullet, None);
    assert_eq!(p[2].bullet_scale, 1.);
    assert_eq!(deck.bytes()?, data);
    deck.slides[0].shapes[0].x += 10.;
    let saved = deck.bytes()?;
    assert!(xml(&saved, PAGE).contains("straße"));
    assert_eq!(read(&saved)?.slides[0].shapes[0].text, text);
    Ok(())
}

#[test]
fn gradient_focus_linear_tint_and_opacity_are_kept_in_shape_space() -> Result<()> {
    let fill = r#"<a:gradFill><a:gsLst>
       <a:gs pos="0"><a:srgbClr val="000000"><a:tint val="55000"/><a:alpha val="40000"/></a:srgbClr></a:gs>
       <a:gs pos="100000"><a:srgbClr val="FFFFFF"><a:shade val="0"/></a:srgbClr></a:gs>
       </a:gsLst><a:path path="circle"><a:fillToRect l="75000" t="0" r="25000" b="100000"/></a:path></a:gradFill>"#;
    let s = sp(3, "渐变", 0).replace(
        r#"<a:solidFill><a:schemeClr val="accent1"/></a:solidFill>"#,
        fill,
    );
    let data = fixture(&scene("sld", "", &s, ""));
    let mut deck = read(&data)?;
    let paint = deck.slides[0].shapes[0].design.paint.as_ref().unwrap();
    assert!(paint.radial);
    assert_eq!(paint.focus, [0.75, 0.]);
    assert_eq!(paint.stops[0].color, 0xb3b3b3);
    assert_eq!(paint.stops[0].alpha, 0.4);
    assert_eq!(paint.stops[1].color, 0);
    let ([w, h], pixels) = paint.rgba(320., 160.);
    let first = 4 * (w * 3 / 4);
    assert!(pixels[first] > 176 && pixels[first + 3] <= 104);
    assert_eq!(pixels[4 * w * (h - 1)], 0);
    assert_eq!(pixels[4 * w * (h - 1) + 3], 255);
    let vertical = Paint {
        radial: false,
        angle: 90.,
        ..paint.clone()
    };
    let horizontal = Paint {
        angle: 0.,
        ..vertical.clone()
    };
    assert_eq!(vertical.rgba(320., 160.).0, [1, 256]);
    assert_eq!(horizontal.rgba(320., 160.).0, [256, 1]);
    assert_eq!(deck.bytes()?, data);
    deck.slides[0].shapes[0].x += 12.;
    assert!(xml(&deck.bytes()?, PAGE).contains(fill));
    Ok(())
}

#[test]
fn keyframes_follow_per_channel_times_and_keep_the_imported_xml() -> Result<()> {
    let track = |field: &str, delay: u32, curve: &str, values: &str| {
        format!(
            r#"<p:anim calcmode="lin"><p:cBhvr><p:cTn dur="500" {curve}><p:stCondLst><p:cond delay="{delay}"/></p:stCondLst></p:cTn>
        <p:tgtEl><p:spTgt spid="24"><p:txEl><p:pRg st="0" end="0"/></p:txEl></p:spTgt></p:tgtEl>
        <p:attrNameLst><p:attrName>{field}</p:attrName></p:attrNameLst></p:cBhvr><p:tavLst>{values}</p:tavLst></p:anim>"#
        )
    };
    let point = |t: u32, value: &str| {
        format!(r#"<p:tav tm="{t}"><p:val><p:strVal val="{value}"/></p:val></p:tav>"#)
    };
    let first = track(
        "ppt_w",
        0,
        r#"decel="50000""#,
        &(point(0, "#ppt_w") + &point(100000, "#ppt_w*.1")),
    );
    let second = track(
        "ppt_w",
        500,
        r#"accel="50000""#,
        &(point(0, "#ppt_w*.1") + &point(100000, "#ppt_w")),
    );
    let turn = track(
        "style.rotation",
        0,
        "",
        &(point(0, "-90") + &point(50000, "-13") + &point(100000, "0")),
    );
    let motion = track(
        "ppt_x",
        0,
        "",
        &(point(0, "#ppt_x+.25") + &point(100000, "#ppt_x")),
    );
    let timing = format!(
        r#"<p:timing><p:tnLst><p:par><p:cTn id="1" presetID="25" presetClass="entr" nodeType="clickEffect"><p:childTnLst>{first}{second}{turn}{motion}</p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>"#
    );
    let source = fixture(&scene("sld", "", &sp(24, "小标题", 0), &timing));
    let mut deck = read(&source)?;
    let a = &deck.slides[0].scene.animation;
    assert_eq!(a.clicks(), 1);
    assert_eq!(a.duration(1), 1.);
    let e = &a.steps[1].effects[0];
    let Change::Keyframes(k) = &e.change else {
        panic!("lost subtracks")
    };
    let at = |time| k.sample(e.progress(time));
    assert_eq!(at(0.).rotation, -90.);
    assert_eq!(at(0.25).rotation, -13.);
    assert_eq!(at(0.25).shift, [0.125, 0.]);
    for (t, expected) in [(0.25, 0.4), (0.5, 0.1), (0.75, 0.4), (1., 1.)] {
        assert!((at(t).scale[0] - expected).abs() < 0.0001);
        assert_eq!(at(t).scale[1], 1.);
    }
    assert_eq!(at(0.75).rotation, 0.);
    deck.slides[0].shapes[0].x += 12.;
    let saved = deck.bytes()?;
    assert!(xml(&saved, PAGE).contains(&timing));
    let rejected = timing.replace("#ppt_x+.25", "#ppt_x+unknown()");
    let other = read(&fixture(&scene("sld", "", &sp(24, "保留", 0), &rejected)))?;
    assert!(!matches!(
        other.slides[0].scene.animation.steps[1].effects[0].change,
        Change::Keyframes(_)
    ));
    Ok(())
}

#[test]
fn glyph_scale_precedes_rotation_and_does_not_reflow_the_paragraph() {
    let raster = |angle, stretch| {
        raster_text_scaled(
            [240, 240],
            angle,
            stretch,
            &[TextPiece {
                text: "ABCDE测试",
                family: "",
                rect: [-86., -18., 172., 36.],
                size: 28.,
                bold: false,
                italic: false,
                underline: false,
                strike: false,
                rgba: 0x3388eeff,
                background: 0,
            }],
        )
    };
    let bounds = |pixels: Vec<u8>| {
        let (mut l, mut t, mut r, mut b) = (240usize, 240usize, 0usize, 0usize);
        for (pos, texel) in pixels.chunks_exact(4).enumerate() {
            if texel[3] < 32 {
                continue;
            }
            let (x, y) = (pos % 240, pos / 240);
            l = l.min(x);
            t = t.min(y);
            r = r.max(x);
            b = b.max(y);
        }
        assert!(l < r && t < b);
        (r - l, b - t)
    };
    let (wide, high) = bounds(raster(0., [1., 1.]).unwrap());
    let (x, y) = bounds(raster(90., [0.25, 1.]).unwrap());
    assert!(x.abs_diff(high) < 5 && y.abs_diff(wide / 4) < 5);
    assert!(raster(90., [0., 1.]).is_none());
    assert!(raster(45., [1., f32::NAN]).is_none());
}

#[test]
fn patterned_shapes_retain_theme_alpha_and_clip_in_local_axes() -> Result<()> {
    let fill = r#"<a:pattFill prst="pct5"><a:fgClr><a:schemeClr val="accent1"><a:alpha val="50000"/></a:schemeClr></a:fgClr><a:bgClr><a:srgbClr val="FFFFFF"/></a:bgClr></a:pattFill>"#;
    let rect = sp(3, "纹理", 0).replace(
        r#"<a:solidFill><a:schemeClr val="accent1"/></a:solidFill>"#,
        fill,
    );
    let data = fixture(&scene("sld", "", &rect, ""));
    let mut deck = read(&data)?;
    let o = &deck.slides[0].shapes[0];
    let (dims, rgba) = o.pattern_rgba([12., 12.], 0., [false; 2]).unwrap();
    assert_eq!(dims, [32, 32]);
    assert_eq!(
        rgba.chunks_exact(4)
            .filter(|p| *p == [0x14, 0x7f, 0x6c, 128])
            .count(),
        52
    );
    assert_eq!(
        rgba.chunks_exact(4).filter(|p| *p == [255; 4]).count(),
        1024 - 52
    );
    assert_eq!(
        o.design.paint.as_ref().unwrap().rgba(12., 12.),
        (dims, rgba)
    );
    let ([w, h], rotated) = o.pattern_rgba([12., 12.], 45., [true, false]).unwrap();
    assert_eq!(rotated[3], 0);
    assert!(rotated[((h / 2) * w + w / 2) * 4 + 3] > 0);
    assert_eq!(deck.bytes()?, data);
    deck.slides[0].shapes[0].x += 12.;
    let moved = deck.bytes()?;
    assert!(xml(&moved, PAGE).contains(fill));
    let mut edited = read(&moved)?;
    edited.slides[0].shapes[0].set_fill(Some(0x6752e0));
    let saved = edited.bytes()?;
    assert!(!xml(&saved, PAGE).contains("pattFill"));
    assert_eq!(read(&saved)?.slides[0].shapes[0].fill, Some(0x6752e0));
    Ok(())
}

#[test]
fn vertical_axis_preserves_physical_margins_and_additive_rotation() -> Result<()> {
    for (vert, angle, expected) in [
        ("vert270", -80., [-26., 31., 94., 36.]),
        ("vert", 100., [-28., 33., 94., 36.]),
        ("horz", 10., [1., 2., 36., 94.]),
    ] {
        let props = format!(
            r#"<a:bodyPr vert="{vert}" rot="600000" lIns="12700" tIns="25400" rIns="38100" bIns="50800" anchor="ctr"/>"#
        );
        let shape = sp(3, "含糖率", 0).replace(r#"<a:bodyPr anchor="ctr"/>"#, &props);
        let mut deck = read(&fixture(&scene("sld", "", &shape, "")))?;
        let o = &mut deck.slides[0].shapes[0];
        let body = o.rich_text().unwrap();
        assert_eq!(body.angle(), angle);
        assert_eq!(body.line_box([0., 0., 40., 100.], o.inset, 1.), expected);
        o.text.push('新');
        o.sync_text();
        let saved = deck.bytes()?;
        assert!(xml(&saved, PAGE).contains(&props));
        let reopened = read(&saved)?;
        let o = &reopened.slides[0].shapes[0];
        assert_eq!(o.rich_text().unwrap().angle(), angle);
        assert!(o.text.ends_with('新'));
    }
    Ok(())
}

#[test]
fn translating_a_zero_width_line_keeps_exact_source_extents() -> Result<()> {
    for cx in [0, 1, 63, 123456789] {
        let ext = format!(r#"<a:ext cx="{cx}" cy="762000"/>"#);
        let line = sp(3, "", 0)
            .replace(r#"prst="rect""#, r#"prst="line""#)
            .replace(r#"<a:ext cx="2540000" cy="762000"/>"#, &ext);
        let mut deck = read(&fixture(&scene("sld", "", &line, "")))?;
        deck.slides[0].shapes[0].x += 3.25;
        let saved = deck.bytes()?;
        assert!(xml(&saved, PAGE).contains(&ext), "{ext}");
        assert_eq!(read(&saved)?.slides[0].shapes[0].x, 3.25);
    }
    Ok(())
}

#[test]
fn paragraph_stops_justify_and_tabs_remain_editable() -> Result<()> {
    let pp = r#"<a:pPr algn="just" marL="381000" indent="-381000" defTabSz="457200"><a:tabLst><a:tab pos="1524000" algn="l"/><a:tab pos="508000"/><a:tab pos="508000"/></a:tabLst></a:pPr>"#;
    let tree = sp(3, "\t引文\t\t署名", 0).replace("<a:p>", &format!("<a:p>{pp}"));
    let data = fixture(&scene("sld", "", &tree, ""));
    let mut deck = read(&data)?;
    let o = &mut deck.slides[0].shapes[0];
    let p = &o.rich_text().unwrap().paragraphs[0];
    assert!(p.justify);
    assert_eq!((p.left, p.indent, p.tab_interval), (30., -30., 36.));
    assert_eq!(p.tab_stops, [40., 120.]);
    o.text = o.text.replace("引文", "金句");
    o.sync_text();
    let saved = deck.bytes()?;
    let copy = read(&saved)?;
    assert!(copy.slides[0].shapes[0].text.starts_with("\t金句\t\t署名"));
    assert!(xml(&saved, PAGE).contains(pp));
    Ok(())
}

#[test]
fn symbol_math_is_display_only_and_keeps_rich_source_ranges() -> Result<()> {
    let original = "x=y \u{f0de} \u{f0d6}x \u{f0a3} z";
    let plain = sp(4, original, 0);
    let symbol = r#"<a:sym typeface="Symbol" charset="2"/>"#;
    let math = sp(3, original, 0).replace(
        r#"<a:rPr b="1" lang="zh-CN"/>"#,
        &format!(r#"<a:rPr b="1" lang="zh-CN">{symbol}</a:rPr>"#),
    );
    let data = fixture(&scene("sld", "", &(math + &plain), ""));
    let mut deck = read(&data)?;
    for (s, expected) in deck.slides[0].shapes.iter().zip(["x=y ⇒ √x ≤ z", original]) {
        let p = &s.rich_text().unwrap().paragraphs[0];
        let r = &p.runs[0];
        assert_eq!(&s.text[r.range.clone()], original);
        assert_eq!(r.display(&s.text[r.range.clone()]), expected);
        assert_eq!(&s.text[p.runs[1].range.clone()], "结尾");
    }
    let shape = &mut deck.slides[0].shapes[0];
    shape.text.push('。');
    shape.sync_text();
    let out = xml(&deck.bytes()?, PAGE);
    assert_eq!(out.matches(original).count(), 2);
    assert!(out.contains(symbol));
    Ok(())
}
