//! Use one layout for the editor's size hint and the final PDF text. Each
//! Unicode scalar has its own CID, even when several map to the same glyph.
use super::*;
use std::{collections::BTreeMap, ops::Range};
use subsetter::GlyphRemapper;
use ttf_parser::{Face, GlyphId};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Default)]
struct Font {
    cids: BTreeMap<char, u16>,
    codes: Vec<(char, u16, f32)>,
    glyphs: GlyphRemapper,
}

impl Font {
    fn code(&mut self, font: &Face<'_>, c: char, gid: GlyphId) -> Result<(u16, f32)> {
        let cid = if let Some(&id) = self.cids.get(&c) {
            id
        } else {
            let id = u16::try_from(self.codes.len() + 1)?;
            let mapped = self.glyphs.remap(gid.0);
            let width = f32::from(font.glyph_hor_advance(gid).unwrap_or(font.units_per_em()))
                * 1000.
                / f32::from(font.units_per_em());
            self.codes.push((c, mapped, width));
            self.cids.insert(c, id);
            id
        };
        Ok((cid, self.codes[usize::from(cid) - 1].2))
    }

    fn embed(&self, doc: &mut Document, face: &Face<'_>, index: u32) -> Result<ObjectId> {
        let subset = subsetter::subset(face.raw_face().data, index, &self.glyphs)
            .context("无法嵌入 PDF 字体子集")?;
        let mut file = Stream::new(
            dictionary! {"Length1" => i64::try_from(subset.len())?},
            subset,
        );
        file.compress()?;
        let file = doc.add_object(file);
        // The six-letter prefix distinguishes multiple subsets in one PDF.
        let mut n = file.0;
        let mut name = [b'A'; 6];
        for b in name.iter_mut().rev() {
            *b += (n % 26) as u8;
            n /= 26;
        }
        let mut name = name.to_vec();
        name.push(b'+');
        let ps = face.names().into_iter().find_map(|name| {
            (name.name_id == ttf_parser::name_id::POST_SCRIPT_NAME)
                .then(|| name.to_string())
                .flatten()
        });
        name.extend_from_slice(ps.as_deref().unwrap_or("QingbanText").as_bytes());
        let name = Object::Name(name);
        let k = 1000. / f32::from(face.units_per_em());
        let rect = face.global_bounding_box();
        let flags = 4 | i64::from(face.is_monospaced()) | (i64::from(face.is_italic()) << 6);
        let desc = doc.add_object(dictionary! {
            "Type" => "FontDescriptor", "FontName" => name.clone(), "Flags" => flags,
            "FontBBox" => nums([rect.x_min, rect.y_min, rect.x_max, rect.y_max].map(|v| f32::from(v) * k)),
            "ItalicAngle" => face.italic_angle(), "StemV" => if face.is_bold() { 120 } else { 80 },
            "Ascent" => f32::from(face.ascender()) * k,
            "Descent" => f32::from(face.descender()) * k,
            "CapHeight" => f32::from(face.capital_height().unwrap_or(face.ascender())) * k,
            "FontFile2" => file,
        });
        let mut unicode = String::from(
            "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
             /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
             /CMapName /Qingban-UCS def\n/CMapType 2 def\n\
             1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
        );
        let mut next = 1;
        let mut gids = vec![0, 0]; // reserve CID 0 for .notdef
        let mut widths = Vec::new();
        for block in self.codes.chunks(100) {
            writeln!(unicode, "{} beginbfchar", block.len())?;
            for &(c, gid, width) in block {
                write!(unicode, "<{next:04X}> <")?;
                for unit in c.encode_utf16(&mut [0; 2]) {
                    write!(unicode, "{unit:04X}")?;
                }
                unicode.push_str(">\n");
                gids.extend(gid.to_be_bytes());
                widths.push(Object::from(width));
                next += 1;
            }
            unicode.push_str("endbfchar\n");
        }
        unicode.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
        let mut cmap = Stream::new(Dictionary::new(), unicode.into_bytes());
        cmap.compress()?;
        let cmap = doc.add_object(cmap);
        let mapping = doc.add_object(Stream::new(Dictionary::new(), gids));
        let cid = doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "CIDFontType2", "BaseFont" => name.clone(),
            "CIDSystemInfo" => dictionary!{
                "Registry" => Object::string_literal("Adobe"),
                "Ordering" => Object::string_literal("Identity"),
                "Supplement" => 0,
            },
            "FontDescriptor" => desc, "CIDToGIDMap" => mapping,
            "W" => vec![1.into(), Object::Array(widths)],
        });
        Ok(doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type0", "BaseFont" => name,
            "Encoding" => "Identity-H", "DescendantFonts" => vec![cid.into()],
            "ToUnicode" => cmap,
        }))
    }
}

#[derive(Default)]
struct Line {
    range: Range<usize>,
    width: f32,
    glyphs: Vec<(usize, u16)>,
    ends: Vec<f32>,
}

#[derive(Default)]
struct Layout {
    fonts: [Font; fonts::COUNT],
    lines: Vec<Line>,
    width: f32,
    height: f32,
}

enum Detail {
    Measure,
    Advances,
    Paint,
}

// Unicode word boundaries keep Latin words, contractions and decimal groups
// together. Join adjacent punctuation where a break would strand it.
fn joined(left: &str, right: &str) -> bool {
    let (Some(last), Some(first)) = (left.chars().next_back(), right.chars().next()) else {
        return false;
    };
    if last.is_whitespace() || first.is_whitespace() {
        return false;
    }
    "（《【「『“‘〈〔［([{".contains(last)
        || "，。！？：；、…）】》」』”’〉〕］％,.;:?!%)]}".contains(first)
        || ("+−-¥￥$".contains(last) && first.is_ascii_digit())
}

impl Layout {
    fn finish(&mut self, line: &mut Line, end: usize, next: usize) {
        line.range.end = end;
        self.width = self.width.max(line.width);
        self.lines.push(std::mem::take(line));
        line.range.start = next;
    }
}

fn layout(
    text: &str,
    size: f32,
    width: f32,
    style: TextStyle,
    detail: Detail,
    legacy: bool,
) -> Result<Layout> {
    ensure!(
        width.is_finite() && width > 0. && size.is_finite() && size > 0.,
        "无效的文字尺寸"
    );
    ensure!(text.len() <= 256 * 1024, "单个文本框内容过长");
    ensure!((100..=250).contains(&style.leading), "无效的行距");
    ensure!((980..=1000).contains(&style.width_per_mille), "无效的字宽");
    let scale = f32::from(style.width_per_mille) / 1000.;
    let sources = fonts::sources(style);
    let mut out = Layout::default();
    let mut line = Line::default();
    let mut words = text.split_word_bound_indices().peekable();
    let mut group = Vec::new();
    while let Some((start, word)) = words.next() {
        let mut end = start + word.len();
        if matches!(word, "\n" | "\r" | "\r\n") {
            out.finish(&mut line, start, end);
            continue;
        }
        while !legacy
            && let Some(&(_, next)) = words.peek()
            && joined(&text[start..end], next)
        {
            end += next.len();
            words.next();
        }
        group.clear();
        let mut span = 0.;
        for (offset, ch) in text[start..end].char_indices() {
            let (c, count) = if ch == '\t' { (' ', 4) } else { (ch, 1) };
            let (f, font, gid) = sources
                .iter()
                .enumerate()
                .find_map(|(n, source)| {
                    let font = source.get()?;
                    let gid = font.glyph_index(c)?;
                    (gid.0 != 0).then_some((n, font, gid))
                })
                .with_context(|| format!("没有可嵌入 PDF 的字体支持字符「{c}」"))?;
            let (cid, advance) = out.fonts[f].code(font, c, gid)?;
            let step = advance * scale * size / 1000. * count as f32;
            span += step;
            group.push((start + offset, f, cid, count, step, ch == ' '));
        }
        if !legacy
            && start > line.range.start
            && span <= width + 0.01
            && line.width + span > width + 0.01
            && !word.starts_with(' ')
        {
            out.finish(&mut line, start, start);
        }
        for &(byte, f, cid, count, mut step, space) in &group {
            if byte > line.range.start && line.width + step > width + 0.01 {
                if space && !legacy {
                    // Retain trailing space CIDs, but don't create a line of
                    // just whitespace when a word fills the text box exactly.
                    step = (width - line.width).max(0.);
                } else {
                    out.finish(&mut line, byte, byte);
                }
            }
            line.width += step;
            match detail {
                Detail::Measure => {}
                Detail::Advances => line.ends.push(line.width),
                Detail::Paint => line.glyphs.extend(std::iter::repeat_n((f, cid), count)),
            }
        }
    }
    out.finish(&mut line, text.len(), text.len());
    out.height = out.lines.len() as f32 * size * f32::from(style.leading) / 100.;
    Ok(out)
}

pub(super) fn measure(text: &str, size: f32, width: f32, style: TextStyle) -> Result<[f32; 2]> {
    let l = layout(text, size, width, style, Detail::Measure, false)?;
    Ok([l.width, l.height])
}

pub(in crate::pdf_edit) fn metrics(
    text: &str,
    size: f32,
    width: f32,
    style: TextStyle,
) -> Result<crate::pdf_edit::TextMetrics> {
    let l = layout(text, size, width, style, Detail::Measure, false)?;
    let sources = fonts::sources(style);
    let fonts = l
        .fonts
        .iter()
        .enumerate()
        .filter(|(_, f)| !f.codes.is_empty())
        .filter_map(|(n, _)| {
            let face = sources[n].get()?;
            face.names().into_iter().find_map(|name| {
                (name.name_id == ttf_parser::name_id::POST_SCRIPT_NAME)
                    .then(|| name.to_string())
                    .flatten()
            })
        })
        .collect();
    Ok(crate::pdf_edit::TextMetrics {
        original: false,
        lines: l.lines.len(),
        width: l.width,
        height: l.height,
        width_per_mille: style.width_per_mille,
        fonts,
    })
}

pub(super) fn lines(
    text: &str,
    size: f32,
    width: f32,
    style: TextStyle,
) -> Result<Vec<(Range<usize>, f32)>> {
    let l = layout(text, size, width, style, Detail::Measure, false)?;
    Ok(l.lines
        .into_iter()
        .map(|line| (line.range, line.width))
        .collect())
}

type Advances = (Range<usize>, f32, Vec<f32>);

/// Offsets are local to a line. A tab has one scalar but advances four spaces.
pub(in crate::pdf_edit) fn advances(
    text: &str,
    size: f32,
    width: f32,
    style: TextStyle,
    legacy: bool,
) -> Result<Vec<Advances>> {
    let l = layout(text, size, width, style, Detail::Advances, legacy)?;
    Ok(l.lines
        .into_iter()
        .map(|line| (line.range, line.width, line.ends))
        .collect())
}

pub(super) fn paint(
    doc: &mut Document,
    resources: &mut Dictionary,
    out: &mut String,
    text: &str,
    item: &Item,
) -> Result<()> {
    let [_, _, width, height] = item.rect;
    let (size, style) = (item.size, item.style);
    let l = layout(text, size, width, style, Detail::Paint, false)?;
    ensure!(
        l.width <= width + 0.1 && l.height <= height + 0.1,
        "文字超出文本框，请扩大选框或减小字号"
    );
    let sources = fonts::sources(style);
    let mut fonts = Dictionary::new();
    let mut synth = [(false, false); fonts::COUNT];
    for (id, f) in l.fonts.iter().enumerate() {
        if !f.codes.is_empty() {
            let face = sources[id].get().context("未找到可嵌入的字体")?;
            fonts.set(format!("F{id}"), f.embed(doc, face, sources[id].index)?);
            synth[id] = (
                style.bold && !face.is_bold(),
                style.italic && !face.is_italic() && face.italic_angle().abs() < 0.1,
            );
        }
    }
    resources.set("Font", fonts);
    // If a script lacks a bold or italic face, use PDF text fill+stroke or
    // a 12-degree text matrix shear. Neither changes CIDs or text extraction.
    if synth.iter().any(|s| s.0) {
        writeln!(out, "{} w 1 j", size * 0.03)?;
    }
    out.push_str("BT\n");
    let scale = f32::from(style.width_per_mille) / 1000.;
    writeln!(out, "{} Tz", f32::from(style.width_per_mille) / 10.)?;
    let leading = f32::from(style.leading) / 100.;
    for (n, line) in l.lines.iter().enumerate() {
        let baseline = height - size * (0.375 + (n as f32 + 0.5) * leading);
        let mut x = crate::pdf_edit::layout::offset(style, width, line.width);
        let mut shear = None;
        for run in line.glyphs.chunk_by(|a, b| a.0 == b.0) {
            let slot = run[0].0;
            let (stroke, slant) = synth[slot];
            if shear != Some(slant) {
                let skew = if slant { 0.21256 } else { 0. };
                writeln!(out, "1 0 {skew} 1 {x} {baseline} Tm")?;
                shear = Some(slant);
            }
            let mode = if stroke { 2 } else { 0 };
            write!(out, "{mode} Tr /F{slot} {size} Tf <")?;
            for &(_, cid) in run {
                write!(out, "{cid:04X}")?;
                x += l.fonts[slot].codes[usize::from(cid) - 1].2 * scale * size / 1000.;
            }
            out.push_str("> Tj\n");
        }
    }
    out.push_str("ET\n");
    Ok(())
}
