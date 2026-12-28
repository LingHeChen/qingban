//! Many generators position each character/word with separate Tj operations.
//! Group only consecutive, identically styled horizontal runs on one baseline.
//! Whitespace and positioning inside a TJ program are retained for highlighting.
use super::*;
use crate::pdf_edit::search::Glyph;

pub(super) struct Line {
    pub item: Item,
    pub last: usize,
    pub glyphs: Option<Vec<Glyph>>,
    pub(super) font: Vec<u8>,
    slot: usize,
    boundary: usize,
    horizontal: bool,
}

impl Line {
    fn join(&mut self, next: &mut Line) -> bool {
        let [x, y, w, h] = self.item.rect;
        let [nx, ny, nw, nh] = next.item.rect;
        let gap = nx - (x + w);
        let em = self.item.size;
        if !(self.horizontal
            && next.horizontal
            && self.last + 1 == next.last
            && self.slot == next.slot
            && self.boundary == next.boundary
            && self.font == next.font
            && self.item.color == next.item.color
            && self.item.style == next.item.style
            && (em - next.item.size).abs() < 0.01
            && (y - ny).abs() < 0.12
            && (h - nh).abs() < 0.12
            && gap >= -0.12 * em
            && gap <= 0.38 * em
            && nx > x
            && nx + nw > x + w)
        {
            return false;
        }
        let (Content::Text(a), Content::Text(b)) = (&mut self.item.content, &next.item.content)
        else {
            return false;
        };
        if a.len() + b.len() + 1 > 64 * 1024 {
            return false;
        }
        let mut offset = a.len();
        // A narrow word space is commonly implemented as a position change
        // instead of a space glyph. Do not insert spaces between CJK glyphs.
        if gap > em * 0.16
            && a.ends_with(|c: char| c.is_ascii_alphanumeric())
            && b.starts_with(|c: char| c.is_ascii_alphanumeric())
        {
            a.push(' ');
            offset += 1;
            if let Some(positions) = &mut self.glyphs {
                positions.push(Glyph {
                    end: offset,
                    rect: [x + w, y, gap, h],
                });
            }
        } else if gap > em * 0.16
            && !a.ends_with(char::is_whitespace)
            && !b.starts_with(char::is_whitespace)
        {
            return false;
        }
        if let (Some(positions), Some(more)) = (&mut self.glyphs, next.glyphs.take()) {
            positions.extend(more.into_iter().map(|g| Glyph {
                end: g.end + offset,
                rect: g.rect,
            }));
        } else {
            self.glyphs = None;
        }
        a.push_str(b);
        self.last = next.last;
        self.item.rect[2] = nx + nw - x;
        true
    }
}

pub(super) fn each(
    doc: &Document,
    page: ObjectId,
    space: Space,
    measure: bool,
    mut visit: impl FnMut(Line) -> Result<bool>,
) -> Result<()> {
    let mut current: Option<Line> = None;
    let mut total = 0usize;
    walk(doc, page, space, |item, target| {
        let Id::Original(last) = item.id else {
            unreachable!()
        };
        let horizontal = target.horizontal();
        total += target.original.text.len();
        ensure!(total <= 32 * 1024 * 1024, "页面文字数据过多，无法安全编辑");
        let mut next = Line {
            glyphs: if measure { target.positions() } else { None },
            item,
            last,
            horizontal,
            font: target.style.font.clone(),
            slot: target.slot,
            boundary: target.boundary,
        };
        if let Some(line) = current.as_mut()
            && line.join(&mut next)
        {
            return Ok(true);
        }
        if let Some(line) = current.take()
            && !visit(line)?
        {
            return Ok(false);
        }
        current = Some(next);
        Ok(true)
    })?;
    if let Some(line) = current {
        visit(line)?;
    }
    Ok(())
}
