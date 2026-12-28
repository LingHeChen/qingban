use super::*;

#[test]
fn paste_special_preserves_destination_types_and_styles_after_reopen() -> Result<()> {
    let mut book = Book::read(Package::new(crate::Kind::Sheet.template().to_vec())?)?;
    let sh = &mut book.sheets[0];
    sh.paste((0, 0), "10\t=$A1+A$1+$A$1\t\n3\t4\t=B2*10")?;
    sh.paste((3, 4), "keep\t5\n42\t=7\nuntouched\t0")?;
    let mut bold = sh.style((0, 1));
    bold.bold = true;
    bold.fill = Some(0xacdcfe);
    sh.set_style((0, 1), bold);
    sh.set_style((1, 1), bold);
    sh.set_style((5, 4), bold);
    let (block, _) = sh.copy_block(&[], &[], (0, 0), (1, 2), None)?;
    let mut options = PasteOptions {
        kind: Paste::Formulas,
        transpose: true,
        skip_blanks: true,
    };
    assert_eq!(block.paste(sh, (3, 4), None, options)?, (true, (5, 5)));
    assert_eq!(sh.input((3, 4)), "keep");
    assert_eq!(sh.input((4, 4)), "=$A5+D$1+$A$1");
    assert_eq!(sh.input((5, 5)), "=E6*10");
    assert!(!sh.style((4, 4)).bold);
    options.kind = Paste::Formats;
    assert!(block.paste(sh, (3, 4), None, options)?.0);
    let back = Book::read(Package::new(book.bytes()?)?)?;
    let sh = &back.sheets[0];
    assert_eq!(sh.input((4, 4)), "=$A5+D$1+$A$1");
    assert_eq!(sh.style((4, 4)), bold);
    assert_eq!(sh.input((4, 5)), "=7");
    assert_eq!(sh.style((4, 5)), bold);
    assert_eq!(sh.input((5, 4)), "untouched");
    assert_eq!(sh.style((5, 4)), bold);
    Ok(())
}

#[test]
fn paste_special_transposes_quoted_tsv_and_checks_before_writing() -> Result<()> {
    let mut sh = Sheet::default();
    sh.set((2, 1), "保留".into());
    let options = PasteOptions {
        kind: Paste::Values,
        transpose: true,
        skip_blanks: true,
    };
    let rows = [4, 0, 2];
    let text = "A\t\"B\nB\"\t\n1\t=2\t3";
    assert_eq!(
        sh.paste_text_special((0, 1), text, Some(&rows), options)?,
        (true, (2, 2))
    );
    assert_eq!(sh.input((4, 1)), "A");
    assert_eq!(sh.input((4, 2)), "1");
    assert_eq!(sh.input((0, 1)), "B\nB");
    assert_eq!(sh.literal_text((0, 2)), "=2");
    assert!(!sh.is_formula((0, 2)));
    assert_eq!(sh.input((2, 1)), "保留");
    assert_eq!(sh.input((2, 2)), "3");
    let too_long = format!("替换\t{}", "x".repeat(32768));
    assert!(
        sh.paste_text_special((0, 1), &too_long, Some(&rows), options)
            .is_err()
    );
    assert_eq!(sh.input((4, 1)), "A");
    Ok(())
}
