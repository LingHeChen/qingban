//! Formatting runs use physical byte offsets (FC), not logical positions
//! in the piece table. Each FKP occupies a 512-byte WordDocument page.
use super::*;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Props {
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    size: Option<usize>,
    color: Option<[u8; 3]>,
    pub picture: Option<usize>,
    pub hidden: bool,
    pub in_table: bool,
    pub row_end: bool,
    align: Option<&'static str>,
    heading: Option<usize>,
    before_break: bool,
    before: Option<usize>,
    after: Option<usize>,
    first: Option<i16>,
}

impl Props {
    pub fn paragraph(&self) -> String {
        let mut xml = String::new();
        if let Some(n) = self.heading {
            xml.push_str(&format!(r#"<w:pStyle w:val="Heading{n}"/>"#));
        }
        if self.before_break {
            xml.push_str("<w:pageBreakBefore/>");
        }
        if self.before.is_some() || self.after.is_some() {
            xml.push_str(&format!(
                r#"<w:spacing w:before="{}" w:after="{}"/>"#,
                self.before.unwrap_or(0),
                self.after.unwrap_or(0)
            ));
        }
        if let Some(size) = self.first {
            let key = if size < 0 { "hanging" } else { "firstLine" };
            xml.push_str(&format!(r#"<w:ind w:{key}="{}"/>"#, size.unsigned_abs()));
        }
        if let Some(a) = self.align {
            xml.push_str(&format!(r#"<w:jc w:val="{a}"/>"#));
        }
        if xml.is_empty() {
            xml
        } else {
            format!("<w:pPr>{xml}</w:pPr>")
        }
    }
    pub fn run(&self) -> String {
        let mut xml = String::new();
        for (tag, value) in [("b", self.bold), ("i", self.italic)] {
            if let Some(v) = value {
                xml.push_str(&format!(r#"<w:{tag} w:val="{}"/>"#, u8::from(v)));
            }
        }
        if let Some([r, g, b]) = self.color {
            xml.push_str(&format!(r#"<w:color w:val="{r:02X}{g:02X}{b:02X}"/>"#));
        }
        if let Some(size) = self.size {
            xml.push_str(&format!(r#"<w:sz w:val="{size}"/>"#));
        }
        if let Some(u) = self.underline {
            xml.push_str(&format!(
                r#"<w:u w:val="{}"/>"#,
                if u { "single" } else { "none" }
            ));
        }
        if xml.is_empty() {
            xml
        } else {
            format!("<w:rPr>{xml}</w:rPr>")
        }
    }
    fn read(mut b: &[u8], para: bool) -> Result<Self> {
        let mut prop = Self::default();
        if para {
            let style = word(b, 0)? & 0x0fff;
            if (1..=9).contains(&style) {
                prop.heading = Some(style);
            }
            b = &b[2..];
        }
        sprms(b, |code, op| {
            let flag = || byte(op, 0).map(|v| v & 1 != 0);
            match code {
                0x0835 => prop.bold = Some(flag()?),
                0x0836 => prop.italic = Some(flag()?),
                0x083c | 0x0800 => prop.hidden |= flag()?,
                0x2a3e => prop.underline = Some(byte(op, 0)? != 0),
                0x4a43 => prop.size = Some(word(op, 0)?.clamp(2, 400)),
                0x6870 => prop.color = Some([op[0], op[1], op[2]]),
                0x6a03 => prop.picture = Some(dword(op, 0)?),
                0x2403 | 0x2461 => {
                    prop.align = Some(match byte(op, 0)? {
                        1 => "center",
                        2 => "right",
                        3 => "both",
                        _ => "left",
                    })
                }
                0x2407 => prop.before_break = flag()?,
                0xa413 => prop.before = Some(word(op, 0)?),
                0xa414 => prop.after = Some(word(op, 0)?),
                0x8411 | 0x8460 => prop.first = Some(word(op, 0)? as i16),
                0x2416 => prop.in_table = flag()?,
                0x2417 => prop.row_end = flag()?,
                0x6649 => prop.in_table = dword(op, 0)? > 0,
                _ => {}
            }
            Ok(())
        })?;
        Ok(prop)
    }
}

// sprm.spra determines the operand width, with a two-byte size on TDefTable.
fn sprms(mut data: &[u8], mut handle: impl FnMut(usize, &[u8]) -> Result<()>) -> Result<()> {
    while data.len() >= 2 {
        let code = word(data, 0)?;
        data = &data[2..];
        let size = match code >> 13 {
            0 | 1 => 1,
            2 | 4 | 5 => 2,
            3 => 4,
            6 if matches!(code, 0xd606 | 0xd608) => {
                let n = word(data, 0)?;
                data = &data[2..];
                n.saturating_sub(1)
            }
            6 => {
                let n = byte(data, 0)? as usize;
                data = &data[1..];
                n
            }
            _ => 3,
        };
        handle(code, slice(data, 0, size)?)?;
        data = &data[size..];
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Runs(Vec<(usize, usize, Props)>);
impl Runs {
    pub fn at(&self, offset: usize) -> Props {
        self.0
            .get(self.0.partition_point(|&(_, end, _)| end <= offset))
            .filter(|&&(start, _, _)| start <= offset)
            .map(|r| r.2)
            .unwrap_or_default()
    }
    pub fn load(doc: &[u8], table: &[u8], para: bool, reader: &mut Reader<'_>) -> Result<Self> {
        let b = pair(doc, table, if para { 13 } else { 12 })?;
        let mut runs = Vec::new();
        if b.is_empty() {
            return Ok(Self(runs));
        }
        ensure!(b.len() >= 4 && b.len() % 8 == 4, "文档格式索引无效");
        let count = b.len() / 8;
        ensure!(count <= doc.len() / 512, "格式页数量过多");
        for i in 0..count {
            reader.progress.check()?;
            let page = dword(b, (count + 1 + i) * 4)? & 0x3fffff;
            let fkp = slice(doc, page * 512, 512)?;
            let size = fkp[511] as usize;
            for j in 0..size {
                let start = dword(fkp, j * 4)?;
                let end = dword(fkp, j * 4 + 4)?;
                let offset =
                    2 * byte(fkp, (size + 1) * 4 + j * if para { 13 } else { 1 })? as usize;
                if offset == 0 || end <= start {
                    continue;
                }
                let n = byte(fkp, offset)? as usize;
                let props = if !para {
                    slice(fkp, offset + 1, n)?
                } else if n != 0 {
                    slice(fkp, offset + 1, n * 2 - 1)?
                } else {
                    slice(fkp, offset + 2, byte(fkp, offset + 1)? as usize * 2)?
                };
                let Ok(style) = Props::read(props, para) else {
                    reader.warn("部分文字格式无法还原");
                    continue;
                };
                ensure!(runs.len() < 500_000, "文档格式段过多");
                runs.push((start, end, style));
            }
        }
        runs.sort_unstable_by_key(|r| r.1);
        Ok(Self(runs))
    }
}

pub(super) fn section(doc: &[u8], table: &[u8], reader: &mut Reader<'_>) -> Result<String> {
    let sections = pair(doc, table, 6)?;
    if sections.len() < 20 {
        return Ok(String::new());
    }
    let n = (sections.len() - 4) / 16;
    if n > 1 {
        reader.warn("多节文档沿用首页页面设置");
    }
    let offset = dword(sections, 4 * (n + 1) + 2)?;
    if offset == 0xffffffff {
        return Ok(String::new());
    }
    let b = slice(doc, offset + 2, word(doc, offset)?)?;
    let mut values = [11906, 16838, 1440, 1440, 1440, 1440];
    sprms(b, |code, op| {
        let index = match code {
            0xb01f => 0,
            0xb020 => 1,
            0xb021 => 2,
            0xb022 => 3,
            0x9023 => 4,
            0x9024 => 5,
            _ => return Ok(()),
        };
        values[index] = word(op, 0)?;
        if index >= 4 {
            values[index] = (values[index] as i16).unsigned_abs() as usize;
        }
        Ok(())
    })?;
    let [w, h, l, r, t, b] = values;
    let orientation = if w > h { "landscape" } else { "portrait" };
    Ok(format!(
        r#"<w:sectPr><w:pgSz w:w="{w}" w:h="{h}" w:orient="{orientation}"/><w:pgMar w:top="{t}" w:bottom="{b}" w:left="{l}" w:right="{r}" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#
    ))
}
