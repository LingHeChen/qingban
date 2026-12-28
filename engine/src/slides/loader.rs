//! Load the actual slide -> layout -> master -> theme relationship chain.
//! A document may use arbitrary part names or several unrelated themes.
use super::{
    drawing::{Canvas, Layer},
    theme::{Theme, flag},
    *,
};
use std::collections::HashSet;
mod legacy;

struct Part {
    path: String,
    xml: String,
    rels: Relations,
    web: Relations,
    by_type: HashMap<String, String>,
}
impl Part {
    fn read(pkg: &Package, path: &str) -> Result<Self> {
        let mut rels = Relations::new();
        let mut web = Relations::new();
        let mut by_type = HashMap::new();
        if let Ok(text) = pkg.xml(&rel_path(path)) {
            let doc = Document::parse(&text).context("幻灯片关系表损坏")?;
            for r in doc.root_element().children().filter(Node::is_element) {
                if attr(r, "TargetMode").is_some_and(|s| s.eq_ignore_ascii_case("external")) {
                    if attr(r, "Type").is_some_and(|s| s.ends_with("/hyperlink"))
                        && let (Some(id), Some(target)) = (attr(r, "Id"), attr(r, "Target"))
                        && links::safe_web(target)
                    {
                        web.insert(id.to_string(), target.to_string());
                    }
                    continue;
                }
                if let (Some(id), Some(target)) = (attr(r, "Id"), attr(r, "Target")) {
                    let path = relative(path, target);
                    if let Some(typ) = attr(r, "Type").and_then(|s| s.rsplit('/').next()) {
                        by_type
                            .entry(typ.to_string())
                            .or_insert_with(|| path.clone());
                    }
                    rels.insert(id.to_string(), path);
                }
            }
        }
        Ok(Self {
            path: path.to_string(),
            xml: pkg.xml(path)?,
            rels,
            web,
            by_type,
        })
    }
    fn layer<'a>(&'a self, d: &'a Document<'a>) -> Layer<'a> {
        Layer {
            path: &self.path,
            root: d.root_element(),
            links: &self.rels,
            web: Some(&self.web),
        }
    }
}
struct Reader<'a> {
    pkg: &'a Package,
    cache: HashMap<String, Arc<Part>>,
    table_styles: Option<String>,
    pictures: HashMap<String, Option<Picture>>,
    remaining: usize,
    size: [f32; 2],
}
impl Reader<'_> {
    fn part(&mut self, owner: Option<&Part>, typ: &str) -> Result<Option<Arc<Part>>> {
        let Some(p) = owner.and_then(|o| o.by_type.get(typ)) else {
            return Ok(None);
        };
        if let Some(cached) = self.cache.get(p) {
            return Ok(Some(cached.clone()));
        }
        let part =
            Arc::new(Part::read(self.pkg, p).with_context(|| format!("读取演示资源失败 {p}"))?);
        self.cache.insert(p.clone(), part.clone());
        Ok(Some(part))
    }
    fn page(
        &mut self,
        slide: Part,
        source: Option<(Node, &str)>,
        root: Node,
        index: usize,
    ) -> Result<Slide> {
        let page_doc = Document::parse(&slide.xml)?;
        let page = slide.layer(&page_doc);
        let layout = self.part(Some(&slide), "slideLayout")?;
        let master = self.part(layout.as_deref(), "slideMaster")?;
        let theme = self.part(master.as_deref(), "theme")?;
        let layout_doc = layout
            .as_ref()
            .map(|p| Document::parse(&p.xml))
            .transpose()?;
        let master_doc = master
            .as_ref()
            .map(|p| Document::parse(&p.xml))
            .transpose()?;
        let theme_doc = theme
            .as_ref()
            .map(|p| Document::parse(&p.xml))
            .transpose()?;
        let layout = layout
            .as_ref()
            .zip(layout_doc.as_ref())
            .map(|(p, d)| p.layer(d));
        let master = master
            .as_ref()
            .zip(master_doc.as_ref())
            .map(|(p, d)| p.layer(d));
        let theme = theme
            .as_ref()
            .zip(theme_doc.as_ref())
            .map(|(p, d)| p.layer(d));
        let sources = [master, layout, Some(page)]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        let mapped = sources.iter().map(|p| p.root).collect::<Vec<_>>();
        let palette = Theme::new(theme.map(|t| t.root), &mapped);
        let (notes, notes_read_only) = read_notes(self.pkg, &slide);
        let mut scene = Scene {
            master: master.map(|p| p.path.to_owned()),
            layout: layout.map(|p| p.path.to_owned()),
            theme: theme.map(|p| p.path.to_owned()),
            hidden: flag(page.root, "show") == Some(false),
            notes,
            notes_read_only,
            transition: timing::transition(&mapped),
            ..Default::default()
        };
        let mut canvas = Canvas {
            pkg: self.pkg,
            sources: &sources,
            theme_part: theme,
            table_styles: self.table_styles.as_deref(),
            text: text::TextSource {
                theme: &palette,
                master: master.map(|p| p.root),
                presentation: Some(root),
                index,
            },
            pictures: &mut self.pictures,
            remaining: &mut self.remaining,
            unsupported: &mut scene.unsupported,
            size: self.size,
        };
        scene.backdrop = canvas.background();
        let background = scene
            .backdrop
            .as_ref()
            .and_then(|s| s.fill)
            .unwrap_or(0xffffff);
        // A layout may suppress the master's artwork while providing its own.
        // A page can in turn suppress both. Dimensions and styles still inherit.
        let show_layout = flag(page.root, "showMasterSp") != Some(false);
        let show_master = layout.is_none_or(|l| flag(l.root, "showMasterSp") != Some(false));
        let mut shapes = Vec::new();
        let mut ordinal = 0;
        // Lifting a group targeted by an outside connector or an opaque
        // animation would leave a dangling reference.
        let protected = page
            .root
            .descendants()
            .filter(Node::is_element)
            .filter_map(|n| {
                if tag(n, "stCxn") || tag(n, "endCxn") {
                    attr(n, "id")
                } else {
                    attr(n, "spid")
                }
            })
            .filter_map(|id| id.parse::<u32>().ok())
            .collect();
        for src in &sources {
            let is_page = tag(src.root, "sld");
            if !is_page && tag(src.root, "sldMaster") && !show_master {
                continue;
            }
            let Some(tree) = child(src.root, "cSld").and_then(|n| child(n, "spTree")) else {
                ensure!(!is_page, "缺少幻灯片画布");
                continue;
            };
            for n in drawing_nodes(tree) {
                // Placeholder examples in masters/layouts are formatting data, not visible labels.
                if !is_page && !drawing::is_template_artwork(n) {
                    continue;
                }
                let mut shape = canvas.object(*src, n, 0)?;
                if is_page {
                    shape.index_source(&mut ordinal, &protected);
                    shapes.push(shape);
                } else if !shape.design.hidden {
                    scene.underlay.push(shape)
                }
            }
        }
        if !show_layout {
            scene.suppressed_underlay = Some(std::mem::take(&mut scene.underlay));
        }
        if let Some(controls) = child(page.root, "cSld").and_then(|n| child(n, "controls")) {
            scene.posters = self.previews(&slide, controls);
            scene.unsupported.push("旧式控件（仅支持静态预览）".into());
        }
        scene.animation = timing::animation(page.root, &palette, &mut scene.unsupported);
        let mut ids = HashSet::new();
        scene.animation.retain_targets(&shapes, &mut ids);
        let scene = Arc::new(scene);
        let Some((id, rel)) = source else {
            return Ok(Slide {
                template: Some(scene.clone()),
                scene,
                background,
                ..Slide::blank()
            });
        };
        let (can_append, can_auto, builds) = program::recognize(page.root, &scene.animation);
        let builds = Arc::new(builds);
        let max_id = page
            .root
            .descendants()
            .filter(|n| tag(*n, "cNvPr"))
            .filter_map(|n| attr(n, "id")?.parse().ok())
            .max()
            .unwrap_or(1);
        let original = Arc::new(Source {
            scene: scene.clone(),
            builds: builds.clone(),
            can_append,
            can_auto,
            max_id,
            path: slide.path.clone(),
            id: id.attribute("id").context("无效的页码")?.into(),
            rel: rel.into(),
            shapes: shapes.clone(),
            background,
        });
        Ok(Slide {
            identity: links::identity(),
            original: Some(original),
            template: None,
            copy: false,
            background_edit: background::Edit::Original,
            background,
            shapes,
            scene,
            builds,
        })
    }
}
fn read_notes(pkg: &Package, p: &Part) -> (String, bool) {
    let Some(path) = p.by_type.get("notesSlide") else {
        return Default::default();
    };
    pkg.xml(path)
        .ok()
        .and_then(|xml| handout::read(&xml))
        .unwrap_or_else(|| (String::new(), true))
}
impl Deck {
    /// Resolve the current layout again against an empty slide, so slide-only
    /// backgrounds, color overrides, notes and timing never leak to a new page.
    pub fn blank_after(&self, index: usize) -> Result<Slide> {
        let current = self.slides.get(index).context("页面不存在")?;
        let xml = self.pkg.xml(PART)?;
        let doc = Document::parse(&xml)?;
        let mut page = Part {
            path: String::new(),
            xml: BLANK.to_string(),
            rels: Relations::new(),
            web: Relations::new(),
            by_type: HashMap::new(),
        };
        if let Some(path) = &current.scene.layout {
            page.by_type.insert("slideLayout".into(), path.clone());
        }
        let mut reader = Reader {
            pkg: &self.pkg,
            table_styles: None,
            cache: HashMap::new(),
            pictures: HashMap::new(),
            remaining: 200_000,
            size: [self.width, self.height],
        };
        let mut blank = reader.page(
            page,
            None,
            doc.root_element(),
            self.first_number + index + 1,
        )?;
        blank.inherit_footer(current, self.first_number + index + 1);
        Ok(blank)
    }
    pub fn read(pkg: Package) -> Result<Self> {
        let pres = Part::read(&pkg, PART)?;
        let doc = Document::parse(&pres.xml)?;
        let root = doc.root_element();
        let size = child(root, "sldSz");
        let width = size
            .and_then(|n| points(n, "cx"))
            .unwrap_or(960.)
            .clamp(60., 6000.);
        let height = size
            .and_then(|n| points(n, "cy"))
            .unwrap_or(540.)
            .clamp(60., 6000.);
        let mut reader = Reader {
            pkg: &pkg,
            table_styles: pkg
                .xml(
                    pres.by_type
                        .get("tableStyles")
                        .map_or("ppt/tableStyles.xml", String::as_str),
                )
                .ok(),
            cache: HashMap::new(),
            pictures: HashMap::new(),
            size: [width, height],
            remaining: 200_000,
        };
        let mut slides = vec![];
        let first = attr(root, "firstSlideNum")
            .and_then(|n| n.parse::<u16>().ok())
            .unwrap_or(1) as usize;
        for id in child(root, "sldIdLst")
            .context("没有幻灯片目录")?
            .children()
            .filter(|n| tag(*n, "sldId"))
        {
            let rel = rid(id).context("缺少幻灯片关联")?;
            let path = pres.rels.get(rel).context("缺失幻灯片")?;
            ensure!(slides.len() < 10000, "幻灯片页数超出限制");
            let slide = reader
                .page(
                    Part::read(&pkg, path)?,
                    Some((id, rel)),
                    root,
                    first + slides.len(),
                )
                .with_context(|| format!("无法读取第 {} 页", slides.len() + 1))?;
            slides.push(slide);
        }
        ensure!(!slides.is_empty(), "演示文稿没有页面");
        // A foreground picture reused as a background already has a part in
        // this package. Synthetic tiles and recolored previews must never
        // point back to the raw source bitmap.
        let picture_parts = reader
            .pictures
            .into_iter()
            .filter_map(|(path, pic)| {
                let name = path.strip_prefix("ppt/media/")?;
                let id = pic?.cache_id();
                name.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
                    .then(|| (id, format!("media/{name}")))
            })
            .collect();
        Ok(Self {
            pkg,
            picture_parts: Arc::new(picture_parts),
            first_number: first,
            shows: Arc::new(custom::Shows::read(root, &slides)),
            sections: Arc::new(sections::Sections::read(root, &slides)),
            slides,
            width,
            height,
        })
    }
}
