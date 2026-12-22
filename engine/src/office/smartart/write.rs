use super::{drawingml::Store, xml::DGM, *};

const FIELDS: [(&str, &str, &str); 5] = [
    ("data", "diagramData", "diagramData"),
    ("layout", "diagramLayout", "diagramLayout"),
    ("quickStyle", "diagramQuickStyle", "diagramStyle"),
    ("colors", "diagramColors", "diagramColors"),
    (
        "drawing",
        "http://schemas.microsoft.com/office/2007/relationships/diagramDrawing",
        "diagramDrawing",
    ),
];

/// Preserve the producer's run properties, links and paragraph attributes
/// when a node is renamed. Unchanged nodes and unrelated XML are untouched.
fn text_body(body: Node, text: &str) -> String {
    let paragraphs = body.children().filter(|n| tag(*n, "p")).collect::<Vec<_>>();
    let mut out = String::new();
    for c in body
        .children()
        .filter(|n| tag(*n, "bodyPr") || tag(*n, "lstStyle"))
    {
        out.push_str(raw(c));
    }
    let prefix = body
        .lookup_prefix("http://schemas.openxmlformats.org/drawingml/2006/main")
        .or_else(|| body.lookup_prefix("http://purl.oclc.org/ooxml/drawingml/main"))
        .unwrap_or("a");
    let ns = body
        .lookup_namespace_uri(Some(prefix))
        .unwrap_or("http://schemas.openxmlformats.org/drawingml/2006/main");
    for (i, s) in text.split('\n').enumerate() {
        let old = paragraphs.get(i).or(paragraphs.last()).copied();
        let props = old
            .and_then(|p| child(p, "pPr"))
            .map(raw)
            .unwrap_or_default();
        let run = old
            .and_then(|p| desc(p, "rPr"))
            .map(raw)
            .unwrap_or_default();
        let end = old
            .and_then(|p| child(p, "endParaRPr"))
            .map(raw)
            .unwrap_or_default();
        out.push_str(&format!(r#"<{prefix}:p xmlns:{prefix}="{ns}">{props}<{prefix}:r>{run}<{prefix}:t>{}</{prefix}:t></{prefix}:r>{end}</{prefix}:p>"#,esc(s)));
    }
    wrap(body, &out)
}
fn data_edits(xml: &str, model: &SmartArt, old: &Original, rel: Option<&str>) -> Result<String> {
    let doc = Document::parse(xml)?;
    let pts = desc(doc.root_element(), "ptLst").context("缺少 SmartArt 节点")?;
    let ids = old
        .ids
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect::<HashMap<_, _>>();
    let mut changes = Vec::new();
    for pt in pts.children().filter(|p| tag(*p, "pt")) {
        let Some(&i) = attr(pt, "modelId").and_then(|id| ids.get(id)) else {
            continue;
        };
        let text = &model.nodes[i].text;
        if &old.base.nodes[i].text == text {
            continue;
        }
        if let Some(body) = child(pt, "t") {
            changes.push((body.range(), text_body(body, text)));
            if let Some(a) = child(pt, "prSet").and_then(|p| p.attribute_node("phldr")) {
                changes.push((a.range_value(), "0".into()));
            }
        } else {
            let label = text
                .split('\n')
                .map(|s| format!("<a:p><a:r><a:t>{}</a:t></a:r></a:p>", esc(s)))
                .collect::<String>();
            let ns = pt.tag_name().namespace().unwrap_or(DGM);
            let t = format!(
                r#"<dgm:t xmlns:dgm="{ns}" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:bodyPr/><a:lstStyle/>{label}</dgm:t>"#
            );
            let before = pt
                .children()
                .filter(|n| tag(*n, "prSet") || tag(*n, "spPr"))
                .map(raw)
                .collect::<String>();
            let ext = child(pt, "extLst").map(raw).unwrap_or_default();
            changes.push((pt.range(), wrap(pt, &format!("{before}{t}{ext}"))));
        }
    }
    if let Some(key) = rel
        && let Some(a) =
            desc(doc.root_element(), "dataModelExt").and_then(|n| n.attribute_node("relId"))
    {
        changes.push((a.range_value(), key.to_owned()));
    }
    patch(xml, changes)
}
fn drawing_edits(xml: &str, model: &SmartArt, old: &Original, size: [f32; 2]) -> Result<String> {
    let doc = Document::parse(xml)?;
    let tree = desc(doc.root_element(), "spTree").context("缺少 SmartArt 图形")?;
    let mut changes = Vec::new();
    for (i, sp) in read::shapes(tree).enumerate() {
        // The cached drawing has absolute EMU positions in the host frame.
        // Scale only top-level transforms. Child group space, custom paths,
        // rotations and producer-specific style data stay in local units.
        if let Some([w, h]) = old.size.filter(|prev| *prev != size) {
            let outer = child(sp, "spPr")
                .or_else(|| child(sp, "grpSpPr"))
                .and_then(|p| child(p, "xfrm"))
                .or_else(|| child(sp, "xfrm"));
            for xf in outer.into_iter().chain(child(sp, "txXfrm")) {
                for (tag, keys) in [("off", ["x", "y"]), ("ext", ["cx", "cy"])] {
                    let Some(pair) = child(xf, tag) else { continue };
                    for (axis, key) in keys.iter().enumerate() {
                        let Some(a) = pair.attribute_node(*key) else {
                            continue;
                        };
                        if let Ok(value) = a.value().parse::<i64>() {
                            let adjusted = (value as f64 * f64::from(size[axis])
                                / f64::from([w, h][axis].max(0.001)))
                            .round() as i64;
                            let adjusted = if tag == "ext" && value > 0 {
                                adjusted.max(1)
                            } else {
                                adjusted
                            };
                            changes.push((a.range_value(), adjusted.to_string()));
                        }
                    }
                }
            }
        }
        if model.changed_text(&old.base, i)
            && let Some(text) = model.drawing_text(i)
            && let Some(body) = child(sp, "txBody")
        {
            changes.push((body.range(), text_body(body, &text)));
        }
    }
    patch(xml, changes)
}

fn relation(ids: &[String]) -> String {
    format!(
        r#"<a:graphicData xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" uri="{DGM}"><dgm:relIds xmlns:dgm="{DGM}" xmlns:r="{REL}" r:dm="{}" r:lo="{}" r:qs="{}" r:cs="{}"/></a:graphicData>"#,
        ids[0], ids[1], ids[2], ids[3]
    )
}
fn create(store: &mut Store, count: usize) -> Result<(Vec<String>, Vec<String>)> {
    let mut names = vec![];
    let mut ids = vec![];
    for &(stem, kind, part) in FIELDS.iter().take(count) {
        let ct = if part == "diagramDrawing" {
            "application/vnd.ms-office.drawingml.diagramDrawing+xml".to_owned()
        } else {
            format!("application/vnd.openxmlformats-officedocument.drawingml.{part}+xml")
        };
        let path = store.part(&format!("diagrams/{stem}"), "xml", &ct)?;
        ids.push(store.link(kind, &path)?);
        names.push(path);
    }
    Ok((names, ids))
}

// Both the editable tree and the rendered cache can reference the
// same pictures. They have separate relationship namespaces.
fn pictures(store: &mut Store, model: &SmartArt, parts: &[String]) -> Result<()> {
    let mut seen = HashMap::new();
    let mut refs = new_rels();
    for (i, node) in model.nodes.iter().enumerate() {
        let Some(pic) = node.picture() else {
            continue;
        };
        let path = if let Some(p) = seen.get(&pic.cache_id()) {
            p
        } else {
            let path = store.image("media/diagram", pic)?;
            seen.entry(pic.cache_id()).or_insert(path)
        };
        let relative = drawingml::target(&parts[0], path);
        add_rel(&mut refs, &format!("rIdImage{i}"), "image", &relative)?;
    }
    if !seen.is_empty() {
        for index in [0, 4] {
            store
                .changes
                .insert(rel_path(&parts[index]), refs.as_bytes().to_vec());
        }
    }
    Ok(())
}

/// Hosts retain ownership of the anchor and non-visual shape id. A missing
/// replacement means the existing relationship ids remain valid.
pub(in crate::office) fn store(
    store: &mut Store,
    model: &SmartArt,
    size: [f32; 2],
    existing: bool,
) -> Result<Option<String>> {
    model.validate()?;
    let original = model.source.as_deref();
    let local = format!("{}/diagrams/", store.root());
    let can_update = existing
        && original.is_some()
        && model
            .paths()
            .all(|p| p.starts_with(&local) && store.unique(p) && !store.changes.contains_key(p));
    let reuse = model.can_reuse()
        && original.is_some_and(|s| {
            (s.drawing.is_none() || s.cached || s.empty_cache)
                && s.parts.iter().all(|p| {
                    p.starts_with(&local) && store.pkg.archive().index_for_name(p).is_some()
                })
        });
    if reuse && let Some(old) = original {
        let count = if old.drawing.is_some() { 5 } else { 4 };
        let (parts, links) = if can_update {
            (model.paths().cloned().collect::<Vec<_>>(), vec![])
        } else {
            create(store, count)?
        };
        let mut output = Vec::new();
        for (i, p) in model.paths().enumerate() {
            if can_update && i != 0 && (i != 4 || !old.cached) {
                continue;
            }
            let bytes = match i {
                0 => data_edits(
                    &store.pkg.xml(p)?,
                    model,
                    old,
                    links.get(4).map(String::as_str),
                )?
                .into_bytes(),
                4 if old.cached => {
                    drawing_edits(&store.pkg.xml(p)?, model, old, size)?.into_bytes()
                }
                _ => store.pkg.get(p)?,
            };
            output.push((parts[i].clone(), bytes));
            if !can_update && let Ok(rels) = store.pkg.get(&rel_path(p)) {
                output.push((rel_path(&parts[i]), rels));
            }
        }
        store.changes.extend(output);
        return Ok((!can_update).then(|| relation(&links)));
    }
    let drawing = model.drawing(size)?;
    // After editing structure, re-use private diagram paths when possible.
    // Shared originals are copy-on-write, including their cached drawings.
    let old_link = if can_update
        && let Some(old) = original
        && let Some(path) = &old.drawing
    {
        let text = store.pkg.xml(&old.parts[0])?;
        let doc = Document::parse(&text)?;
        desc(doc.root_element(), "dataModelExt")
            .and_then(|n| attr(n, "relId"))
            .filter(|id| {
                store
                    .pkg
                    .rels(store.owner)
                    .ok()
                    .and_then(|l| l.get(*id).cloned())
                    .as_ref()
                    == Some(path)
            })
            .map(String::from)
    } else {
        None
    };
    let (parts, links, key) = if let Some(key) = old_link {
        (model.paths().cloned().collect::<Vec<_>>(), vec![], key)
    } else {
        let (parts, links) = create(store, 5)?;
        let key = links[4].clone();
        (parts, links, key)
    };
    pictures(store, model, &parts)?;
    let content = [
        xml::data(model, &key),
        xml::layout(model),
        xml::style(),
        xml::colors(model),
        xml::drawing(model, &drawing),
    ];
    for (name, data) in parts.into_iter().zip(content) {
        store.changes.insert(name, data.into_bytes());
    }
    Ok((!links.is_empty()).then(|| relation(&links)))
}
