//! Read PDF navigation and document objects without evaluating links, forms,
//! scripts or attachments. Keep each source page mapped to its live tab order.
use super::*;
use crate::native::Pdf;
use lopdf::{Dictionary, Document as PdfData, LoadOptions, Object, ObjectId};
use std::{collections::HashSet, rc::Rc};

fn val<'a>(doc: &'a PdfData, d: &'a Dictionary, key: &[u8]) -> Option<&'a Object> {
    doc.dereference(d.get(key).ok()?).ok().map(|v| v.1)
}
fn dict<'a>(doc: &'a PdfData, d: &'a Dictionary, key: &[u8]) -> Option<&'a Dictionary> {
    val(doc, d, key)?.as_dict().ok()
}
fn string(v: &Object) -> String {
    match v {
        Object::Name(name) => String::from_utf8_lossy(name).into_owned(),
        Object::String(..) => lopdf::decode_text_string(v).unwrap_or_default(),
        Object::Integer(n) => n.to_string(),
        Object::Real(n) => format!("{n:.1}"),
        Object::Boolean(b) => b.to_string(),
        _ => String::new(),
    }
}
fn get(doc: &PdfData, d: &Dictionary, key: &[u8]) -> String {
    val(doc, d, key).map(string).unwrap_or_default()
}

fn inherited<'a>(doc: &'a PdfData, mut node: &'a Dictionary, key: &[u8]) -> Option<&'a Object> {
    for _ in 0..48 {
        if let Some(v) = val(doc, node, key) {
            return Some(v);
        }
        node = dict(doc, node, b"Parent")?;
    }
    None
}

fn coordinates(value: Option<&Object>) -> String {
    value
        .and_then(|v| v.as_array().ok())
        .map(|v| v.iter().take(4).map(string).collect::<Vec<_>>().join(", "))
        .unwrap_or_default()
}

fn destination(
    doc: &PdfData,
    node: &Dictionary,
    order: &HashMap<ObjectId, usize>,
) -> (Option<usize>, String) {
    let Some(v) =
        val(doc, node, b"Dest").or_else(|| dict(doc, node, b"A").and_then(|a| val(doc, a, b"D")))
    else {
        return (None, String::new());
    };
    let Ok(items) = v.as_array() else {
        return (None, string(v));
    };
    let page = items
        .first()
        .and_then(|o| o.as_reference().ok())
        .and_then(|id| order.get(&id).copied());
    let at = page.map_or_else(|| "目标不在当前页组".into(), |i| format!("第 {} 页", i + 1));
    (page, at)
}

fn catalog(
    doc: &PdfData,
    order: &HashMap<ObjectId, usize>,
    inv: &mut Inventory,
    stop: &AtomicBool,
) -> Result<()> {
    let root = doc.catalog()?;
    // Metadata that carries meaning for a reviewer. Ignore creation tools,
    // volatile modification dates, trailer IDs and transport details.
    if let Some(info) = dict(doc, &doc.trailer, b"Info") {
        for (key, name) in [
            ("Title", "文档标题"),
            ("Subject", "主题"),
            ("Author", "作者"),
            ("Keywords", "关键词"),
        ] {
            let value = get(doc, info, key.as_bytes());
            if !value.trim().is_empty() {
                inv.add(Category::Properties, name, Entry::new(value.trim()));
            }
        }
    }
    for (key, name) in [
        ("Lang", "文档语言"),
        ("PageMode", "打开方式"),
        ("PageLayout", "视图布局"),
    ] {
        let value = get(doc, root, key.as_bytes());
        if !value.is_empty() {
            inv.add(Category::Properties, name, Entry::new(value));
        }
    }
    let mut stack = vec![];
    if let Some(tree) = dict(doc, root, b"Outlines")
        && let Ok(first) = tree.get(b"First")
    {
        stack.push((first, 1));
    }
    let mut seen = HashSet::new();
    while let Some((item, level)) = stack.pop() {
        visual::check(stop)?;
        if level > 64 || inv.n > MAX_ITEMS {
            inv.partial("书签层级过深或条目过多");
            break;
        }
        let Ok((id, obj)) = doc.dereference(item) else {
            continue;
        };
        if id.is_some_and(|k| !seen.insert(k)) {
            continue;
        }
        let Ok(d) = obj.as_dict() else { continue };
        let title = get(doc, d, b"Title");
        let (page, target) = destination(doc, d, order);
        let key = fingerprint(title.trim());
        let mut entry = Entry::new(format!("{level} 级 · {title}"))
            .key(key)
            .value((level as u8, key));
        if page.is_none() && !target.is_empty() {
            entry = entry.value((level, key, &target));
        }
        entry.page = page;
        inv.add(Category::Outline, "大纲", entry);
        if let Ok(next) = d.get(b"Next") {
            stack.push((next, level));
        }
        if let Ok(child) = d.get(b"First") {
            stack.push((child, level + 1));
        }
    }
    if let Some(props) = dict(doc, root, b"OCProperties")
        && let Some(Object::Array(groups)) = val(doc, props, b"OCGs")
    {
        let state = dict(doc, props, b"D");
        let hidden: HashSet<_> = state
            .and_then(|d| val(doc, d, b"OFF"))
            .and_then(|v| v.as_array().ok())
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_reference().ok())
            .collect();
        for group in groups.iter().take(MAX_ITEMS) {
            if let Ok((id, Object::Dictionary(d))) = doc.dereference(group) {
                let name = get(doc, d, b"Name");
                let visibility = if id.is_some_and(|k| hidden.contains(&k)) {
                    "隐藏"
                } else {
                    "显示"
                };
                inv.add(
                    Category::Objects,
                    "图层",
                    Entry::new(format!("{name} · {visibility}")).key(name),
                );
            }
        }
    }
    // Tagged PDFs may carry actual heading, paragraph, list and table structure.
    // Read only K descendants; parent pointers and references may form cycles.
    if let Some(tree) = dict(doc, root, b"StructTreeRoot")
        && let Ok(k) = tree.get(b"K")
    {
        let mut tags = vec![(k, 0, None)];
        let mut seen = HashSet::new();
        let mut budget = MAX_ITEMS;
        while let Some((item, level, owner)) = tags.pop() {
            visual::check(stop)?;
            if level > 96 || budget == 0 {
                inv.partial("PDF 标签树过长，部分节点未展开");
                break;
            }
            budget -= 1;
            let Ok((id, obj)) = doc.dereference(item) else {
                continue;
            };
            if id.is_some_and(|k| !seen.insert(k)) {
                continue;
            }
            if let Object::Array(array) = obj {
                tags.extend(
                    array
                        .iter()
                        .take(budget.saturating_sub(tags.len()))
                        .rev()
                        .map(|v| (v, level, owner)),
                );
                continue;
            }
            let Ok(d) = obj.as_dict() else { continue };
            let page = d
                .get(b"Pg")
                .and_then(Object::as_reference)
                .ok()
                .and_then(|id| order.get(&id).copied())
                .or(owner);
            let name = get(doc, d, b"S");
            if !name.is_empty() {
                let (category, label) = match name.as_str() {
                    "Table" | "TR" | "TH" | "TD" | "TBody" | "THead" => {
                        (Category::Tables, "表格标签")
                    }
                    "H" | "H1" | "H2" | "H3" | "H4" | "H5" | "H6" | "Sect" | "TOC" => {
                        (Category::Outline, "章节标签")
                    }
                    "Figure" | "Formula" => (Category::Graphics, "图形标签"),
                    _ => (Category::Body, "正文标签"),
                };
                let title = get(doc, d, b"T");
                let alt = get(doc, d, b"Alt");
                let mut e = Entry::new(format!("层级 {} · {name} {title} {alt}", level + 1));
                e.page = page;
                inv.add(category, label, e);
            }
            if let Ok(k) = d.get(b"K") {
                tags.push((k, level + 1, page));
            }
        }
    }
    // Walk the embedded-files name tree, including indirect Kids nodes.
    if let Some(names) = dict(doc, root, b"Names")
        && let Ok(files) = names.get(b"EmbeddedFiles")
    {
        let mut stack = vec![files];
        let mut seen = HashSet::new();
        while let Some(item) = stack.pop() {
            visual::check(stop)?;
            let Ok((id, Object::Dictionary(d))) = doc.dereference(item) else {
                continue;
            };
            if id.is_some_and(|k| !seen.insert(k)) {
                continue;
            }
            if seen.len() > MAX_ITEMS {
                inv.partial("附件条目过多");
                break;
            }
            if let Some(Object::Array(kids)) = val(doc, d, b"Kids") {
                stack.extend(kids.iter().take(MAX_ITEMS.saturating_sub(stack.len())));
            }
            if let Some(Object::Array(pairs)) = val(doc, d, b"Names") {
                for pair in pairs.chunks_exact(2).take(MAX_ITEMS) {
                    let name = string(&pair[0]);
                    let Some(spec) = doc
                        .dereference(&pair[1])
                        .ok()
                        .and_then(|(_, o)| o.as_dict().ok())
                    else {
                        continue;
                    };
                    attachment(doc, spec, name, None, inv);
                }
            }
        }
    }
    Ok(())
}

fn attachment(
    doc: &PdfData,
    spec: &Dictionary,
    fallback: String,
    page: Option<usize>,
    inv: &mut Inventory,
) {
    let name = [get(doc, spec, b"UF"), get(doc, spec, b"F"), fallback]
        .into_iter()
        .find(|v| !v.is_empty())
        .unwrap_or_default();
    let data = dict(doc, spec, b"EF")
        .and_then(|v| val(doc, v, b"F").or_else(|| val(doc, v, b"UF")))
        .and_then(|o| o.as_stream().ok());
    let mut entry = if let Some(data) = data {
        let key = fingerprint(&data.content);
        Entry::new(format!(
            "{name} · {} 字节 · {:06X}",
            data.content.len(),
            key & 0xffffff
        ))
        .key(&name)
        .value((&name, key))
    } else {
        Entry::new(name)
    };
    entry.page = page;
    inv.add(Category::Objects, "附件", entry);
}

fn annotation(
    doc: &PdfData,
    d: &Dictionary,
    page: usize,
    order: &HashMap<ObjectId, usize>,
    inv: &mut Inventory,
) {
    let subtype = get(doc, d, b"Subtype");
    let point = coordinates(val(doc, d, b"Rect"));
    let (category, kind, info) = match subtype.as_str() {
        "Link" => {
            let action = dict(doc, d, b"A");
            let uri = action.map(|a| get(doc, a, b"URI")).unwrap_or_default();
            if !uri.is_empty() {
                (Category::Objects, "外部链接", uri)
            } else {
                let (_, target) = destination(doc, d, order);
                let action = action.map(|a| get(doc, a, b"S")).unwrap_or_default();
                (Category::Objects, "文内链接", format!("{action} {target}"))
            }
        }
        "Widget" => {
            let field = |key: &[u8]| inherited(doc, d, key).map(string).unwrap_or_default();
            let flags = inherited(doc, d, b"Ff")
                .and_then(|v| v.as_i64().ok())
                .unwrap_or(0);
            let name = field(b"T");
            let value = if flags & 8192 == 0 {
                field(b"V")
            } else {
                "受保护字段".into()
            };
            let ty = match field(b"FT").as_str() {
                "Tx" => "文本框",
                "Ch" => "选择框",
                "Btn" => "按钮",
                "Sig" => "签名域",
                _ => "控件",
            };
            let options = inherited(doc, d, b"Opt")
                .and_then(|v| v.as_array().ok())
                .map(|v| v.iter().take(50).map(string).collect::<Vec<_>>().join("、"))
                .unwrap_or_default();
            (
                Category::Objects,
                "表单字段",
                format!("{ty} · {name} {value} {options} · 属性 {flags}"),
            )
        }
        "FileAttachment" => {
            if let Some(spec) = dict(doc, d, b"FS") {
                attachment(doc, spec, String::new(), Some(page), inv);
            }
            return;
        }
        "Popup" => return,
        _ => (
            Category::Review,
            "批注",
            format!(
                "{subtype} · {} {}",
                get(doc, d, b"T"),
                get(doc, d, b"Contents")
            ),
        ),
    };
    let entry = Entry::new(format!("{info}   位置 [{point}]"))
        .key(&info)
        .at(page, None);
    inv.add(category, kind, entry);
}

/// A page can paint an image through a nested Form XObject. Traverse the
/// page's inherited resources without decoding image data or following cycles.
fn media_on_page(
    doc: &PdfData,
    page: &Dictionary,
    index: usize,
    cache: &mut HashMap<ObjectId, u64>,
    inv: &mut Inventory,
    stop: &AtomicBool,
) -> Result<()> {
    let Some(Object::Dictionary(resources)) = inherited(doc, page, b"Resources") else {
        return Ok(());
    };
    let mut stack = vec![resources];
    let mut seen = HashSet::new();
    let mut budget = MAX_ITEMS;
    while let Some(resources) = stack.pop() {
        let Some(objects) = dict(doc, resources, b"XObject") else {
            continue;
        };
        for (_, reference) in objects.iter() {
            visual::check(stop)?;
            if budget == 0 || inv.n > MAX_ITEMS {
                inv.partial("部分图像资源未展开");
                return Ok(());
            }
            budget -= 1;
            let Ok((Some(id), Object::Stream(stream))) = doc.dereference(reference) else {
                continue;
            };
            if !seen.insert(id) {
                continue;
            }
            let d = &stream.dict;
            match get(doc, d, b"Subtype").as_str() {
                "Form" => {
                    if let Some(r) = dict(doc, d, b"Resources") {
                        stack.push(r);
                    }
                }
                "Image" => {
                    let key = *cache.entry(id).or_insert_with(|| {
                        let mask = val(doc, d, b"SMask").and_then(|m| m.as_stream().ok());
                        fingerprint(&(&stream.content, mask.map(|m| &m.content)))
                    });
                    let width = get(doc, d, b"Width");
                    let height = get(doc, d, b"Height");
                    let label = format!("{width} × {height} px · 图像 {:06X}", key & 0xffffff);
                    inv.add(
                        Category::Graphics,
                        "图片",
                        Entry::new(label)
                            .key(key)
                            .value((key, width, height))
                            .at(index, None),
                    );
                }
                _ => (),
            }
        }
    }
    Ok(())
}

pub(super) fn collect(pdf: &Pdf, inv: &mut Inventory, stop: &AtomicBool) -> Result<()> {
    let mut sources = Vec::<Vec<usize>>::new();
    let mut seen = HashMap::new();
    for (i, p) in pdf.pages.iter().enumerate() {
        let slot = *seen.entry(Rc::as_ptr(&p.src)).or_insert_with(|| {
            sources.push(Vec::new());
            sources.len() - 1
        });
        sources[slot].push(i);
        for n in &p.notes {
            let name = if n.inline { "文本批注" } else { "便笺" };
            inv.add(
                Category::Review,
                "批注",
                Entry::new(format!(
                    "{name} · {}   位置 {:.2}%, {:.2}% · {:.1} pt",
                    n.text,
                    n.x * 100.,
                    n.y * 100.,
                    n.size
                ))
                .key(&n.text)
                .at(i, None),
            );
        }
    }
    for indices in sources {
        visual::check(stop)?;
        let bytes = pdf.pages[indices[0]].source_bytes()?;
        let doc = PdfData::load_mem_with_options(
            bytes,
            LoadOptions::with_max_decompressed_size(64 * 1024 * 1024),
        )
        .context("PDF 对象树不可读")?;
        if doc.is_encrypted() || doc.encryption_state.is_some() {
            inv.partial("加密 PDF 仅检查页面与可读文字");
            continue;
        }
        let ids: Vec<_> = doc.page_iter().take(50_001).collect();
        let mut order = HashMap::new();
        for &i in &indices {
            if let Some(&id) = ids.get(pdf.pages[i].ordinal()) {
                order.entry(id).or_insert(i);
            }
        }
        catalog(&doc, &order, inv, stop)?;
        let mut media = HashMap::new();
        for i in indices {
            visual::check(stop)?;
            if inv.n > MAX_ITEMS {
                return Ok(());
            }
            let p = &pdf.pages[i];
            let Some(&id) = ids.get(p.ordinal()) else {
                inv.partial("部分 PDF 页面没有对应的对象树");
                continue;
            };
            let page = doc.get_dictionary(id)?;
            if inv.geometry.want.contains(&i) {
                inv.geometry.read(&doc, id, p.turns, i);
            }
            let rot = inherited(&doc, page, b"Rotate")
                .and_then(|v| v.as_i64().ok())
                .unwrap_or(0)
                .rem_euclid(360);
            let angle = (rot + 90 * i64::from(p.turns)).rem_euclid(360);
            let media_box = coordinates(inherited(&doc, page, b"MediaBox"));
            let crop = coordinates(inherited(&doc, page, b"CropBox"));
            let crop = if crop.is_empty() { &media_box } else { &crop };
            inv.add(
                Category::Pages,
                "旋转与裁切",
                Entry::new(format!("{angle}° · 介质 [{media_box}] · 裁切 [{crop}]")).at(i, None),
            );
            if let Ok(nodes) = doc.get_page_annotations(id) {
                for d in nodes {
                    annotation(&doc, d, i, &order, inv);
                }
            }
            media_on_page(&doc, page, i, &mut media, inv, stop)?;
        }
    }
    for ((category, _), group) in &mut inv.groups {
        if *category != Category::Outline {
            group.sort_by_key(|v| v.page);
        }
    }
    Ok(())
}
