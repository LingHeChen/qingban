use super::*;
#[path = "../../../engine/tests/support/word_form.rs"]
mod sample;

fn open(count: usize) -> Harness {
    let mut h = Harness::new();
    h.size = vec2(1240., 1450.);
    h.app.add(
        "form.docx".into(),
        None,
        Body::read(Kind::Word, sample::form(count)).unwrap(),
    );
    h.idle();
    h
}

#[test]
fn word_form_has_one_outline_per_cell_at_different_zooms() {
    let mut h = open(30);
    for zoom in [0.55, 1.25, 1.] {
        h.app.tabs[0].view.zoom = zoom;
        h.idle();
        let scene = h.rendered();
        let s = 1.28 * zoom;
        let mut logos = 0;
        let mut rules = Vec::new();
        for item in &scene.shapes {
            match &item.shape {
                Primitive::Picture(rect, _) if (rect.width() / s - 120.).abs() < 0.1 => logos += 1,
                Primitive::Quad { rect, fill, .. }
                    if *fill == rgb(0) && (rect.width() / s - 450.5).abs() < 0.1 =>
                {
                    rules.push(rect.top())
                }
                _ => {}
            }
        }
        assert_eq!(logos, 1);
        assert_eq!(
            rules.len(),
            2,
            "there should be no border between paragraphs in the last cell"
        );
        assert!(((rules[1] - rules[0]) / s - 480.5).abs() < 0.1);
        let (a, b) = (
            h.painted("Code", Rect::EVERYTHING).unwrap(),
            h.painted("Date", Rect::EVERYTHING).unwrap(),
        );
        assert!((b.x - a.x) / s > 218.);
    }
    let code = h.painted("Code", Rect::EVERYTHING).unwrap();
    h.click(code.x + 118., code.y);
    h.text("QA");
    assert_eq!(h.word().lines[2].text, "QA");
    let row = h.painted("Row008", Rect::EVERYTHING).unwrap();
    h.click(row.x + 110., row.y);
    h.text("+");
    assert_eq!(h.word().lines[12].text, "Row008+");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.word().lines[12].text, "Row008");
    let Body::Word(saved) = Body::read(Kind::Word, h.tab().body.bytes().unwrap()).unwrap() else {
        unreachable!()
    };
    assert_eq!(saved.lines[2].text, "QA");
    assert_eq!(saved.lines[2].style.font, Some("Georgia"));
    assert!(saved.lines[2].style.bold);
    assert_eq!(saved.lines[12].text, "Row008");
}

#[test]
fn word_form_continuation_remains_editable_and_uses_the_same_width() {
    let mut h = open(55);
    h.app.tabs[0].view.zoom = 0.55;
    h.idle();
    let start = h.painted("Row000", Rect::EVERYTHING).unwrap();
    let last = h.painted("Row054", Rect::EVERYTHING).unwrap();
    assert!((last.x - start.x).abs() < 0.05);
    assert!(last.y - start.y > 55. * 16. * 0.55 * 1.28);
    h.click(last.x + 25., last.y);
    h.text("X");
    assert_eq!(h.word().lines[58].text, "Row054X");
}

#[test]
fn word_repeated_heading_is_a_view_of_the_original_row() {
    let mut h = open(55);
    h.app.tabs[0].view.zoom = 0.55;
    h.idle();
    let mut headings: Vec<_> = h
        .rendered()
        .shapes
        .iter()
        .filter_map(|item| {
            let Primitive::Text(t) = &item.shape else {
                return None;
            };
            (t.paragraph.text() == "Code").then_some(t.visual_bounding_rect().center())
        })
        .collect();
    headings.sort_by(|a, b| a.y.total_cmp(&b.y));
    assert_eq!(headings.len(), 2);
    assert!((headings[0].x - headings[1].x).abs() < 0.1);
    h.click(headings[1].x, headings[1].y);
    h.text("Z");
    assert_eq!(h.word().lines[1].text, "ZCode");
    assert_eq!(h.word().lines.len(), 60);
    h.idle();
    assert_eq!(
        h.rendered()
            .shapes
            .iter()
            .filter(|s| matches!(&s.shape,Primitive::Text(t) if t.paragraph.text()=="ZCode"))
            .count(),
        2
    );
}

#[test]
fn word_one_editable_paragraph_can_flow_between_columns() {
    let mut h = Harness::new();
    h.size = vec2(1000., 1100.);
    h.app.add(
        "sections.docx".into(),
        None,
        Body::read(Kind::Word, sample::columns()).unwrap(),
    );
    h.idle();
    let f = h.rendered();
    let block = f
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Primitive::Text(t) if t.paragraph.text().starts_with("line00") => Some(t),
            _ => None,
        })
        .unwrap();
    let rows = &block.paragraph.rows;
    assert_eq!(rows.len(), 20);
    let second = rows.windows(2).position(|w| w[1].y < w[0].y).unwrap() + 1;
    let row = &rows[second];
    let x = row.x_for(row.start());
    assert!(x > 100.);
    let at = block.origin + vec2(x + 1., row.y + row.height * 0.5);
    h.click(at.x, at.y);
    h.text("X");
    let expected = format!("Xline{second:02}");
    assert!(h.word().lines[1].text.contains(&expected));
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(!h.word().lines[1].text.contains(&expected));
    let close = h.painted("Closing", Rect::EVERYTHING).unwrap();
    h.click(close.x, close.y);
    h.text("!");
    assert!(h.word().lines[2].text.contains('!'));
}

#[test]
fn word_inline_math_and_notes_keep_text_offsets() {
    let mut h = Harness::new();
    h.size = vec2(900., 900.);
    h.app.add(
        "objects.docx".into(),
        None,
        Body::read(Kind::Word, sample::objects(2)).unwrap(),
    );
    h.idle();
    let at = |h: &mut Harness, s: &str| h.painted(s, Rect::EVERYTHING).unwrap();
    let body = at(&mut h, "LeftRight");
    let end = at(&mut h, "i  EndRemark");
    let foot = at(&mut h, "1  Foot000");
    assert!(body.y < end.y && end.y < foot.y);
    let f = h.rendered();
    let mut width = 0.;
    let mut click = None;
    for item in &f.shapes {
        if let Primitive::Text(t) = &item.shape
            && t.paragraph.text() == "LeftRight"
        {
            let row = &t.paragraph.rows[0];
            assert_eq!(row.objects.len(), 2);
            width = row.objects[0].2.x;
            click = Some(t.origin.x + row.x_for(2));
            assert!(row.x_for(4) - row.x_for(3) > width);
        }
    }
    assert!(width > 8.);
    h.click(click.unwrap(), body.y);
    h.text("X");
    assert_eq!(h.word().lines[0].text, "LeXftRight");
    assert_eq!(h.word().lines[0].drawings[0].at, 5);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.word().lines[0].drawings[0].at, 4);
}

#[test]
fn word_vertical_merge_keeps_neighbouring_rows_and_caret_aligned() {
    let mut h = Harness::new();
    h.size = vec2(1100., 1180.);
    h.app.add(
        "merged.docx".into(),
        None,
        Body::read(Kind::Word, sample::merged_report()).unwrap(),
    );
    h.idle();
    for zoom in [0.8, 1.15] {
        h.app.tabs[0].view.zoom = zoom;
        h.idle();
        let top = h.painted("Top", Rect::EVERYTHING).unwrap();
        let bottom = h.painted("Bottom", Rect::EVERYTHING).unwrap();
        let next = h.painted("Next", Rect::EVERYTHING).unwrap();
        let spacing = (bottom.y - top.y) / (zoom * 1.28);
        assert!(
            (spacing - 30.5).abs() < 0.05,
            "spacing {spacing}, zoom {zoom}"
        );
        assert!(next.y - top.y > 200. * zoom * 1.28);
    }
    let entry = h.painted("Gamma", Rect::EVERYTHING).unwrap();
    h.click(entry.x + 60., entry.y);
    h.text("B");
    assert_eq!(h.word().lines[2].text, "GammaB");
    assert!(h.word().lines[4].text.is_empty());
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.word().lines[2].text, "Gamma");
    let top = h.painted("Top", Rect::EVERYTHING).unwrap();
    h.click(top.x + 50., top.y);
    h.key(Key::ArrowRight, Modifiers::NONE);
    assert_eq!(h.tab().view.index, 5);
    h.key(Key::ArrowLeft, Modifiers::NONE);
    assert_eq!(h.tab().view.index, 3);
    h.key(Key::ArrowDown, Modifiers::NONE);
    h.text("X");
    assert!(h.word().lines[5].text.contains('X'));
    assert!(h.word().lines[4].text.is_empty());
}
