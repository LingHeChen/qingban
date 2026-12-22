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
    font: Option<u16>,
    line: Option<(i16, bool)>,
    border: Option<(u8, u8)>,
    snap: Option<bool>,
    pub style_id: u16,
}

impl Props {
    pub fn paragraph(&self, mark: &str) -> String {
        let mut xml = String::new();
        if let Some(n) = self.heading {
            xml.push_str(&format!(r#"<w:pStyle w:val="Heading{n}"/>"#));
        }
        if self.before_break {
            xml.push_str("<w:pageBreakBefore/>");
        }
        if let Some((size, space)) = self.border {
            xml.push_str(&format!(r#"<w:pBdr><w:bottom w:val="single" w:sz="{size}" w:space="{space}" w:color="000000"/></w:pBdr>"#));
        }
        if self.snap == Some(false) {
            xml.push_str(r#"<w:snapToGrid w:val="0"/>"#);
        }
        if self.before.is_some() || self.after.is_some() || self.line.is_some() {
            let mut line = String::new();
            if let Some((height, multiple)) = self.line {
                let rule = if multiple {
                    "auto"
                } else if height < 0 {
                    "exact"
                } else {
                    "atLeast"
                };
                line = format!(r#" w:line="{}" w:lineRule="{rule}""#, height.unsigned_abs());
            }
            xml.push_str(&format!(
                r#"<w:spacing w:before="{}" w:after="{}"{line}/>"#,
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
        // The end-of-paragraph character has its own CHPX. It controls the
        // line box and the initial typing style even in empty table cells.
        xml.push_str(mark);
        if xml.is_empty() {
            xml
        } else {
            format!("<w:pPr>{xml}</w:pPr>")
        }
    }
    pub fn run(&self, fonts: &[String]) -> String {
        let mut xml = String::new();
        if let Some(name) = self
            .font
            .and_then(|id| fonts.get(id as usize))
            .filter(|f| !f.is_empty())
        {
            let name = esc(name);
            xml.push_str(&format!(
                r#"<w:rFonts w:ascii="{name}" w:hAnsi="{name}" w:eastAsia="{name}"/>"#
            ));
        }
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
            prop.style_id = style as u16;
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
                0x2447 => prop.snap = Some(flag()?),
                0x6412 => prop.line = Some((word(op, 0)? as i16, word(op, 2)? != 0)),
                0x4a50 => prop.font = Some(word(op, 0)? as u16),
                0x6426 if op[1] != 0 && op[1] != 255 => {
                    prop.border = Some((op[0].clamp(2, 96), op[3] & 31))
                }
                0xc650 if op.len() >= 8 && op[5] != 0 && op[5] != 255 => {
                    prop.border = Some((op[4].clamp(2, 96), op[6] & 31))
                }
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
pub(super) fn sprms(
    mut data: &[u8],
    mut handle: impl FnMut(usize, &[u8]) -> Result<()>,
) -> Result<()> {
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
pub(super) struct Runs(
    Vec<(usize, usize, Props)>,
    std::collections::HashMap<usize, table::RowSpec>,
);
impl Runs {
    pub fn row(&self, offset: usize) -> table::RowSpec {
        self.0
            .get(self.0.partition_point(|&(_, end, _)| end <= offset))
            .and_then(|r| self.1.get(&r.0))
            .cloned()
            .unwrap_or_default()
    }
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
        let mut rows = std::collections::HashMap::new();
        if b.is_empty() {
            return Ok(Self(runs, rows));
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
                if para && style.row_end {
                    if let Ok(row) = table::RowSpec::read(&props[2..]) {
                        rows.insert(start, row);
                    } else {
                        reader.warn("部分表格使用默认列宽");
                    }
                }
                runs.push((start, end, style));
            }
        }
        runs.sort_unstable_by_key(|r| r.1);
        Ok(Self(runs, rows))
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
    let mut values = [11906, 16838, 1440, 1440, 1440, 1440, 720, 720, 0, 0, 0];
    sprms(b, |code, op| {
        let index = match code {
            0xb01f => 0,
            0xb020 => 1,
            0xb021 => 2,
            0xb022 => 3,
            0x9023 => 4,
            0x9024 => 5,
            0xb017 => 6,
            0xb018 => 7,
            0x9031 => 8,
            0x5032 => 9,
            0x300a => {
                values[10] = byte(op, 0)? as usize;
                return Ok(());
            }
            _ => return Ok(()),
        };
        values[index] = word(op, 0)?;
        if matches!(index, 4 | 5) {
            values[index] = (values[index] as i16).unsigned_abs() as usize;
        }
        Ok(())
    })?;
    let [w, h, l, r, t, b, header, footer, pitch, mode, first] = values;
    let grid = match mode {
        1 => "linesAndChars",
        2 => "lines",
        3 => "snapToChars",
        _ => "default",
    };
    let grid = if mode != 0 && pitch > 0 {
        format!(r#"<w:docGrid w:type="{grid}" w:linePitch="{pitch}"/>"#)
    } else {
        String::new()
    };
    let title = if first != 0 { "<w:titlePg/>" } else { "" };
    let orientation = if w > h { "landscape" } else { "portrait" };
    Ok(format!(
        r#"<w:sectPr><w:pgSz w:w="{w}" w:h="{h}" w:orient="{orientation}"/><w:pgMar w:top="{t}" w:bottom="{b}" w:left="{l}" w:right="{r}" w:header="{header}" w:footer="{footer}" w:gutter="0"/>{title}{grid}</w:sectPr>"#
    ))
}

/// Paragraph styles are stored in STSH, independently of direct formatting
/// (PAPX/CHPX). Empty form lines in particular inherit the Normal point size.
#[derive(Default)]
pub(super) struct Styles {
    styles: Vec<(Props, Props)>,
    pub fonts: Vec<String>,
}
impl Styles {
    pub fn read(doc: &[u8], table: &[u8]) -> Self {
        Self {
            styles: pair(doc, table, 1)
                .and_then(Self::styles)
                .unwrap_or_default(),
            fonts: pair(doc, table, 15)
                .and_then(Self::fonts)
                .unwrap_or_default(),
        }
    }
    fn fonts(data: &[u8]) -> Result<Vec<String>> {
        let count = word(data, 0)?;
        ensure!(count <= 8192, "字体过多");
        let mut pos = 4;
        let mut fonts = Vec::with_capacity(count);
        for _ in 0..count {
            let len = byte(data, pos)? as usize + 1;
            let f = slice(data, pos, len)?;
            let name = wide(f.get(40..).unwrap_or_default());
            fonts.push(
                name.split('\0')
                    .next()
                    .unwrap_or("")
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(64)
                    .collect(),
            );
            pos += len;
        }
        Ok(fonts)
    }
    fn styles(data: &[u8]) -> Result<Vec<(Props, Props)>> {
        let count = word(data, 2)?;
        let fixed = word(data, 4)?;
        ensure!(count <= 4096 && fixed >= 6, "样式表结构异常");
        let mut pos = 2 + word(data, 0)?;
        let mut out = vec![(Props::default(), Props::default()); count];
        for style in &mut out {
            let len = word(data, pos)?;
            let std = slice(data, pos + 2, len)?;
            pos += 2 + len;
            if std.is_empty() || word(std, 2)? & 15 != 1 {
                continue;
            }
            let p = fixed + 4 + word(std, fixed)? * 2;
            let pap = word(std, p)?;
            style.0 = Props::read(slice(std, p + 2, pap)?, true).unwrap_or_default();
            if word(std, 4)? & 15 >= 2 {
                let ch = p + 2 + pap.next_multiple_of(2);
                style.1 =
                    Props::read(slice(std, ch + 2, word(std, ch)?)?, false).unwrap_or_default();
            }
        }
        Ok(out)
    }
    pub fn paragraph(&self, mut pr: Props) -> Props {
        if let Some((default, _)) = self.styles.get(pr.style_id as usize) {
            pr.border = pr.border.or(default.border);
            pr.align = pr.align.or(default.align);
            pr.line = pr.line.or(default.line);
            pr.before = pr.before.or(default.before);
            pr.after = pr.after.or(default.after);
            pr.first = pr.first.or(default.first);
            pr.snap = pr.snap.or(default.snap);
        }
        pr
    }
    pub fn defaults(&self, pkg: &Package, changes: &mut Changes) -> Result<()> {
        let Some((_, normal)) = self.styles.first() else {
            return Ok(());
        };
        let mut xml = pkg.xml("word/styles.xml")?;
        let doc = roxmltree::Document::parse(&xml)?;
        let Some(defaults) = crate::office::child(doc.root_element(), "docDefaults") else {
            return Ok(());
        };
        let r = normal.run(&self.fonts);
        let defaults_range = defaults.range();
        xml.replace_range(defaults_range,&format!(r#"<w:docDefaults><w:rPrDefault>{r}</w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="0"/></w:pPr></w:pPrDefault></w:docDefaults>"#));
        changes.insert("word/styles.xml".into(), xml.into_bytes());
        Ok(())
    }
}
