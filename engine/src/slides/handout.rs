//! Speaker notes are separate OPC parts. Text editors see only the body,
//! never a date, page number, footer or slide thumbnail. Multiple independent
//! text boxes can be read, but merging them into one on save would be lossy.
use super::*;
const NOTES: &str = "application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml";
const MASTER: &str = "application/vnd.openxmlformats-officedocument.presentationml.notesMaster+xml";
const NS: &str = r#"xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main""#;
const START: &str = r#"<p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>"#;
const FINISH: &str = "</p:spTree></p:cSld>";
const IMAGE: &str = r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="幻灯片图像"/><p:cNvSpPr><a:spLocks noGrp="1" noRot="1" noChangeAspect="1"/></p:cNvSpPr><p:nvPr><p:ph type="sldImg"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x="457200" y="457200"/><a:ext cx="5943600" cy="4114800"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:sp>"#;
fn body(id: u32, text: &str) -> String {
    let ps = text
        .split('\n')
        .map(|s| format!("<a:p><a:r><a:t>{}</a:t></a:r></a:p>", esc(s)))
        .collect::<String>();
    format!(
        r#"<p:sp {NS}><p:nvSpPr><p:cNvPr id="{id}" name="演讲备注"/><p:cNvSpPr/><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x="457200" y="5029200"/><a:ext cx="5943600" cy="3657600"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/>{ps}</p:txBody></p:sp>"#
    )
}
fn fields<'a>(tree: Node<'a, 'a>) -> Vec<(Node<'a, 'a>, String)> {
    let mut out = vec![];
    for n in drawing_nodes(tree).filter(|n| tag(*n, "sp")) {
        if drawing::placeholder(n)
            .is_some_and(|ph| !matches!(attr(ph, "type"), Some("body" | "obj") | None))
        {
            continue;
        }
        let Some(b) = child(n, "txBody") else {
            continue;
        };
        let mut lines = vec![];
        for p in b.children().filter(|n| tag(*n, "p")) {
            let mut s = String::new();
            for e in p.descendants().filter(Node::is_element) {
                if tag(e, "br") {
                    s.push('\n')
                }
                if tag(e, "t") {
                    s.push_str(e.text().unwrap_or_default())
                }
            }
            lines.push(s)
        }
        out.push((b, lines.join("\n")));
    }
    out
}
pub(super) fn read(xml: &str) -> Option<(String, bool)> {
    let doc = Document::parse(xml).ok()?;
    let fields = fields(desc(doc.root_element(), "spTree")?);
    let labels = fields
        .iter()
        .map(|(_, s)| s.as_str())
        .filter(|s| !s.trim().is_empty())
        .collect::<Vec<_>>();
    Some((labels.join("\n"), labels.len() > 1))
}
fn replace(src: &str, text: &str) -> Result<String> {
    let doc = Document::parse(src)?;
    let tree = desc(doc.root_element(), "spTree").context("备注页缺少画布")?;
    let list = fields(tree);
    let mut active = list.iter().filter(|(_, s)| !s.trim().is_empty());
    let first = active.next().or_else(|| list.first());
    ensure!(
        active.next().is_none(),
        "该备注页包含多个独立文本框，暂不支持合并写入"
    );
    let edits = if let Some((b, s)) = first {
        let old = Shape::textbox(0., 0., 1., 1., s);
        let new = Shape::textbox(0., 0., 1., 1., text);
        let updated = splice::paragraphs(*b, &old, &new);
        vec![(b.range(), updated)]
    } else {
        let max = tree
            .descendants()
            .filter(|n| tag(*n, "cNvPr"))
            .filter_map(|n| attr(n, "id")?.parse::<u32>().ok())
            .max()
            .unwrap_or(1);
        let shape = body(max.checked_add(1).context("备注对象编号超出范围")?, text);
        let at = child(tree, "extLst").map_or(
            tree.range().start + raw(tree).rfind("</").context("备注页无法追加")?,
            |v| v.range().start,
        );
        vec![(at..at, shape)]
    };
    let out = patch(src, edits)?;
    Document::parse(&out).context("演讲备注写入异常")?;
    Ok(out)
}
impl Slide {
    pub fn notes_mut(&mut self) -> Option<&mut String> {
        if self.scene.notes_read_only {
            return None;
        }
        Some(&mut Arc::make_mut(&mut self.scene).notes)
    }
    pub(super) fn notes_changed(&self) -> bool {
        self.original
            .as_ref()
            .map_or("", |s| s.scene.notes.as_str())
            != self.notes()
    }
}
fn fresh_id(xml: &str, stem: &str) -> String {
    (1..)
        .map(|n| format!("rIdQB{stem}{n}"))
        .find(|v| !xml.contains(v))
        .unwrap()
}
fn fresh_part(pkg: &Package, changes: &Changes, types: &str, folder: &str, base: &str) -> String {
    (1000..)
        .map(|n| format!("ppt/{folder}/{base}{n}.xml"))
        .find(|p| {
            !changes.contains_key(p)
                && !types.contains(p)
                && pkg.archive().file_names().all(|s| s != p)
        })
        .unwrap()
}
fn relationship(src: &str, page: &str, kind: &str) -> Option<String> {
    let doc = Document::parse(src).ok()?;
    let rel = doc.root_element().children().find(|n| {
        attr(*n, "TargetMode") != Some("External")
            && attr(*n, "Type").and_then(|v| v.rsplit('/').next()) == Some(kind)
    })?;
    Some(relative(page, attr(rel, "Target")?))
}
fn part_text(pkg: &Package, changes: &Changes, name: &str) -> Result<String> {
    if let Some(b) = changes.get(name) {
        return Ok(std::str::from_utf8(b)?.to_string());
    }
    pkg.xml(name)
}
/// Called after structural changes, so a new notes master and a reordered
/// slide list update the same presentation and relationship documents.
fn master(deck: &Deck, types: &mut String, changes: &mut Changes) -> Result<String> {
    let rel_path_pres = rel_path(PART);
    let mut rels = part_text(&deck.pkg, changes, &rel_path_pres)?;
    if let Some(path) = relationship(&rels, PART, "notesMaster") {
        return Ok(path);
    }
    let pres = part_text(&deck.pkg, changes, PART)?;
    let doc = Document::parse(&pres)?;
    let root = doc.root_element();
    let id = fresh_id(&rels, "Master");
    let tag_id = format!(r#"<p:notesMasterId {NS} xmlns:r="{REL}" r:id="{id}"/>"#);
    let edits = if let Some(list) = child(root, "notesMasterIdLst") {
        ensure!(
            child(list, "notesMasterId").is_none(),
            "原演示文稿缺少备注母版关系"
        );
        vec![(list.range(), wrap(list, &tag_id))]
    } else {
        let index = root
            .children()
            .find(|n| n.is_element() && !tag(*n, "sldMasterIdLst"))
            .context("缺少幻灯片列表")?
            .range()
            .start;
        vec![(
            index..index,
            format!("<p:notesMasterIdLst {NS}>{tag_id}</p:notesMasterIdLst>"),
        )]
    };
    changes.insert(PART.into(), patch(&pres, edits)?.into_bytes());
    let m = fresh_part(&deck.pkg, changes, types, "notesMasters", "notesMaster");
    add_rel(&mut rels, &id, "notesMaster", &format!("/{m}"))?;
    changes.insert(rel_path_pres, rels.into_bytes());
    add_type(types, &m, MASTER)?;
    let base = body(3, "");
    let xml = format!(
        r#"<p:notesMaster {NS}>{START}{IMAGE}{base}{FINISH}<p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/><p:notesStyle><a:lvl1pPr><a:defRPr sz="1200"/></a:lvl1pPr></p:notesStyle></p:notesMaster>"#
    );
    changes.insert(m.clone(), xml.into_bytes());
    if let Some(t) = deck.slides.iter().find_map(|s| s.scene.theme.as_ref()) {
        let mut r = new_rels();
        add_rel(&mut r, "rId1", "theme", &format!("/{t}"))?;
        changes.insert(rel_path(&m), r.into_bytes());
    }
    Ok(m)
}
pub(super) fn save(
    deck: &Deck,
    edits: Vec<(String, &Slide)>,
    types: &mut String,
    changes: &mut Changes,
) -> Result<()> {
    for (page, slide) in edits {
        ensure!(!slide.scene.notes_read_only, "该备注页仅支持查看");
        let path = rel_path(&page);
        let mut refs = part_text(&deck.pkg, changes, &path).unwrap_or_else(|_| new_rels());
        if let Some(file) = relationship(&refs, &page, "notesSlide") {
            ensure!(file.starts_with("ppt/notesSlides/"), "备注引用路径异常");
            let original = part_text(&deck.pkg, changes, &file)?;
            let result = replace(&original, slide.notes())?;
            changes.insert(file, result.into_bytes());
        } else {
            let template = master(deck, types, changes)?;
            let file = fresh_part(&deck.pkg, changes, types, "notesSlides", "notesSlide");
            let id = fresh_id(&refs, "Notes");
            add_rel(&mut refs, &id, "notesSlide", &format!("/{file}"))?;
            changes.insert(path, refs.into_bytes());
            let b = body(3, slide.notes());
            let data = format!(
                r#"<p:notes {NS}>{START}{IMAGE}{b}{FINISH}<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:notes>"#
            );
            let mut links = new_rels();
            add_rel(&mut links, "rId1", "notesMaster", &format!("/{template}"))?;
            add_rel(&mut links, "rId2", "slide", &format!("/{page}"))?;
            changes.insert(rel_path(&file), links.into_bytes());
            add_type(types, &file, NOTES)?;
            changes.insert(file, data.into_bytes());
        }
    }
    Ok(())
}
