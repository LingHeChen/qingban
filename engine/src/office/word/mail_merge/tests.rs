use super::*;
use crate::Kind;

fn document(content: &str) -> Result<Word> {
    let pkg = Package::new(Kind::Word.template().to_vec())?;
    let mut changes = Changes::new();
    changes.insert(
        PART.into(),
        format!(r#"<w:document xmlns:w="{W}"><w:body>{content}<w:sectPr/></w:body></w:document>"#)
            .into_bytes(),
    );
    changes.insert("word/settings.xml".into(), format!(r#"<w:settings xmlns:w="{W}"><w:mailMerge><w:connectString w:val="recipients"/></w:mailMerge><w:zoom w:percent="100"/></w:settings>"#).into_bytes());
    changes.insert("word/_rels/settings.xml.rels".into(), br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/mailMergeSource" TargetMode="External" Target="file:///recipients.xlsx" Id="rId1"/></Relationships>"#.to_vec());
    Word::read(Package::new(pkg.save(changes)?)?)
}

#[test]
fn mail_merge_preserves_runs_cells_and_publishes_only_complete_batches() -> Result<()> {
    let word = document(
        r#"
        <w:p><w:r><w:rPr><w:b/></w:rPr><w:t>致 {{姓</w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>名}}，{{部门}}</w:t></w:r></w:p>
        <w:tbl><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:p>
        <w:fldSimple w:instr=" MERGEFIELD 姓名 "><w:r><w:rPr><w:color w:val="009966"/></w:rPr><w:t>示例</w:t></w:r></w:fldSimple>
        <w:r><w:t> → </w:t></w:r>
        <w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> MERGE</w:instrText></w:r><w:r><w:instrText>FIELD "部门" \* MERGEFORMAT</w:instrText></w:r>
        <w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>旧数据</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>
        </w:p></w:tc></w:tr></w:tbl>"#,
    )?;
    let stop = AtomicBool::new(false);
    let progress = AtomicUsize::new(0);
    let template = Arc::new(Template::read(&word, &stop)?);
    assert_eq!(template.fields(), &["姓名", "部门"]);
    let mut book = Book::read(Package::workbook(Kind::Sheet.template().to_vec())?)?;
    let sheet = &mut book.sheets[0];
    for (row, vals) in [
        ["通讯录", ""],
        ["姓名", "部门"],
        ["周 /?:*", "产品&设计\n<文档>\t组"],
        ["", ""],
        ["隐", "藏"],
        ["周 /?:*", ""],
    ]
    .iter()
    .enumerate()
    {
        for (col, &val) in vals.iter().enumerate() {
            sheet.set((row, col), val.into());
        }
    }
    sheet.set_rows_hidden(4..5, true)?;
    let headers = Headings::read(&book, 0, 1, &stop)?;
    let config = Mapping {
        rows: 2..6,
        columns: vec![0, 1],
        filename: Some(0),
    };
    let batch = template.prepare(&book, &headers, &config, &stop)?;
    assert_eq!(
        (
            batch.records().len(),
            batch.hidden,
            batch.skipped,
            batch.partial
        ),
        (2, 1, 1, 1)
    );
    assert_eq!(batch.records()[0].filename, "003-周.docx");
    assert_eq!(batch.records()[1].filename, "006-周.docx");
    assert_eq!(batch.empty_fields(1).collect::<Vec<_>>(), ["部门"]);
    book.sheets[0].set((2, 1), "=1/0".into());
    assert!(template.prepare(&book, &headers, &config, &stop).is_err());
    let expected = "致 周 /?:*，产品&设计\n<文档>\t组";
    assert_eq!(batch.preview(0).next().as_deref(), Some(expected));
    let single = batch.open_copy(0)?;
    assert_eq!(single.lines[0].text, expected);
    assert_eq!(single.lines[1].text, "周 /?:* → 产品&设计\n<文档>\t组");
    let xml = single.pkg.xml(PART)?;
    assert!(xml.contains("<w:b/>") && xml.contains("<w:i/>") && xml.contains("009966"));
    assert!(!xml.contains("MERGE") && !xml.contains("{{") && !xml.contains("旧数据"));
    assert!(
        !single
            .pkg
            .xml("word/_rels/settings.xml.rels")?
            .contains("recipients")
    );
    let settings = single.pkg.xml("word/settings.xml")?;
    assert!(!settings.contains("recipients") && settings.contains("zoom"));
    assert!(word.pkg.xml(PART)?.contains("MERGE"));
    assert!(word.pkg.xml("word/settings.xml")?.contains("recipients"));
    let parent = tempfile::tempdir()?;
    let stage = || batch.stage(parent.path(), &stop, &progress);
    drop(stage()?);
    assert_eq!(parent.path().read_dir()?.count(), 0);
    let path = stage()?.publish("邀请函.docx")?;
    assert_eq!(progress.load(Relaxed), 2);
    assert_eq!(path.read_dir()?.count(), 2);
    let saved = Word::read(Package::new(fs::read(path.join("003-周.docx"))?)?)?;
    assert_eq!(saved.lines[0].text, expected);
    assert_ne!(stage()?.publish("邀请函.docx")?, path);
    stop.store(true, Relaxed);
    assert!(stage().is_err());
    assert_eq!(parent.path().read_dir()?.count(), 2);
    Ok(())
}

#[test]
fn mail_merge_rejects_recipient_fields_in_text_boxes_but_allows_static_boxes() -> Result<()> {
    let stop = AtomicBool::new(false);
    let read = |content: &str| {
        let doc = document(&format!(
            r#"<w:p><w:r><w:t>{{{{姓名}}}}</w:t></w:r></w:p>
            <w:p><w:r><w:pict xmlns:v="urn:schemas-microsoft-com:vml"><v:shape><v:textbox>
            <w:txbxContent><w:p>{content}</w:p></w:txbxContent>
            </v:textbox></v:shape></w:pict></w:r></w:p>"#
        ))?;
        Template::read(&doc, &stop)
    };
    for field in [
        r#"<w:fldSimple w:instr="MERGEFIELD 姓名"><w:r><w:t>旧姓名</w:t></w:r></w:fldSimple>"#,
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>
        <w:r><w:instrText> MERGE</w:instrText></w:r><w:r><w:instrText>FIELD 姓名 </w:instrText></w:r>
        <w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>旧姓名</w:t></w:r>
        <w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
        "<w:r><w:t>{</w:t></w:r><w:r><w:t>{姓名}}</w:t></w:r>",
    ] {
        let err = read(field).err().context("文本框中的合并域未被拦截")?;
        assert!(err.to_string().contains("文本框"));
    }
    let plain = read(
        r#"<w:r><w:t>第</w:t></w:r><w:fldSimple w:instr="PAGE"><w:r><w:t>1</w:t></w:r></w:fldSimple>"#,
    )?;
    assert_eq!(plain.fields(), &["姓名"]);
    Ok(())
}

#[test]
fn mail_merge_requires_explicit_matching_for_ambiguous_columns_and_rejects_unsafe_fields()
-> Result<()> {
    let stop = AtomicBool::new(false);
    let word = document("<w:p><w:r><w:t>{{姓名}}</w:t></w:r></w:p>")?;
    let template = Arc::new(Template::read(&word, &stop)?);
    let book = Book::csv(
        "姓名,姓名\n甲,乙\n".as_bytes().to_vec(),
        &Default::default(),
    )?;
    let h = Headings::read(&book, 0, 0, &stop)?;
    assert!(h.matching("姓名").is_none());
    let mut m = Mapping {
        rows: 1..2,
        columns: vec![],
        filename: None,
    };
    assert!(template.prepare(&book, &h, &m, &stop).is_err());
    m.columns.push(1);
    let batch = template.prepare(&book, &h, &m, &stop)?;
    assert_eq!(batch.open_copy(0)?.lines[0].text, "乙");
    m.rows = 0..1;
    assert!(template.prepare(&book, &h, &m, &stop).is_err());
    let unsupported = document(
        r#"<w:p><w:fldSimple w:instr="MERGEFIELD 姓名 \b abc"><w:r><w:t>旧</w:t></w:r></w:fldSimple></w:p>"#,
    )?;
    assert!(Template::read(&unsupported, &stop).is_err());
    Ok(())
}
