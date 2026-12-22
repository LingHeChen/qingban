use super::*;

#[derive(Default)]
pub(super) struct Block<'a> {
    kind: usize,
    content: Option<Record<'a>>,
    formatting: Option<&'a [u8]>,
}
impl<'a> Block<'a> {
    pub fn new(header: &[u8]) -> Result<Self> {
        Ok(Self {
            kind: dword(header, 0)?,
            ..Default::default()
        })
    }
    pub fn accept(&mut self, record: Record<'a>) -> Result<()> {
        match record.kind {
            0xf9f => self.kind = dword(record.data, 0)?,
            0xfa0 | 0xfa8 => {
                ensure!(record.data.len() <= 4 * 1024 * 1024, "PPT 文本框过大");
                self.content = Some(record);
            }
            0xfa1 => self.formatting = Some(record.data),
            _ => {}
        }
        Ok(())
    }
    pub fn read(&self, budget: &mut usize, palette: &[u32]) -> Result<(String, Style)> {
        let mut style = Style {
            size: if matches!(self.kind, 0 | 6) { 32. } else { 18. },
            ..Default::default()
        };
        let Some(r) = self.content else {
            return Ok((String::new(), style));
        };
        *budget = budget
            .checked_sub(r.data.len() * 3)
            .context("PPT 文本总量过大")?;
        let text = if r.kind == 0xfa0 {
            wide(r.data)
        } else {
            compressed(r.data)
        };
        if let Some(b) = self.formatting
            && let Ok(s) = first_style(b, text.encode_utf16().count() + 1, style, palette)
        {
            style = s;
        }
        Ok((
            text.trim_end_matches('\0').replace(['\r', '\x0b'], "\n"),
            style,
        ))
    }
}

// A StyleTextPropAtom stores all paragraph runs before the character runs.
// The slide editor currently uses a single text style for a new shape.
fn first_style(b: &[u8], mut remaining: usize, mut style: Style, palette: &[u32]) -> Result<Style> {
    let mut p = 0;
    while remaining > 0 {
        let n = dword(b, p)?;
        ensure!(n != 0, "PPT 文本样式长度无效");
        let first = p == 0;
        let flags = dword(b, p + 6)?;
        p += 10;
        remaining = remaining.saturating_sub(n);
        if flags & 15 != 0 {
            p += 2;
        }
        p += 2 * (flags & 0xd0).count_ones() as usize;
        if flags & 0x20 != 0 {
            p += 4;
        }
        if flags & 0x800 != 0 {
            if first {
                style.align = match word(b, p)? {
                    1 => Align::Center,
                    2 => Align::Right,
                    _ => Align::Left,
                };
            }
            p += 2;
        }
        p += 2 * (flags & 0xf500).count_ones() as usize;
        if flags & 0x100000 != 0 {
            p += 2 + 4 * word(b, p)?;
        }
        if flags & 0x10000 != 0 {
            p += 2;
        }
        if flags & 0xe0000 != 0 {
            p += 2;
        }
        if flags & 0x200000 != 0 {
            p += 2;
        }
    }
    let flags = dword(b, p + 4)?;
    p += 8;
    if flags & 0xffff != 0 {
        let value = word(b, p)?;
        style.bold = value & 1 != 0;
        style.italic = value & 2 != 0;
        style.underline = value & 4 != 0;
        p += 2;
    }
    p += 2 * (flags & 0xe10000).count_ones() as usize;
    if flags & 0x20000 != 0 {
        style.size = (word(b, p)? as f32).clamp(2., 400.);
        p += 2;
    }
    if flags & 0x40000 != 0 {
        let index = byte(b, p + 3)?;
        if index == 0xfe {
            style.color = u32::from_be_bytes([0, b[p], b[p + 1], b[p + 2]]);
        } else if let Some(c) = palette.get(index as usize) {
            style.color = *c;
        }
    }
    Ok(style)
}

// Notes pages have their own persist IDs and order. Only extract the notes
// body (TextType 2), never the slide number, header or slide thumbnail.
pub(super) fn notes(
    src: Record<'_>,
    page: &Page<'_>,
    budget: &mut usize,
) -> Result<(usize, String)> {
    *budget = budget.checked_sub(src.data.len()).context("演讲备注过大")?;
    let mut id = None;
    let mut lines = Vec::new();
    for child in src.children() {
        let child = child?;
        match child.kind {
            0x3f1 => id = Some(dword(child.data, 0)?),
            0x40c => note_shapes(child, &mut lines, budget, 0)?,
            _ => {}
        }
    }
    if lines.is_empty() {
        for block in &page.outline {
            if block.kind == 2 {
                lines.push(block.read(budget, &[])?.0);
            }
        }
    }
    Ok((id.context("演讲备注缺少幻灯片编号")?, lines.join("\n")))
}
fn note_shapes(
    src: Record<'_>,
    lines: &mut Vec<String>,
    budget: &mut usize,
    depth: usize,
) -> Result<()> {
    ensure!(depth < 32, "演讲备注嵌套过深");
    for obj in src.children() {
        let obj = obj?;
        match obj.kind {
            0xf002..=0xf004 => note_shapes(obj, lines, budget, depth + 1)?,
            0xf00d => {
                let mut block = Block::default();
                for atom in obj.children() {
                    block.accept(atom?)?;
                }
                if block.kind == 2 && block.content.is_some() {
                    ensure!(lines.len() < 4096, "演讲备注过多");
                    lines.push(block.read(budget, &[])?.0);
                }
            }
            _ => {}
        }
    }
    Ok(())
}
