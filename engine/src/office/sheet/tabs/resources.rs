//! New sheets must own their drawing/chart parts. Only immutable images may
//! be shared. When deleting a sheet, keep parts that have another owner.
use super::*;

pub(super) struct Resources<'a> {
    pkg: &'a Package,
    types: String,
    rels: String,
    reserved: BTreeSet<String>,
    copies: BTreeMap<String, String>,
    pub changes: Changes,
}

impl<'a> Resources<'a> {
    pub fn new(pkg: &'a Package) -> Result<Self> {
        Ok(Self {
            pkg,
            types: pkg.xml(TYPES)?,
            rels: pkg.xml(&rel_path(PART))?,
            reserved: pkg.part_names().map(str::to_owned).collect(),
            copies: BTreeMap::new(),
            changes: Changes::new(),
        })
    }
    fn reserve(&mut self, old: &str) -> Result<String> {
        let (dir, name) = old.rsplit_once('/').context("工作表资源路径无效")?;
        let (stem, ext) = name.rsplit_once('.').context("工作表资源后缀无效")?;
        let base = stem.trim_end_matches(|c: char| c.is_ascii_digit());
        for i in 1..=20001 {
            let new = format!("{dir}/{base}{i}.{ext}");
            if !self.reserved.contains(&rel_path(&new)) && self.reserved.insert(new.clone()) {
                let doc = Document::parse(&self.types)?;
                let ct = doc
                    .root_element()
                    .children()
                    .find(|&n| {
                        attr(n, "PartName").is_some_and(|s| s.trim_start_matches('/') == old)
                    })
                    .and_then(|n| attr(n, "ContentType"))
                    .map(str::to_owned);
                if let Some(ct) = ct {
                    add_type(&mut self.types, &new, &ct)?;
                }
                return Ok(new);
            }
        }
        bail!("工作簿资源过多，无法建立副本")
    }
    fn copy_part(&mut self, path: &str, depth: usize) -> Result<String> {
        if let Some(existing) = self.copies.get(path) {
            return Ok(existing.clone());
        }
        ensure!(
            depth < 12 && self.copies.len() < 1024,
            "资源关联过多，无法安全复制"
        );
        ensure!(
            self.pkg.1.index_for_name(path).is_some(),
            "缺少工作表资源 {path}"
        );
        let dest = self.reserve(path)?;
        self.copies.insert(path.into(), dest.clone());
        let rel = rel_path(path);
        if self.pkg.1.index_for_name(&rel).is_none() {
            return Ok(dest);
        }
        let raw = self.pkg.xml(&rel)?;
        let d = Document::parse(&raw)?;
        let mut edits = vec![];
        for n in d
            .root_element()
            .children()
            .filter(|&n| tag(n, "Relationship"))
        {
            if attr(n, "TargetMode") == Some("External") {
                continue;
            }
            let kind = attr(n, "Type")
                .unwrap_or_default()
                .rsplit('/')
                .next()
                .unwrap_or("");
            let link = n.attribute_node("Target").context("工作表资源关系无效")?;
            let part = relative(path, link.value());
            match kind {
                "hyperlink" | "image" | "audio" | "video" | "media" | "theme" => continue,
                "drawing" | "chart" | "chartEx" | "chartStyle" | "chartColorStyle"
                | "chartUserShapes" | "comments" | "vmlDrawing" | "printerSettings" | "package"
                | "diagramLayout" | "diagramColors" | "diagramData" | "diagramQuickStyle"
                | "diagramDrawing" => {}
                "table" => bail!("含有结构化表格，复制会导致表名冲突，请先转换为普通区域"),
                _ => bail!("暂不能安全复制含 {kind} 的工作表，已保留原表"),
            }
            let new = self.copy_part(&part, depth + 1)?;
            edits.push((link.range_value(), esc(&drawingml::target(&dest, &new))));
        }
        self.changes
            .insert(rel_path(&dest), patch(&raw, edits)?.into_bytes());
        Ok(dest)
    }

    pub fn duplicate(
        &mut self,
        path: &str,
        sheets: &[Node],
        index: usize,
        name: &str,
    ) -> Result<String> {
        let new = self.copy_part(path, 0)?;
        let n = sheets[index];
        let id = sheets
            .iter()
            .filter_map(|s| attr(*s, "sheetId").and_then(|k| k.parse::<u32>().ok()))
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .context("工作表编号超出范围")?;
        let mut link = format!("rIdQBCopy{id}");
        while self.rels.contains(&link) {
            link.push('a')
        }
        add_rel(
            &mut self.rels,
            &link,
            "worksheet",
            &drawingml::target(PART, &new),
        )?;
        Ok(format!(
            r#"<{} xmlns:r="{REL}" name="{}" sheetId="{id}" r:id="{link}"/>"#,
            qname(n),
            esc(name)
        ))
    }

    pub fn remove(&mut self, path: &str, id: &str) -> Result<()> {
        let mut incoming: HashMap<String, usize> = HashMap::new();
        let mut children: HashMap<String, Vec<String>> = HashMap::new();
        for part in self.pkg.part_names().filter(|n| n.ends_with(".rels")) {
            let Some((dir, file)) = part.rsplit_once("/_rels/") else {
                continue;
            };
            let owner = format!("{dir}/{}", file.trim_end_matches(".rels"));
            let raw = self.pkg.xml(part)?;
            let doc = Document::parse(&raw)?;
            for node in doc
                .root_element()
                .children()
                .filter(|&n| tag(n, "Relationship") && attr(n, "TargetMode") != Some("External"))
            {
                let Some(link) = attr(node, "Target") else {
                    continue;
                };
                let target = relative(&owner, link);
                if owner == path {
                    ensure!(
                        !attr(node, "Type")
                            .is_some_and(|t| t.ends_with("/pivotTable") || t.ends_with("/table")),
                        "工作表含结构化表格或数据透视表，请先移除其关联"
                    );
                }
                *incoming.entry(target.clone()).or_default() += 1;
                children.entry(owner.clone()).or_default().push(target);
            }
        }
        ensure!(
            incoming.get(path) == Some(&1),
            "此工作表仍关联其他对象，请先移除关联"
        );
        let mut pending = vec![path.to_owned()];
        while let Some(part) = pending.pop() {
            ensure!(
                part.starts_with("xl/")
                    && part != PART
                    && part != STYLE
                    && part != "xl/sharedStrings.xml",
                "文档中存在无法安全移除的共享资源"
            );
            self.changes.insert(part.clone(), Vec::new());
            self.changes.insert(rel_path(&part), Vec::new());
            for next in children.remove(&part).into_iter().flatten() {
                if let Some(count) = incoming.get_mut(&next) {
                    *count -= 1;
                    if *count == 0 {
                        pending.push(next)
                    }
                }
            }
        }
        self.drop_rel(Some(id))
    }
    fn drop_rel(&mut self, id: Option<&str>) -> Result<()> {
        let d = Document::parse(&self.rels)?;
        let mut edits = vec![];
        for node in d
            .root_element()
            .children()
            .filter(|&n| tag(n, "Relationship"))
        {
            if attr(node, "Type").is_some_and(|t| t.ends_with("/calcChain")) {
                if let Some(path) = attr(node, "Target") {
                    let part = relative(PART, path);
                    ensure!(part == "xl/calcChain.xml", "工作簿的计算链位置异常");
                    self.changes.insert(part, vec![]);
                }
                edits.push((node.range(), String::new()))
            } else if id.is_some() && attr(node, "Id") == id {
                edits.push((node.range(), String::new()))
            }
        }
        self.rels = patch(&self.rels, edits)?;
        Ok(())
    }
    pub fn finish(
        mut self,
        streams: &mut Streams<'a>,
        copy: Option<References<'a>>,
        stop: &'a AtomicBool,
    ) -> Result<Changes> {
        if let Some(copy) = copy {
            self.drop_rel(None)?;
            let pkg = self.pkg;
            for (old, new) in self.copies {
                let is_sheet = old.contains("/worksheets/");
                streams.insert(
                    new,
                    Box::new(move |w| {
                        if is_sheet || old.contains("/charts/") && old.ends_with(".xml") {
                            Transform {
                                refs: Some(copy),
                                deselect: false,
                                duplicate: is_sheet,
                            }
                            .write(pkg, &old, w, stop)
                        } else {
                            std::io::copy(&mut pkg.archive().by_name(&old)?, w)?;
                            Ok(())
                        }
                    }),
                );
            }
        }
        let d = Document::parse(&self.types)?;
        let removals = d
            .root_element()
            .children()
            .filter(|&n| {
                attr(n, "PartName").is_some_and(|name| {
                    self.changes
                        .get(name.trim_start_matches('/'))
                        .is_some_and(Vec::is_empty)
                })
            })
            .map(|n| (n.range(), String::new()))
            .collect();
        self.changes
            .insert(TYPES.to_owned(), patch(&self.types, removals)?.into_bytes());
        self.changes.insert(rel_path(PART), self.rels.into_bytes());
        Ok(self.changes)
    }
}
