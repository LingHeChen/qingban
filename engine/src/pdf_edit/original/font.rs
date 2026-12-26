//! Metrics and reversible encodings for horizontal PDF text.
//! Widths here are PDF text-space widths (1/1000 em), not UI font metrics.
use super::number;
use crate::pdf_edit::{TextStyle, Typeface};
use lopdf::{Dictionary, Document, Encoding, Object};

enum Width<'a> {
    Uniform(f64),
    Sequential(&'a [Object]),
}

struct Range<'a> {
    first: u16,
    last: u16,
    width: Width<'a>,
}

#[derive(PartialEq)]
enum Codes {
    Single,
    Identity,
    Unicode,
}

pub(super) struct Font<'a> {
    codes: Codes,
    encoding: Encoding<'a>,
    base: &'a [u8],
    ranges: Vec<Range<'a>>,
    default: Option<f64>,
    pub ascent: f64,
    pub descent: f64,
}

fn code(value: &Object) -> Option<u16> {
    value.as_i64().ok()?.try_into().ok()
}

fn sequence<'a>(first: u16, arr: &'a [Object]) -> Option<Range<'a>> {
    let last = first.checked_add(arr.len().checked_sub(1)?.try_into().ok()?)?;
    Some(Range {
        first,
        last,
        width: Width::Sequential(arr),
    })
}

fn widths<'a>(doc: &'a Document, d: &'a Dictionary) -> Option<Vec<Range<'a>>> {
    let mut result = Vec::new();
    if d.has(b"W") {
        let mut data = d.get_deref(b"W", doc).ok()?.as_array().ok()?.iter();
        while let Some(start) = data.next() {
            let first = code(start)?;
            let (_, next) = doc.dereference(data.next()?).ok()?;
            let range = match next {
                Object::Array(arr) => sequence(first, arr)?,
                _ => Range {
                    first,
                    last: code(next)?,
                    width: Width::Uniform(number(data.next()?)?),
                },
            };
            if range.last < range.first
                || result.last().is_some_and(|r: &Range| r.last >= range.first)
            {
                return None;
            }
            result.push(range);
        }
    } else if d.has(b"Widths") {
        let first = code(d.get_deref(b"FirstChar", doc).ok()?)?;
        let values = d.get_deref(b"Widths", doc).ok()?.as_array().ok()?;
        result.push(sequence(first, values)?);
    }
    Some(result)
}

impl<'a> Font<'a> {
    pub fn read(doc: &'a Document, font: &'a Dictionary) -> Option<Self> {
        let subtype = font.get(b"Subtype").ok()?.as_name().ok()?;
        let base = font.get(b"BaseFont").ok()?.as_name().ok()?;
        let mut metrics = font;
        let codes = match subtype {
            b"Type0" => {
                let names = font
                    .get_deref(b"DescendantFonts", doc)
                    .ok()?
                    .as_array()
                    .ok()?;
                metrics = doc.dereference(names.first()?).ok()?.1.as_dict().ok()?;
                match font.get_deref(b"Encoding", doc).ok()?.as_name().ok()? {
                    b"Identity-H" => Codes::Identity,
                    b"UniGB-UCS2-H" | b"UniGB-UTF16-H" | b"UniCNS-UCS2-H" | b"UniCNS-UTF16-H"
                    | b"UniJIS-UCS2-H" | b"UniJIS-UTF16-H" | b"UniKS-UCS2-H" | b"UniKS-UTF16-H" => {
                        Codes::Unicode
                    }
                    _ => return None,
                }
            }
            b"TrueType" | b"Type1" | b"MMType1" => Codes::Single,
            _ => return None,
        };
        // An unmapped CID is a glyph number, never a Unicode scalar.
        if codes == Codes::Identity && !font.has(b"ToUnicode") {
            return None;
        }
        let custom = font
            .get_deref(b"Encoding", doc)
            .ok()
            .is_some_and(|obj| obj.as_dict().is_ok_and(|d| d.has(b"Differences")));
        let max_map = 2 * 1024 * 1024;
        let encoding = if codes == Codes::Single && custom && font.has(b"ToUnicode") {
            // Quartz may omit glyphs from ToUnicode and use private /gidNN
            // names. Mapping absent glyphs as StandardEncoding would turn
            // punctuation into unrelated characters during an edit.
            let mut only_map = Dictionary::new();
            only_map.set("Type", "Font");
            only_map.set("Subtype", Object::Name(subtype.to_vec()));
            only_map.set(
                "ToUnicode",
                font.get(b"ToUnicode").ok()?.as_reference().ok()?,
            );
            let Encoding::UnicodeMapEncoding(map) =
                only_map.get_font_encoding_with_limit(doc, max_map).ok()?
            else {
                return None;
            };
            Encoding::UnicodeMapEncoding(map)
        } else {
            font.get_font_encoding_with_limit(doc, max_map).ok()?
        };
        if (font.has(b"ToUnicode") || codes == Codes::Identity)
            && !matches!(encoding, Encoding::UnicodeMapEncoding(_))
        {
            return None;
        }
        if codes == Codes::Single {
            if matches!(encoding, Encoding::SimpleEncoding(_))
                || custom && matches!(encoding, Encoding::OneByteEncoding(_))
            {
                return None;
            }
            if !font.has(b"ToUnicode")
                && !font.has(b"Encoding")
                && !base.starts_with(b"Helvetica")
                && !base.starts_with(b"Times-")
                && !base.starts_with(b"Courier")
            {
                return None;
            }
        }
        let fd = metrics
            .get_deref(b"FontDescriptor", doc)
            .ok()
            .and_then(|f| f.as_dict().ok());
        let metric = |key: &[u8]| number(fd?.get(key).ok()?);
        let ascent = metric(b"Ascent")
            .filter(|v| (300.0..=1600.).contains(v))
            .unwrap_or(815.)
            / 1000.;
        let descent = metric(b"Descent")
            .filter(|v| (-800.0..=0.).contains(v))
            .unwrap_or(-207.)
            / 1000.;
        let default = match codes {
            Codes::Single => None,
            _ => Some(metrics.get(b"DW").ok().and_then(number).unwrap_or(1000.)),
        };
        Some(Self {
            codes,
            encoding,
            base,
            ranges: widths(doc, metrics)?,
            default,
            ascent,
            descent,
        })
    }

    pub fn stride(&self) -> usize {
        if self.codes == Codes::Single { 1 } else { 2 }
    }

    pub fn style(&self) -> TextStyle {
        // Preserve the source font itself whenever its encoding permits.
        // The name only provides defaults for a newly embedded replacement.
        let name = String::from_utf8_lossy(self.base).to_ascii_lowercase();
        let face = if ["courier", "mono", "consolas", "menlo"]
            .iter()
            .any(|s| name.contains(s))
        {
            Typeface::Mono
        } else if [
            "times", "song", "ming", "mincho", "cambria", "georgia", "serif",
        ]
        .iter()
        .any(|s| name.contains(s))
        {
            Typeface::Serif
        } else {
            Typeface::Auto
        };
        TextStyle {
            face,
            bold: ["bold", "heavy", "black", "demi"]
                .iter()
                .any(|s| name.contains(s)),
            italic: name.contains("italic") || name.contains("oblique"),
            ..TextStyle::default()
        }
    }

    fn width(&self, raw: u16) -> Option<f64> {
        // CIDs 1..95 in Adobe-GB1 correspond to the printable ASCII
        // characters. For other predefined CMaps the variable glyph widths
        // use CIDs rather than Unicode numbers.
        let code = if self.codes == Codes::Unicode {
            if self.base.starts_with(b"STSong") && (32..=126).contains(&raw) {
                raw - 31
            } else {
                return self.default;
            }
        } else {
            raw
        };
        let i = self.ranges.partition_point(|r| r.last < code);
        if let Some(range) = self.ranges.get(i).filter(|r| r.first <= code) {
            return match range.width {
                Width::Uniform(x) => Some(x),
                Width::Sequential(widths) => number(widths.get((code - range.first) as usize)?),
            };
        }
        self.default.or_else(|| standard(self.base, code))
    }

    pub fn single_byte_mapped(&self, byte: u8) -> Option<bool> {
        match &self.encoding {
            Encoding::UnicodeMapEncoding(map) if self.codes == Codes::Single => {
                Some(map.get(u32::from(byte), 1).is_some())
            }
            _ => None,
        }
    }

    pub fn read_string(&self, bytes: &[u8]) -> Option<String> {
        if bytes.len() > 64 * 1024 || !bytes.len().is_multiple_of(self.stride()) {
            return None;
        }
        let value = if self.codes == Codes::Unicode {
            let units = bytes
                .chunks_exact(2)
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect::<Vec<_>>();
            String::from_utf16(&units).ok()?
        } else if let Encoding::UnicodeMapEncoding(map) = &self.encoding {
            let mut units = Vec::with_capacity(bytes.len() / self.stride());
            for chunk in bytes.chunks_exact(self.stride()) {
                let code = chunk
                    .iter()
                    .fold(0u32, |code, &b| (code << 8) | u32::from(b));
                let mapped = map.get(code, self.stride() as u8)?;
                if mapped.is_empty() || mapped.len() > 64 || units.len() + mapped.len() > 64 * 1024
                {
                    return None;
                }
                units.extend_from_slice(&mapped);
            }
            String::from_utf16(&units).ok()?
        } else {
            self.encoding.bytes_to_string(bytes).ok()?
        };
        if value.contains('\u{fffd}')
            || value.chars().any(char::is_control)
            || (value.is_empty() && !bytes.is_empty())
            || (self.codes == Codes::Single
                && !matches!(self.encoding, Encoding::UnicodeMapEncoding(_))
                && value.chars().count() != bytes.len())
        {
            return None;
        }
        Some(value)
    }

    pub fn encode(&self, text: &str) -> Option<Vec<u8>> {
        let bytes = if self.codes == Codes::Unicode {
            // A PDF text-showing operand is not a PDF metadata string.
            // No leading BOM; it would be drawn as an extra character.
            if text.chars().any(|c| c as u32 > 0xffff) {
                return None;
            }
            if self.base.starts_with(b"STSong") && encoding_rs::GBK.encode(text).2 {
                return None;
            }
            text.encode_utf16().flat_map(u16::to_be_bytes).collect()
        } else {
            self.encoding.string_to_bytes(text)
        };
        if self.read_string(&bytes)? != text {
            return None;
        }
        for b in bytes.chunks_exact(self.stride()) {
            let cid = if b.len() == 1 {
                u16::from(b[0])
            } else {
                u16::from_be_bytes([b[0], b[1]])
            };
            if cid == 0 || self.width(cid).is_none_or(|w| w <= 0.) {
                return None;
            }
        }
        Some(bytes)
    }

    pub fn measure(&self, bytes: &[u8], tracking: f64, word: f64) -> Option<f64> {
        let mut width = 0.;
        for glyph in bytes.chunks_exact(self.stride()) {
            let code = if glyph.len() == 1 {
                u16::from(glyph[0])
            } else {
                u16::from_be_bytes([glyph[0], glyph[1]])
            };
            let w = self.width(code)?;
            if !(0.0..=10000.).contains(&w) {
                return None;
            }
            width += w + tracking;
            if glyph == b" " {
                width += word;
            }
        }
        Some(width)
    }
}

// Standard 14 fonts may omit both /Widths and /FontDescriptor. Only the
// printable ASCII repertoire is independent of the platform's substitutes.
fn standard(base: &[u8], code: u16) -> Option<f64> {
    let i = usize::from(code.checked_sub(32)?);
    if i >= 95 {
        return None;
    }
    if base.starts_with(b"Courier") {
        return Some(600.);
    }
    let widths: &[u16; 95] = match base {
        b"Helvetica" | b"Helvetica-Oblique" => &[
            278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556,
            556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667,
            667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722,
            667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500,
            556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278,
            556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
        ],
        b"Helvetica-Bold" | b"Helvetica-BoldOblique" => &[
            278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278, 278, 556,
            556, 556, 556, 556, 556, 556, 556, 556, 556, 333, 333, 584, 584, 584, 611, 975, 722,
            722, 722, 722, 667, 611, 778, 722, 278, 556, 722, 611, 833, 722, 778, 667, 778, 722,
            667, 611, 722, 667, 944, 667, 667, 611, 333, 278, 333, 584, 556, 333, 556, 611, 556,
            611, 556, 333, 611, 611, 278, 278, 556, 278, 889, 611, 611, 611, 611, 389, 556, 333,
            611, 556, 778, 556, 556, 500, 389, 280, 389, 584,
        ],
        b"Times-Roman" => &[
            250, 333, 408, 500, 500, 833, 778, 180, 333, 333, 500, 564, 250, 333, 250, 278, 500,
            500, 500, 500, 500, 500, 500, 500, 500, 500, 278, 278, 564, 564, 564, 444, 921, 722,
            667, 667, 722, 611, 556, 722, 722, 333, 389, 722, 611, 889, 722, 722, 556, 722, 667,
            556, 611, 722, 722, 944, 722, 722, 611, 333, 278, 333, 469, 500, 333, 444, 500, 444,
            500, 444, 333, 500, 500, 278, 278, 500, 278, 778, 500, 500, 500, 500, 333, 389, 278,
            500, 500, 722, 500, 500, 444, 480, 200, 480, 541,
        ],
        b"Times-Bold" => &[
            250, 333, 555, 500, 500, 1000, 833, 278, 333, 333, 500, 570, 250, 333, 250, 278, 500,
            500, 500, 500, 500, 500, 500, 500, 500, 500, 333, 333, 570, 570, 570, 500, 930, 722,
            667, 722, 722, 667, 611, 778, 778, 389, 500, 778, 667, 944, 722, 778, 611, 778, 722,
            556, 667, 722, 722, 1000, 722, 722, 667, 333, 278, 333, 581, 500, 333, 500, 556, 444,
            556, 444, 333, 500, 556, 278, 333, 556, 278, 833, 556, 500, 556, 556, 444, 389, 333,
            556, 500, 722, 500, 500, 444, 394, 220, 394, 520,
        ],
        _ => return None,
    };
    Some(f64::from(widths[i]))
}
