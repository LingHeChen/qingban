//! Some older files put a preview outside spTree. Read only the declarative
//! VML layout and the associated package image, never the control itself.
use super::*;

fn length(value: &str) -> Option<f32> {
    let value = value.trim();
    let units = [
        ("pt", 1.),
        ("px", 0.75),
        ("in", 72.),
        ("cm", 72. / 2.54),
        ("mm", 72. / 25.4),
    ];
    let (s, mul) = units
        .iter()
        .find_map(|(u, m)| value.strip_suffix(u).map(|s| (s, *m)))
        .unwrap_or((value, 1.));
    let n = s.trim().parse::<f32>().ok()? * mul;
    (n.is_finite() && n.abs() < 1_000_000.).then_some(n)
}
fn bounds(style: &str) -> Option<[f32; 4]> {
    let mut rect = [0.; 4];
    for item in style.split(';') {
        let Some((k, v)) = item.split_once(':') else {
            continue;
        };
        match k.trim() {
            "left" | "margin-left" => rect[0] = length(v)?,
            "top" | "margin-top" => rect[1] = length(v)?,
            "width" => rect[2] = length(v)?,
            "height" => rect[3] = length(v)?,
            "visibility" if v.trim() == "hidden" => return None,
            _ => {}
        }
    }
    (rect[2] > 0. && rect[3] > 0.).then_some(rect)
}

impl Reader<'_> {
    pub(super) fn previews(&mut self, page: &Part, controls: Node) -> Vec<Shape> {
        let Some(path) = page.by_type.get("vmlDrawing") else {
            return vec![];
        };
        let Ok(vml) = Part::read(self.pkg, path) else {
            return vec![];
        };
        if vml.xml.len() > 4 * 1024 * 1024 {
            return vec![];
        }
        // Legacy downlevel-revealed conditional markers aren't XML tags.
        let xml = vml
            .xml
            .replace("<![if gte mso 9]>", "")
            .replace("<![endif]>", "");
        let Ok(doc) = Document::parse(&xml) else {
            return vec![];
        };
        let mut ids: HashSet<_> = controls
            .children()
            .filter(|n| tag(*n, "control"))
            .filter_map(|n| attr(n, "spid")?.parse::<u32>().ok())
            .take(256)
            .collect();
        let mut result = Vec::new();
        for shape in doc.descendants().filter(|n| tag(*n, "shape")) {
            if self.remaining == 0 || ids.is_empty() {
                break;
            }
            let Some(id) = attr(shape, "spid")
                .or_else(|| attr(shape, "id"))
                .and_then(|s| s.trim_start_matches("_x0000_s").parse::<u32>().ok())
            else {
                continue;
            };
            if !ids.remove(&id) {
                continue;
            }
            let Some([x, y, w, h]) = attr(shape, "style").and_then(bounds) else {
                continue;
            };
            let Some(part) = child(shape, "imagedata")
                .and_then(|im| attr(im, "relid").or_else(|| rid(im)))
                .and_then(|rel| vml.rels.get(rel))
            else {
                continue;
            };
            let Some(pic) = self.pictures.entry(part.clone()).or_insert_with(|| {
                let data = self.pkg.get(part).ok()?;
                if !matches!(
                    image::guess_format(&data).ok()?,
                    image::ImageFormat::Png | image::ImageFormat::Jpeg
                ) {
                    return None;
                }
                Picture::from_bytes(data).ok()
            }) else {
                continue;
            };
            let mut preview = Shape::textbox(x, y, w, h, "");
            preview.editable = false;
            preview.image = Some(pic.clone());
            preview.design = Arc::new(Design {
                locked: true,
                ..Default::default()
            });
            self.remaining -= 1;
            result.push(preview);
        }
        result
    }
}
