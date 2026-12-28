//! Native text layouts from the page's current slide master. Empty slots are
//! real placeholders, never sample text stamped into the user's content.
use super::*;

struct Slot {
    kind: String,
    idx: u32,
}

impl Slot {
    fn title(&self) -> bool {
        matches!(self.kind.as_str(), "title" | "ctrTitle")
    }
    fn xml(&self) -> String {
        format!(r#"<p:ph type="{}" idx="{}"/>"#, self.kind, self.idx)
    }
    fn shape(&self, id: u32) -> String {
        let name = match self.kind.as_str() {
            "subTitle" => "副标题",
            "title" | "ctrTitle" => "标题",
            _ => "内容",
        };
        let ph = self.xml();
        format!(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name}占位符 {id}"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr>{ph}</p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p/></p:txBody></p:sp>"#
        )
    }
}

pub struct SlideLayout {
    pub name: String,
    pub kind: String,
    path: String,
    master: String,
    slots: Vec<Slot>,
}

impl SlideLayout {
    pub fn active(&self, slide: &Slide) -> bool {
        slide.scene.layout.as_deref() == Some(self.path.as_str())
    }
    fn load(pkg: &Package, path: &str, master: &str) -> Result<Option<Self>> {
        let xml = pkg.xml(path)?;
        let doc = Document::parse(&xml)?;
        let root = doc.root_element();
        let cs = child(root, "cSld").context("缺少版式定义")?;
        let tree = child(cs, "spTree").context("缺少版式画布")?;
        let kind = attr(root, "type").unwrap_or("cust");
        let name = match kind {
            "title" => "标题幻灯片",
            "obj" | "tx" => "标题和内容",
            "secHead" => "节标题",
            "twoObj" | "twoTx" => "两栏内容",
            "twoTxTwoObj" => "对比",
            "titleOnly" => "仅标题",
            "blank" => "空白",
            "objTx" => "内容与题注",
            "cust" => attr(cs, "name").unwrap_or("自定义"),
            _ => return Ok(None),
        };
        let mut slots = vec![];
        for ph in drawing_nodes(tree).filter_map(drawing::placeholder) {
            let role = attr(ph, "type").unwrap_or("obj");
            match role {
                "dt" | "ftr" | "sldNum" | "hdr" => continue,
                "title" | "ctrTitle" | "subTitle" | "obj" | "body" => {}
                _ => return Ok(None),
            }
            slots.push(Slot {
                kind: role.to_owned(),
                idx: attr(ph, "idx")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or_default(),
            });
        }
        if slots.len() > 12 {
            return Ok(None);
        }
        Ok(Some(Self {
            name: name.to_owned(),
            kind: kind.to_owned(),
            path: path.to_owned(),
            master: master.to_owned(),
            slots,
        }))
    }

    fn apply(&self, src: &str, slide: &Slide) -> Result<String> {
        let doc = Document::parse(src)?;
        let root = doc.root_element();
        let tree = child(root, "cSld")
            .and_then(|c| child(c, "spTree"))
            .context("幻灯片画布缺失")?;
        let mut edits = vec![];
        let mut unused: Vec<_> = self.slots.iter().collect();
        let mut next = tree
            .descendants()
            .filter(|n| tag(*n, "cNvPr"))
            .filter_map(|n| n.attribute("id")?.parse::<u32>().ok())
            .max()
            .unwrap_or(1);
        let shapes: Vec<_> = drawing_nodes(tree).collect();
        ensure!(shapes.len() == slide.shapes.len(), "幻灯片对象不匹配");
        let protected: std::collections::HashSet<_> = root
            .descendants()
            .filter_map(|n| {
                if tag(n, "stCxn") || tag(n, "endCxn") {
                    n.attribute("id")
                } else {
                    n.attribute("spid")
                }
            })
            .collect();
        let mut has_slots = false;
        for (&n, shape) in shapes.iter().zip(&slide.shapes) {
            let Some(ph) = drawing::placeholder(n) else {
                continue;
            };
            let kind = shape.design.placeholder.as_deref().unwrap_or("obj");
            if matches!(kind, "dt" | "ftr" | "hdr" | "sldNum") {
                continue;
            }
            has_slots = true;
            let idx = attr(ph, "idx").and_then(|s| s.parse().ok()).unwrap_or(0u32);
            let title = matches!(kind, "title" | "ctrTitle");
            let matched = unused
                .iter()
                .position(|s| s.idx == idx && s.title() == title)
                .or_else(|| unused.iter().position(|s| s.title() == title));
            if !tag(n, "sp") || !shape.editable || shape.design.locked || shape.image.is_some() {
                // Populated chart and picture slots keep their own geometry.
                if let Some(j) = matched {
                    unused.remove(j);
                }
                continue;
            }
            let tr = child(n, "spPr").and_then(|p| child(p, "xfrm"));
            if let Some(j) = matched {
                let slot = unused.remove(j);
                let updated = replace_attrs(
                    ph,
                    &[("type", slot.kind.clone()), ("idx", slot.idx.to_string())],
                );
                edits.push((
                    ph.range(),
                    format!("{updated}>{}</{}>", contents(ph), qname(ph)),
                ));
                if let Some(t) = tr {
                    // Let the layout specify position and size. Keep the
                    // object's own rotation, flips and any producer extensions.
                    for c in t.children().filter(|c| tag(*c, "off") || tag(*c, "ext")) {
                        edits.push((c.range(), String::new()));
                    }
                }
            } else {
                let id = desc(n, "cNvPr")
                    .and_then(|c| c.attribute("id"))
                    .unwrap_or_default();
                // Only remove an untouched empty slot created by this editor.
                // An imported empty shape may still contain an action or effect.
                let generated = Slot {
                    kind: kind.to_owned(),
                    idx,
                };
                if shape.text.is_empty()
                    && !protected.contains(id)
                    && raw(n) == generated.shape(shape.shape_id())
                {
                    edits.push((n.range(), String::new()));
                } else if tr
                    .and_then(|t| drawing::box_from(t, false, false))
                    .is_none()
                {
                    // A filled placeholder with no matching slot must remain
                    // visible when switching to a simpler (even blank) layout.
                    splice::movement(n, shape, shape, &mut edits)?;
                }
            }
        }
        // On a free-form slide don't cover hand-placed objects with prompts.
        if has_slots || shapes.is_empty() {
            let mut inserted = String::new();
            for slot in unused {
                next = next.checked_add(1).context("对象编号超出范围")?;
                inserted.push_str(&slot.shape(next));
            }
            let at = shapes
                .first()
                .copied()
                .or_else(|| child(tree, "extLst"))
                .map_or_else(
                    || tree.range().start + raw(tree).rfind("</").unwrap_or(0),
                    |node| node.range().start,
                );
            edits.push((at..at, inserted));
        }
        patch(src, edits)
    }
}

impl Deck {
    pub fn page_layouts(&self, page: usize) -> Result<Vec<SlideLayout>> {
        let master = self
            .slides
            .get(page)
            .and_then(|s| s.scene.master.as_deref())
            .context("当前页没有可用母版")?;
        let refs = self.pkg.rels(master)?;
        let xml = self.pkg.xml(master)?;
        let doc = Document::parse(&xml)?;
        let list = child(doc.root_element(), "sldLayoutIdLst").context("当前母版没有版式")?;
        let mut choices = vec![];
        for id in list.children().filter(|n| tag(*n, "sldLayoutId")) {
            if let Some(path) = rid(id).and_then(|r| refs.get(r))
                && let Some(mut layout) = SlideLayout::load(&self.pkg, path, master)?
            {
                let duplicates = choices
                    .iter()
                    .filter(|s: &&SlideLayout| s.kind == layout.kind)
                    .count();
                if duplicates > 0 {
                    layout.name.push_str(&format!(" {}", duplicates + 1));
                }
                choices.push(layout);
            }
        }
        ensure!(!choices.is_empty(), "当前母版没有常用文字版式");
        Ok(choices)
    }

    pub fn with_layout(&self, index: usize, layout: &SlideLayout, insert: bool) -> Result<Self> {
        ensure!(
            self.slides.get(index).and_then(|s| s.scene.master.as_ref()) == Some(&layout.master),
            "当前页的母版已变更，请重新选择版式"
        );
        let mut work = self.clone();
        let page = index + usize::from(insert);
        if insert {
            work.insert_blank_after(index)?;
        }
        let pkg = Package::new(work.bytes()?)?;
        let xml = pkg.xml(PART)?;
        let doc = Document::parse(&xml)?;
        let id = child(doc.root_element(), "sldIdLst")
            .and_then(|n| n.children().filter(|n| tag(*n, "sldId")).nth(page))
            .and_then(rid)
            .context("幻灯片目录缺失")?;
        let path = pkg.rels(PART)?.remove(id).context("幻灯片关系缺失")?;
        let refs = pkg.xml(&rel_path(&path))?;
        let doc = Document::parse(&refs)?;
        let current = doc
            .root_element()
            .children()
            .find(|n| attr(*n, "Type").is_some_and(|t| t.ends_with("/slideLayout")))
            .and_then(|n| n.attribute_node("Target"))
            .context("幻灯片没有版式关联")?;
        let mut changes = Changes::new();
        changes.insert(
            rel_path(&path),
            patch(
                &refs,
                vec![(current.range_value(), format!("/{}", esc(&layout.path)))],
            )?
            .into_bytes(),
        );
        let target = layout.apply(&pkg.xml(&path)?, &work.slides[page])?;
        changes.insert(path, target.into_bytes());
        Self::read(Package::new(pkg.save(changes)?)?)
    }
}
