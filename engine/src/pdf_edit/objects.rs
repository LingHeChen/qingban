//! Editable additions are ordinary PDF Form XObjects. A single page-local
//! invocation paints the layer; updating it never rewrites the page's original
//! operators. The PDF remains readable without any Qingban-specific support.
use super::{Content, Id, Item, Space, TextStyle, Typeface};
use anyhow::{Context, Result, bail, ensure};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;

mod fonts;
mod picture;
mod text;

pub(super) use picture::embed as embed_picture;
pub(super) use text::advances as text_advances;
pub(super) use text::metrics as text_metrics;

pub(super) fn text_size_with_style(
    text: &str,
    size: f32,
    width: f32,
    style: TextStyle,
) -> Result<[f32; 2]> {
    text::measure(text, size, width, style)
}

pub(super) fn text_lines(
    text: &str,
    size: f32,
    width: f32,
    style: TextStyle,
) -> Result<Vec<(std::ops::Range<usize>, f32)>> {
    text::lines(text, size, width, style)
}

const LAYER: &str = "QBEditLayer";
const MAX_ITEMS: usize = 4096;
const MAX_RECORD: usize = 4 * 1024 * 1024;

pub(super) fn nums<const N: usize>(values: [f32; N]) -> Object {
    Object::Array(values.into_iter().map(Object::from).collect())
}

pub(super) fn transparency(doc: &mut Document) {
    if matches!(doc.version.as_str(), "1.0" | "1.1" | "1.2" | "1.3") {
        doc.version = "1.4".to_owned();
    }
}

fn id(item: &Item) -> Result<u64> {
    match item.id {
        Id::Added(id) if id != 0 => Ok(id),
        _ => bail!("无效的 PDF 编辑对象编号"),
    }
}

// Keep the model coordinates at the last edit, in the page's then-visible
// orientation. No dependence on /Rotate inheritance or a zero CropBox origin.
#[derive(Serialize, Deserialize)]
struct Record {
    crop: [f32; 4],
    rotation: i32,
    rect: [f32; 4],
    color: u32,
    size: f32,
    #[serde(default)]
    style: TextStyle,
    kind: Kind,
}

#[derive(Serialize, Deserialize)]
enum Kind<Points = Vec<[f32; 2]>> {
    Text(String),
    Image,
    Highlight,
    Underline,
    Strike,
    Rectangle,
    Arrow([[f32; 2]; 2]),
    Ink(Points),
}

fn in_space(mut item: Item, from: Space, to: Space) -> Item {
    if from.rotation == to.rotation && from.crop == to.crop {
        return item;
    }
    let [x, y, w, h] = item.rect;
    let convert = |point| to.to_view(from.to_pdf(point));
    let [x0, y0] = convert([x, y]);
    let [x1, y1] = convert([x + w, y + h]);
    item.rect = [x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs()];
    let points: &mut [[f32; 2]] = match &mut item.content {
        Content::Ink(p) => p,
        Content::Arrow(p) => p,
        _ => return item,
    };
    let turns = (to.rotation - from.rotation).rem_euclid(360) / 90;
    for point in points {
        for _ in 0..turns {
            *point = [1. - point[1], point[0]];
        }
    }
    item
}

impl Record {
    fn read(
        doc: &Document,
        form: &Stream,
        remaining: &mut usize,
        text_only: bool,
    ) -> Result<Option<Self>> {
        let tagged = form.dict.get(b"QBIsText").and_then(Object::as_bool).ok();
        if text_only && tagged == Some(false) {
            return Ok(None);
        }
        let stream = form.dict.get_deref(b"QBEdit", doc)?.as_stream()?;
        let data = stream
            .get_plain_content_with_limit(MAX_RECORD.min(*remaining))
            .context("PDF 编辑对象数据过大或损坏")?;
        *remaining -= data.len();
        if text_only && tagged.is_none() {
            // Older records have no fast tag. Ignore the entire ink payload
            // instead of allocating and decoding thousands of coordinates.
            #[derive(Deserialize)]
            struct Probe {
                kind: Kind<serde::de::IgnoredAny>,
            }
            if !matches!(serde_json::from_slice::<Probe>(&data)?.kind, Kind::Text(_)) {
                return Ok(None);
            }
        }
        let m: Self = serde_json::from_slice(&data).context("无法识别 PDF 编辑对象")?;
        if text_only && !matches!(m.kind, Kind::Text(_)) {
            return Ok(None);
        }
        ensure!(
            matches!(m.rotation, 0 | 90 | 180 | 270)
                && m.crop.iter().all(|v| v.abs() < 1e8)
                && m.crop[2] > m.crop[0]
                && m.crop[3] > m.crop[1],
            "无效的 PDF 编辑坐标"
        );
        Ok(Some(m))
    }

    fn space(&self) -> Space {
        Space {
            crop: self.crop,
            rotation: self.rotation,
        }
    }

    fn item(self, id: u64, doc: &Document, form: &Stream, budget: &mut usize) -> Result<Item> {
        let space = self.space();
        let content = match self.kind {
            Kind::Text(t) => Content::Text(t),
            Kind::Image => Content::Image(picture::read(doc, form, budget)?),
            Kind::Highlight => Content::Highlight,
            Kind::Underline => Content::Underline,
            Kind::Strike => Content::Strike,
            Kind::Rectangle => Content::Rectangle,
            Kind::Arrow(p) => Content::Arrow(p),
            Kind::Ink(p) => Content::Ink(p),
        };
        let item = Item {
            id: Id::Added(id),
            rect: self.rect,
            color: self.color,
            size: self.size,
            style: self.style,
            content,
        };
        item.check(space)?;
        Ok(item)
    }

    fn save(doc: &mut Document, item: &Item, space: Space) -> Result<ObjectId> {
        let kind = match &item.content {
            Content::Text(s) => Kind::Text(s.clone()),
            Content::Image(_) => Kind::Image,
            Content::EmbeddedImage { .. } => bail!("原有图片不能保存为新增 PDF 对象"),
            Content::Highlight => Kind::Highlight,
            Content::Underline => Kind::Underline,
            Content::Strike => Kind::Strike,
            Content::Rectangle => Kind::Rectangle,
            Content::Arrow(p) => Kind::Arrow(*p),
            Content::Ink(p) => Kind::Ink(p.clone()),
        };
        let data = serde_json::to_vec(&Self {
            crop: space.crop,
            rotation: space.rotation,
            rect: item.rect,
            color: item.color,
            size: item.size,
            style: item.style,
            kind,
        })?;
        ensure!(data.len() <= MAX_RECORD, "PDF 编辑对象过于复杂");
        let mut record = Stream::new(Dictionary::new(), data);
        record.compress()?;
        Ok(doc.add_object(record))
    }
}

// The same resource dictionary may be inherited by many pages. Only detach
// it when writing, then replace just this page's /XObject branch.
pub(super) fn resources(doc: &Document, mut id: ObjectId) -> Result<Option<&Dictionary>> {
    for _ in 0..128 {
        let node = doc.get_dictionary(id)?;
        if node.has(b"Resources") {
            return Ok(Some(node.get_deref(b"Resources", doc)?.as_dict()?));
        }
        if !node.has(b"Parent") {
            return Ok(None);
        }
        id = node.get(b"Parent")?.as_reference()?;
    }
    bail!("PDF 页面资源继承层级异常")
}

pub(super) fn xobjects<'a>(
    doc: &'a Document,
    dict: &'a Dictionary,
) -> Result<Option<&'a Dictionary>> {
    if !dict.has(b"XObject") {
        return Ok(None);
    }
    Ok(Some(dict.get_deref(b"XObject", doc)?.as_dict()?))
}

struct Layer {
    name: String,
    // Preserve stacking order explicitly. PDF dictionary order is immaterial.
    entries: Vec<(u64, ObjectId)>,
}

impl Layer {
    fn find(doc: &Document, page: ObjectId) -> Result<Option<Self>> {
        let Some(resources) = resources(doc, page)? else {
            return Ok(None);
        };
        let Some(objects) = xobjects(doc, resources)? else {
            return Ok(None);
        };
        for (name, value) in objects {
            if !name.starts_with(LAYER.as_bytes()) {
                continue;
            }
            let Ok(layer) = doc.dereference(value)?.1.as_stream() else {
                continue;
            };
            if !layer.dict.has(b"QBLayerVersion") {
                continue;
            }
            let name = std::str::from_utf8(name)?.to_owned();
            ensure!(
                layer.dict.get(b"QBLayerVersion")?.as_i64()? == 1
                    && name[LAYER.len()..].bytes().all(|c| c.is_ascii_digit()),
                "此页面含有新版 PDF 编辑内容，请更新轻办"
            );
            let res = layer.dict.get_deref(b"Resources", doc)?.as_dict()?;
            let children = xobjects(doc, res)?.context("无法读取 PDF 对象列表")?;
            ensure!(children.len() <= MAX_ITEMS, "本页 PDF 编辑对象太多");
            // Each generated record is a single /QB... Do, not an arbitrary
            // content program. Bound decoding even for an altered document.
            let stream = layer.get_plain_content_with_limit(32 * MAX_ITEMS)?;
            let mut entries = Vec::new();
            let mut seen = std::collections::HashSet::new();
            for op in lopdf::content::Content::decode_strict(&stream)?.operations {
                ensure!(
                    op.operator == "Do" && op.operands.len() == 1,
                    "PDF 编辑层已被其他程序更改"
                );
                let key = op.operands[0].as_name()?;
                let hex = key.strip_prefix(b"QB").context("无效的 PDF 编辑对象")?;
                let id = u64::from_str_radix(std::str::from_utf8(hex)?, 16)?;
                ensure!(id != 0 && seen.insert(id), "PDF 编辑对象编号重复");
                entries.push((id, children.get(key)?.as_reference()?));
            }
            ensure!(entries.len() == children.len(), "PDF 编辑层内容不完整");
            return Ok(Some(Self { name, entries }));
        }
        Ok(None)
    }

    fn new(doc: &Document, page: ObjectId) -> Result<Self> {
        let mut name = LAYER.to_owned();
        if let Some(r) = resources(doc, page)?
            && let Some(objects) = xobjects(doc, r)?
        {
            let mut n = 0;
            while objects.has(name.as_bytes()) {
                n += 1;
                name = format!("{LAYER}{n}");
            }
        }
        Ok(Self {
            name,
            entries: Vec::new(),
        })
    }

    fn attach(
        &self,
        doc: &mut Document,
        page: ObjectId,
        space: Space,
        initial: bool,
    ) -> Result<()> {
        let mut forms = Dictionary::new();
        let mut calls = String::new();
        for &(code, form) in &self.entries {
            let name = format!("QB{code:016X}");
            writeln!(calls, "/{name} Do")?;
            forms.set(name, form);
        }
        let dict = dictionary! {
            "Type" => "XObject", "Subtype" => "Form", "QBLayerVersion" => 1,
            // New edits must not permanently clip previously drawn artwork
            // when the user later restores the page's original CropBox.
            "BBox" => nums(super::trim::layer_bounds(doc, page, space)),
            "Resources" => dictionary! { "XObject" => forms },
        };
        let mut form = Stream::new(dict, calls.into_bytes());
        form.compress()?;
        let id = doc.add_object(form);
        let mut r = resources(doc, page)?.cloned().unwrap_or_default();
        let mut x = xobjects(doc, &r)?.cloned().unwrap_or_default();
        x.set(self.name.clone(), id);
        r.set("XObject", x);
        if initial {
            invoke(doc, page, &self.name)?;
        }
        doc.get_dictionary_mut(page)?.set("Resources", r);
        Ok(())
    }
}

pub(super) fn invoke(doc: &mut Document, page: ObjectId, name: &str) -> Result<()> {
    // Isolate any original clipping path, CTM, text state or opacity.
    // Retain original streams, including indirect /Contents arrays.
    let dict = doc.get_dictionary(page)?;
    let mut streams = match dict.get(b"Contents") {
        Err(_) | Ok(Object::Null) => Vec::new(),
        Ok(value) => match doc.dereference(value)?.1 {
            Object::Array(a) => a.clone(),
            Object::Stream(_) if value.as_reference().is_ok() => vec![value.clone()],
            _ => bail!("无法安全追加到此 PDF 页面"),
        },
    };
    let start = doc.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()));
    let end = format!("\nQ\n/{} Do\n", name);
    let end = doc.add_object(Stream::new(Dictionary::new(), end.into_bytes()));
    streams.insert(0, start.into());
    streams.push(end.into());
    doc.get_dictionary_mut(page)?.set("Contents", streams);
    Ok(())
}

pub(super) fn scan(doc: &Document, page: ObjectId, space: Space) -> Result<Vec<Item>> {
    Ok(scan_layer(doc, page, space, false)?
        .into_iter()
        .map(|(item, _)| item)
        .collect())
}

pub(super) fn scan_text(doc: &Document, page: ObjectId, space: Space) -> Result<Vec<Item>> {
    Ok(scan_text_with_layout(doc, page, space)?
        .into_iter()
        .map(|(item, _)| item)
        .collect())
}

/// The flag is true for text painted by the older per-character layout.
pub(super) fn scan_text_with_layout(
    doc: &Document,
    page: ObjectId,
    space: Space,
) -> Result<Vec<(Item, bool)>> {
    scan_layer(doc, page, space, true)
}

fn scan_layer(
    doc: &Document,
    page: ObjectId,
    space: Space,
    text_only: bool,
) -> Result<Vec<(Item, bool)>> {
    let Some(layer) = Layer::find(doc, page)? else {
        return Ok(Vec::new());
    };
    // Bound the total work even when many forms point to the same compressed
    // resource. A per-stream limit alone does not cover repeated references.
    let mut image_budget = 256 * 1024 * 1024;
    let mut record_budget = 32 * 1024 * 1024;
    let mut items = Vec::new();
    for (id, form) in layer.entries {
        let form = doc.get_object(form)?.as_stream()?;
        if let Some(record) = Record::read(doc, form, &mut record_budget, text_only)? {
            let from = record.space();
            let item = record.item(id, doc, form, &mut image_budget)?;
            let legacy = !form.dict.has(b"QBWordWrap");
            items.push((in_space(item, from, space), legacy));
        }
    }
    Ok(items)
}

pub(super) fn image_turns(doc: &Document, page: ObjectId, space: Space, id: u64) -> Result<u8> {
    let layer = Layer::find(doc, page)?.context("未找到图片图层")?;
    let (_, form) = layer
        .entries
        .iter()
        .find(|(n, _)| *n == id)
        .context("未找到所选图片")?;
    let mut budget = MAX_RECORD;
    let entry = Record::read(doc, doc.get_object(*form)?.as_stream()?, &mut budget, false)?
        .context("无法读取图片位置")?;
    Ok(((space.rotation - entry.space().rotation).rem_euclid(360) / 90) as u8)
}

pub(super) fn last_id(doc: &Document, page: ObjectId) -> Result<u64> {
    Ok(Layer::find(doc, page)?
        .and_then(|layer| layer.entries.into_iter().map(|(id, _)| id).max())
        .unwrap_or(0))
}

#[cfg(test)]
fn change(
    doc: &mut Document,
    page: ObjectId,
    space: Space,
    before: Option<&Item>,
    after: Option<&Item>,
) -> Result<()> {
    change_many(doc, page, space, &[(before, after)])
}

pub(super) fn change_many(
    doc: &mut Document,
    page: ObjectId,
    space: Space,
    changes: &[(Option<&Item>, Option<&Item>)],
) -> Result<()> {
    if changes.is_empty() {
        return Ok(());
    }
    let layer = Layer::find(doc, page)?;
    let initial = layer.is_none();
    let mut layer = match layer {
        Some(layer) => layer,
        None => Layer::new(doc, page)?,
    };
    for &(before, after) in changes {
        match (before, after) {
            (None, Some(item)) => {
                item.check(space)?;
                let id = id(item)?;
                ensure!(
                    !layer.entries.iter().any(|&(n, _)| id == n),
                    "PDF 编辑对象编号重复"
                );
                ensure!(layer.entries.len() < MAX_ITEMS, "单页编辑对象已达上限");
                let form = form(doc, item, space, None)?;
                layer.entries.push((id, form));
            }
            (Some(old), next) => {
                let number = id(old)?;
                let i = layer
                    .entries
                    .iter()
                    .position(|&(n, _)| n == number)
                    .context("PDF 编辑对象不存在")?;
                if let Some(next) = next {
                    ensure!(id(next)? == number, "PDF 编辑对象已改变");
                    next.check(space)?;
                    let prior = layer.entries[i].1;
                    let mut remaining = MAX_RECORD;
                    let orig = Record::read(
                        doc,
                        doc.get_object(prior)?.as_stream()?,
                        &mut remaining,
                        false,
                    )?
                    .context("PDF 编辑对象不存在")?
                    .space();
                    let item = in_space(next.clone(), space, orig);
                    let same_style = old.size == next.size
                        && old.color == next.color
                        && old.style == next.style
                        && (old.rect[2] - next.rect[2]).abs() < 0.001
                        && (old.rect[3] - next.rect[3]).abs() < 0.001;
                    let reuse = ((matches!(old.content, Content::Image(_)) || same_style)
                        && old.content == next.content)
                        .then_some(prior);
                    layer.entries[i].1 = form(doc, &item, orig, reuse)?;
                } else {
                    layer.entries.remove(i);
                }
            }
            (None, None) => bail!("请选择 PDF 编辑对象"),
        }
    }
    layer.attach(doc, page, space, initial)
}

fn form(
    doc: &mut Document,
    item: &Item,
    space: Space,
    reuse: Option<ObjectId>,
) -> Result<ObjectId> {
    let [x, y, w, h] = item.rect;
    let [e, f] = space.to_pdf([x, y + h]);
    let (a, b) = match space.rotation {
        90 => (0., 1.),
        180 => (-1., 0.),
        270 => (0., -1.),
        _ => (1., 0.),
    };
    // Keep the image in its unit square. A resize then changes the matrix
    // alone, leaving the image and soft mask byte-for-byte intact.
    let (width, height) = if matches!(item.content, Content::Image(_)) {
        (1., 1.)
    } else {
        (w, h)
    };
    let mut stream = if let Some(id) = reuse {
        // A move does not require re-decoding or replacing the embedded font
        // or image. Keep the exact appearance even if system fonts changed.
        doc.get_object(id)?.as_stream()?.clone()
    } else {
        let mut resources = Dictionary::new();
        let mut ops = String::new();
        let pad = paint(doc, &mut resources, &mut ops, item)?;
        let mut form = Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Form",
                "BBox" => nums([-pad, -pad, width + pad, height + pad]),
                "Resources" => resources,
            },
            ops.into_bytes(),
        );
        if matches!(item.content, Content::Text(_)) {
            form.dict.set("QBWordWrap", true);
        }
        form.compress()?;
        form
    };
    let (sx, sy) = (w / width, h / height);
    stream
        .dict
        .set("Matrix", nums([a * sx, b * sx, -b * sy, a * sy, e, f]));
    let record = Record::save(doc, item, space)?;
    stream.dict.set("QBEdit", record);
    stream
        .dict
        .set("QBIsText", matches!(item.content, Content::Text(_)));
    Ok(doc.add_object(stream))
}

pub(super) fn paint(
    doc: &mut Document,
    res: &mut Dictionary,
    out: &mut String,
    item: &Item,
) -> Result<f32> {
    let [_, _, w, h] = item.rect;
    if let Content::Image(data) = &item.content {
        let id = embed_picture(doc, data)?;
        res.set("XObject", dictionary! { "Im" => id });
        out.push_str("/Im Do\n");
        return Ok(0.);
    }
    let [red, green, blue] =
        [16, 8, 0].map(|shift| ((item.color >> shift) & 255_u32) as f32 / 255.);
    writeln!(out, "{red} {green} {blue} rg {red} {green} {blue} RG")?;
    let weight = item.size.clamp(0.1, 512.);
    let point = |[x, y]: [f32; 2]| [x * w, (1. - y) * h];
    match &item.content {
        Content::Text(value) => {
            text::paint(doc, res, out, value, item)?;
            // A glyph may have a small negative bearing or extend below
            // the typographic line box. Do not crop its outermost strokes.
            return Ok(item.size * 0.4);
        }
        Content::Highlight => {
            transparency(doc);
            res.set(
                "ExtGState",
                dictionary! {
                    "H" => dictionary! { "Type" => "ExtGState", "ca" => 0.4, "BM" => "Multiply" },
                },
            );
            writeln!(out, "/H gs 0 0 {w} {h} re f")?;
            return Ok(0.);
        }
        Content::Underline | Content::Strike => {
            let y = if matches!(item.content, Content::Strike) {
                h * 0.5
            } else {
                (weight * 0.5).min(h / 2.)
            };
            writeln!(out, "{weight} w 0 {y} m {w} {y} l S")?;
        }
        Content::Rectangle => {
            writeln!(out, "{weight} w 0 0 {w} {h} re S")?;
        }
        Content::Arrow([from, to]) => {
            let [x, y] = point(*from);
            let [tx, ty] = point(*to);
            let (dx, dy) = (tx - x, ty - y);
            let len = dx.hypot(dy);
            ensure!(len > 0., "箭头起点和终点不能重合");
            let head = (weight * 4.).max(6.).min(len * 0.6);
            let (a, b) = (dx / len * head, dy / len * head);
            writeln!(
                out,
                "{weight} w 1 J {x} {y} m {} {} l S",
                tx - a * 0.5,
                ty - b * 0.5
            )?;
            writeln!(
                out,
                "{tx} {ty} m {} {} l {} {} l h f",
                tx - a - b * 0.45,
                ty - b + a * 0.45,
                tx - a + b * 0.45,
                ty - b - a * 0.45
            )?;
            return Ok(weight.max(head));
        }
        Content::Ink(points) => {
            writeln!(out, "{weight} w 1 J 1 j")?;
            for (i, &p) in points.iter().enumerate() {
                let [x, y] = point(p);
                writeln!(out, "{x} {y} {}", if i == 0 { "m" } else { "l" })?;
            }
            out.push_str("S\n");
        }
        Content::Image(_) => unreachable!(),
        Content::EmbeddedImage { .. } => bail!("请先选择要插入的图片文件"),
    }
    Ok(weight)
}

#[cfg(test)]
mod tests;
