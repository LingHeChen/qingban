//! Picture fills are owned by a chart part and may have different rIds
//! than the containing drawing. Only follow internal image relationships.
use super::*;
use crate::office::drawingml::{Image, Store};

#[derive(Clone, Debug, PartialEq)]
pub(super) struct PictureFill {
    image: Image,
    path: String,
    id: String,
    alpha: Option<f32>,
    crop: [f32; 4],
    tile: Option<String>,
}

impl PictureFill {
    pub fn read(n: Node, owner: Option<(&Package, &str)>) -> Option<Self> {
        let (pkg, part) = owner?;
        let fill = child(child(n, "spPr")?, "blipFill")?;
        let blip = child(fill, "blip")?;
        let id = attr(blip, "embed")?.to_owned();
        let path = pkg.rels(part).ok()?.remove(&id)?;
        let image = Image(Picture::from_bytes(pkg.get(&path).ok()?).ok()?);
        let alpha = child(blip, "alphaModFix")
            .and_then(|n| theme::fraction(n, "amt"))
            .map(|v| v.clamp(0., 1.));
        let crop = graphics::image_crop(fill);
        let tile = child(fill, "tile").map(|t| {
            ["tx", "ty", "sx", "sy", "flip", "algn"]
                .iter()
                .filter_map(|k| Some(format!(r#" {k}="{}""#, esc(attr(t, k)?))))
                .collect()
        });
        Some(Self {
            image,
            path,
            id,
            alpha,
            crop,
            tile,
        })
    }
    pub fn apply(&self, shape: &mut Shape) {
        let d = Arc::make_mut(&mut shape.design);
        d.crop = self.crop;
        d.image_alpha = self.alpha;
        let pic = &self.image.0;
        if let Some(attributes) = &self.tile {
            let xml = format!("<tile{attributes}/>");
            // The renderer bakes one tile surface when the object is created,
            // never once per frame. Cap the work even for very large anchors.
            if let Ok(doc) = Document::parse(&xml)
                && let Some(tiled) =
                    graphics::tile(pic, d, [shape.w, shape.h], doc.root_element(), &mut 16416)
            {
                shape.image = Some(tiled);
                d.image_alpha = None;
                return;
            }
        }
        shape.image = Some(pic.clone());
    }
    pub fn xml(&self) -> String {
        let alpha = self
            .alpha
            .map(|a| format!(r#"<a:alphaModFix amt="{}"/>"#, (a * 100000.).round() as i32))
            .unwrap_or_default();
        let [l, t, r, b] = self.crop.map(|v| (v * 100000.).round() as i32);
        let mode = self
            .tile
            .as_ref()
            .map(|v| format!("<a:tile{v}/>"))
            .unwrap_or_else(|| "<a:stretch><a:fillRect/></a:stretch>".into());
        format!(
            r#"<a:blipFill><a:blip r:embed="{}">{alpha}</a:blip><a:srcRect l="{l}" t="{t}" r="{r}" b="{b}"/>{mode}</a:blipFill>"#,
            esc(&self.id)
        )
    }
    pub fn store(&self, store: &mut Store, name: &str, refs: &mut String) -> Result<()> {
        let doc = Document::parse(refs)?;
        if doc
            .root_element()
            .children()
            .any(|n| attr(n, "Id") == Some(self.id.as_str()))
        {
            return Ok(());
        }
        let target = if store.pkg.archive().index_for_name(&self.path).is_some() {
            self.path.clone()
        } else {
            store.image("media/chart", &self.image.0)?
        };
        add_rel(refs, &self.id, "image", &drawingml::target(name, &target))
    }
}
