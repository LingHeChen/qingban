use super::*;

fn deck() -> Result<Deck> {
    let mut deck = Deck::read(Package::new(
        include_bytes!("../../../assets/blank.pptx").to_vec(),
    )?)?;
    deck.slides = (0..5).map(|_| Slide::blank()).collect();
    for (i, slide) in deck.slides.iter_mut().enumerate() {
        *slide.notes_mut().unwrap() = format!("发言 {i}");
    }
    deck.add_section(2, "演示 & 讨论")?;
    Ok(deck)
}

fn reopen(d: &Deck) -> Result<Deck> {
    Deck::read(Package::new(d.bytes()?)?)
}

#[test]
fn sections_follow_slides_notes_and_shows_through_edits() -> Result<()> {
    let mut d = deck()?;
    let show = d.set_custom_show(None, "开场与讨论", &[0, 3])?;
    let sections = d.sections().to_vec();
    let mut d = reopen(&d)?;
    assert_eq!(d.sections(), sections);
    assert_eq!(d.move_section(1, false)?, 0..3);
    assert_eq!(d.custom_pages(show), Some(vec![3, 1]));
    d.rename_section(1, "第一节 <开场>")?;
    assert_eq!(
        d.place_pages(&BTreeSet::from([1, 3]), 5, Some(1), true)?,
        Some(5..7)
    );
    d.insert_blank_after(2)?;
    d.remove_pages(&BTreeSet::from([0, 2, 3]))?;
    let mut d = reopen(&d)?;
    assert_eq!(d.sections()[0].pages, 0..1);
    assert_eq!(d.sections()[0].id, sections[1].id);
    assert_eq!(d.sections()[1].pages, 1..5);
    assert_eq!(d.sections()[1].name, "第一节 <开场>");
    assert_eq!(d.custom_pages(show), Some(vec![1, 0]));
    assert_eq!(d.slides[3].notes(), "发言 3");
    assert_eq!(d.slides[4].notes(), "发言 0");
    // Move the first page across the boundary without changing page order.
    d.place_pages(&BTreeSet::from([0]), 1, Some(1), false)?;
    let mut d = reopen(&d)?;
    assert_eq!(d.sections()[0].pages, 0..0);
    assert_eq!(d.sections()[1].pages, 0..5);
    d.remove_section(0)?;
    d.remove_section(0)?;
    let d = reopen(&d)?;
    assert!(!d.pkg.xml(PART)?.contains("sectionLst"));
    assert_eq!(d.slides.len(), 5);
    assert_eq!(d.custom_pages(show), Some(vec![1, 0]));
    Ok(())
}

#[test]
fn unknown_section_extensions_block_rearrangement_without_losing_edits() -> Result<()> {
    let pkg = Package::new(deck()?.bytes()?)?;
    let xml = pkg
        .xml(PART)?
        .replacen("</p14:section>", "<p14:extLst/></p14:section>", 1);
    let mut d = Deck::read(Package::new(
        pkg.save(Changes::from([(PART.to_owned(), xml.clone().into_bytes())]))?,
    )?)?;
    assert!(d.add_section(1, "新节").is_err());
    assert!(d.insert_blank_after(0).is_err());
    assert!(d.remove_pages(&BTreeSet::from([1])).is_err());
    assert_eq!(d.slides.len(), 5);
    *d.slides[0].notes_mut().unwrap() = "安全更改".into();
    let d = reopen(&d)?;
    assert_eq!(d.slides[0].notes(), "安全更改");
    assert_eq!(d.pkg.xml(PART)?, xml);
    Ok(())
}
