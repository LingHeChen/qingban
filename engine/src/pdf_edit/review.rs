//! Review the page's annotation array, independently of the page text and
//! graphic editing tools. Never open an attachment or execute an action.
use super::*;
use lopdf::{Dictionary, Object};
use std::collections::HashSet;

mod write;

const MAX_ROWS: usize = 50_000;
const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_CONTENTS: usize = 64 * 1024;
const NOTE_COLOR: u32 = 0xf9c45d;
const TEXT_COLOR: u32 = 0x133931;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewKind {
    Note,
    Text,
    Highlight,
    Underline,
    Strike,
    Ink,
    Shape,
    Stamp,
    Other,
}

impl ReviewKind {
    fn parse(kind: &[u8]) -> Option<Self> {
        Some(match kind {
            b"Text" => Self::Note,
            b"FreeText" => Self::Text,
            b"Highlight" => Self::Highlight,
            b"Underline" | b"Squiggly" => Self::Underline,
            b"StrikeOut" => Self::Strike,
            b"Ink" => Self::Ink,
            b"Square" | b"Circle" | b"Line" | b"Polygon" | b"PolyLine" => Self::Shape,
            b"Stamp" => Self::Stamp,
            b"Caret" | b"FileAttachment" | b"Sound" | b"Redact" => Self::Other,
            // Links, widgets and popups are not separate review comments.
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReviewValue {
    pub text: String,
    pub color: u32,
    pub size: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Review {
    pub page: usize,
    pub kind: ReviewKind,
    pub value: ReviewValue,
    pub author: String,
    pub rect: Option<[f32; 4]>,
    pub writable: bool,
    slot: usize,
    object: Option<ObjectId>,
    page_id: ObjectId,
}

#[derive(Default)]
pub struct ReviewList {
    pub entries: Vec<Review>,
    pub partial: bool,
    bytes: usize,
}

impl ReviewList {
    pub(super) fn full(&self) -> bool {
        self.entries.len() >= MAX_ROWS || self.bytes >= MAX_BYTES
    }
    fn push(&mut self, row: Review) {
        self.bytes += row.author.len() + row.value.text.len();
        self.entries.push(row);
        self.partial |= self.full();
    }
}

// The owner of a popup or reply cannot be silently replaced. Direct inline
// dictionaries in /Annots count too, including those on other pages.
fn linked(doc: &Document) -> HashSet<ObjectId> {
    let mut links = HashSet::new();
    let mut inspect = |d: &Dictionary| {
        for key in [b"IRT".as_slice(), b"Parent"] {
            if let Ok(id) = d.get(key).and_then(Object::as_reference) {
                links.insert(id);
            }
        }
    };
    for object in doc.objects.values() {
        if let Ok(d) = object.as_dict() {
            inspect(d);
            if let Ok(a) = d.get(b"Annots").and_then(Object::as_array) {
                for child in a.iter().filter_map(|o| o.as_dict().ok()) {
                    inspect(child);
                }
            }
        } else if let Ok(a) = object.as_array() {
            for child in a.iter().filter_map(|o| o.as_dict().ok()) {
                inspect(child);
            }
        }
    }
    links
}

fn bounds(doc: &Document, d: &Dictionary) -> Option<[f32; 4]> {
    let rect = d.get_deref(b"Rect", doc).ok()?.as_array().ok()?;
    if rect.len() != 4 {
        return None;
    }
    let mut out = [0.; 4];
    for (p, obj) in out.iter_mut().zip(rect) {
        *p = doc.dereference(obj).ok()?.1.as_float().ok()?;
        if !p.is_finite() {
            return None;
        }
    }
    let [a, b, c, d] = out;
    (a != c && b != d).then(|| [a.min(c), b.min(d), a.max(c), b.max(d)])
}

fn visible(space: Space, [l, b, r, t]: [f32; 4]) -> [f32; 4] {
    let [a, c] = space.to_view([l, b]);
    let [d, e] = space.to_view([r, t]);
    [a.min(d), c.min(e), (d - a).abs(), (e - c).abs()]
}

fn rgb(raw: &Object) -> Option<u32> {
    let channel = |n: &Object| n.as_float().ok().filter(|f| (0.0..=1.).contains(f));
    let rgb = match raw.as_array().ok()?.as_slice() {
        [gray] => [channel(gray)?; 3],
        [r, g, b] => [channel(r)?, channel(g)?, channel(b)?],
        [c, m, y, k] => {
            let black = channel(k)?;
            [channel(c)?, channel(m)?, channel(y)?].map(|v| 1. - (v + black).min(1.))
        }
        _ => return None,
    };
    let [r, g, b] = rgb.map(|c| (c * 255.).round() as u32);
    Some((r << 16) | (g << 8) | b)
}

fn decode(doc: &Document, a: &Dictionary, key: &[u8], max: usize) -> Option<String> {
    if !a.has(key) {
        return Some(String::new());
    }
    let obj = a.get_deref(key, doc).ok()?;
    if obj.as_str().ok()?.len() > max * 2 + 2 {
        return None;
    }
    let text = lopdf::decode_text_string(obj)
        .ok()?
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    (text.len() <= max && !text.contains('\0')).then_some(text)
}

fn free_size(d: &Dictionary, da: &str) -> f32 {
    fn size(d: &Dictionary, da: &str) -> Option<f32> {
        if let Ok(size) = d.get(b"QBReviewSize").and_then(Object::as_float) {
            return Some(size);
        }
        let mut previous = "";
        for token in da.split_ascii_whitespace() {
            if token == "Tf" {
                return previous.parse().ok();
            }
            previous = token;
        }
        None
    }
    size(d, da)
        .filter(|s| (8.0..=96.).contains(s))
        .unwrap_or(16.)
}

pub(super) struct Reader<'a> {
    doc: &'a Document,
    editable: bool,
    linked: HashSet<ObjectId>,
}

impl<'a> Reader<'a> {
    pub(super) fn new(doc: &'a Document, editable: bool) -> Self {
        Self {
            doc,
            editable,
            linked: if editable {
                linked(doc)
            } else {
                HashSet::new()
            },
        }
    }
    pub(super) fn entry(
        &self,
        page: usize,
        page_id: ObjectId,
        space: Space,
        slot: usize,
        obj: &Object,
    ) -> Result<Option<Review>> {
        let d = self.doc.dereference(obj)?.1.as_dict()?;
        let subtype = d.get_deref(b"Subtype", self.doc)?.as_name()?;
        let Some(kind) = ReviewKind::parse(subtype) else {
            return Ok(None);
        };
        let object = obj.as_reference().ok();
        let author = decode(self.doc, d, b"T", 2048);
        let text = decode(self.doc, d, b"Contents", MAX_CONTENTS);
        let rect = bounds(self.doc, d)
            .map(|b| visible(space, b))
            .filter(|b| b.iter().all(|c| c.abs() <= 100_000.));
        let color = d
            .get_deref(
                if kind == ReviewKind::Text {
                    b"QBColor"
                } else {
                    b"C"
                },
                self.doc,
            )
            .ok()
            .and_then(rgb)
            .unwrap_or(match kind {
                ReviewKind::Text => TEXT_COLOR,
                ReviewKind::Note | ReviewKind::Highlight => NOTE_COLOR,
                _ => 0x667783,
            });
        // The previous PDFium writer encoded /DA as UTF-16, unlike PDFKit.
        let da = if kind == ReviewKind::Text {
            decode(self.doc, d, b"DA", 4096).unwrap_or_default()
        } else {
            String::new()
        };
        let size = if kind == ReviewKind::Text {
            free_size(d, &da)
        } else {
            16.
        };
        let owned = match subtype {
            b"Text" | b"FreeText" => {
                // Older native writers set /T and the app's exact defaults,
                // but had no private tag. Avoid claiming arbitrary comments.
                matches!(d.get(b"QBReview"), Ok(Object::Boolean(true)))
                    || match kind {
                        ReviewKind::Note => {
                            d.get_deref(b"C", self.doc).ok().and_then(rgb) == Some(NOTE_COLOR)
                                && (!d.has(b"Name")
                                    || d.get(b"Name").and_then(Object::as_name).ok()
                                        == Some(b"Note".as_slice()))
                                && rect.is_some_and(|[_, _, w, h]| {
                                    (w - 20.).abs() < 0.1 && (h - 20.).abs() < 0.1
                                })
                        }
                        ReviewKind::Text => {
                            (da.starts_with("/Helv ") && da.ends_with(" Tf 0.075 0.224 0.192 rg"))
                                || (da.starts_with("/PingFangSC-Regular ")
                                    && da.ends_with(" Tf 0.065 0.172 0.144 rg"))
                        }
                        _ => false,
                    }
            }
            b"Underline" | b"StrikeOut" | b"Highlight" => {
                matches!(d.get(b"QBTextMarkup"), Ok(Object::Boolean(true)))
            }
            _ => false,
        };
        let writable = self.editable
            && owned
            && author.as_deref() == Some("轻办")
            && text.is_some()
            && rect.is_some_and(|[x, y, w, h]| {
                let [pw, ph] = space.size();
                x >= -0.02 && y >= -0.02 && x + w <= pw + 0.02 && y + h <= ph + 0.02
            })
            && object.is_some_and(|id| !self.linked.contains(&id))
            && d.get(b"F")
                .and_then(Object::as_i64)
                .is_ok_and(|flags| flags & !(4 | 8 | 16) == 0)
            && (!d.has(b"P") || d.get(b"P").and_then(Object::as_reference).ok() == Some(page_id))
            && ![
                b"Popup".as_slice(),
                b"IRT",
                b"Parent",
                b"RC",
                b"RT",
                b"State",
                b"StateModel",
                b"OC",
                b"A",
                b"AA",
            ]
            .iter()
            .any(|key| d.has(key));
        Ok(Some(Review {
            page,
            page_id,
            slot,
            object,
            kind,
            writable,
            rect,
            value: ReviewValue {
                text: text.unwrap_or_else(|| "内容过长或编码不受支持".into()),
                color,
                size,
            },
            author: author.unwrap_or_default(),
        }))
    }

    pub(super) fn page(
        &self,
        list: &mut ReviewList,
        page: usize,
        id: ObjectId,
        turns: i32,
        pending: Vec<crate::native::Note>,
    ) {
        let Ok(d) = self.doc.get_dictionary(id) else {
            list.partial = true;
            return;
        };
        if !d.has(b"Annots") && pending.is_empty() {
            return;
        }
        let Ok(space) = Space::read(self.doc, id, turns) else {
            list.partial = true;
            return;
        };
        if d.has(b"Annots") {
            if let Ok(refs) = d.get_deref(b"Annots", self.doc).and_then(Object::as_array) {
                list.partial |= refs.len() > MAX_ROWS;
                for (slot, obj) in refs.iter().take(MAX_ROWS).enumerate() {
                    match self.entry(page, id, space, slot, obj) {
                        Ok(Some(entry)) => list.push(entry),
                        Ok(None) => (),
                        Err(_) => list.partial = true,
                    }
                    if list.full() {
                        return;
                    }
                }
            } else {
                list.partial = true;
            }
        }
        // In-memory annotations produced by the older native page pipeline.
        for (i, note) in pending.into_iter().enumerate() {
            let [w, h] = space.size();
            let (kind, color) = if note.inline {
                (ReviewKind::Text, TEXT_COLOR)
            } else {
                (ReviewKind::Note, NOTE_COLOR)
            };
            list.push(Review {
                page,
                page_id: id,
                slot: i,
                object: None,
                kind,
                author: "轻办".into(),
                writable: false,
                rect: Some([w * note.x - 10., h * note.y - 10., 20., 20.]),
                value: ReviewValue {
                    text: note.text,
                    color,
                    size: note.size,
                },
            });
            if list.full() {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests;
