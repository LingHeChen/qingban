use super::*;
use std::fmt::Write as _;

#[derive(Default)]
pub(super) struct Styles<'a> {
    fonts: Vec<&'a [u8]>,
    xfs: Vec<&'a [u8]>,
    custom: BTreeMap<usize, String>,
    palette: Vec<String>,
}

impl<'a> Styles<'a> {
    pub fn record(&mut self, id: usize, b: &'a [u8]) -> Result<()> {
        match id {
            0x31 => {
                ensure!(self.fonts.len() < 2048, "字体过多");
                self.fonts.push(b);
            }
            0xe0 => {
                ensure!(self.xfs.len() < 4096, "样式过多");
                self.xfs.push(b);
            }
            0x41e => {
                let id = word(b, 0)?;
                if id >= 164 {
                    let code = string(b, 2, false)?;
                    ensure!(
                        code.len() <= 4096 && self.custom.len() < 4096,
                        "数字格式过多或过长"
                    );
                    self.custom.insert(id, code);
                }
            }
            0x92 => {
                let count = word(b, 0)?;
                ensure!(count <= 56, "工作簿调色板损坏");
                self.palette = slice(b, 2, count * 4)?
                    .chunks_exact(4)
                    .map(|c| format!("{:02X}{:02X}{:02X}", c[0], c[1], c[2]))
                    .collect();
            }
            _ => {}
        }
        Ok(())
    }
    fn color(&self, index: usize) -> Option<&str> {
        let base = [
            "000000", "FFFFFF", "FF0000", "00FF00", "0000FF", "FFFF00", "FF00FF", "00FFFF",
        ];
        if index < 8 {
            return Some(base[index]);
        }
        let defaults = [
            "800000", "008000", "000080", "808000", "800080", "008080", "C0C0C0", "808080",
            "9999FF", "993366", "FFFFCC", "CCFFFF", "660066", "FF8080", "0066CC", "CCCCFF",
            "000080", "FF00FF", "FFFF00", "00FFFF", "800080", "800000", "008080", "0000FF",
            "00CCFF", "CCFFFF", "CCFFCC", "FFFF99", "99CCFF", "FF99CC", "CC99FF", "FFCC99",
            "3366FF", "33CCCC", "99CC00", "FFCC00", "FF9900", "FF6600", "666699", "969696",
            "003366", "339966", "003300", "333300", "993300", "993366", "333399", "333333",
        ];
        self.palette
            .get(index - 8)
            .map(String::as_str)
            .or_else(|| base.get(index - 8).copied())
            .or_else(|| defaults.get(index.saturating_sub(16)).copied())
    }

    fn font(&self, font: &[u8]) -> Result<String> {
        let mut xml = String::from("<font>");
        if word(font, 6)? >= 600 {
            xml.push_str("<b/>");
        }
        if word(font, 2)? & 2 != 0 {
            xml.push_str("<i/>");
        }
        if word(font, 2)? & 8 != 0 {
            xml.push_str("<strike/>");
        }
        if byte(font, 10)? != 0 {
            xml.push_str("<u/>");
        }
        if let Some(color) = self.color(word(font, 4)?) {
            write!(xml, r#"<color rgb="FF{color}"/>"#)?;
        }
        let name = string(font, 14, true)?;
        let size = word(font, 0)? as f32 / 20.;
        write!(
            xml,
            r#"<sz val="{size}"/><name val="{}"/></font>"#,
            esc(&name)
        )?;
        Ok(xml)
    }
    fn border(&self, xf: &[u8]) -> Result<String> {
        let a = dword(xf, 10)?;
        let b = dword(xf, 14)?;
        if a & 65535 == 0 {
            return Ok(String::new());
        }
        let mut xml = String::from("<border>");
        for (i, (name, color)) in [
            ("left", a >> 16),
            ("right", a >> 23),
            ("top", b),
            ("bottom", b >> 7),
        ]
        .iter()
        .enumerate()
        {
            let id = (a >> (4 * i)) & 15;
            let Some(style) = [
                "",
                "thin",
                "medium",
                "dashed",
                "dotted",
                "thick",
                "double",
                "hair",
                "mediumDashed",
                "dashDot",
                "mediumDashDot",
                "dashDotDot",
                "mediumDashDotDot",
                "slantDashDot",
            ]
            .get(id) else {
                continue;
            };
            if id != 0 {
                let color = self.color(color & 127).unwrap_or("000000");
                write!(
                    xml,
                    r#"<{name} style="{style}"><color rgb="FF{color}"/></{name}>"#
                )?;
            }
        }
        xml.push_str("</border>");
        Ok(xml)
    }

    pub fn xml(&self) -> Result<Vec<u8>> {
        let mut xml = format!(
            r#"<styleSheet xmlns="{NS}"><numFmts count="{}">"#,
            self.custom.len()
        );
        for (id, fmt) in &self.custom {
            write!(
                xml,
                r#"<numFmt numFmtId="{id}" formatCode="{}"/>"#,
                esc(fmt)
            )?;
        }
        write!(
            xml,
            r#"</numFmts><fonts count="{}">"#,
            self.fonts.len().max(1)
        )?;
        if self.fonts.is_empty() {
            xml.push_str("<font/>");
        }
        for font in &self.fonts {
            xml.push_str(&self.font(font)?);
        }
        let mut fills = vec![
            r#"<fill><patternFill patternType="none"/></fill>"#.to_owned(),
            r#"<fill><patternFill patternType="gray125"/></fill>"#.to_owned(),
        ];
        let mut borders = vec!["<border/>".to_owned()];
        let mut xfs = String::new();
        for xf in &self.xfs {
            let font = word(xf, 0)?;
            let font = font - usize::from(font >= 5); // Font index 4 is reserved.
            let font = if font < self.fonts.len() { font } else { 0 };
            let fmt = word(xf, 2)?;
            let mut fill = 0;
            if dword(xf, 14)? >> 26 != 0
                && let Some(c) = self.color(word(xf, 18)? & 127)
            {
                fill = fills.len();
                fills.push(format!(r#"<fill><patternFill patternType="solid"><fgColor rgb="FF{c}"/><bgColor indexed="64"/></patternFill></fill>"#));
            }
            let border = self.border(xf)?;
            let border = if border.is_empty() {
                0
            } else {
                borders.push(border);
                borders.len() - 1
            };
            let a = byte(xf, 6)?;
            let align = [
                "general",
                "left",
                "center",
                "right",
                "fill",
                "justify",
                "centerContinuous",
                "distributed",
            ][(a & 7) as usize];
            let vertical = match (a >> 4) & 7 {
                0 => "top",
                1 => "center",
                3 => "justify",
                4 => "distributed",
                _ => "bottom",
            };
            let wrap = (a >> 3) & 1;
            write!(
                xfs,
                r#"<xf numFmtId="{fmt}" fontId="{font}" fillId="{fill}" borderId="{border}" xfId="0" applyNumberFormat="1" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="{align}" vertical="{vertical}" wrapText="{wrap}"/></xf>"#
            )?;
        }
        if xfs.is_empty() {
            xfs.push_str("<xf/>");
        }
        write!(
            xml,
            r#"</fonts><fills count="{}">{}</fills><borders count="{}">{}</borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="{}">{xfs}</cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#,
            fills.len(),
            fills.concat(),
            borders.len(),
            borders.concat(),
            self.xfs.len().max(1)
        )?;
        Ok(xml.into_bytes())
    }
    pub fn len(&self) -> usize {
        self.xfs.len().max(1)
    }
}
