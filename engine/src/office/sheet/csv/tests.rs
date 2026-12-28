use super::*;
use Shift::*;

fn read(data: impl Into<Vec<u8>>) -> Result<Book> {
    Book::csv(data.into(), &LoadProgress::default())
}

#[test]
fn batch_insert_checks_index_before_allocating_and_keeps_ragged_rows_sparse() -> Result<()> {
    let stop = AtomicBool::new(false);
    check_fields(ROWS * 64)?;
    for (input, action, end) in [
        ("a\n".repeat(4097), InsertCol, (0, COLS - 2)),
        (",".repeat(COLS - 1), InsertRow, (4095, 0)),
    ] {
        let book = read(input.clone())?;
        let err = book
            .shifted_range(0, ((0, 0), end), action, &stop)
            .err()
            .unwrap();
        assert!(err.to_string().contains("索引"));
        assert_eq!(book.bytes()?, input.as_bytes());
    }
    let raw = format!("a,b,,\n{}", "c\n".repeat(5000));
    let book = read(raw.clone())?;
    let range = ((0, 1), (0, COLS - 4));
    let wider = book.shifted_range(0, range, InsertCol, &stop)?;
    assert_eq!(wider.sheets[0].extent(), (5000, COLS - 1));
    assert_eq!(
        wider.shifted_range(0, range, DeleteCol, &stop)?.bytes()?,
        raw.as_bytes()
    );
    Ok(())
}

#[test]
fn shifts_preserve_empty_records_mixed_eols_and_decimal_comma_on_reopen() -> Result<()> {
    for (raw, at, action, expected) in [
        ("a\n\nb", (2, 0), DeleteRow, "a\n\"\""),
        ("a,b\nx,", (0, 0), DeleteCol, "b\n\"\""),
        ("a\rb\n\nx", (1, 0), DeleteRow, "a\r\"\"\nx"),
        ("a,b\rx,\nx,y,", (0, 0), DeleteCol, "b\r\"\"\ny,"),
        (
            "id;price\r\n1;12,34",
            (0, 0),
            DeleteCol,
            "price\r\n\"12,34\"",
        ),
    ] {
        let shifted = read(raw)?.shifted(0, at, action)?;
        assert_eq!(shifted.bytes()?, expected.as_bytes());
        let saved = read(shifted.bytes()?)?;
        assert_eq!(saved.sheets[0].extent(), shifted.sheets[0].extent());
        assert_eq!(
            saved.sheets[0].input((1, 0)),
            shifted.sheets[0].input((1, 0))
        );
    }
    Ok(())
}

#[test]
fn pending_edits_keep_source_encoding_and_unselected_values() -> Result<()> {
    let stop = AtomicBool::new(false);
    let raw = "姓名;金额;尾列\r\n甲;\"一\r\n二\";\r\n乙;原文;";
    let changed = raw.replace("原文", "\"更改;后\"");
    for enc in [
        Encoding::Utf8Bom,
        Encoding::Utf16Le,
        Encoding::Utf16Be,
        Encoding::Gbk,
    ] {
        let bytes = |text: &str| -> Result<Vec<u8>> {
            let mut v = enc.bom().to_vec();
            enc.write(&mut v, text)?;
            assert_eq!(v.len(), enc.bom().len() + encoded_size(text, enc)?);
            Ok(v)
        };
        let mut book = read(bytes(raw)?)?;
        book.sheets[0].set((2, 1), "更改;后".into());
        let range = ((0, 1), (2, 3));
        let inserted = book.shifted_range(0, range, InsertCol, &stop)?;
        let reopened = read(inserted.bytes()?)?;
        assert_eq!(reopened.sheets[0].input((2, 4)), "更改;后");
        assert_eq!(
            reopened
                .shifted_range(0, range, DeleteCol, &stop)?
                .bytes()?,
            bytes(&changed)?
        );
    }
    // GBK C3 A9 denotes a different character from UTF-8 C3 A9.
    let original = b"\xd6\xd0,\xc3\xa9";
    let book = read(original.to_vec())?;
    let err = book.shifted(0, (0, 0), DeleteCol).err().unwrap();
    assert!(err.to_string().contains("GBK"));
    assert_eq!(book.bytes()?, original);
    Ok(())
}
