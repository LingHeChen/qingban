//! Body, headers and footers share a piece table, but have separate fields,
//! relationship sets and paragraph boundaries. Never treat separators as text.
use super::*;
use crate::office::{REL, new_rels};
use std::ops::Range;

pub(super) struct Stories<'a> {
    pub doc: &'a [u8],
    pub table: &'a [u8],
    pub data: &'a [u8],
    pub chars: Runs,
    pub paras: Runs,
}
impl Stories<'_> {
    pub fn write(
        &self,
        parts: &[(usize, usize, bool)],
        range: Range<usize>,
        out: &mut Writer<'_>,
        reader: &mut Reader<'_>,
    ) -> Result<()> {
        let mut start = 0;
        for &(offset, count, single) in parts {
            if start >= range.end {
                break;
            }
            let end = start + count;
            let a = start.max(range.start);
            let b = end.min(range.end);
            if a < b {
                let width = if single { 1 } else { 2 };
                let offset = offset + (a - start) * width;
                let text = slice(self.doc, offset, (b - a) * width)?;
                for (i, bytes) in text.chunks_exact(width).enumerate() {
                    let cp = a + i;
                    if cp % 1024 == 0 {
                        if range.start == 0 {
                            reader.progress.report(10 + 70 * cp / range.end.max(1))?;
                        } else {
                            reader.progress.check()?;
                        }
                        ensure!(out.size() <= 64 * 1024 * 1024, "正文格式展开后过大");
                    }
                    let pos = offset + i * width;
                    let c = if !single {
                        u16::from_le_bytes([bytes[0], bytes[1]])
                    } else if (128..160).contains(&bytes[0]) {
                        encoding_rs::WINDOWS_1252
                            .decode_without_bom_handling(bytes)
                            .0
                            .encode_utf16()
                            .next()
                            .unwrap_or(0xfffd)
                    } else {
                        bytes[0] as u16
                    };
                    let para = if matches!(c, 7 | 13) {
                        let p = out.styles.paragraph(self.paras.at(pos));
                        if c == 7 && p.row_end {
                            out.row = Some(self.paras.row(pos));
                        }
                        p
                    } else {
                        Props::default()
                    };
                    out.unit(c, cp, self.chars.at(pos), para, self.data, reader)?;
                }
            }
            start = end;
        }
        out.flush_story()
    }

    pub fn headers(
        &self,
        pkg: &Package,
        out: &mut Writer<'_>,
        section: &mut String,
        reader: &mut Reader<'_>,
    ) -> Result<()> {
        let dop = pair(self.doc, self.table, 31).unwrap_or_default();
        let even = dop.first().is_some_and(|b| b & 1 != 0);
        // Dop2000.copts follows Dop97 and two dwords. Bit 3 immediately
        // after copts80 disables the grid within table cells.
        let grid = section.contains("<w:docGrid") && !dop.get(512).is_some_and(|b| b & 8 != 0);
        if grid || even {
            let mut settings = pkg.xml("word/settings.xml")?;
            if grid {
                settings =
                    settings.replacen("<w:compat>", "<w:compat><w:adjustLineHeightInTable/>", 1);
            }
            if even {
                settings = settings.replacen("<w:compat>", "<w:evenAndOddHeaders/><w:compat>", 1);
            }
            out.changes
                .insert("word/settings.xml".into(), settings.into_bytes());
        }
        let count = dword(self.doc, 84)?;
        if count == 0 {
            return Ok(());
        }
        let base = dword(self.doc, 76)? + dword(self.doc, 80)?;
        if count > 1024 * 1024 || base > 32 * 1024 * 1024 {
            reader.warn("页眉页脚过大，已跳过");
            return Ok(());
        }
        let Ok(index) = pair(self.doc, self.table, 11) else {
            reader.warn("页眉页脚索引不可用");
            return Ok(());
        };
        let Ok(parts) = pieces(self.doc, self.table, base + count) else {
            reader.warn("页眉页脚内容不完整");
            return Ok(());
        };
        let mut refs = String::new();
        // PlcfHdd starts with six separator stories; odd pages provide the
        // default story. The final CR of each nonempty story is a guard.
        for (slot, variant, footer) in [
            (7, "default", false),
            (6, "even", false),
            (10, "first", false),
            (9, "default", true),
            (8, "even", true),
            (11, "first", true),
        ] {
            if (variant == "even" && !even)
                || (variant == "first" && !section.contains("<w:titlePg"))
            {
                continue;
            }
            let (Ok(start), Ok(end)) = (dword(index, slot * 4), dword(index, slot * 4 + 4)) else {
                reader.warn("页眉页脚索引不完整");
                continue;
            };
            if end < start || end > count {
                reader.warn("页眉页脚位置无效");
                continue;
            }
            if end - start <= 1 {
                continue;
            }
            let mut band = Writer::new(pkg, out.styles)?;
            band.rels = new_rels();
            band.types = out.types.clone();
            band.images = out.images;
            band.image_bytes = out.image_bytes;
            if self
                .write(&parts, base + start..base + end - 1, &mut band, reader)
                .is_err()
            {
                reader.progress.check()?;
                reader.warn("部分页眉页脚未导入");
                continue;
            }
            let (kind, element) = if footer {
                ("footer", "ftr")
            } else {
                ("header", "hdr")
            };
            let file = format!("{kind}{slot}.xml");
            let path = format!("word/{file}");
            let id = format!("rIdQbStory{slot}");
            refs.push_str(&format!(
                r#"<w:{kind}Reference w:type="{variant}" r:id="{id}"/>"#
            ));
            add_rel(&mut out.rels, &id, kind, &file)?;
            add_type(
                &mut band.types,
                &path,
                &format!(
                    "application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml"
                ),
            )?;
            let xml = format!(
                r#"<w:{element} xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="{REL}">{}</w:{element}>"#,
                band.xml
            );
            if band.images != out.images {
                out.changes
                    .insert(format!("word/_rels/{file}.rels"), band.rels.into_bytes());
            }
            out.changes.extend(band.changes);
            out.changes.insert(path, xml.into_bytes());
            out.types = band.types;
            out.images = band.images;
            out.image_bytes = band.image_bytes;
        }
        if !refs.is_empty() {
            if section.is_empty() {
                *section = "<w:sectPr></w:sectPr>".into();
            }
            section.insert_str("<w:sectPr>".len(), &refs);
        }
        Ok(())
    }
}
