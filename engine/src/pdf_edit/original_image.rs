//! Edit one placement of an existing image. The XObject itself may be
//! referenced by other graphics programs, by later Do calls or by other pages.
mod graphics;

use super::{
    Content, Id, Item, Space, objects,
    original::{MAX_BYTES, Matrix, Resources, numbers, stream},
};
use anyhow::{Context, Result, ensure};
use graphics::{Graphics, Placement};
use lopdf::{
    Dictionary, Document, Object, ObjectId,
    content::{Content as Operators, Operation},
};
use std::collections::BTreeMap;

// The no-op marker retains the Do ordinal of a deleted placement. A future
// edit can still address a later copy of the very same image unambiguously.
const REMOVED: &[u8] = b"QBRemovedImage";

pub(super) fn scan(doc: &Document, page: ObjectId, space: Space) -> Result<Vec<Item>> {
    Ok(walk(doc, page, space, None)?.items)
}

fn image_size(doc: &Document, dict: &Dictionary) -> Option<(u32, u32)> {
    if dict.get(b"Subtype").ok()?.as_name().ok()? != b"Image"
        || dict.has(b"Mask")
        || dict.has(b"Alternates")
        || dict.has(b"OC")
        || dict.has(b"F")
        || (dict.has(b"ImageMask") && dict.get_deref(b"ImageMask", doc).ok()?.as_bool().ok()?)
    {
        return None;
    }
    let dimension = |key| {
        let n = dict.get_deref(key, doc).ok()?.as_i64().ok()?;
        u32::try_from(n).ok().filter(|&n| n > 0)
    };
    Some((dimension(b"Width")?, dimension(b"Height")?))
}

// Read only image dictionaries, even for a full-page high-DPI scan. A
// straightforward grayscale alpha channel travels with the image; masking
// by other graphics programs or a color key is deliberately unsupported.
fn image(doc: &Document, xobjects: &Dictionary, key: &[u8]) -> Option<Content> {
    let d = &xobjects.get_deref(key, doc).ok()?.as_stream().ok()?.dict;
    let (width, height) = image_size(doc, d)?;
    if d.has(b"SMask") {
        let mask = &d.get_deref(b"SMask", doc).ok()?.as_stream().ok()?.dict;
        if mask.has(b"SMask")
            || mask.has(b"Matte")
            || image_size(doc, mask)? != (width, height)
            || mask.get_deref(b"ColorSpace", doc).ok()?.as_name().ok()? != b"DeviceGray"
        {
            return None;
        }
    }
    Some(Content::EmbeddedImage { width, height })
}

struct Source {
    image: Content,
    inner: Matrix,
    child: Option<Vec<u8>>,
}

fn read_source(
    doc: &Document,
    resources: &Resources<'_>,
    xobjects: &Dictionary,
    key: &[u8],
    forms_left: &mut usize,
) -> Option<Source> {
    if let Some(image) = image(doc, xobjects, key) {
        return Some(Source {
            image,
            inner: Matrix::UNIT,
            child: None,
        });
    }
    // Quartz wraps individual pictures in a local transparency group. A
    // group is selectable only if the single image is its entire artwork.
    let form = xobjects.get_deref(key, doc).ok()?.as_stream().ok()?;
    let d = &form.dict;
    if d.get(b"Subtype").ok()?.as_name().ok()? != b"Form"
        || d.has(b"F")
        || d.has(b"OC")
        || d.has(b"Ref")
        || d.has(b"QBLayerVersion")
        || d.has(b"QBEdit")
    {
        return None;
    }
    *forms_left = forms_left.checked_sub(1)?;
    let values = |key| d.get_deref(key, doc).ok()?.as_array().ok();
    let crop = numbers::<4>(values(b"BBox")?).ok()?.map(|v| v as f32);
    let local = Space { crop, rotation: 0 };
    let matrix = if d.has(b"Matrix") {
        Matrix(numbers(values(b"Matrix")?).ok()?)
    } else {
        Matrix::UNIT
    };
    let children = d
        .get_deref(b"Resources", doc)
        .ok()?
        .as_dict()
        .ok()?
        .get_deref(b"XObject", doc)
        .ok()?
        .as_dict()
        .ok()?;
    let bytes = form.get_plain_content_with_limit(16 * 1024).ok()?;
    let ops = Operators::decode_strict(&bytes).ok()?.operations;
    let mut state = Graphics::new(local);
    let mut found = None;
    for op in ops {
        match (op.operator.as_str(), op.operands.as_slice()) {
            ("Do", [Object::Name(child)]) if found.is_none() => {
                let placed = state.placement(local, false, Matrix::UNIT)?;
                found = Some(Source {
                    image: image(doc, children, child)?,
                    inner: matrix.concat(placed.ctm.0),
                    child: Some(child.clone()),
                });
            }
            ("q" | "Q" | "cm" | "re" | "W" | "W*" | "n" | "ri", _) => {
                state.observe(&op, resources, local).ok()?
            }
            _ => return None,
        }
    }
    found
}

struct Target {
    slot: usize,
    op: usize,
    key: Vec<u8>,
    placement: Placement,
    child: Option<Vec<u8>>,
}

#[derive(Default)]
struct Scene {
    items: Vec<Item>,
    selected: Option<Target>,
    // Include masked, clipped and other unselectable placements.
    uses: BTreeMap<Vec<u8>, usize>,
}

fn walk(doc: &Document, page: ObjectId, space: Space, before: Option<&Item>) -> Result<Scene> {
    let mut scene = Scene::default();
    let resources = Resources::read(doc, page)?;
    let Some(dict) = resources.dict.filter(|d| d.has(b"XObject")) else {
        return Ok(scene);
    };
    let xobjects = dict.get_deref(b"XObject", doc)?.as_dict()?;
    let mut state = Graphics::new(space);
    let mut left = MAX_BYTES;
    let mut steps = 0;
    let mut sequence = 0;
    let mut sources = BTreeMap::new();
    let mut forms_left = 256;
    for (slot, id) in stream::contents(doc, page)?.into_iter().enumerate() {
        let source = doc.get_object(id)?.as_stream()?;
        ensure!(!source.dict.has(b"F"), "本页图片依赖外部文件");
        let bytes = source.get_plain_content_with_limit(left)?;
        left -= bytes.len();
        let ops = Operators::decode_strict(&bytes)?.operations;
        steps += ops.len();
        ensure!(steps <= 500_000, "本页图形过多，暂不支持修改原图");
        let mut inline = false;
        for (index, op) in ops.iter().enumerate() {
            match (op.operator.as_str(), op.operands.as_slice()) {
                ("BI", _) => inline = true,
                ("MP", [Object::Name(tag)]) if tag == REMOVED => sequence += 1,
                ("Do", [Object::Name(key)]) => {
                    let id = Id::OriginalImage(sequence);
                    sequence += 1;
                    if let Some(before) = before {
                        *scene.uses.entry(key.clone()).or_default() += 1;
                        if before.id != id {
                            continue;
                        }
                    }
                    // The byte locator never crosses opaque inline-image payloads.
                    if inline || !xobjects.has(key) {
                        continue;
                    }
                    let Some(source) = sources.entry(key.clone()).or_insert_with(|| {
                        read_source(doc, &resources, xobjects, key, &mut forms_left)
                    }) else {
                        continue;
                    };
                    // Reuse an existing isolated cm instead of nesting one
                    // more q/Q pair for every subsequent drag or resize.
                    let isolated = index >= 2
                        && ops[index - 2].operator == "q"
                        && ops[index - 1].operator == "cm"
                        && ops.get(index + 1).is_some_and(|o| o.operator == "Q");
                    let Some(placement) = state.placement(space, isolated, source.inner) else {
                        continue;
                    };
                    let item = Item {
                        id,
                        rect: placement.rect,
                        content: source.image.clone(),
                        color: 0,
                        size: 1.,
                        style: Default::default(),
                    };
                    if let Some(before) = before {
                        ensure!(before == &item, "原图已变化，请重新选择");
                        scene.selected = Some(Target {
                            slot,
                            op: index,
                            key: key.clone(),
                            placement,
                            child: source.child.clone(),
                        });
                    } else {
                        ensure!(scene.items.len() < 20_000, "本页图片过多，暂不支持修改原图");
                        scene.items.push(item);
                    }
                }
                ("Do", _) => anyhow::bail!("原图指令不完整"),
                _ => state.observe(op, &resources, space)?,
            }
        }
    }
    Ok(scene)
}

pub(super) fn crop_source<'a>(
    doc: &'a Document,
    page: ObjectId,
    space: Space,
    item: &Item,
) -> Result<(&'a lopdf::Stream, [[f32; 2]; 3])> {
    let target = walk(doc, page, space, Some(item))?
        .selected
        .context("找不到要裁切的原图")?;
    let resources = Resources::read(doc, page)?;
    let xobjects = resources
        .dict
        .context("缺少原图资源")?
        .get_deref(b"XObject", doc)?
        .as_dict()?;
    let stream = xobjects.get_deref(&target.key, doc)?.as_stream()?;
    let source = if let Some(child) = target.child {
        stream
            .dict
            .get_deref(b"Resources", doc)?
            .as_dict()?
            .get_deref(b"XObject", doc)?
            .as_dict()?
            .get_deref(&child, doc)?
            .as_stream()?
    } else {
        stream
    };
    Ok((source, target.placement.source_axes(space)))
}

fn operation(name: &str, key: &[u8]) -> Operation {
    Operation::new(name, vec![Object::Name(key.into())])
}

// A legacy form without /Resources may look up images in the invoking
// page. Do not retire a name if such a use cannot be ruled out.
fn may_retire(doc: &Document, page: ObjectId, res: &Dictionary, x: &Dictionary) -> bool {
    if res.has(b"Pattern")
        || res.has(b"ExtGState")
        || doc.get_dictionary(page).is_ok_and(|d| d.has(b"Annots"))
    {
        return false;
    }
    if res.has(b"Font")
        && !res
            .get_deref(b"Font", doc)
            .and_then(Object::as_dict)
            .is_ok_and(|fonts| {
                fonts.iter().all(|(_, obj)| {
                    doc.dereference(obj)
                        .and_then(|(_, obj)| obj.as_dict())
                        .is_ok_and(|font| {
                            matches!(
                                font.get(b"Subtype").and_then(Object::as_name),
                                Ok(b"Type0" | b"Type1" | b"TrueType" | b"MMType1")
                            )
                        })
                })
            })
    {
        return false;
    }
    x.iter().all(|(_, obj)| {
        doc.dereference(obj)
            .and_then(|(_, obj)| obj.as_stream())
            .is_ok_and(|s| {
                s.dict
                    .get(b"Subtype")
                    .and_then(Object::as_name)
                    .is_ok_and(|t| t == b"Image" || (t == b"Form" && s.dict.has(b"Resources")))
            })
    })
}

fn replace_source(
    doc: &mut Document,
    x: &Dictionary,
    key: &[u8],
    child: Option<&[u8]>,
    data: &[u8],
) -> Result<ObjectId> {
    let picture = objects::embed_picture(doc, data)?;
    let Some(child) = child else {
        return Ok(picture);
    };
    // Retain the group's own color space, isolated transparency and clipping
    // program. Its stream, resources and XObject map can all be shared.
    let mut group = x.get_deref(key, doc)?.as_stream()?.clone();
    let mut resources = group.dict.get_deref(b"Resources", doc)?.as_dict()?.clone();
    let mut nested = resources.get_deref(b"XObject", doc)?.as_dict()?.clone();
    nested.set(child, picture);
    resources.set("XObject", nested);
    group.dict.set("Resources", resources);
    Ok(doc.add_object(group))
}

pub(super) fn change(
    doc: &mut Document,
    page: ObjectId,
    space: Space,
    before: &Item,
    after: Option<&Item>,
) -> Result<()> {
    let scene = walk(doc, page, space, Some(before))?;
    let Target {
        slot,
        op,
        key,
        placement,
        child,
    } = scene.selected.context("找不到原图，请重新选择")?;
    let mut draw = operation("Do", &key);
    let mut range = op..op + 1;
    let mut replacement = None;
    let mut transform = None;
    if let Some(next) = after {
        next.check(space)?;
        ensure!(next.id == before.id, "原图编号不一致");
        match &next.content {
            Content::EmbeddedImage { .. } if next.content == before.content => {}
            Content::Image(data) => replacement = Some(data),
            _ => anyhow::bail!("请为该对象选择新的图片"),
        }
        if next.rect != before.rect {
            transform = Some(placement.transform(space, next.rect)?);
        }
    }
    // Never mutate a shared resource dictionary, an inherited dictionary or
    // the source stream. A replacement gets its own page-local image name.
    let mut updated = None;
    if replacement.is_some() || after.is_none() {
        let mut res = Resources::read(doc, page)?
            .dict
            .context("原图片资源缺失")?
            .clone();
        let mut x = res.get_deref(b"XObject", doc)?.as_dict()?.clone();
        // Fresh private names are never dependencies of source forms.
        // Reclaim them on the last use even on pages with annotations or
        // graphics states, so repeatedly replacing a large image stays cheap.
        let owned = key.starts_with(b"QBImage")
            && x.get_deref(&key, doc)?
                .as_stream()?
                .dict
                .get(b"QBImageKey")
                .and_then(Object::as_name)
                .ok()
                == Some(key.as_slice());
        let retire = scene.uses.get(&key) == Some(&1) && (owned || may_retire(doc, page, &res, &x));
        if let Some(data) = replacement {
            let name = (0..=x.len() + scene.uses.len())
                .map(|n| format!("QBImage{n:X}"))
                .find(|n| !x.has(n.as_bytes()) && !scene.uses.contains_key(n.as_bytes()))
                .context("无法分配图片资源名称")?;
            let picture = replace_source(doc, &x, &key, child.as_deref(), data)?;
            doc.get_object_mut(picture)?
                .as_stream_mut()?
                .dict
                .set("QBImageKey", Object::Name(name.as_bytes().to_vec()));
            draw = operation("Do", name.as_bytes());
            x.set(name, picture);
        }
        if retire {
            x.remove(&key);
        }
        if retire || replacement.is_some() {
            res.set("XObject", x);
            updated = Some(res);
        }
    }
    let ops = if after.is_none() {
        vec![operation("MP", REMOVED)]
    } else if let Some(matrix) = transform {
        let cm = Operation::new("cm", matrix.into_iter().map(Object::Real).collect());
        if placement.parent.is_some() {
            range.start -= 1;
            vec![cm, draw]
        } else {
            vec![
                Operation::new("q", vec![]),
                cm,
                draw,
                Operation::new("Q", vec![]),
            ]
        }
    } else {
        vec![draw]
    };
    stream::rewrite(doc, page, slot, range, &ops)?;
    if let Some(dict) = updated {
        doc.get_dictionary_mut(page)?.set("Resources", dict);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
