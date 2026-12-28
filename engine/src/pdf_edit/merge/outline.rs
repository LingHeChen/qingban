//! Keep the destination catalog and its existing outline nodes. Imported
//! targets are made explicit to avoid collisions between named destinations.
use super::*;
use std::collections::HashMap;

type Names<'a> = HashMap<&'a [u8], &'a Object>;

fn destination(
    doc: &Document,
    entry: &Dictionary,
    names: &Names<'_>,
    allowed: &HashSet<ObjectId>,
) -> Result<Option<Object>> {
    ensure!(!entry.has(b"AA"), "无法安全合并自动动作");
    let mut value = if entry.has(b"A") {
        let action = entry.get_deref(b"A", doc)?.as_dict()?;
        ensure!(
            !action.has(b"Next") && !entry.has(b"Dest"),
            "无法安全合并组合动作"
        );
        match action.get_deref(b"S", doc)?.as_name()? {
            b"URI" => return Ok(None),
            b"GoTo" => action.get_deref(b"D", doc)?,
            _ => bail!("所选页面含不支持的链接动作"),
        }
    } else if entry.has(b"Dest") {
        entry.get_deref(b"Dest", doc)?
    } else {
        return Ok(None);
    };
    if let Object::Name(name) | Object::String(name, _) = value {
        let named = names.get(name.as_slice()).context("所选页的命名链接无效")?;
        value = doc.dereference(named)?.1;
    }
    if let Object::Dictionary(dict) = value {
        value = dict.get_deref(b"D", doc)?;
    }
    let array = value.as_array()?;
    ensure!(
        array
            .first()
            .and_then(|p| p.as_reference().ok())
            .is_some_and(|p| allowed.contains(&p)),
        "有链接指向未选页面，请一并选择目标页"
    );
    Ok(Some(value.clone()))
}

pub(super) fn annotations(
    source: &mut Document,
    selected: &[ObjectId],
    allowed: &HashSet<ObjectId>,
    stop: &AtomicBool,
) -> Result<()> {
    let names = navigation::names(source, source.catalog()?, stop)?;
    let mut patches = Vec::new();
    for &page in selected {
        active(stop)?;
        let data = source.get_dictionary(page)?;
        ensure!(
            !data.has(b"AA") && !data.has(b"PresSteps"),
            "页面含自动动作，已停止合并"
        );
        if !data.has(b"Annots") {
            continue;
        }
        let entries = data.get_deref(b"Annots", source)?.as_array()?;
        ensure!(entries.len() <= 50_000, "页面批注过多");
        let mut changed = false;
        let mut next = Vec::new();
        for item in entries {
            let (id, obj) = source.dereference(item)?;
            let dict = obj.as_dict()?;
            ensure!(
                !matches!(
                    dict.get_deref(b"Subtype", source)?.as_name()?,
                    b"Widget" | b"RichMedia" | b"Screen" | b"Movie" | b"3D"
                ),
                "页面含表单或交互媒体，已停止合并"
            );
            let Some(dest) = destination(source, dict, &names, allowed)? else {
                next.push(item.clone());
                continue;
            };
            let mut copy = dict.clone();
            copy.remove(b"A");
            copy.set("Dest", dest);
            if let Some(id) = id {
                patches.push((id, copy));
                next.push(item.clone());
            } else {
                next.push(Object::Dictionary(copy));
                changed = true;
            }
        }
        if changed {
            let mut copy = data.clone();
            copy.set("Annots", next);
            patches.push((page, copy));
        }
    }
    for (id, dict) in patches {
        *source.get_dictionary_mut(id)? = dict;
    }
    Ok(())
}

pub(super) fn read(doc: &Document, ids: &[ObjectId], stop: &AtomicBool) -> Result<Vec<Bookmark>> {
    let order = ids.iter().enumerate().map(|(i, &id)| (id, i)).collect();
    let marks = navigation::collect(doc, &order, stop, navigation::LIMIT)?;
    ensure!(!marks.partial, "书签目录不完整，已停止合并");
    if doc.catalog()?.has(b"Outlines") {
        let root = doc.catalog()?.get(b"Outlines")?.as_reference()?;
        bookmark::validate(doc, root, &marks.bookmarks)?;
    }
    Ok(marks.bookmarks)
}

/// Only selected destinations are transferred. Keep ancestor headings so
/// their children don't become an unrelated flat list.
pub(super) fn append(
    doc: &mut Document,
    source: &Document,
    ids: &[ObjectId],
    allowed: &HashSet<ObjectId>,
    stop: &AtomicBool,
) -> Result<usize> {
    let marks = read(source, ids, stop)?;
    let mut keep = Vec::with_capacity(marks.len());
    let mut parents = Vec::<Option<usize>>::new();
    let mut stack = Vec::<usize>::new();
    for (i, mark) in marks.iter().enumerate() {
        let has_target = mark.page.is_some_and(|p| allowed.contains(&ids[p]));
        let node = source.get_dictionary(mark.node.context("源书签格式无效")?)?;
        ensure!(
            mark.page.is_some() || !node.has(b"A") && !node.has(b"Dest"),
            "源文件含无法定位的书签"
        );
        stack.truncate(mark.level as usize - 1);
        parents.push(stack.last().copied());
        stack.push(i);
        keep.push(has_target);
    }
    for i in (0..marks.len()).rev() {
        if keep[i]
            && let Some(parent) = parents[i]
        {
            keep[parent] = true;
        }
    }
    if !keep.contains(&true) {
        return Ok(0);
    }
    let names = navigation::names(source, source.catalog()?, stop)?;
    let root = bookmark::root(doc)?;
    let mut total = 0;
    let mut nodes = vec![root; marks.len()];
    for (i, mark) in marks.iter().enumerate().filter(|(i, _)| keep[*i]) {
        active(stop)?;
        let id = doc.new_object_id();
        nodes[i] = id;
        let parent = parents[i].map_or(root, |p| nodes[p]);
        let old = source.get_dictionary(mark.node.unwrap())?;
        let mut fresh = Dictionary::new();
        for key in [b"Title".as_slice(), b"F", b"C", b"Count"] {
            if let Ok(value) = old.get(key) {
                fresh.set(key.to_vec(), value.clone());
            }
        }
        if mark.page.is_some_and(|p| allowed.contains(&ids[p])) {
            let dest = destination(source, old, &names, allowed)?.context("源书签目标无效")?;
            fresh.set("Dest", dest);
        }
        fresh.set("Parent", parent);
        let container = doc.get_dictionary_mut(parent)?;
        if let Ok(prev) = container.get(b"Last").and_then(Object::as_reference) {
            fresh.set("Prev", prev);
            container.set("Last", id);
            doc.get_dictionary_mut(prev)?.set("Next", id);
        } else {
            container.set("First", id);
            container.set("Last", id);
        }
        doc.set_object(id, fresh);
        total += 1;
    }
    Ok(total)
}
