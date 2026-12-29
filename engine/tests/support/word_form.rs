//! Synthetic form shared by the desktop and engine regression suites.
//! No personal document, cached preview, or machine-specific font is needed.
use std::io::{Cursor, Write};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
pub fn form(count: usize) -> Vec<u8> {
    let paragraphs=(0..count).map(|i|format!(
        r#"<w:p><w:pPr><w:pStyle w:val="Entry"/></w:pPr><w:r><w:t>Row{i:03}</w:t></w:r></w:p>"#
    )).collect::<String>();
    let body = format!(
        r#"<w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>
    <w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:sz w:val="32"/></w:rPr><w:t>Journal</w:t></w:r></w:p>
    <w:tbl><w:tblPr><w:tblW w:w="9000" w:type="dxa"/><w:tblInd w:w="320" w:type="dxa"/>
        <w:tblBorders><w:top w:val="single"/><w:bottom w:val="single"/><w:left w:val="single"/>
        <w:right w:val="single"/><w:insideH w:val="single"/><w:insideV w:val="single"/></w:tblBorders>
        <w:tblCellMar><w:start w:type="dxa" w:w="120"/></w:tblCellMar>
    </w:tblPr><w:tblGrid><w:gridCol w:w="1800"/><w:gridCol w:w="3000"/><w:gridCol w:w="4200"/></w:tblGrid>
    <w:tr><w:trPr><w:trHeight w:val="620" w:hRule="atLeast"/><w:tblHeader/></w:trPr>
    <w:tc><w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>Code</w:t></w:r></w:p></w:tc>
    <w:tc><w:p><w:pPr><w:rPr><w:rFonts w:ascii="Georgia" w:eastAsia="Georgia"/><w:b/></w:rPr></w:pPr></w:p></w:tc><w:tc><w:p><w:pPr><w:ind w:firstLineChars="200"/></w:pPr><w:r><w:t>Date</w:t></w:r></w:p></w:tc></w:tr>
    <w:tr><w:tc><w:tcPr><w:gridSpan w:val="3"/></w:tcPr>{paragraphs}</w:tc></w:tr>
    </w:tbl><w:p/><w:sectPr><w:headerReference w:type="default" r:id="h"/><w:footerReference w:type="default" r:id="f"/>
    <w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="800" w:bottom="900" w:left="720" w:right="720" w:header="600" w:footer="400"/>
    <w:docGrid w:type="lines" w:linePitch="320"/></w:sectPr></w:body></w:document>"#
    );
    package(body)
}

pub fn columns() -> Vec<u8> {
    let rows = (0..20)
        .map(|i| format!("<w:t>line{i:02}</w:t>"))
        .collect::<Vec<_>>()
        .join("<w:br/>");
    let margins = r#"<w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720"/>"#;
    package(format!(
        r#"<w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>
    <w:p><w:pPr><w:sectPr><w:footerReference w:type="default" r:id="f"/>
      <w:pgSz w:w="5000" w:h="6000"/>{margins}</w:sectPr></w:pPr><w:r><w:t>Opening</w:t></w:r></w:p>
    <w:p><w:pPr><w:spacing w:line="280" w:lineRule="exact"/></w:pPr><w:r>{rows}</w:r></w:p>
    <w:p><w:r><w:t>Closing</w:t></w:r></w:p>
    <w:sectPr><w:pgSz w:w="6000" w:h="5000" w:orient="landscape"/>{margins}
      <w:cols w:num="2" w:space="400"/></w:sectPr></w:body></w:document>"#
    ))
}

pub fn package(body: String) -> Vec<u8> {
    let parts=[
        ("[Content_Types].xml",r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
        <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
        <Default Extension="png" ContentType="image/png"/><Default Extension="xml" ContentType="application/xml"/>
        <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
        <Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/>
        <Override PartName="/word/footer1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml"/>
        </Types>"#.into()),
        ("_rels/.rels",format!(r#"<Relationships xmlns="{REL}"><Relationship Type="{R}/officeDocument" Id="doc" Target="word/document.xml"/></Relationships>"#)),
        ("word/document.xml",body),
        ("word/numbering.xml",format!(r#"<w:numbering xmlns:w="{W}">
          <w:abstractNum w:abstractNumId="3">
            <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1)"/>
              <w:pPr><w:ind w:left="360" w:hanging="360"/></w:pPr></w:lvl>
            <w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%1.%2)"/>
              <w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl>
          </w:abstractNum>
          <w:num w:numId="2"><w:abstractNumId w:val="3"/></w:num>
          <w:num w:numId="4"><w:abstractNumId w:val="3"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="7"/></w:lvlOverride></w:num>
        </w:numbering>"#)),
        ("word/theme/theme1.xml",r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
          <a:themeElements><a:fontScheme><a:majorFont><a:latin typeface="Georgia"/></a:majorFont>
          <a:minorFont><a:latin typeface="Courier New"/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"#.into()),
        ("word/styles.xml",format!(r#"<w:styles xmlns:w="{W}">
        <w:style w:type="paragraph" w:styleId="Bilingual"><w:rPr><w:rFonts w:asciiTheme="minorHAnsi" w:hAnsi="Georgia" w:eastAsia="宋体"/></w:rPr></w:style>
        <w:style w:type="character" w:styleId="Base"><w:rPr><w:b/><w:color w:val="123456"/></w:rPr></w:style>
        <w:style w:type="character" w:styleId="Em"><w:basedOn w:val="Base"/><w:rPr><w:i/></w:rPr></w:style>
        <w:style w:type="paragraph" w:styleId="Normal"><w:rPr><w:sz w:val="20"/></w:rPr></w:style>
        <w:style w:type="paragraph" w:styleId="Entry"><w:basedOn w:val="Normal"/></w:style>
        <w:style w:type="paragraph" w:styleId="Logo"><w:pPr><w:pBdr><w:bottom w:val="single" w:sz="8" w:space="2"/></w:pBdr></w:pPr></w:style></w:styles>"#)),
        ("word/settings.xml",format!(r#"<w:settings xmlns:w="{W}"><w:compat><w:adjustLineHeightInTable/>
            <w:compatSetting w:name="compatibilityMode" w:val="14"/></w:compat></w:settings>"#)),
        ("word/_rels/document.xml.rels",format!(r#"<Relationships xmlns="{REL}"><Relationship Type="{R}/header" Id="h" Target="header1.xml"/>
            <Relationship Type="{R}/image" Id="pic" Target="media/logo.png"/>
            <Relationship Type="{R}/numbering" Id="num" Target="numbering.xml"/>
            <Relationship Type="{R}/footer" Id="f" Target="footer1.xml"/></Relationships>"#)),
        ("word/header1.xml",format!(r#"<w:hdr xmlns:w="{W}" xmlns:r="{R}" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
            <w:p><w:pPr><w:pStyle w:val="Logo"/></w:pPr><w:r><w:drawing><wp:inline><wp:extent cx="1524000" cy="304800"/>
            <a:graphic><a:graphicData><a:blip r:embed="logo"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p></w:hdr>"#)),
        ("word/_rels/header1.xml.rels",format!(r#"<Relationships xmlns="{REL}"><Relationship Type="{R}/image" Id="logo" Target="media/logo.png"/></Relationships>"#)),
        ("word/footer1.xml",format!(r#"<w:ftr xmlns:w="{W}"><w:p><w:r><w:t>Sheet-</w:t></w:r>
        <w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> PAGE </w:instrText></w:r>
        <w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t>/</w:t></w:r>
        <w:fldSimple w:instr=" NUMPAGES "><w:r><w:t>99</w:t></w:r></w:fldSimple></w:p></w:ftr>"#)),
    ];
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default();
    for (name, s) in parts {
        out.start_file(name, opts).unwrap();
        out.write_all(s.as_bytes()).unwrap();
    }
    out.start_file("word/media/logo.png", opts).unwrap();
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(20, 4)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    out.write_all(&png.into_inner()).unwrap();
    out.finish().unwrap().into_inner()
}

/// Two paragraph-relative logos followed by an editable inline picture.
/// Asymmetric margins distinguish centering on the page from the text area.
pub fn picture_cover() -> Vec<u8> {
    let graphic =
        r#"<a:graphic><a:graphicData><a:blip r:embed="pic"/></a:graphicData></a:graphic>"#;
    let spacing =
        r#"<w:pPr><w:spacing w:before="0" w:after="0" w:line="400" w:lineRule="exact"/></w:pPr>"#;
    package(format!(
        r#"<w:document xmlns:w="{W}" xmlns:r="{R}"
        xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
        xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><w:body>
        <w:p>{spacing}</w:p>
        <w:p>{spacing}<w:r><w:drawing><wp:anchor>
          <wp:positionH relativeFrom="margin"><wp:posOffset>889000</wp:posOffset></wp:positionH>
          <wp:positionV relativeFrom="paragraph"><wp:posOffset>12700</wp:posOffset></wp:positionV>
          <wp:extent cx="1016000" cy="152400"/><wp:wrapNone/>{graphic}
        </wp:anchor></w:drawing></w:r></w:p>
        <w:p>{spacing}<w:r><w:drawing><wp:anchor>
          <wp:positionH relativeFrom="page"><wp:align>center</wp:align></wp:positionH>
          <wp:positionV relativeFrom="paragraph"><wp:posOffset>25400</wp:posOffset></wp:positionV>
          <wp:extent cx="762000" cy="152400"/><wp:wrapNone/>{graphic}
        </wp:anchor></w:drawing></w:r></w:p>
        <w:p>{spacing}<w:r><w:drawing><wp:inline>
          <wp:extent cx="508000" cy="152400"/>{graphic}
        </wp:inline></w:drawing></w:r></w:p>
        <w:sectPr><w:pgSz w:w="6000" w:h="6000"/>
          <w:pgMar w:top="600" w:right="1000" w:left="600" w:bottom="600"/>
        </w:sectPr></w:body></w:document>"#
    ))
}

pub fn objects(notes: usize) -> Vec<u8> {
    let data = package(format!(
        r#"<w:document xmlns:w="{W}" xmlns:r="{R}"
        xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"
        xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
        xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><w:body>
        <w:p><w:r><w:t>Left</w:t></w:r>
        <m:oMath><m:f><m:num><m:r><m:t>Num</m:t></m:r></m:num><m:den><m:r><m:t>Den</m:t></m:r></m:den></m:f></m:oMath>
        <w:r><w:t>Right</w:t></w:r><w:r><w:footnoteReference w:id="4"/></w:r></w:p>
        <w:p><w:r><w:drawing><wp:anchor distL="38100" distR="38100">
        <wp:positionH relativeFrom="page"><wp:posOffset>1524000</wp:posOffset></wp:positionH>
        <wp:positionV relativeFrom="page"><wp:posOffset>889000</wp:posOffset></wp:positionV>
        <wp:extent cx="762000" cy="190500"/><wp:wrapSquare wrapText="bothSides"/>
        <a:graphic><a:graphicData><a:blip r:embed="pic"/></a:graphicData></a:graphic>
        </wp:anchor></w:drawing><w:t>One two three four five six seven eight nine ten eleven twelve</w:t></w:r></w:p>
        <w:p><w:r><w:t>Conclusion</w:t><w:endnoteReference w:id="2"/></w:r></w:p>
        <w:sectPr><w:pgSz w:w="6000" w:h="6000"/><w:pgMar w:top="720" w:right="720" w:left="720" w:bottom="720"/></w:sectPr>
        </w:body></w:document>"#
    ));
    let mut zip = zip::ZipWriter::new_append(Cursor::new(data)).unwrap();
    let opt = zip::write::SimpleFileOptions::default();
    zip.start_file("word/footnotes.xml", opt).unwrap();
    let body = (0..notes)
        .map(|n| format!("<w:p><w:r><w:t>Foot{n:03}</w:t></w:r></w:p>"))
        .collect::<String>();
    write!(
        zip,
        r#"<w:footnotes xmlns:w="{W}"><w:footnote w:id="4">{body}</w:footnote></w:footnotes>"#
    )
    .unwrap();
    zip.start_file("word/endnotes.xml", opt).unwrap();
    write!(zip,r#"<w:endnotes xmlns:w="{W}"><w:endnote w:id="2"><w:p><w:r><w:t>EndRemark</w:t></w:r></w:p></w:endnote></w:endnotes>"#).unwrap();
    zip.finish().unwrap().into_inner()
}

pub fn merged_report() -> Vec<u8> {
    package(format!(
        r#"<w:document xmlns:w="{W}"><w:body>
        <w:tbl><w:tblPr><w:tblBorders><w:insideH w:val="single"/></w:tblBorders></w:tblPr>
        <w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="4200"/></w:tblGrid>
        <w:tr><w:trPr><w:trHeight w:val="600"/></w:trPr>
          <w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr>
          <w:p><w:r><w:t>Alpha</w:t></w:r></w:p><w:p><w:r><w:t>Beta</w:t></w:r></w:p>
          <w:p><w:r><w:t>Gamma</w:t></w:r></w:p></w:tc>
          <w:tc><w:p><w:r><w:t>Top</w:t></w:r></w:p></w:tc></w:tr>
        <w:tr><w:trPr><w:trHeight w:val="600"/></w:trPr>
          <w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc>
          <w:tc><w:p><w:r><w:t>Bottom</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
        <w:p><w:pPr><w:tabs><w:tab w:val="right" w:pos="6800" w:leader="dot"/></w:tabs></w:pPr>
          <w:r><w:t>Index</w:t><w:tab/><w:t>45</w:t><w:br w:type="page"/></w:r></w:p>
        <w:p><w:r><w:t>Next</w:t></w:r></w:p>
        <w:sectPr><w:pgSz w:w="9000" w:h="4400"/><w:pgMar w:top="720" w:left="720"
        w:right="720" w:bottom="720"/></w:sectPr></w:body></w:document>"#
    ))
}
