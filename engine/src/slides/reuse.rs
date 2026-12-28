//! Reuse slides without rasterising them. Import only the selected pages and
//! their native part graph. Work on a new package and validate the result
//! before handing it to the editor as a single undoable change.
use super::*;
use std::collections::{HashSet, VecDeque};

const NS: &str = r#"xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;

/// The preview and the imported parts always come from the same snapshot.
pub struct ReuseSource(Deck);

impl ReuseSource {
    pub fn read(bytes: Vec<u8>) -> Result<Self> {
        Ok(Self(Deck::read(Package::new(bytes)?)?))
    }

    pub fn preview(&self) -> &Deck {
        &self.0
    }
}

struct Graph<'a> {
    source: &'a Package,
    names: HashSet<&'a str>,
    reserved: HashSet<String>,
    kinds: HashMap<String, String>,
    defaults: HashMap<String, String>,
    paths: HashMap<String, String>,
    queue: VecDeque<(String, String, String)>,
    masters: Vec<String>,
    existing_notes: Option<String>,
    notes: Option<String>,
    serial: u32,
    next_layout: u32,
    extra_types: String,
}

impl<'a> Graph<'a> {
    fn new(
        source: &'a Package,
        dest: &Package,
        next_layout: u32,
        notes: Option<String>,
    ) -> Result<Self> {
        let mut kinds = HashMap::new();
        let mut defaults = HashMap::new();
        let xml = source.xml(TYPES)?;
        let doc = Document::parse(&xml)?;
        for n in doc.root_element().children().filter(Node::is_element) {
            let Some(t) = attr(n, "ContentType") else {
                continue;
            };
            if let Some(p) = attr(n, "PartName") {
                kinds.insert(p.trim_start_matches('/').to_string(), t.to_string());
            } else if let Some(ext) = attr(n, "Extension") {
                defaults.insert(ext.to_ascii_lowercase(), t.to_string());
            }
        }
        Ok(Self {
            source,
            names: source.part_names().collect(),
            reserved: dest.part_names().map(str::to_ascii_lowercase).collect(),
            kinds,
            defaults,
            paths: Default::default(),
            queue: Default::default(),
            masters: vec![],
            existing_notes: notes,
            notes: None,
            serial: 0,
            next_layout,
            extra_types: String::new(),
        })
    }

    fn register(&mut self, source_path: &str, kind: &str) -> Result<String> {
        if let Some(mapped) = self.paths.get(source_path) {
            return Ok(mapped.clone());
        }
        if kind == "notesMaster"
            && let Some(existing) = &self.existing_notes
        {
            return Ok(existing.clone());
        }
        ensure!(
            self.names.contains(source_path),
            "缺少来源资源 {source_path}"
        );
        let folder = match kind {
            "slide" => "slides",
            "slideLayout" => "slideLayouts",
            "slideMaster" => "slideMasters",
            "notesSlide" => "notesSlides",
            "notesMaster" => "notesMasters",
            "theme" | "themeOverride" => "theme",
            "image" | "audio" | "video" | "media" => "media",
            "chart" | "chartEx" | "chartStyle" | "chartColorStyle" => "charts",
            "chartUserShapes" => "drawings",
            "diagramData" | "diagramLayout" | "diagramDrawing" | "diagramColors"
            | "diagramQuickStyle" => "diagrams",
            "package" => "embeddings",
            _ => bail!("选中页包含暂不支持复用的资源（{kind}），请换一页试试"),
        };
        let ext = source_path
            .rsplit_once('.')
            .map(|(_, s)| s.to_ascii_lowercase())
            .context("资源没有扩展名")?;
        ensure!(
            !ext.is_empty() && ext.len() <= 12 && ext.bytes().all(|v| v.is_ascii_alphanumeric()),
            "资源类型不受支持"
        );
        let ty = self
            .kinds
            .get(source_path)
            .or_else(|| self.defaults.get(&ext))
            .context("缺少资源的内容类型")?;
        if kind == "package" {
            ensure!(
                ext == "xlsx"
                    && ty == "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                "仅支持复用普通 Excel 内嵌工作簿"
            );
        } else if folder != "media" {
            ensure!(
                ext == "xml" && ty.ends_with("xml"),
                "此资源不是普通 Office XML 格式"
            );
        } else {
            ensure!(
                ty.starts_with("image/") || ty.starts_with("audio/") || ty.starts_with("video/"),
                "不支持的媒体资源类型"
            );
        }
        let name = loop {
            self.serial += 1;
            let p = format!("ppt/{folder}/{kind}QB{}.{ext}", self.serial);
            if self.reserved.insert(p.to_ascii_lowercase())
                && self.reserved.insert(rel_path(&p).to_ascii_lowercase())
            {
                break p;
            }
        };
        if kind == "slideMaster" {
            self.masters.push(name.clone());
        } else if kind == "notesMaster" {
            ensure!(self.notes.is_none(), "暂不能合并多个备注母版");
            self.notes = Some(name.clone());
        }
        self.extra_types.push_str(&format!(
            r#"<Override PartName="/{name}" ContentType="{}"/>"#,
            esc(ty)
        ));
        self.queue
            .push_back((source_path.to_owned(), name.clone(), kind.to_owned()));
        self.paths.insert(source_path.to_owned(), name.clone());
        Ok(name)
    }

    fn part_id(&mut self) -> Result<u32> {
        self.next_layout = self
            .next_layout
            .checked_add(1)
            .context("母版或版式编号已满")?;
        Ok(self.next_layout)
    }

    fn copy_parts(&mut self, changes: &mut Changes) -> Result<()> {
        let mut copied = 0usize;
        while let Some((old, new, kind)) = self.queue.pop_front() {
            let mut data = self.source.get(&old)?;
            ensure!(!data.is_empty(), "来源资源为空 {old}");
            copied = copied.saturating_add(data.len());
            ensure!(copied <= 256 * 1024 * 1024, "复用资源过大，请分批插入");
            if kind == "slideMaster" {
                // Slide master and layout numeric IDs share one namespace.
                let xml = std::str::from_utf8(&data)?;
                let doc = Document::parse(xml)?;
                let mut edits = vec![];
                for n in doc.descendants().filter(|n| tag(*n, "sldLayoutId")) {
                    let id = n.attribute_node("id").context("缺少版式编号")?;
                    edits.push((id.range_value(), self.part_id()?.to_string()));
                }
                data = patch(xml, edits)?.into_bytes();
            }
            changes.insert(new.clone(), data);
            let rels = rel_path(&old);
            if !self.names.contains(rels.as_str()) {
                continue;
            }
            let xml = self.source.xml(&rels)?;
            let doc = Document::parse(&xml)?;
            let mut edits = vec![];
            for rel in doc.root_element().children().filter(Node::is_element) {
                let t = attr(rel, "Type")
                    .and_then(|s| s.rsplit('/').next())
                    .context("缺少资源类型")?;
                let target = rel.attribute_node("Target").context("缺少资源地址")?;
                if attr(rel, "TargetMode").is_some_and(|s| s.eq_ignore_ascii_case("External")) {
                    // Keep web links as metadata. Never open or fetch any target.
                    ensure!(
                        t == "hyperlink"
                            && ["https://", "http://", "mailto:"]
                                .iter()
                                .any(|prefix| target
                                    .value()
                                    .to_ascii_lowercase()
                                    .starts_with(prefix)),
                        "所选页面含外部链接资源，请先在源文件中嵌入"
                    );
                    continue;
                }
                let src = relative(&old, target.value());
                ensure!(
                    t != "slide" || self.paths.contains_key(&src),
                    "页面跳转指向未勾选的幻灯片，请一并选中目标页"
                );
                let dest = self.register(&src, t)?;
                edits.push((target.range_value(), format!("/{}", esc(&dest))));
            }
            changes.insert(rel_path(&new), patch(&xml, edits)?.into_bytes());
        }
        Ok(())
    }
}

fn insert_list(
    root: Node,
    name: &str,
    values: &str,
    edits: &mut Vec<(Range<usize>, String)>,
) -> Result<()> {
    if values.is_empty() {
        return Ok(());
    }
    if let Some(list) = child(root, name) {
        edits.push((
            list.range(),
            wrap(list, &format!("{}{values}", contents(list))),
        ));
    } else {
        let at = root
            .children()
            .find(|n| n.is_element() && (name == "sldMasterIdLst" || !tag(*n, "sldMasterIdLst")))
            .context("缺少演示文稿目录")?
            .range()
            .start;
        edits.push((at..at, format!("<p:{name} {NS}>{values}</p:{name}>")));
    }
    Ok(())
}

impl Deck {
    pub fn reuse_pages(
        &self,
        after: usize,
        source: &ReuseSource,
        indices: &[usize],
    ) -> Result<Self> {
        let donor = source.preview();
        self.check_sections()?;
        ensure!(
            after < self.slides.len() && !indices.is_empty(),
            "请先选择幻灯片"
        );
        ensure!(
            self.slides.len() + indices.len() <= 10000,
            "幻灯片页数超出限制"
        );
        ensure!(
            (self.width - donor.width).abs() < 0.01 && (self.height - donor.height).abs() < 0.01,
            "两份演示文稿尺寸不同，暂时只能复用相同页面尺寸的幻灯片"
        );
        ensure!(
            indices.windows(2).all(|w| w[0] < w[1]),
            "请选择不重复且按顺序排列的页面"
        );

        // Serialize pending edits first so the new graph never points into an
        // older undo state. Nothing is written to either file on disk.
        let pkg = Package::new(self.bytes()?)?;
        let xml = pkg.xml(PART)?;
        let doc = Document::parse(&xml)?;
        let root = doc.root_element();
        let list = child(root, "sldIdLst").context("没有幻灯片目录")?;
        let at = list
            .children()
            .filter(|n| tag(*n, "sldId"))
            .nth(after)
            .context("页面不存在")?
            .range()
            .end;
        let mut id = list
            .children()
            .filter_map(|n| n.attribute("id")?.parse::<u32>().ok())
            .max()
            .unwrap_or(255)
            .max(255);
        let mut master_id = root
            .descendants()
            .filter(|n| tag(*n, "sldMasterId"))
            .filter_map(|n| n.attribute("id")?.parse::<u32>().ok())
            .max()
            .unwrap_or(0)
            .max(0x8000_0000);
        let mut rels = pkg.xml(&rel_path(PART))?;
        let refs = Document::parse(&rels)?;
        let mut notes = None;
        let mut rel_ids = HashSet::new();
        for link in refs.root_element().children().filter(Node::is_element) {
            if let Some(id) = attr(link, "Id") {
                rel_ids.insert(id.to_owned());
            }
            let Some(path) = attr(link, "Target").map(|t| relative(PART, t)) else {
                continue;
            };
            match attr(link, "Type").and_then(|v| v.rsplit('/').next()) {
                Some("notesMaster") => notes = Some(path),
                Some("slideMaster") => {
                    let master = pkg.xml(&path)?;
                    let m = Document::parse(&master)?;
                    for i in m.descendants().filter(|n| tag(*n, "sldLayoutId")) {
                        if let Some(x) = i.attribute("id").and_then(|x| x.parse().ok()) {
                            master_id = master_id.max(x);
                        }
                    }
                }
                _ => {}
            }
        }
        let mut graph = Graph::new(&donor.pkg, &pkg, master_id, notes)?;
        let mut serial = 0;
        let mut add = |kind: &str, path: &str| -> Result<String> {
            loop {
                serial += 1;
                let r = format!("rIdQBReuse{serial}");
                if rel_ids.insert(r.clone()) {
                    add_rel(&mut rels, &r, kind, &format!("/{path}"))?;
                    return Ok(r);
                }
            }
        };
        let mut pages = String::new();
        let mut inserted_ids = Vec::with_capacity(indices.len());
        for &i in indices {
            let original = donor
                .slides
                .get(i)
                .and_then(|s| s.original.as_ref())
                .context("来源页不存在")?;
            let path = graph.register(&original.path, "slide")?;
            let rel = add("slide", &path)?;
            id = id
                .checked_add(1)
                .filter(|&n| n < 0x8000_0000)
                .context("幻灯片编号已满")?;
            pages.push_str(&format!(r#"<p:sldId {NS} id="{id}" r:id="{rel}"/>"#));
            inserted_ids.push(id.to_string());
        }
        let mut changes = Changes::new();
        graph.copy_parts(&mut changes)?;
        let mut edits = vec![(at..at, pages)];
        if let Some(section) = self.section_at(after) {
            let mut sections = (*self.sections).clone();
            sections.inserted(section, indices.len());
            let mut ids = list
                .children()
                .filter(|n| tag(*n, "sldId"))
                .filter_map(|n| n.attribute("id").map(str::to_string))
                .collect::<Vec<_>>();
            ensure!(ids.len() == self.slides.len(), "幻灯片目录缺少页面编号");
            ids.splice(after + 1..after + 1, inserted_ids);
            if let Some(edit) = sections.edit(root, &ids, true)? {
                edits.push(edit);
            }
        }
        let mut masters = String::new();
        for path in std::mem::take(&mut graph.masters) {
            let rel = add("slideMaster", &path)?;
            let n = graph.part_id()?;
            masters.push_str(&format!(r#"<p:sldMasterId {NS} id="{n}" r:id="{rel}"/>"#));
        }
        insert_list(root, "sldMasterIdLst", &masters, &mut edits)?;
        if let Some(path) = &graph.notes {
            let rel = add("notesMaster", path)?;
            insert_list(
                root,
                "notesMasterIdLst",
                &format!(r#"<p:notesMasterId {NS} r:id="{rel}"/>"#),
                &mut edits,
            )?;
        }
        changes.insert(PART.into(), patch(&xml, edits)?.into_bytes());
        changes.insert(rel_path(PART), rels.into_bytes());
        changes.insert(
            TYPES.into(),
            append_xml(&pkg.xml(TYPES)?, &graph.extra_types)?.into_bytes(),
        );
        let mut result = Self::read(Package::new(pkg.save(changes)?)?)?;
        ensure!(
            result.slides.len() == self.slides.len() + indices.len(),
            "复用后的页数不符"
        );
        result.refresh_numbers(after + 1..result.slides.len());
        Ok(result)
    }
}
