//! A shared read-only outline for the PDF sidebar and structural comparison.
//! Follow only in-document destinations. No launch actions or remote links.
use super::*;
use lopdf::{Dictionary, Object};
use std::{
    collections::{HashMap, HashSet},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Debug, PartialEq)]
pub struct Bookmark {
    pub(crate) node: Option<ObjectId>,
    pub title: String,
    pub level: u8,
    /// Index in the current tab, including unsaved page reordering.
    pub page: Option<usize>,
    pub point: Option<[f32; 2]>,
    pub(crate) unresolved: String,
}

#[derive(Deserialize)]
pub(crate) struct NativeLink {
    pub rect: [f32; 4],
    pub page: Option<usize>,
    pub point: Option<[f32; 2]>,
    pub url: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LinkTarget {
    Page(usize, Option<[f32; 2]>),
    Web(String),
}

impl Pdf {
    /// Resolve source page IDs against the current tab, including unsaved
    /// reorders. Never let a deleted destination refer to an unrelated page.
    pub fn page_links(&self, index: usize) -> Vec<([f32; 4], LinkTarget)> {
        let Some(page) = self.pages.get(index) else {
            return vec![];
        };
        let native = page.native_links();
        if native.is_empty() {
            return vec![];
        }
        let mut order = HashMap::new();
        for (i, p) in self.pages.iter().enumerate() {
            if Rc::ptr_eq(&page.src, &p.src) {
                order.entry(p.ordinal()).or_insert(i);
            }
        }
        order.insert(page.ordinal(), index);
        native
            .into_iter()
            .filter_map(|link| {
                if !link.rect.iter().all(|v| v.is_finite())
                    || link.rect[2] <= 0.
                    || link.rect[3] <= 0.
                {
                    return None;
                }
                let target = if let Some(n) = link.page {
                    LinkTarget::Page(*order.get(&n)?, link.point)
                } else {
                    let url = link.url?;
                    let (scheme, _) = url.split_once("://")?;
                    if !page.copyable()
                        || !(scheme.eq_ignore_ascii_case("http")
                            || scheme.eq_ignore_ascii_case("https"))
                    {
                        return None;
                    }
                    LinkTarget::Web(url)
                };
                Some((link.rect, target))
            })
            .collect()
    }
}
#[derive(Default, Debug)]
pub struct Outline {
    pub bookmarks: Vec<Bookmark>,
    pub partial: bool,
}
pub(super) const LIMIT: usize = 80_000;

fn field<'a>(doc: &'a Document, d: &'a Dictionary, key: &[u8]) -> Option<&'a Object> {
    Some(doc.dereference(d.get(key).ok()?).ok()?.1)
}
fn key(o: &Object) -> Option<&[u8]> {
    match o {
        Object::String(bytes, _) | Object::Name(bytes) => Some(bytes),
        _ => None,
    }
}
fn text(o: &Object) -> String {
    match o {
        Object::String(..) => lopdf::decode_text_string(o).unwrap_or_default(),
        Object::Name(v) => String::from_utf8_lossy(v).into_owned(),
        _ => String::new(),
    }
}
pub(super) fn names<'a>(
    doc: &'a Document,
    root: &'a Dictionary,
    stop: &AtomicBool,
) -> Result<HashMap<&'a [u8], &'a Object>> {
    let mut out = HashMap::new();
    if let Some(Object::Dictionary(d)) = field(doc, root, b"Dests") {
        for (name, dest) in d.iter().take(LIMIT) {
            out.insert(name.as_slice(), dest);
        }
    }
    let mut stack = Vec::new();
    if let Some(Object::Dictionary(d)) = field(doc, root, b"Names")
        && let Ok(tree) = d.get(b"Dests")
    {
        stack.push(tree);
    }
    let mut seen = HashSet::new();
    let mut visited = 0;
    while let Some(node) = stack.pop() {
        ensure!(!stop.load(Ordering::Relaxed), "已取消");
        visited += 1;
        if visited > LIMIT || out.len() >= LIMIT {
            break;
        }
        let Ok((id, Object::Dictionary(node))) = doc.dereference(node) else {
            continue;
        };
        if id.is_some_and(|id| !seen.insert(id)) {
            continue;
        }
        if let Some(Object::Array(items)) = field(doc, node, b"Names") {
            for pair in items.chunks_exact(2).take(LIMIT - out.len()) {
                if let Some(name) = key(&pair[0]) {
                    out.insert(name, &pair[1]);
                }
            }
        }
        if let Some(Object::Array(kids)) = field(doc, node, b"Kids") {
            stack.extend(
                kids.iter()
                    .take(LIMIT.saturating_sub(visited + stack.len())),
            );
        }
    }
    Ok(out)
}

fn target(
    doc: &Document,
    d: &Dictionary,
    named: &HashMap<&[u8], &Object>,
    order: &HashMap<ObjectId, usize>,
) -> (Option<usize>, String, Option<[f32; 2]>) {
    let mut destination = field(doc, d, b"Dest");
    if destination.is_none()
        && let Some(Object::Dictionary(action)) = field(doc, d, b"A")
    {
        let local = matches!(field(doc,action,b"S"),Some(Object::Name(name)) if name==b"GoTo");
        let dest = field(doc, action, b"D");
        if !local {
            return (None, dest.map(text).unwrap_or_default(), None);
        }
        destination = dest;
    }
    let Some(mut dest) = destination else {
        return (None, String::new(), None);
    };
    if let Some(name) = key(dest) {
        let Some((_, resolved)) = named.get(name).and_then(|v| doc.dereference(v).ok()) else {
            return (None, text(dest), None);
        };
        dest = resolved;
    }
    if let Object::Dictionary(d) = dest
        && let Some(v) = field(doc, d, b"D")
    {
        dest = v;
    }
    let page = dest
        .as_array()
        .ok()
        .and_then(|v| v.first())
        .and_then(|v| v.as_reference().ok())
        .and_then(|id| order.get(&id))
        .copied();
    if page.is_none() {
        (None, "目标不在当前页组".into(), None)
    } else {
        let point = dest.as_array().ok().and_then(|values| {
            let num = |i: usize| values.get(i)?.as_float().ok().filter(|n| n.is_finite());
            match values.get(1)?.as_name().ok()? {
                b"XYZ" => Some([num(2).unwrap_or(0.), num(3)?]),
                b"FitH" | b"FitBH" => Some([0., num(2)?]),
                b"FitR" => Some([num(2)?, num(5)?]),
                _ => None,
            }
        });
        (page, String::new(), point)
    }
}

pub(crate) fn collect(
    doc: &Document,
    order: &HashMap<ObjectId, usize>,
    stop: &AtomicBool,
    limit: usize,
) -> Result<Outline> {
    let mut result = Outline::default();
    let root = doc.catalog()?;
    let Some(first) =
        field(doc, root, b"Outlines").and_then(|o| o.as_dict().ok()?.get(b"First").ok())
    else {
        return Ok(result);
    };
    let named = names(doc, root, stop)?;
    let mut stack = vec![(first, 1u8)];
    let mut seen = HashSet::new();
    let mut remaining = 8 * 1024 * 1024usize;
    while let Some((item, level)) = stack.pop() {
        ensure!(!stop.load(Ordering::Relaxed), "已取消");
        if result.bookmarks.len() >= limit.min(LIMIT) {
            result.partial = true;
            break;
        }
        let Ok((id, Object::Dictionary(d))) = doc.dereference(item) else {
            result.partial = true;
            continue;
        };
        if id.is_some_and(|id| !seen.insert(id)) {
            result.partial = true;
            continue;
        }
        let title = field(doc, d, b"Title").map(text).unwrap_or_default();
        let (page, unresolved, point) = target(doc, d, &named, order);
        let Some(left) = remaining.checked_sub(title.len() + unresolved.len()) else {
            result.partial = true;
            break;
        };
        remaining = left;
        result.bookmarks.push(Bookmark {
            node: id,
            title,
            level,
            page,
            point,
            unresolved,
        });
        if let Ok(next) = d.get(b"Next") {
            stack.push((next, level));
        }
        if let Ok(child) = d.get(b"First") {
            if level < 64 {
                stack.push((child, level + 1));
            } else {
                result.partial = true;
            }
        }
    }
    Ok(result)
}
