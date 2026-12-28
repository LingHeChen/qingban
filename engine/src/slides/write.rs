//! OOXML splice writer adapted from Qingban 0.5.0. Unedited parts stay byte-identical.
use super::*;
use std::collections::HashSet;
impl Deck {
    pub fn bytes(&self) -> Result<Vec<u8>> {
        ensure!(!self.slides.is_empty(), "至少保留一页");
        let mut changes = Changes::new();
        let owners = frame::owners(self);
        let xml = self.pkg.xml(PART)?;
        let doc = Document::parse(&xml)?;
        let list = child(doc.root_element(), "sldIdLst").context("没有幻灯片目录")?;
        let mut rels = self.pkg.xml(&rel_path(PART))?;
        let mut types = self.pkg.xml(TYPES)?;
        let mut next = list
            .children()
            .filter_map(|c| c.attribute("id")?.parse::<u32>().ok())
            .max()
            .unwrap_or(255)
            .max(255);
        let mut ids = String::new();
        let mut count = 0;
        let mut images = HashMap::<u64, String>::new();
        let mut old_order = vec![];
        let mut new_order = vec![];
        let mut slide_numbers = Vec::new();
        let mut original_ids = HashMap::new();
        let mut kept = HashSet::new();
        let mut copies = HashMap::new();
        let occupied: HashSet<_> = self.pkg.part_names().map(str::to_ascii_lowercase).collect();
        for n in list.children().filter(|&n| tag(n, "sldId")) {
            let rel = rid(n).context("幻灯片缺少关联")?;
            original_ids.insert(rel, raw(n));
            old_order.push(rel.to_owned());
        }
        let mut serial = 1000;
        let mut speaker_edits = vec![];
        let mut paths = Vec::with_capacity(self.slides.len());
        for slide in &self.slides {
            let (path, id, rel) = if let Some(orig) = &slide.original
                && !slide.copy
            {
                (orig.path.clone(), orig.id.clone(), orig.rel.clone())
            } else {
                next = next
                    .checked_add(1)
                    .filter(|&n| n < 0x8000_0000)
                    .context("幻灯片编号超出范围")?;
                while types.contains(&format!("slides/slide{serial}.xml"))
                    || occupied.contains(&format!("ppt/slides/slide{serial}.xml"))
                    || rels.contains(&format!("rIdQB{serial}"))
                {
                    serial += 1
                }
                let target = format!("slides/slide{serial}.xml");
                let path = format!("ppt/{target}");
                let rel = format!("rIdQB{serial}");
                add_type(&mut types, &path, SLIDE_TYPE)?;
                add_rel(&mut rels, &rel, "slide", &target)?;
                serial += 1;
                (path, next.to_string(), rel)
            };
            kept.insert(path.clone());
            paths.push(path.clone());
            if slide.copy
                && let Some(orig) = &slide.original
            {
                copies
                    .entry(orig.path.as_str())
                    .or_insert_with(|| path.clone());
            }
            if let Some(old) = original_ids.get(rel.as_str()) {
                // A slide ID can own extensions that do not belong to the
                // slide part. Preserve them when a page is reordered.
                ids.push_str(old);
            } else {
                ids.push_str(&format!(
                    r#"<p:sldId xmlns:r="{REL}" id="{id}" r:id="{rel}"/>"#
                ));
            }
            if !self.sections().is_empty() {
                slide_numbers.push(id);
            }
            new_order.push(rel);
            if slide.notes_changed() {
                speaker_edits.push((path.clone(), slide));
            }
            let (src, mut refs) = if let Some(o) = &slide.original {
                (
                    self.pkg.xml(&o.path)?,
                    self.pkg
                        .xml(&rel_path(&o.path))
                        .unwrap_or_else(|_| new_rels()),
                )
            } else {
                let mut refs = new_rels();
                let first_layout = self.pkg.archive();
                let layout = if slide.template.is_some() {
                    slide.scene.layout.as_deref()
                } else {
                    first_layout.file_names().find(|p| {
                        p.starts_with("ppt/slideLayouts/slideLayout") && p.ends_with(".xml")
                    })
                };
                if let Some(layout) = layout {
                    add_rel(&mut refs, "rId1", "slideLayout", &format!("/{layout}"))?;
                }
                (BLANK.to_string(), refs)
            };
            if slide.copy
                && let Some(o) = &slide.original
            {
                refs = self.copy_refs(&o.path, &path, &refs, &mut types, &mut changes)?;
            }
            let orig_refs = refs.clone();
            let mut media_ids = HashMap::new();
            for (index, shape) in slide.shapes.iter().enumerate() {
                if shape.origin.is_none()
                    && let Some(m) = &shape.media
                {
                    media_ids.insert(
                        index,
                        media::store_media(m, &mut count, &mut types, &mut refs, &mut changes)?,
                    );
                }
            }
            let frames = frame::prepare(
                slide,
                &src,
                &mut frame::Store {
                    owner: &path,
                    pkg: &self.pkg,
                    refs: &mut refs,
                    types: &mut types,
                    changes: &mut changes,
                    owners: &owners,
                },
            )?;
            let mut image_ids = HashMap::<u64, String>::new();
            let result = render_slide(slide, &src, &media_ids, &frames, &mut |pic| {
                if let Some(id) = image_ids.get(&pic.cache_id()) {
                    return Ok(id.clone());
                }
                count += 1;
                while types.contains(&format!("media/qbp{count}."))
                    || refs.contains(&format!("rIdQBP{count}"))
                    || occupied.contains(&format!("ppt/media/qbp{count}.{}", pic.extension()))
                {
                    count += 1;
                }
                let id = format!("rIdQBP{count}");
                // Each slide owns its relationship, but the same picture on
                // multiple pages needs only one physical media part.
                let name = if let Some(name) = self
                    .picture_parts
                    .get(&pic.cache_id())
                    .or_else(|| images.get(&pic.cache_id()))
                {
                    name.clone()
                } else {
                    let ext = pic.extension();
                    let name = format!("media/qbp{count}.{ext}");
                    add_type(&mut types, &format!("ppt/{name}"), &format!("image/{ext}"))?;
                    changes.insert(format!("ppt/{name}"), pic.bytes.to_vec());
                    images.insert(pic.cache_id(), name.clone());
                    name
                };
                add_rel(&mut refs, &id, "image", &format!("../{name}"))?;
                image_ids.insert(pic.cache_id(), id.clone());
                Ok(id)
            })?;
            if slide.copy || result != src {
                changes.insert(path.clone(), result.into_bytes());
            }
            if slide.copy || orig_refs != refs {
                changes.insert(rel_path(&path), refs.into_bytes());
            }
        }
        let mut slide_edits = self.custom_show_edits(doc.root_element(), &new_order)?;
        if let Some(edit) =
            self.sections
                .edit(doc.root_element(), &slide_numbers, old_order != new_order)?
        {
            slide_edits.push(edit);
        }
        if old_order != new_order {
            let live: HashSet<_> = new_order.iter().map(String::as_str).collect();
            slide_edits.push((list.range(), wrap(list, &ids)));
            for n in doc.descendants().filter(Node::is_element) {
                if tag(n, "sld")
                    && !n.ancestors().any(|a| tag(a, "custShowLst"))
                    && n.parent().is_some_and(|p| tag(p, "sldLst"))
                    && rid(n).is_some_and(|r| original_ids.contains_key(r) && !live.contains(r))
                {
                    slide_edits.push((n.range(), String::new()));
                }
            }
            // Remove references to deleted pages (and their own parts).
            let r = Document::parse(&rels)?;
            let mut rem = vec![];
            let mut deleted = HashSet::new();
            let mut removed_parts = HashSet::new();
            let used_notes = self
                .slides
                .iter()
                .filter(|page| !page.copy)
                .filter_map(|page| notes_path(&self.pkg, &page.original.as_ref()?.path))
                .collect::<std::collections::HashSet<_>>();
            for link in r
                .root_element()
                .children()
                .filter(|&n| attr(n, "Type").is_some_and(|v| v.ends_with("/slide")))
            {
                if let Some(id) = attr(link, "Id")
                    && original_ids.contains_key(id)
                    && !live.contains(id)
                    && let Some(t) = attr(link, "Target")
                {
                    rem.push((link.range(), String::new()));
                    let path = relative(PART, t);
                    if kept.contains(&path) {
                        continue;
                    }
                    deleted.insert(path.clone());
                    removed_parts.insert(path.clone());
                    changes.insert(path.clone(), vec![]);
                    changes.insert(rel_path(&path), vec![]);
                    let notes = notes_path(&self.pkg, &path)
                        .filter(|p| p.starts_with("ppt/notesSlides/") && !used_notes.contains(p));
                    if let Some(p) = &notes {
                        removed_parts.insert(p.clone());
                        changes.insert(p.clone(), vec![]);
                        changes.insert(rel_path(p), vec![]);
                    }
                }
            }
            if !deleted.is_empty() {
                let d = Document::parse(&types)?;
                types = patch(
                    &types,
                    d.root_element()
                        .children()
                        .filter(|&n| {
                            attr(n, "PartName")
                                .is_some_and(|v| removed_parts.contains(v.trim_start_matches('/')))
                        })
                        .map(|n| (n.range(), String::new()))
                        .collect(),
                )?;
                for page in kept {
                    self.repair_jumps(&page, &deleted, &copies, &mut changes)?;
                }
            }
            rels = patch(&rels, rem)?;
            changes.insert(rel_path(PART), rels.into_bytes());
        }
        if !slide_edits.is_empty() {
            changes.insert(PART.into(), patch(&xml, slide_edits)?.into_bytes());
        }
        handout::save(self, speaker_edits, &mut types, &mut changes)?;
        self.save_links(&paths, &mut changes)?;
        if types != self.pkg.xml(TYPES)? {
            changes.insert(TYPES.into(), types.into_bytes());
        }
        self.pkg.save(changes)
    }

    // A PowerPoint jump is a hyperlink node plus a per-slide relationship.
    // Redirect it to a surviving copy, otherwise drop that link only.
    fn repair_jumps(
        &self,
        path: &str,
        deleted: &HashSet<String>,
        copies: &HashMap<&str, String>,
        changes: &mut Changes,
    ) -> Result<()> {
        let staged = |p: &str| -> Result<String> {
            if let Some(data) = changes.get(p) {
                return Ok(std::str::from_utf8(data)?.to_string());
            }
            self.pkg.xml(p)
        };
        let table = rel_path(path);
        let Ok(rels) = staged(&table) else {
            return Ok(());
        };
        let doc = Document::parse(&rels)?;
        let mut edits = vec![];
        let mut unlinked = HashSet::new();
        for r in doc.root_element().children().filter(Node::is_element) {
            if !attr(r, "Type").is_some_and(|s| s.ends_with("/slide"))
                || attr(r, "TargetMode") == Some("External")
            {
                continue;
            }
            let Some(target) = r.attribute_node("Target") else {
                continue;
            };
            let p = relative(path, target.value());
            if !deleted.contains(&p) {
                continue;
            }
            if let Some(to) = copies.get(p.as_str()) {
                edits.push((target.range_value(), format!("/{}", esc(to))));
            } else if let Some(id) = attr(r, "Id") {
                unlinked.insert(id);
                edits.push((r.range(), String::new()));
            }
        }
        if !unlinked.is_empty() {
            let src = staged(path)?;
            let d = Document::parse(&src)?;
            let links: Vec<_> = d
                .descendants()
                .filter(|n| {
                    matches!(
                        n.tag_name().name(),
                        "hlinkClick" | "hlinkHover" | "hlinkMouseOver"
                    ) && rid(*n).is_some_and(|id| unlinked.contains(id))
                })
                .map(|n| (n.range(), String::new()))
                .collect();
            if !links.is_empty() {
                changes.insert(path.into(), patch(&src, links)?.into_bytes());
            }
        }
        if !edits.is_empty() {
            changes.insert(table, patch(&rels, edits)?.into_bytes());
        }
        Ok(())
    }
}
fn render_slide(
    slide: &Slide,
    src: &str,
    media_ids: &HashMap<usize, (String, String)>,
    frames: &HashMap<usize, String>,
    store: &mut impl FnMut(&Picture) -> Result<String>,
) -> Result<String> {
    let stripped = slide.strip_edited_builds(src)?;
    let src = stripped.as_deref().unwrap_or(src);
    let doc = Document::parse(src)?;
    let tree = desc(doc.root_element(), "spTree").context("缺少画布")?;
    let nodes: Vec<_> = drawing_nodes(tree).collect();
    let sources = slide.source_objects(tree)?;
    let mut edits = vec![];
    let mut used = vec![false; sources.len()];
    // Deleting a group and lifting its children are different edits. Only
    // drop timing targets for source IDs that really disappear.
    let mut deleted: std::collections::HashSet<_> = nodes
        .iter()
        .flat_map(|n| n.descendants().filter(|v| tag(*v, "cNvPr")))
        .filter_map(|n| attr(n, "id"))
        .collect();
    if let Some(bg) = slide.background_xml(store)? {
        let at = tree.range().start;
        edits.push((
            tree.parent()
                .and_then(|n| child(n, "bg"))
                .map_or(at..at, |n| n.range()),
            bg,
        ));
    }
    let mut next = tree
        .descendants()
        .filter(|&n| tag(n, "cNvPr"))
        .filter_map(|n| attr(n, "id")?.parse::<u64>().ok())
        .max()
        .unwrap_or(1);
    next = next.max(slide.max_source_id() as u64);
    let mut ordered = Vec::with_capacity(slide.shapes.len());
    let mut playback_updates = vec![];
    let mut leaf = |shape_index: Option<usize>, shape: &Shape| -> Result<String> {
        let mut added = String::new();
        let frame = shape_index.and_then(|i| frames.get(&i));
        if let Some(detached) = &shape.detached {
            let doc = Document::parse(&detached.xml)?;
            let image = shape.image.as_ref().map(&mut *store).transpose()?;
            added = splice::rewrite(
                doc.root_element(),
                &detached.original,
                shape,
                frame.map(String::as_str),
                image.as_deref(),
            )?;
        } else if let Some(index) = shape.origin {
            let &(n, original) = sources.get(index).context("源对象编号不匹配")?;
            if shape.replica.is_none() {
                ensure!(!used[index], "对象编号重复");
                used[index] = true;
                for id in n
                    .descendants()
                    .filter(|v| tag(*v, "cNvPr"))
                    .filter_map(|v| attr(v, "id"))
                {
                    deleted.remove(id);
                }
            }
            if let Some(m) = &shape.media
                && (shape.replica.is_some()
                    || original
                        .media
                        .as_ref()
                        .is_none_or(|o| o.playback != m.playback))
            {
                ensure!(shape.shape_id() != 0, "媒体对象缺少编号");
                playback_updates.push((shape.shape_id().to_string(), m.clone()));
            }
            let new_image = shape
                .image
                .as_ref()
                .filter(|pic| {
                    shape.can_store_replacement()
                        && original
                            .image
                            .as_ref()
                            .is_none_or(|old| old.cache_id() != pic.cache_id())
                })
                .map(&mut *store)
                .transpose()?;
            added = splice::rewrite(
                n,
                original,
                shape,
                frame.map(String::as_str),
                new_image.as_deref(),
            )?;
        } else {
            let next = if shape.shape_id() != 0 {
                u64::from(shape.shape_id())
            } else {
                next += 1;
                ensure!(next <= u64::from(u32::MAX), "对象编号超出范围");
                next
            };
            let tr = xfrm(shape);
            let hidden = shape.visibility_attr();
            let shape_pr = |preset: &str, fill: &str| {
                format!(
                    r#"<p:spPr>{tr}<a:prstGeom prst="{}"><a:avLst/></a:prstGeom>{fill}</p:spPr>"#,
                    esc(preset)
                )
            };
            let name = |base: &str| {
                if shape.design.name.is_empty() {
                    format!("{base} {next}")
                } else {
                    esc(&shape.design.name)
                }
            };
            if let Some(data) = frame {
                added = frame::frame_xml(shape, next, data);
            } else if let Some(m) = &shape.media {
                let pr = shape_pr("rect", "");
                let ids = shape_index
                    .and_then(|i| media_ids.get(&i))
                    .context("媒体关系缺失")?;
                let poster = shape.image.as_ref().map(&mut *store).transpose()?;
                added.push_str(&media::media_xml(m, next, &pr, ids, poster.as_deref()));
                playback_updates.push((next.to_string(), m.clone()));
            } else if let Some(pic) = &shape.image {
                let id = store(pic)?;
                let pr = shape_pr("rect", "");
                let crop = picture::region(shape.design.crop);
                let props = shape.nv_properties("pic", "");
                added.push_str(&format!(r#"<p:pic><p:nvPicPr><p:cNvPr id="{next}" name="{}"{hidden}/>{props}<p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="{id}"/>{crop}<a:stretch><a:fillRect/></a:stretch></p:blipFill>{pr}</p:pic>"#,name("Picture")));
            } else {
                let (preset, tx, base) = if shape.design.preset.is_empty() {
                    ("rect", r#" txBox="1""#, "Text")
                } else {
                    (shape.design.preset.as_str(), "", "Shape")
                };
                let pr = shape_pr(preset, &fill_xml(shape.fill));
                let nv = shape.footer_nv();
                let props = shape.nv_properties("sp", tx);
                added.push_str(&format!(r#"<p:sp><p:nvSpPr><p:cNvPr id="{next}" name="{}"{hidden}/>{props}{nv}</p:nvSpPr>{pr}{}</p:sp>"#,name(base),text_xml(shape)))
            }
        }
        Ok(added)
    };
    for (i, shape) in slide.shapes.iter().enumerate() {
        let mut xml = String::new();
        emit_object(&mut xml, Some(i), shape, &mut leaf)?;
        ordered.push(xml);
    }
    // Replace drawing slots in paint order. Unknown XML between slots is
    // preserved. Leave every unchanged node byte for byte intact.
    for (i, n) in nodes.iter().enumerate() {
        let value = ordered.get(i).map_or("", String::as_str);
        if raw(*n) != value {
            edits.push((n.range(), value.to_owned()));
        }
    }
    let added = ordered.get(nodes.len()..).unwrap_or_default().concat();
    edits.extend(splice::remove_targets(doc.root_element(), &deleted));
    if !added.is_empty() {
        let at = child(tree, "extLst")
            .map(|n| n.range().start)
            .unwrap_or(tree.range().start + raw(tree).rfind("</").context("无法插入对象")?);
        edits.push((at..at, added))
    }
    let resolved = playback::write(&patch(src, edits)?, &playback_updates)?;
    slide.write_settings(slide.write_program(resolved)?)
}
// New groups own only the wrapper. Each imported child still goes through
// the ordinary source splice so that its runs, links and original IDs survive.
fn emit_object(
    xml: &mut String,
    index: Option<usize>,
    s: &Shape,
    leaf: &mut impl FnMut(Option<usize>, &Shape) -> Result<String>,
) -> Result<()> {
    if s.origin.is_none()
        && s.is_group()
        && let Some(group) = &s.design.group
    {
        ensure!(s.shape_id() != 0, "组合缺少有效编号");
        xml.push_str(&format!(
            r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="{}" name="{}"{}/>{}<p:nvPr/></p:nvGrpSpPr><p:grpSpPr>{}</p:grpSpPr>"#,
            s.shape_id(), esc(s.object_name()), s.visibility_attr(), s.nv_properties("grpSp",""), xfrm(s)
        ));
        for child in &group.objects {
            emit_object(xml, None, child, leaf)?;
        }
        xml.push_str("</p:grpSp>");
    } else {
        let value = leaf(index, s)?;
        if xml.is_empty() {
            *xml = value;
        } else {
            xml.push_str(&value);
        }
    }
    Ok(())
}
pub(super) fn fill_xml(color: Option<u32>) -> String {
    color.map_or_else(
        || "<a:noFill/>".into(),
        |rgb| {
            format!(
                r#"<a:solidFill><a:srgbClr val="{:06X}"/></a:solidFill>"#,
                rgb & 0xffffff
            )
        },
    )
}
fn xfrm(s: &Shape) -> String {
    use frame::emu;
    let mut rot = if s.design.rotation == 0. {
        String::new()
    } else {
        format!(
            " rot=\"{}\"",
            (s.design.rotation.rem_euclid(360.) * 60000.).round() as u32
        )
    };
    if s.design.flip_x {
        rot.push_str(r#" flipH="1""#);
    }
    if s.design.flip_y {
        rot.push_str(r#" flipV="1""#);
    }
    let mut extra = String::new();
    if s.is_group()
        && let Some(g) = &s.design.group
    {
        let [x, y, w, h] = g.space.map(emu);
        extra = format!(r#"<a:chOff x="{x}" y="{y}"/><a:chExt cx="{w}" cy="{h}"/>"#);
    }
    format!(
        r#"<a:xfrm{rot}><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/>{extra}</a:xfrm>"#,
        emu(s.x),
        emu(s.y),
        emu(s.w),
        emu(s.h)
    )
}
pub(super) fn text_xml(s: &Shape) -> String {
    let layout = s.text_box_style();
    let mut result = format!(
        r#"<p:txBody><a:bodyPr wrap="{}" anchor="{}" lIns="{}" tIns="{}" rIns="0" bIns="0"/><a:lstStyle/>"#,
        layout.wrap_xml(),
        layout.anchor_xml(),
        (s.inset[0] * 12700.) as i32,
        (s.inset[1] * 12700.) as i32
    );
    let st = s.style;
    let align = match st.align {
        Align::Left => "l",
        Align::Center => "ctr",
        Align::Right => "r",
    };
    let paragraph = layout.paragraph_xml(TextBoxStyle::default(), None, Some(align), s);
    let font = s.font_xml();
    for text in s.text.split('\n') {
        let props = format!(
            r#"<a:rPr sz="{}" b="{}" i="{}" u="{}"><a:solidFill><a:srgbClr val="{:06X}"/></a:solidFill>{font}</a:rPr>"#,
            (st.size * 100.).round() as i32,
            st.bold as u8,
            st.italic as u8,
            if st.underline { "sng" } else { "none" },
            st.color
        );
        let run = s.footer_run(&props, text);
        result.push_str(&format!("<a:p>{paragraph}{run}</a:p>"));
    }
    result.push_str("</p:txBody>");
    result
}

const NOTES_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml";
fn notes_path(pkg: &Package, page: &str) -> Option<String> {
    let refs = pkg.xml(&rel_path(page)).ok()?;
    let doc = Document::parse(&refs).ok()?;
    let n = doc.root_element().children().find(|r| {
        attr(*r, "Type").is_some_and(|v| v.ends_with("/notesSlide"))
            && attr(*r, "TargetMode") != Some("External")
    })?;
    Some(relative(page, attr(n, "Target")?))
}
impl Deck {
    // A copied notes page must point back to the new slide. Reuse its
    // notes master, images and internal anchors; never resolve remote links.
    fn copy_refs(
        &self,
        source: &str,
        path: &str,
        refs: &str,
        types: &mut String,
        changes: &mut Changes,
    ) -> Result<String> {
        let r = Document::parse(refs)?;
        let mut edits = Vec::new();
        for link in r.root_element().children().filter(Node::is_element) {
            let ty = attr(link, "Type")
                .and_then(|v| v.rsplit('/').next())
                .unwrap_or_default();
            if matches!(ty, "comments" | "comment" | "threadedComments") {
                edits.push((link.range(), String::new()));
                continue;
            }
            let Some(target) = link.attribute_node("Target") else {
                continue;
            };
            if attr(link, "TargetMode") == Some("External") {
                continue;
            }
            let old = relative(source, target.value());
            if ty != "notesSlide" {
                if old == source || old != relative(path, target.value()) {
                    edits.push((
                        target.range_value(),
                        format!("/{}", esc(if old == source { path } else { &old })),
                    ));
                }
                continue;
            }
            let mut id = 1000;
            let name = loop {
                let n = format!("ppt/notesSlides/notesSlide{id}.xml");
                if !types.contains(&n)
                    && !changes.contains_key(&n)
                    && self.pkg.archive().file_names().all(|p| p != n)
                {
                    break n;
                }
                id += 1;
            };
            let note = self.pkg.get(&old).context("未找到原始演讲者备注")?;
            let old_refs = self.pkg.xml(&rel_path(&old)).unwrap_or_else(|_| new_rels());
            let doc = Document::parse(&old_refs)?;
            let mut redirects = vec![];
            let mut linked = false;
            for rel in doc.root_element().children().filter(Node::is_element) {
                if attr(rel, "TargetMode") == Some("External") {
                    continue;
                }
                if let Some(a) = rel.attribute_node("Target") {
                    let dest = if attr(rel, "Type").is_some_and(|s| s.ends_with("/slide")) {
                        linked = true;
                        path.to_owned()
                    } else {
                        relative(&old, a.value())
                    };
                    redirects.push((a.range_value(), format!("/{}", esc(&dest))));
                }
            }
            let mut note_refs = patch(&old_refs, redirects)?;
            if !linked {
                add_rel(&mut note_refs, "rIdQBPage", "slide", &format!("/{path}"))?;
            }
            changes.insert(rel_path(&name), note_refs.into_bytes());
            add_type(types, &name, NOTES_TYPE)?;
            edits.push((target.range_value(), format!("/{name}")));
            changes.insert(name, note);
        }
        patch(refs, edits)
    }
}

#[cfg(test)]
mod link_tests {
    use super::*;

    #[test]
    fn page_delete_preserves_independent_links_and_redirects_a_surviving_copy() -> Result<()> {
        let mut d = Deck::read(Package::new(
            include_bytes!("../../assets/blank.pptx").to_vec(),
        )?)?;
        d.slides.push(d.blank_after(0)?);
        let base = Deck::read(Package::new(d.bytes()?)?)?;
        let p = &base.slides[0].original.as_ref().unwrap().path;
        let t = &base.slides[1].original.as_ref().unwrap().path;
        let mut refs = base.pkg.xml(&rel_path(p))?;
        add_rel(&mut refs, "jumpToSecond", "slide", &format!("/{t}"))?;
        let slide = base.pkg.xml(p)?;
        let doc = Document::parse(&slide)?;
        let title = desc(desc(doc.root_element(), "sp").unwrap(), "cNvPr").unwrap();
        let modified = patch(
            &slide,
            vec![(
                title.range(),
                wrap(
                    title,
                    r#"<a:hlinkClick r:id="jumpToSecond" action="ppaction://hlinksldjump"/>"#,
                ),
            )],
        )?;
        let changed = Changes::from([
            (p.clone(), modified.into_bytes()),
            (rel_path(p), refs.into_bytes()),
        ]);
        let mut d = Deck::read(Package::new(base.pkg.save(changed)?)?)?;
        assert!(matches!(
            d.slides[0].shapes[0].design.jump,
            Some(Jump::Part(_))
        ));
        let copy = d.slides.pop().unwrap().duplicate();
        let out = Deck::read(Package::new(d.bytes()?)?)?;
        assert!(out.slides[0].shapes[0].design.jump.is_none());
        assert!(out.slides[0].scene.layout.is_some());
        d.slides.push(copy);
        let out = Deck::read(Package::new(d.bytes()?)?)?;
        let Some(Jump::Part(dest)) = &out.slides[0].shapes[0].design.jump else {
            panic!()
        };
        assert_eq!(out.linked_slide(dest), Some(1));
        assert_ne!(dest, t);
        Ok(())
    }
}
