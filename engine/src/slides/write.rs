//! OOXML splice writer adapted from Qingban 0.5.0. Unedited parts stay byte-identical.
use super::*;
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
            .filter_map(|c| attr(c, "id")?.parse::<u32>().ok())
            .max()
            .unwrap_or(255)
            .max(255);
        let mut ids = String::new();
        let mut count = 0;
        let mut old_order = vec![];
        let mut new_order = vec![];
        for n in list.children().filter(|&n| tag(n, "sldId")) {
            old_order.push(rid(n).unwrap_or("").to_string())
        }
        let mut serial = 1000;
        let mut speaker_edits = vec![];
        for slide in &self.slides {
            let (path, id, rel) = if let Some(orig) = &slide.original
                && !slide.copy
            {
                (orig.path.clone(), orig.id.clone(), orig.rel.clone())
            } else {
                next = next.checked_add(1).context("幻灯片编号超出范围")?;
                while types.contains(&format!("slides/slide{serial}.xml"))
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
            ids.push_str(&format!(
                r#"<p:sldId xmlns:r="{REL}" id="{id}" r:id="{rel}"/>"#
            ));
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
            let result = render_slide(slide, &src, &media_ids, &frames, &mut |pic| {
                count += 1;
                while types.contains(&format!("media/qbp{count}."))
                    || refs.contains(&format!("rIdQBP{count}"))
                {
                    count += 1;
                }
                let id = format!("rIdQBP{count}");
                let ext = pic.extension();
                let name = format!("media/qbp{count}.{ext}");
                add_type(&mut types, &format!("ppt/{name}"), &format!("image/{ext}"))?;
                add_rel(&mut refs, &id, "image", &format!("../{name}"))?;
                changes.insert(format!("ppt/{name}"), pic.bytes.to_vec());
                Ok(id)
            })?;
            if slide.copy || result != src {
                changes.insert(path.clone(), result.into_bytes());
            }
            if slide.copy || orig_refs != refs {
                changes.insert(rel_path(&path), refs.into_bytes());
            }
        }
        if old_order != new_order {
            changes.insert(
                PART.into(),
                patch(&xml, vec![(list.range(), wrap(list, &ids))])?.into_bytes(),
            );
            // Remove references to deleted pages (and their own parts).
            let r = Document::parse(&rels)?;
            let mut rem = vec![];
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
                    && !new_order.iter().any(|s| s == id)
                    && let Some(t) = attr(link, "Target")
                {
                    rem.push((link.range(), String::new()));
                    let path = relative(PART, t);
                    changes.insert(path.clone(), vec![]);
                    changes.insert(rel_path(&path), vec![]);
                    let notes = notes_path(&self.pkg, &path)
                        .filter(|p| p.starts_with("ppt/notesSlides/") && !used_notes.contains(p));
                    if let Some(p) = &notes {
                        changes.insert(p.clone(), vec![]);
                        changes.insert(rel_path(p), vec![]);
                    }
                    let d = Document::parse(&types)?;
                    types = patch(
                        &types,
                        d.root_element()
                            .children()
                            .filter(|&n| {
                                attr(n, "PartName").is_some_and(|v| {
                                    let v = v.trim_start_matches('/');
                                    v == path || notes.as_deref() == Some(v)
                                })
                            })
                            .map(|n| (n.range(), String::new()))
                            .collect(),
                    )?;
                }
            }
            rels = patch(&rels, rem)?;
            changes.insert(rel_path(PART), rels.into_bytes());
        }
        handout::save(self, speaker_edits, &mut types, &mut changes)?;
        if types != self.pkg.xml(TYPES)? {
            changes.insert(TYPES.into(), types.into_bytes());
        }
        self.pkg.save(changes)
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
    let mut edits = vec![];
    let mut used = vec![false; nodes.len()];
    if slide.source_background() != slide.background {
        let bg = format!(
            r#"<p:bg><p:bgPr><a:solidFill><a:srgbClr val="{:06X}"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>"#,
            slide.background
        );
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
    for (shape_index, shape) in slide.shapes.iter().enumerate() {
        let mut added = String::new();
        if let Some(index) = shape.origin {
            let n = *nodes.get(index).context("源对象编号不匹配")?;
            let original = slide
                .original
                .as_ref()
                .and_then(|o| o.shapes.get(index))
                .context("原始对象已丢失")?;
            if shape.replica.is_none() {
                ensure!(!used[index], "对象编号重复");
                used[index] = true;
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
            added = splice::rewrite(
                n,
                original,
                shape,
                frames.get(&shape_index).map(String::as_str),
            )?;
        } else {
            next = next.checked_add(1).context("对象编号超出范围")?;
            let next = if shape.shape_id() != 0 {
                u64::from(shape.shape_id())
            } else {
                next
            };
            let tr = xfrm(shape);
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
            if let Some(data) = frames.get(&shape_index) {
                added = frame::frame_xml(shape, next, data);
            } else if let Some(m) = &shape.media {
                let pr = shape_pr("rect", "");
                let ids = media_ids.get(&shape_index).context("媒体关系缺失")?;
                let poster = shape.image.as_ref().map(&mut *store).transpose()?;
                added.push_str(&media::media_xml(m, next, &pr, ids, poster.as_deref()));
                playback_updates.push((next.to_string(), m.clone()));
            } else if let Some(pic) = &shape.image {
                let id = store(pic)?;
                let pr = shape_pr("rect", "");
                added.push_str(&format!(r#"<p:pic><p:nvPicPr><p:cNvPr id="{next}" name="{}"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="{id}"/><a:stretch><a:fillRect/></a:stretch></p:blipFill>{pr}</p:pic>"#,name("Picture")));
            } else {
                let (preset, tx, base) = if shape.design.preset.is_empty() {
                    ("rect", r#" txBox="1""#, "Text")
                } else {
                    (shape.design.preset.as_str(), "", "Shape")
                };
                let pr = shape_pr(preset, &fill_xml(shape.fill));
                added.push_str(&format!(r#"<p:sp><p:nvSpPr><p:cNvPr id="{next}" name="{}"/><p:cNvSpPr{tx}/><p:nvPr/></p:nvSpPr>{pr}{}</p:sp>"#,name(base),text_xml(shape)))
            }
        }
        ordered.push(added);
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
    let deleted = nodes
        .iter()
        .enumerate()
        .filter(|(i, _)| !used[*i])
        .flat_map(|(_, n)| {
            n.descendants()
                .filter(|v| tag(*v, "cNvPr"))
                .filter_map(|n| attr(n, "id"))
        })
        .collect();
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
    let emu = |p: f32| (p * 12700.).round() as i64;
    let rot = if s.design.rotation == 0. {
        String::new()
    } else {
        format!(
            " rot=\"{}\"",
            (s.design.rotation.rem_euclid(360.) * 60000.).round() as u32
        )
    };
    format!(
        r#"<a:xfrm{rot}><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></a:xfrm>"#,
        emu(s.x),
        emu(s.y),
        emu(s.w),
        emu(s.h)
    )
}
pub(super) fn text_xml(s: &Shape) -> String {
    let mut result = format!(
        r#"<p:txBody><a:bodyPr wrap="square" lIns="{}" tIns="{}" rIns="0" bIns="0"/><a:lstStyle/>"#,
        (s.inset[0] * 12700.) as i32,
        (s.inset[1] * 12700.) as i32
    );
    let st = s.style;
    let align = match st.align {
        Align::Left => "l",
        Align::Center => "ctr",
        Align::Right => "r",
    };
    for text in s.text.split('\n') {
        result.push_str(&format!(r#"<a:p><a:pPr algn="{align}"/><a:r><a:rPr sz="{}" b="{}" i="{}" u="{}"><a:solidFill><a:srgbClr val="{:06X}"/></a:solidFill></a:rPr><a:t>{}</a:t></a:r></a:p>"#,(st.size*100.).round() as i32,st.bold as u8,st.italic as u8,if st.underline{"sng"}else{"none"},st.color,esc(text)));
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
