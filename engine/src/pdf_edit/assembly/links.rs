//! Page copying can convert an internal destination into a jump to page 1.
//! Only the source graph knows which page the author actually referenced.
use super::*;
use lopdf::Dictionary;
use std::{collections::HashMap, sync::atomic::AtomicBool};

pub(super) struct Links<'a> {
    source: &'a Document,
    pages: HashMap<ObjectId, ObjectId>,
    names: HashMap<&'a [u8], &'a Object>,
}

fn internal(doc: &Document, a: &Dictionary) -> bool {
    matches!(
        a.get_deref(b"Subtype", doc).and_then(Object::as_name),
        Ok(b"Link")
    ) && (a.has(b"Dest")
        || !a.has(b"A")
        || matches!(
            a.get_deref(b"A", doc)
                .and_then(Object::as_dict)
                .and_then(|d| d.get_deref(b"S", doc))
                .and_then(Object::as_name),
            Ok(b"GoTo")
        ))
}

impl<'a> Links<'a> {
    pub(super) fn new(
        source: &'a Document,
        pairs: impl Iterator<Item = (ObjectId, ObjectId)>,
    ) -> Result<Self> {
        let mut pages = HashMap::new();
        for (from, to) in pairs {
            // Match page_links(): prefer the first copy, except self-links.
            pages.entry(from).or_insert(to);
        }
        let names = navigation::names(source, source.catalog()?, &AtomicBool::new(false))?;
        Ok(Self {
            source,
            pages,
            names,
        })
    }

    fn destination(&self, a: &Dictionary, from: ObjectId, to: ObjectId) -> Option<Vec<Object>> {
        let doc = self.source;
        let mut value = a.get_deref(b"Dest", doc).ok().or_else(|| {
            a.get_deref(b"A", doc)
                .ok()?
                .as_dict()
                .ok()?
                .get_deref(b"D", doc)
                .ok()
        })?;
        if let Object::Name(key) | Object::String(key, _) = value {
            value = doc.dereference(self.names.get(key.as_slice())?).ok()?.1;
        }
        if let Object::Dictionary(d) = value {
            value = d.get_deref(b"D", doc).ok()?;
        }
        let (first, params) = value.as_array().ok()?.split_first()?;
        let page = first.as_reference().ok()?;
        let dest = if page == from {
            to
        } else {
            *self.pages.get(&page)?
        };
        let mut result = vec![Object::Reference(dest)];
        if !(1..=5).contains(&params.len()) {
            return None;
        }
        for (i, obj) in params.iter().enumerate() {
            let arg = doc.dereference(obj).ok()?.1;
            match (i, arg) {
                (0, Object::Name(_)) => (),
                (1.., Object::Null | Object::Integer(_) | Object::Real(_)) => (),
                _ => return None,
            }
            result.push(arg.clone());
        }
        Some(result)
    }

    /// Do not rely on the order of annotations in the native export. Copy
    /// each local link with its own rectangle, appearance and coordinates.
    /// A missing target leaves an inert annotation, never an omitted page.
    pub(super) fn restore(
        &self,
        target: &mut Document,
        from: ObjectId,
        to: ObjectId,
    ) -> Result<()> {
        let doc = self.source;
        let page = doc.get_dictionary(from)?;
        if !page.has(b"Annots") {
            return Ok(());
        }
        let source = page.get_deref(b"Annots", doc)?.as_array()?;
        ensure!(source.len() <= 50_000, "页面批注过多");
        let mut links = vec![];
        for item in source {
            let orig = doc.dereference(item)?.1.as_dict()?;
            if !internal(doc, orig) {
                continue;
            }
            let mut a = orig.clone();
            for key in [b"Dest".as_slice(), b"A", b"AA", b"Popup", b"IRT", b"Parent"] {
                a.remove(key);
            }
            if let Some(dest) = self.destination(orig, from, to) {
                a.set("Dest", dest);
            }
            a.set("P", to);
            links.push(Object::Reference(target.try_add_object(a)?));
        }
        if links.is_empty() {
            return Ok(());
        }
        let mut annotations = vec![];
        let mut replacements = links.into_iter();
        let page = target.get_dictionary(to)?;
        if page.has(b"Annots") {
            for obj in page.get_deref(b"Annots", target)?.as_array()? {
                let a = target.dereference(obj)?.1.as_dict()?;
                if internal(target, a) {
                    annotations.extend(replacements.next());
                } else {
                    annotations.push(obj.clone());
                }
            }
        }
        annotations.extend(replacements);
        target.get_dictionary_mut(to)?.set("Annots", annotations);
        Ok(())
    }
}
