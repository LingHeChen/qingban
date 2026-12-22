//! Shared package writer for DrawingML parts. Targets are relative to their
//! actual owner (document, worksheet drawing, slide or related header).
use super::*;
pub(super) mod presets;

#[derive(Clone)]
pub(super) struct Image(pub crate::Picture);
impl PartialEq for Image {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0.bytes, &other.0.bytes) || self.0.bytes == other.0.bytes
    }
}
impl Eq for Image {}
impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Image({} bytes)", self.0.bytes.len())
    }
}

pub(super) fn target(owner: &str, part: &str) -> String {
    let mut from = owner.split('/').collect::<Vec<_>>();
    from.pop();
    let to = part.split('/').collect::<Vec<_>>();
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    "../".repeat(from.len() - common) + &to[common..].join("/")
}

pub(super) struct Store<'a> {
    pub owner: &'a str,
    pub pkg: &'a Package,
    pub refs: &'a mut String,
    pub types: &'a mut String,
    pub changes: &'a mut Changes,
    pub owners: &'a HashMap<String, usize>,
}
impl Store<'_> {
    pub fn root(&self) -> &str {
        self.owner.split('/').next().unwrap_or_default()
    }
    pub fn unique(&self, path: &str) -> bool {
        self.owners.get(path) == Some(&1)
    }
    pub fn part(&mut self, stem: &str, ext: &str, ct: &str) -> Result<String> {
        let archive = self.pkg.archive();
        for i in 1..=20_000 {
            let name = format!("{}/{stem}{i}.{ext}", self.root());
            if archive.index_for_name(&name).is_none()
                && !self.changes.contains_key(&name)
                && !self.types.contains(&format!("/{name}\""))
            {
                add_type(self.types, &name, ct)?;
                return Ok(name);
            }
        }
        bail!("图形资源过多")
    }
    pub fn image(&mut self, stem: &str, pic: &crate::Picture) -> Result<String> {
        let (ext, bytes) = match image::guess_format(&pic.bytes)? {
            image::ImageFormat::Png | image::ImageFormat::Jpeg => {
                (pic.extension(), pic.bytes.to_vec())
            }
            _ => {
                let mut out = Cursor::new(Vec::new());
                image::load_from_memory(&pic.bytes)?.write_to(&mut out, image::ImageFormat::Png)?;
                ("png", out.into_inner())
            }
        };
        let path = self.part(stem, ext, &format!("image/{ext}"))?;
        self.changes.insert(path.clone(), bytes);
        Ok(path)
    }
    pub fn link(&mut self, kind: &str, part: &str) -> Result<String> {
        let mut i = 1;
        while self.refs.contains(&format!("rIdQBG{i}")) {
            i += 1;
        }
        let key = format!("rIdQBG{i}");
        let target = target(self.owner, part);
        if kind.starts_with("http") {
            *self.refs = append_xml(
                self.refs,
                &format!(
                    r#"<Relationship Id="{key}" Type="{kind}" Target="{}"/>"#,
                    esc(&target)
                ),
            )?;
        } else {
            add_rel(self.refs, &key, kind, &target)?;
        }
        Ok(key)
    }
}

/// A graphic owned by a paragraph or spreadsheet anchor, with a reusable
/// vector scene. Immutable snapshots make undo independent of the file.
#[derive(Clone)]
pub struct DrawingObject {
    scene: Arc<slides::Slide>,
    original: Option<(usize, Arc<slides::Slide>)>,
}
impl DrawingObject {
    pub fn new(graphic: slides::Graphic, [w, h]: [f32; 2]) -> Result<Self> {
        ensure!(
            !matches!(graphic, slides::Graphic::Table(_)),
            "请使用原生表格"
        );
        let shape = slides::Shape::from_graphic([0., 0., w, h], graphic)?;
        Ok(Self {
            scene: Self::wrap(shape),
            original: None,
        })
    }
    fn wrap(shape: slides::Shape) -> Arc<slides::Slide> {
        let mut page = slides::Slide::blank();
        page.shapes.push(shape);
        Arc::new(page)
    }
    pub(super) fn read(
        store: (&Package, &Relations),
        node: Node,
        theme: Option<Node>,
        size: [f32; 2],
        index: usize,
        budget: &mut usize,
    ) -> Option<Self> {
        let shape = slides::Shape::drawing_frame(store.0, store.1, node, theme, size, budget)?;
        let scene = Self::wrap(shape);
        Some(Self {
            original: Some((index, scene.clone())),
            scene,
        })
    }
    pub fn scene(&self) -> &slides::Slide {
        &self.scene
    }
    pub fn shape(&self) -> &slides::Shape {
        &self.scene.shapes[0]
    }
    pub fn graphic(&self) -> &slides::Graphic {
        self.shape().graphic().expect("native drawing")
    }
    pub fn size(&self) -> [f32; 2] {
        [self.shape().w, self.shape().h]
    }
    pub fn update(&mut self, graphic: slides::Graphic) -> Result<()> {
        let mut shape = self.shape().clone();
        shape.set_graphic(graphic)?;
        self.scene = Self::wrap(shape);
        Ok(())
    }
    pub fn resize(&mut self, [w, h]: [f32; 2]) -> Result<()> {
        ensure!(
            [w, h].iter().all(|v| (1.0..=16384.).contains(v)),
            "图形尺寸无效"
        );
        let mut shape = self.shape().clone();
        shape.w = w;
        shape.h = h;
        shape.set_graphic(self.graphic().clone())?;
        self.scene = Self::wrap(shape);
        Ok(())
    }
    pub(super) fn index(&self) -> Option<usize> {
        self.original.as_ref().map(|(i, _)| *i)
    }
    pub(super) fn changed(&self) -> bool {
        self.original
            .as_ref()
            .is_none_or(|(_, s)| !Arc::ptr_eq(s, &self.scene))
    }
    pub(super) fn save(&self, store: &mut Store) -> Result<Option<String>> {
        let before = self
            .original
            .as_ref()
            .and_then(|(_, scene)| scene.shapes[0].graphic());
        self.graphic().store_part(store, before, self.size())
    }
}
pub(super) fn owners<'a>(
    pkg: &Package,
    objects: impl Iterator<Item = &'a DrawingObject>,
) -> HashMap<String, usize> {
    let mut counts = HashMap::new();
    for obj in objects {
        obj.graphic().track(&mut counts);
    }
    for (part, n) in counts.clone() {
        if part.contains("/charts/")
            && let Ok(links) = pkg.rels(&part)
        {
            for p in links
                .values()
                .filter(|p| p.contains("/embeddings/Workbook") || p.contains("/charts/QbColors"))
            {
                *counts.entry(p.clone()).or_default() += n;
            }
        }
    }
    counts
}
