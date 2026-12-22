use super::*;
use drawingml::Store;
const XDR: &str = "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const CT: &str = "application/vnd.openxmlformats-officedocument.drawing+xml";
const SHEET: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

pub(in crate::office::sheet) fn attach(xml: String, id: Option<&str>) -> Result<String> {
    let Some(id) = id else { return Ok(xml) };
    let doc = Document::parse(&xml)?;
    let root = doc.root_element();
    ensure!(
        child(root, "drawing").is_none(),
        "已有绘图关系无效，未覆盖原图形"
    );
    let at = root
        .children()
        .filter(Node::is_element)
        .find(|n| {
            matches!(
                n.tag_name().name(),
                "legacyDrawing"
                    | "legacyDrawingHF"
                    | "drawingHF"
                    | "picture"
                    | "oleObjects"
                    | "controls"
                    | "webPublishItems"
                    | "tableParts"
                    | "extLst"
            )
        })
        .map(|n| n.range().start)
        .or_else(|| raw(root).rfind("</").map(|i| i + root.range().start))
        .context("工作表没有结束标记")?;
    patch(
        &xml,
        vec![(
            at..at,
            format!(r#"<drawing xmlns="{SHEET}" xmlns:r="{REL}" r:id="{id}"/>"#),
        )],
    )
}
fn anchor(item: &SheetDrawing, frame: &str) -> String {
    let (row, col) = item.from;
    let [dx, dy] = item.offset.map(|p| (p * 12700.).round() as i64);
    let [w, h] = item.object.size().map(|p| (p * 12700.).round() as i64);
    format!(
        r#"<xdr:oneCellAnchor xmlns:xdr="{XDR}" xmlns:a="{A}"><xdr:from><xdr:col>{col}</xdr:col><xdr:colOff>{dx}</xdr:colOff><xdr:row>{row}</xdr:row><xdr:rowOff>{dy}</xdr:rowOff></xdr:from><xdr:ext cx="{w}" cy="{h}"/>{frame}<xdr:clientData/></xdr:oneCellAnchor>"#
    )
}
fn reposition(a: Node, frame: Node, item: &SheetDrawing, new: &str) -> Result<String> {
    // Excel puts ChartEx and its preview inside mc:AlternateContent. Keep
    // this wrapper, local namespace declarations and clientData when the
    // user changes the anchor. Only the position/size representation changes.
    let source = child(a, "AlternateContent")
        .filter(|alt| frame.ancestors().any(|e| e == *alt))
        .unwrap_or(frame);
    let base = source.range().start;
    let payload = patch(
        raw(source),
        vec![(
            frame.range().start - base..frame.range().end - base,
            new.to_owned(),
        )],
    )?;
    let mut xml = anchor(item, &payload);
    if let Some(props) = child(a, "clientData") {
        xml = xml.replacen("<xdr:clientData/>", raw(props), 1);
    }
    let mut declarations = String::new();
    for ns in a.namespaces() {
        let key = match ns.name() {
            Some("xdr" | "a" | "xml") => continue,
            Some(prefix) => format!("xmlns:{prefix}"),
            None => "xmlns".into(),
        };
        declarations.push_str(&format!(r#" {key}="{}""#, esc(ns.uri())));
    }
    xml.insert_str("<xdr:oneCellAnchor".len(), &declarations);
    Ok(xml)
}
fn content(item: &SheetDrawing, id: u64, data: &str) -> String {
    let name = item.object.graphic().label();
    format!(
        r#"<xdr:graphicFrame macro=""><xdr:nvGraphicFramePr><xdr:cNvPr id="{id}" name="{name} {id}"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr><xdr:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/></xdr:xfrm><a:graphic>{data}</a:graphic></xdr:graphicFrame>"#
    )
}
fn rewrite(
    sheet: &Sheet,
    objects: &[SheetDrawing],
    xml: &str,
    store: &mut Store,
) -> Result<String> {
    let doc = Document::parse(xml)?;
    let root = doc.root_element();
    let mut edits = vec![];
    let anchors = root.children().filter(Node::is_element).collect::<Vec<_>>();
    let mut next = doc
        .descendants()
        .filter(|n| tag(*n, "cNvPr"))
        .filter_map(|n| attr(n, "id")?.parse::<u32>().ok())
        .max()
        .unwrap_or(0) as u64;
    // Delete only frames we could read, retaining unknown records, images,
    // shapes, rich content and their original anchor attributes verbatim.
    for old in sheet.drawing_source()?.items.iter() {
        let i = old.object.index().context("缺少绘图位置")?;
        let a = anchors.get(i).copied().context("绘图锚点不存在")?;
        let Some(item) = objects.iter().find(|d| d.object.index() == Some(i)) else {
            edits.push((a.range(), String::new()));
            continue;
        };
        if !item.moved && !item.object.changed() {
            continue;
        }
        let f = frame(a).context("无法定位表格图形")?;
        let mut new = raw(f).to_owned();
        if let Some(data) = item.object.save(store)? {
            let orig = desc(f, "graphicData").context("绘图数据缺失")?;
            let base = f.range().start;
            new.replace_range(orig.range().start - base..orig.range().end - base, &data);
        }
        if item.moved {
            edits.push((a.range(), reposition(a, f, item, &new)?));
        } else if new != raw(f) {
            edits.push((f.range(), new));
        }
    }
    let mut extra = String::new();
    for d in objects.iter().filter(|d| d.object.index().is_none()) {
        let data = d.object.save(store)?.context("新增绘图关系丢失")?;
        next += 1;
        extra.push_str(&anchor(d, &content(d, next, &data)));
    }
    let changed = patch(xml, edits)?;
    if extra.is_empty() {
        Ok(changed)
    } else {
        append_xml(&changed, &extra)
    }
}

pub(in crate::office::sheet) fn save(
    sheet: &Sheet,
    objects: &[SheetDrawing],
    store: &mut Store,
) -> Result<Option<String>> {
    if !sheet.layer.changed() && !objects.iter().any(|d| d.object.changed()) {
        return Ok(None);
    }
    let source = sheet.drawing_source()?;
    let (part, new_sheet_id, xml) = if let Some(path) = &source.part {
        (path.clone(), None, store.pkg.xml(path)?)
    } else {
        if objects.is_empty() {
            return Ok(None);
        }
        let path = store.part("drawings/drawing", "xml", CT)?;
        let id = store.link("drawing", &path)?;
        (
            path,
            Some(id),
            format!(r#"<xdr:wsDr xmlns:xdr="{XDR}" xmlns:a="{A}"/>"#),
        )
    };
    let rel = rel_path(&part);
    let mut refs = store.pkg.xml(&rel).unwrap_or_else(|_| new_rels());
    let data = rewrite(
        sheet,
        objects,
        &xml,
        &mut Store {
            owner: &part,
            refs: &mut refs,
            pkg: store.pkg,
            types: store.types,
            changes: store.changes,
            owners: store.owners,
        },
    )?;
    if data != xml {
        store.changes.insert(part, data.into_bytes());
    }
    if store.pkg.xml(&rel).ok().as_ref() != Some(&refs) {
        store.changes.insert(rel, refs.into_bytes());
    }
    Ok(new_sheet_id)
}
pub(in crate::office::sheet) fn owners(pkg: &Package) -> HashMap<String, usize> {
    let mut counts = HashMap::new();
    for name in pkg
        .archive()
        .file_names()
        .filter(|n| n.starts_with("xl/drawings/") && n.ends_with(".xml"))
    {
        if let Ok(map) = pkg.rels(name) {
            for path in map.values() {
                *counts.entry(path.clone()).or_default() += 1;
            }
        }
    }
    counts
}

/// Serialize charts decoded by the BIFF importer with the same chart
/// writer as new Excel drawings, without rewriting any worksheet rows.
pub(in crate::office) fn import_charts(
    store: &mut Store,
    standalone: bool,
    charts: Vec<SheetDrawing>,
) -> Result<()> {
    let path = store.part("drawings/drawing", "xml", CT)?;
    add_rel(
        store.refs,
        "legacyDrawing",
        "drawing",
        &drawingml::target(store.owner, &path),
    )?;
    let mut refs = new_rels();
    let mut layer = Store {
        owner: &path,
        refs: &mut refs,
        pkg: store.pkg,
        types: store.types,
        changes: store.changes,
        owners: store.owners,
    };
    let mut xml = format!(r#"<xdr:wsDr xmlns:xdr="{XDR}" xmlns:a="{A}">"#);
    for (i, item) in charts.into_iter().enumerate() {
        let size = item.object.size();
        let data = item.object.save(&mut layer)?.context("图表数据写入失败")?;
        let frame = content(&item, (i + 1) as u64, &data);
        if standalone {
            let [w, h] = size.map(|v| (v * 12700.).round() as i64);
            xml.push_str(&format!(r#"<xdr:absoluteAnchor><xdr:pos x="0" y="0"/><xdr:ext cx="{w}" cy="{h}"/>{frame}<xdr:clientData/></xdr:absoluteAnchor>"#));
        } else {
            xml.push_str(&anchor(&item, &frame));
        }
    }
    xml.push_str("</xdr:wsDr>");
    store.changes.insert(rel_path(&path), refs.into_bytes());
    store.changes.insert(path, xml.into_bytes());
    Ok(())
}
