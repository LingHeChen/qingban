use super::*;
use crate::Kind;
use ReviewChange::{AddComment, AddLink, Bookmark, Comment, Link};

fn source() -> Result<Word> {
    let mut d = Word::read(Package::new(Kind::Word.template().to_vec())?)?;
    d.paste_paragraphs(0, 0..0, "查阅使用指南与示例\n下一节");
    let old = d.lines[0].style;
    d.lines[0].format(3..6, old, Style { bold: true, ..old });
    Ok(d)
}
fn reopen(d: &Word) -> Result<Word> {
    Word::read(Package::new(d.bytes()?)?)
}
#[test]
fn word_review_links_keep_styles_and_shared_destinations() -> Result<()> {
    let mut d = source()?;
    let span = TextSpan::new((0, 2), (0, 6));
    let target = "https://example.org/guide?abc=1&a=b";
    d.change_review(AddLink {
        span,
        target: target.into(),
        label: String::new(),
    })?;
    let mut d = reopen(&d)?;
    let review = d.review()?;
    assert_eq!(review.links[0].target, target);
    assert_eq!(review.links[0].span, span);
    assert_eq!(d.lines[0].review_marks()[0].range, 2..6);
    assert!(!d.lines[0].style_at(2).bold);
    assert!(d.lines[0].style_at(3).bold);
    assert!(!d.lines[0].style_at(6).bold);
    let xml = d.pkg.xml(PART)?;
    let original = &xml[review.links[0].node.clone()];
    let xml = xml.replace(original, &format!("{original}{original}"));
    d = Word::read(Package::new(
        d.pkg
            .save(Changes::from([(PART.to_owned(), xml.into_bytes())]))?,
    )?)?;
    d.change_review(Bookmark {
        span: TextSpan::new((1, 0), (1, 0)),
        name: "下一节".into(),
    })?;
    d.change_review(Link {
        index: 0,
        target: Some("#下一节".into()),
    })?;
    let mut d = reopen(&d)?;
    let review = d.review()?;
    assert_eq!(review.links[0].target, "#下一节");
    assert_eq!(review.links[1].target, target);
    assert_eq!(review.bookmarks[0].at, (1, 0));
    let before = d.bytes()?;
    assert!(
        d.change_review(Link {
            index: 1,
            target: Some("file:///tmp/example".into())
        })
        .is_err()
    );
    assert_eq!(d.bytes()?, before);
    d.change_review(Link {
        index: 1,
        target: None,
    })?;
    let d = reopen(&d)?;
    assert_eq!(d.review()?.links.len(), 1);
    assert_eq!(d.lines[0].text, "查阅使用指南使用指南与示例");
    assert!(d.lines[0].style_at(7).bold);
    Ok(())
}

#[test]
fn word_review_comments_round_trip_without_losing_body_or_replies() -> Result<()> {
    let mut d = source()?;
    let span = TextSpan::new((0, 1), (0, 6));
    d.change_review(AddComment {
        span,
        author: "轻办".into(),
        text: "请核对 <A> & B".into(),
    })?;
    let mut d = reopen(&d)?;
    let review = d.review()?;
    let note = &review.comments[0];
    assert_eq!(note.span, Some(span));
    assert_eq!(note.text, "请核对 <A> & B");
    assert_eq!(note.author, "轻办");
    assert!(note.editable);
    let id = note.id;
    let xml = d.pkg.xml(PART)?;
    d.change_review(Comment {
        id,
        text: Some("已核对\n同意".into()),
    })?;
    let mut d = reopen(&d)?;
    assert_eq!(d.pkg.xml(PART)?, xml);
    assert_eq!(d.review()?.comments[0].text, "已核对\n同意");
    let extended = d.pkg.save(Changes::from([(
        "word/commentsExtended.xml".to_owned(),
        b"<threads/>".to_vec(),
    )]))?;
    let mut guarded = Word::read(Package::new(extended.clone())?)?;
    assert!(guarded.review()?.comments_read_only);
    assert!(guarded.change_review(Comment { id, text: None }).is_err());
    assert_eq!(guarded.bytes()?, extended);
    d.change_review(Comment { id, text: None })?;
    let d = reopen(&d)?;
    assert!(d.review()?.comments.is_empty());
    assert!(!d.pkg.xml(PART)?.contains("commentReference"));
    assert_eq!(d.lines[0].text, "查阅使用指南与示例");
    assert!(d.lines[0].style_at(4).bold);
    Ok(())
}

#[test]
fn word_review_resolve_insert_delete_preserves_style_and_refuses_complex() -> Result<()> {
    let xml = format!(
        r#"<w:document xmlns:w="{W}"><w:body>
     <w:p><w:r><w:t>首</w:t></w:r>
      <w:del w:id="1" w:author="乙"><w:r><w:rPr><w:b/></w:rPr><w:delText xml:space="preserve"> 原文 &amp; </w:delText></w:r></w:del>
      <w:ins w:id="2" w:author="甲"><w:r><w:t>新增</w:t></w:r></w:ins>
      <w:r><w:t>末</w:t></w:r></w:p>
      <w:p><w:ins w:id="3"><w:r><w:fldChar w:fldCharType="begin"/></w:r></w:ins></w:p>
    </w:body></w:document>"#
    );
    let pkg = Package::new(Kind::Word.template().to_vec())?;
    let mut d = Word::read(Package::new(
        pkg.save(Changes::from([(PART.into(), xml.into_bytes())]))?,
    )?)?;
    let review = d.review()?;
    assert_eq!(review.revisions.len(), 3);
    assert!(!review.can_resolve_all());
    assert!(d.resolve_all_revisions(&review, true).is_err());
    assert!(d.lines[0].has_revisions());
    assert_eq!(d.lines[0].text, "首新增末");
    assert_eq!(review.revisions[0].text, " 原文 & ");
    assert!(!review.revisions[2].editable);
    assert!(d.resolve_revision(&review.revisions[2], true).is_err());
    let mut accepted = d.clone();
    for _ in 0..2 {
        accepted.resolve_revision(&accepted.review()?.revisions[0], true)?;
    }
    assert_eq!(reopen(&accepted)?.lines[0].text, "首新增末");
    d.resolve_revision(&review.revisions[0], false)?;
    assert!(d.resolve_revision(&review.revisions[1], false).is_err());
    d.resolve_revision(&d.review()?.revisions[0], false)?;
    let d = reopen(&d)?;
    assert_eq!(d.lines[0].text, "首 原文 & 末");
    assert!(d.lines[0].style_at(2).bold);
    assert!(!d.lines[0].style_at(0).bold);
    assert_eq!(d.review()?.revisions.len(), 1);
    Ok(())
}

#[test]
fn word_review_batch_restores_adjacent_changes_in_order() -> Result<()> {
    let xml = format!(
        r#"<w:document xmlns:w="{W}"><w:body>
     <w:p><w:r><w:t>首🌍</w:t></w:r>
      <w:del w:id="1"><w:r><w:delText>第一</w:delText></w:r></w:del>
      <w:del w:id="2"><w:r><w:rPr><w:b/></w:rPr><w:delText>第二</w:delText></w:r></w:del>
      <w:ins w:id="3"><w:r><w:t>替换</w:t></w:r></w:ins>
      <w:r><w:t>末</w:t></w:r></w:p>
      <w:p><w:r><w:t>中间段</w:t></w:r></w:p>
      <w:p><w:ins w:id="4"><w:r><w:t>新增</w:t></w:r></w:ins></w:p>
    </w:body></w:document>"#
    );
    let pkg = Package::new(Kind::Word.template().to_vec())?;
    let mut d = Word::read(Package::new(
        pkg.save(Changes::from([(PART.into(), xml.into_bytes())]))?,
    )?)?;
    let r = d.review()?;
    assert!(r.can_resolve_all());
    let mut accept = d.clone();
    accept.resolve_all_revisions(&r, true)?;
    let accept = reopen(&accept)?;
    assert!(accept.review()?.revisions.is_empty());
    assert_eq!(accept.lines[0].text, "首🌍替换末");
    assert_eq!(accept.lines[2].text, "新增");
    d.resolve_all_revisions(&r, false)?;
    assert!(d.resolve_all_revisions(&r, true).is_err());
    let d = reopen(&d)?;
    assert!(d.review()?.revisions.is_empty());
    assert_eq!(d.lines[0].text, "首🌍第一第二末");
    assert!(d.lines[0].style_at(4).bold);
    assert_eq!(d.lines[1].text, "中间段");
    assert!(d.lines[2].text.is_empty());
    Ok(())
}

#[test]
fn word_review_record_edits_are_native_atomic_and_keep_original_runs() -> Result<()> {
    let mut d = source()?;
    let text = d.lines[0].text.clone();
    assert!(d.lines[0].can_record());
    let p = &mut d.lines[0];
    p.text = "查阅版本6与示例".into();
    p.record_edit(text.clone(), 5, "轻办")?;
    let prev = p.text.clone();
    p.text = "查阅版本6.1与示例".into();
    p.record_edit(prev, 7, "轻办")?;
    let prev = p.text.clone();
    p.text.push_str(" 🌎");
    p.record_edit(prev, 13, "轻办")?;
    let second = d.lines[1].text.clone();
    d.lines[1].text.clear();
    d.lines[1].record_edit(second.clone(), 0, "轻办")?;
    let r = d.review()?;
    assert!(r.can_resolve_all());
    assert_eq!(r.revisions.len(), 4);
    assert_eq!(r.revisions[0].kind, RevisionKind::Delete);
    assert_eq!(r.revisions[0].text, "使用指南");
    assert_eq!(r.revisions[1].text, "版本6.1");
    assert_eq!(r.revisions[2].text, " 🌎");
    assert_eq!(r.revisions[3].text, second);
    assert_eq!(r.revisions[0].author, "轻办");
    assert!(r.revisions[0].date.ends_with('Z'));
    let mut rejected = reopen(&d)?;
    assert!(!rejected.lines[0].can_record());
    rejected.resolve_all_revisions(&rejected.review()?, false)?;
    let rejected = reopen(&rejected)?;
    assert_eq!(rejected.lines[0].text, text);
    assert_eq!(rejected.lines[1].text, second);
    assert!(rejected.lines[0].style_at(3).bold);
    assert!(!rejected.lines[0].style_at(1).bold);
    let mut accepted = reopen(&d)?;
    accepted.resolve_all_revisions(&accepted.review()?, true)?;
    assert_eq!(reopen(&accepted)?.lines[0].text, "查阅版本6.1与示例 🌎");
    assert!(accepted.lines[1].text.is_empty());
    assert!(accepted.lines[0].can_record());
    Ok(())
}

#[test]
fn word_review_record_repeated_characters_cancel_and_protect_complex() -> Result<()> {
    let mut d = source()?;
    d.lines[0].text = "aab".into();
    d = reopen(&d)?;
    let line = &mut d.lines[0];
    line.text = "aaab".into();
    line.record_edit("aab".into(), 1, "轻办")?;
    let r = d.review()?;
    assert_eq!(r.revisions[0].span.start, (0, 0));
    d.lines[0].text = "aab".into();
    d.lines[0].record_edit("aaab".into(), 0, "轻办")?;
    assert!(d.review()?.revisions.is_empty());
    d.change_review(AddLink {
        span: TextSpan::new((0, 0), (0, 1)),
        target: "https://example.org".into(),
        label: String::new(),
    })?;
    let line = &mut d.lines[0];
    assert!(!line.can_record());
    line.text.clear();
    assert!(line.record_edit("aab".into(), 0, "轻办").is_err());
    assert_eq!(reopen(&d)?.lines[0].text, "aab");
    Ok(())
}
