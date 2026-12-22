//! Word 97–2003 main story. Follow the piece table in logical order;
//! a fast-saved document can contain stale/deleted text elsewhere.
mod floating;
mod format;
mod stories;
mod table;
use super::*;
use crate::Picture;
use crate::office::{TYPES, add_rel, add_type, word::drawing};
use format::{Props, Runs};
use table::Table;

fn pair<'a>(doc: &[u8], table: &'a [u8], index: usize) -> Result<&'a [u8]> {
    ensure!(word(doc, 152)? > index, "Word 文档索引不完整");
    let p = 154 + 8 * index;
    let n = dword(doc, p + 4)?;
    if n == 0 {
        return Ok(&[]);
    }
    slice(table, dword(doc, p)?, n)
}

#[derive(Default)]
struct Paragraph {
    chars: Vec<u16>,
    style: Props,
    xml: String,
}
impl Paragraph {
    fn flush(&mut self, fonts: &[String]) {
        if self.chars.is_empty() {
            return;
        }
        let text = String::from_utf16_lossy(&self.chars);
        self.chars.clear();
        let text = esc(&text)
            .replace('\t', r#"</w:t><w:tab/><w:t xml:space="preserve">"#)
            .replace('\n', r#"</w:t><w:br/><w:t xml:space="preserve">"#);
        self.xml.push_str(&format!(
            r#"<w:r>{}<w:t xml:space="preserve">{text}</w:t></w:r>"#,
            self.style.run(fonts)
        ));
    }
    fn push(&mut self, c: u16, style: Props, fonts: &[String]) {
        if self.style != style {
            self.flush(fonts);
            self.style = style;
        }
        self.chars.push(c);
    }
    fn finish(&mut self, style: Props, mark: Props, fonts: &[String]) -> String {
        self.flush(fonts);
        let xml = format!(
            "<w:p>{}{}</w:p>",
            style.paragraph(&mark.run(fonts)),
            self.xml
        );
        self.xml.clear();
        xml
    }
}

struct Writer<'a> {
    styles: &'a format::Styles,
    row: Option<table::RowSpec>,
    xml: String,
    table: Table,
    line: Paragraph,
    fields: Vec<bool>,
    instructions: usize,
    changes: Changes,
    rels: String,
    types: String,
    floating: std::collections::BTreeMap<usize, Picture>,
    images: usize,
    image_bytes: usize,
    paragraphs: usize,
}
impl<'a> Writer<'a> {
    fn new(pkg: &Package, styles: &'a format::Styles) -> Result<Self> {
        Ok(Self {
            styles,
            row: None,
            xml: String::new(),
            table: Table::default(),
            line: Paragraph::default(),
            fields: Vec::new(),
            instructions: 0,
            changes: Changes::new(),
            rels: pkg.xml("word/_rels/document.xml.rels")?,
            types: pkg.xml(TYPES)?,
            floating: Default::default(),
            images: 0,
            image_bytes: 0,
            paragraphs: 0,
        })
    }
    fn size(&self) -> usize {
        self.xml.len() + self.table.size() + self.line.xml.len() + self.line.chars.len() * 2
    }
    fn picture(&mut self, data: &[u8], style: Props) -> Result<()> {
        let p = style.picture.context("缺少图片位置")?;
        let bytes = slice(data, p, dword(data, p)?)?;
        let head = word(bytes, 4)?;
        let shape = art::Record::at(bytes, head)?.expect(0xf004)?;
        let entry = art::Record::at(bytes, head + 8 + shape.data.len())?.expect(0xf007)?;
        let blip = art::Record::at(entry.data, 36 + byte(entry.data, 33)? as usize)?;
        ensure!(
            self.images < 1024 && self.image_bytes + blip.data.len() <= LIMIT / 2,
            "文档图片过多"
        );
        let mut image = blip.picture()?;
        let dim = |pos| -> Result<f32> {
            Ok(word(bytes, pos)? as f32 * word(bytes, pos + 4)? as f32 / 20000.)
        };
        let (w, h) = (dim(28)?, dim(30)?);
        if w > 0. && h > 0. {
            image.width = w;
            image.height = h;
        }
        self.add_image(image)
    }
    fn add_image(&mut self, image: Picture) -> Result<()> {
        ensure!(
            self.images < 1024 && self.image_bytes + image.bytes.len() <= LIMIT / 2,
            "文档图片过多"
        );
        self.image_bytes += image.bytes.len();
        self.images += 1;
        let id = self.images;
        let ext = image.extension();
        let file = format!("media/qb{id}.{ext}");
        add_rel(&mut self.rels, &format!("rIdQb{id}"), "image", &file)?;
        add_type(
            &mut self.types,
            &format!("word/{file}"),
            &format!("image/{ext}"),
        )?;
        self.changes
            .insert(format!("word/{file}"), image.bytes.to_vec());
        self.line.flush(&self.styles.fonts);
        self.line.xml.push_str(&drawing(&image, id));
        Ok(())
    }
    fn finish_line(&mut self, style: Props, mark: Props, cell: bool) -> Result<()> {
        self.paragraphs += 1;
        ensure!(self.paragraphs <= 200_000, "文档段落过多");
        if cell && style.row_end {
            self.table.row(self.row.take().unwrap_or_default());
            self.line = Paragraph::default();
        } else if cell || style.in_table {
            self.table
                .push(&self.line.finish(style, mark, &self.styles.fonts));
            if cell {
                self.table.cell();
            }
        } else {
            self.table.flush(&mut self.xml);
            self.xml
                .push_str(&self.line.finish(style, mark, &self.styles.fonts));
        }
        Ok(())
    }
    fn unit(
        &mut self,
        c: u16,
        cp: usize,
        style: Props,
        para: Props,
        data: &[u8],
        reader: &mut Reader<'_>,
    ) -> Result<()> {
        match c {
            0x13 => {
                ensure!(self.fields.len() < 128, "Word 域嵌套过深");
                self.fields.push(true);
                self.instructions += 1;
            }
            0x14 => {
                if let Some(field) = self.fields.last_mut()
                    && *field
                {
                    *field = false;
                    self.instructions -= 1;
                }
            }
            0x15 => {
                if self.fields.pop() == Some(true) {
                    self.instructions -= 1;
                }
            }
            _ if self.instructions != 0 => {}
            7 | 13 => self.finish_line(para, style, c == 7)?,
            _ if style.hidden => {}
            1 => {
                if self.picture(data, style).is_err() {
                    reader.warn("部分图片或嵌入对象未导入");
                }
            }
            8 => {
                if let Some(image) = self.floating.remove(&cp) {
                    self.add_image(image)?;
                    reader.warn("浮动图片已按正文位置嵌入");
                } else {
                    reader.warn("部分浮动对象未导入")
                }
            }
            9 => self.line.push(9, style, &self.styles.fonts),
            11 | 14 => self.line.push(10, style, &self.styles.fonts),
            12 => {
                self.line.flush(&self.styles.fonts);
                self.line
                    .xml
                    .push_str(r#"<w:r><w:br w:type="page"/></w:r>"#);
            }
            30 => self.line.push(0x2011, style, &self.styles.fonts),
            31 => self.line.push(0xad, style, &self.styles.fonts),
            32.. => self.line.push(c, style, &self.styles.fonts),
            _ => {}
        }
        Ok(())
    }
    fn flush_story(&mut self) -> Result<()> {
        ensure!(self.fields.is_empty(), "Word 域数据不完整");
        if !self.line.chars.is_empty() || !self.line.xml.is_empty() {
            self.finish_line(Props::default(), Props::default(), false)?;
        }
        self.table.flush(&mut self.xml);
        if self.xml.is_empty() {
            self.xml.push_str("<w:p/>");
        }
        Ok(())
    }
    fn finish(mut self, pkg: Package, section: &str) -> Result<Vec<u8>> {
        let mut xml = pkg.xml("word/document.xml")?;
        let start = xml.find("<w:body>").context("缺少正文模板")? + "<w:body>".len();
        let end = xml
            .find(if section.is_empty() {
                "<w:sectPr"
            } else {
                "</w:body>"
            })
            .context("缺少页面模板")?;
        self.xml.push_str(section);
        xml.replace_range(start..end, &self.xml);
        self.changes
            .insert("word/document.xml".into(), xml.into_bytes());
        self.styles.defaults(&pkg, &mut self.changes)?;
        if self.images > 0 || section.contains("Reference") {
            self.changes.insert(
                "word/_rels/document.xml.rels".into(),
                self.rels.into_bytes(),
            );
            self.changes.insert(TYPES.into(), self.types.into_bytes());
        }
        pkg.save(self.changes)
    }
}

fn pieces(doc: &[u8], table: &[u8], count: usize) -> Result<Vec<(usize, usize, bool)>> {
    let mut clx = pair(doc, table, 33)?;
    if clx.is_empty() {
        let start = dword(doc, 24)?;
        let end = dword(doc, 28)?;
        let single = end.checked_sub(start) == Some(count);
        ensure!(
            single || end.checked_sub(start) == Some(count * 2),
            "Word 文字分段表缺失"
        );
        return Ok(vec![(start, count, single)]);
    }
    while clx.first() == Some(&1) {
        clx = clx
            .get(3 + word(clx, 1)?..)
            .context("Word 格式记录已截断")?;
    }
    ensure!(clx.first() == Some(&2), "缺少 Word 文字分段表");
    let plc = slice(clx, 5, dword(clx, 1)?)?;
    ensure!(
        plc.len() % 12 == 4 && word(plc, 0)? == 0,
        "Word 文字索引错误"
    );
    let n = plc.len() / 12;
    ensure!(n <= 1_000_000, "Word 文字分段过多");
    let mut pieces = Vec::new();
    let mut previous = 0;
    for i in 0..n {
        if previous == count {
            break;
        }
        let next = dword(plc, 4 * (i + 1))?.min(count);
        ensure!(next >= previous, "Word 文字位置无效");
        let fc = dword(plc, 4 * (n + 1) + i * 8 + 2)?;
        let single = fc & 0x40000000 != 0;
        let start = (fc & 0x3fffffff) / if single { 2 } else { 1 };
        pieces.push((start, next - previous, single));
        previous = next;
    }
    ensure!(previous == count, "Word 正文数据不完整");
    Ok(pieces)
}

pub(super) fn convert(reader: &mut Reader<'_>) -> Result<Vec<u8>> {
    let doc = reader.stream("WordDocument")?;
    ensure!(
        word(&doc, 0)? == 0xa5ec && word(&doc, 2)? >= 0xc1,
        "目前支持 Word 97–2003 文档"
    );
    let flags = word(&doc, 10)?;
    ensure!(flags & 0x8100 == 0, "暂不支持加密 DOC，请先解除密码保护");
    let table = reader.stream(if flags & 0x200 != 0 {
        "1Table"
    } else {
        "0Table"
    })?;
    let len = dword(&doc, 76)?;
    ensure!(len <= 16 * 1024 * 1024, "Word 正文超过 1600 万字");
    let main = pieces(&doc, &table, len)?;
    let chars = Runs::load(&doc, &table, false, reader)?;
    let paras = Runs::load(&doc, &table, true, reader)?;
    let data = if reader.ole.is_stream("Data") {
        reader.stream("Data")?
    } else {
        Vec::new()
    };
    let mut section = format::section(&doc, &table, reader)?;
    if [80, 92, 96, 100, 104]
        .iter()
        .any(|&p| dword(&doc, p).unwrap_or(0) != 0)
    {
        reader.warn("注释、脚注或文本框等附属内容未导入");
    }
    let pkg = Package::new(Kind::Word.template().to_vec())?;
    let styles = format::Styles::read(&doc, &table);
    let mut writer = Writer::new(&pkg, &styles)?;
    let stories = stories::Stories {
        doc: &doc,
        table: &table,
        data: &data,
        chars,
        paras,
    };
    writer.floating = floating::read(&doc, &table).unwrap_or_else(|_| {
        reader.warn("部分浮动对象未导入");
        Default::default()
    });
    stories.write(&main, 0..len, &mut writer, reader)?;
    stories.headers(&pkg, &mut writer, &mut section, reader)?;
    writer.finish(pkg, &section)
}
