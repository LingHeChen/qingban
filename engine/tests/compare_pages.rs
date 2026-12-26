use anyhow::Result;
use qingban_engine::{
    Body, Kind,
    compare::{
        self,
        structure::{Delta, Report},
        visual::{self, Book, Frame, Input, Summary},
    },
    native::{Note, Pdf},
};
use std::sync::atomic::AtomicBool;

const PDF: &[u8] = include_bytes!("../../examples/PDF改稿练习.pdf");
const WORD: &[u8] = include_bytes!("../../examples/春山漫步修订稿.docx");

fn books(a: &Body, b: &Body, stop: &AtomicBool) -> Result<[Book; 2]> {
    let read = |body| Input::capture(body)?.prepare(stop)?.book;
    Ok([read(a)?, read(b)?])
}

fn scan(books: &[Book; 2], stop: &AtomicBool) -> Result<Vec<Summary>> {
    visual::align(books, stop, |_, _| {})?
        .into_iter()
        .map(|pair| Ok(Frame::render(books, pair, stop)?.summary))
        .collect()
}

#[test]
fn inserted_page_does_not_mark_following_pages_and_reorder_is_a_move() -> Result<()> {
    let stop = AtomicBool::new(false);
    let a = Pdf::read(PDF)?;
    let mut b = a.clone();
    b.pages
        .insert(1, Pdf::read(Kind::Pdf.template())?.pages.remove(0));
    let pair = books(&Body::Pdf(a.clone()), &Body::Pdf(b), &stop)?;
    let pages = scan(&pair, &stop)?;
    assert_eq!(pages.len(), 3);
    assert_eq!(pages[1].pair.pages, [None, Some(1)]);
    assert_eq!(pages[2].pair.pages, [Some(1), Some(2)]);
    assert_eq!(pages.iter().filter(|s| s.changed()).count(), 1);
    let structure = Report::compare(&pair, &pages, &stop)?;
    assert!(
        structure
            .rows
            .iter()
            .all(|r| r.name != "旋转与裁切" || !r.delta.changed())
    );
    let mut b = a.clone();
    b.pages.swap(0, 1);
    let reordered = books(&Body::Pdf(a), &Body::Pdf(b), &stop)?;
    let pairs = visual::align(&reordered, &stop, |_, _| {})?;
    assert_eq!(pairs.len(), 2);
    assert_eq!(pairs.iter().filter(|s| s.moved).count(), 1);
    assert_eq!(pairs[0].pages, [Some(1), Some(0)]);
    let pages = pairs
        .into_iter()
        .map(|pair| Ok(Frame::render(&reordered, pair, &stop)?.summary))
        .collect::<Result<Vec<_>>>()?;
    let structure = Report::compare(&reordered, &pages, &stop)?;
    assert_eq!(
        structure
            .rows
            .iter()
            .filter(|r| r.delta == Delta::Moved)
            .count(),
        1,
        "{}",
        structure.summary()
    );
    Ok(())
}

#[test]
fn scan_and_pending_note_have_no_body_text_but_differ_on_the_page_and_in_the_report() -> Result<()>
{
    let stop = AtomicBool::new(false);
    let a = Pdf::read(Kind::Pdf.template())?;
    let mut b = a.clone();
    b.pages[0].notes.push(Note {
        x: 0.25,
        y: 0.3,
        inline: true,
        size: 18.,
        text: "Sign here".into(),
    });
    let a = Body::Pdf(a);
    let b = Body::Pdf(b);
    let prepared = Input::capture(&b)?.prepare(&stop)?;
    assert!(prepared.text.is_err());
    let pair = [Input::capture(&a)?.prepare(&stop)?.book?, prepared.book?];
    let pages = scan(&pair, &stop)?;
    assert!(!pages[0].regions.is_empty());
    assert!(pages[0].regions.iter().all(|r| r.visible == [false, true]));
    let st = Report::compare(&pair, &pages, &stop)?;
    assert!(
        st.rows
            .iter()
            .any(|r| r.name == "批注" && r.delta == Delta::Added),
        "{st:?}"
    );
    let bytes = visual::export_pdf(&pair, &pages, &st, ["A", "B"], None, &stop, |_, _| {})?;
    assert_eq!(Pdf::read(&bytes)?.pages.len(), 2);
    let cancel = AtomicBool::new(true);
    assert!(visual::align(&pair, &cancel, |_, _| {}).is_err());
    assert!(Frame::render(&pair, pages[0].pair, &cancel).is_err());
    Ok(())
}

#[test]
fn invisible_link_target_is_a_structural_change_even_when_both_pages_match() -> Result<()> {
    use lopdf::{Document, Object, dictionary};
    let input = |url: &str| -> Result<Body> {
        let mut d = Document::load_mem(Kind::Pdf.template())?;
        let page = d.page_iter().next().unwrap();
        let link=d.add_object(dictionary!{
            "Type"=>"Annot","Subtype"=>"Link","Rect"=>vec![40.into(),40.into(),140.into(),70.into()],
            "Border"=>vec![0.into(),0.into(),0.into()],
            "A"=>dictionary!{"S"=>"URI","URI"=>Object::string_literal(url)}
        });
        d.get_dictionary_mut(page)?
            .set("Annots", vec![Object::Reference(link)]);
        let mut bytes = vec![];
        d.save_to(&mut bytes)?;
        Body::read(Kind::Pdf, bytes)
    };
    let stop = AtomicBool::new(false);
    let pair = books(
        &input("https://example.org/old")?,
        &input("https://example.org/new")?,
        &stop,
    )?;
    let pages = scan(&pair, &stop)?;
    assert!(!pages[0].changed());
    let st = Report::compare(&pair, &pages, &stop)?;
    let link = st.rows.iter().find(|r| r.name == "外部链接").unwrap();
    assert_eq!(link.delta, Delta::Modified);
    assert!(link.label(0).contains("/old") && link.label(1).contains("/new"));
    assert_eq!(st.changes(), 1);
    Ok(())
}

#[test]
fn structural_word_change_and_same_text_across_formats() -> Result<()> {
    let word = Body::read(Kind::Word, WORD.to_vec())?;
    let mut revised = Body::read(Kind::Word, WORD.to_vec())?;
    let Body::Word(w) = &mut revised else {
        unreachable!()
    };
    w.lines[4].style.align = qingban_engine::Align::Right;
    let saved = word.bytes()?;
    let stop = AtomicBool::new(false);
    let pair = books(&word, &revised, &stop)?;
    let pages = scan(&pair, &stop)?;
    assert!(pages.iter().any(Summary::changed));
    let st = Report::compare(&pair, &pages, &stop)?;
    assert!(
        st.rows
            .iter()
            .any(|r| r.name == "段落" && r.delta == Delta::Modified)
    );
    assert!(
        st.rows
            .iter()
            .any(|r| r.name == "表格结构" && r.delta == Delta::Same)
    );
    let original = Body::read(Kind::Pdf, qingban_engine::export::pdf(&word)?)?;
    let pair = books(&original, &word, &stop)?;
    let pages = scan(&pair, &stop)?;
    assert!(pages.iter().all(|s| !s.changed()), "{pages:#?}");
    let st = Report::compare(&pair, &pages, &stop)?;
    assert!(st.mixed);
    assert_eq!(st.changes(), 0, "{}", st.summary());
    let pair = books(&original, &revised, &stop)?;
    let pages = scan(&pair, &stop)?;
    assert!(pages.iter().any(Summary::changed));
    let st = Report::compare(&pair, &pages, &stop)?;
    #[cfg(target_os = "macos")]
    assert!(
        st.rows.iter().any(|r| r.inferred
            && r.delta.changed()
            && r.sides[1].as_ref().is_some_and(|s| s.part == Some(4))),
        "{}",
        st.summary()
    );
    assert!(
        st.rows
            .iter()
            .all(|r| !matches!(r.delta, Delta::Removed | Delta::Added))
    );
    let text = |b| compare::Source::capture(b)?.read(&stop);
    let report =
        compare::Report::compare([text(&word)?, text(&revised)?], Default::default(), &stop)?;
    assert!(report.edits.is_empty());
    assert!(word.bytes()? == saved);
    Ok(())
}
