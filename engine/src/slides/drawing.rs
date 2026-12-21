use super::{
    text::TextSource,
    theme::{flag, fraction},
    *,
};

#[derive(Clone, Copy)]
pub(super) struct Layer<'a> {
    pub path: &'a str,
    pub root: Node<'a, 'a>,
    pub links: &'a Relations,
}
type Xml<'a> = Node<'a, 'a>;
pub(super) struct Canvas<'a, 's> {
    pub pkg: &'s Package,
    pub sources: &'s [Layer<'a>],
    pub theme_part: Option<Layer<'a>>,
    pub text: TextSource<'a, 's>,
    pub size: [f32; 2],
    pub pictures: &'s mut HashMap<String, Option<Picture>>,
    pub remaining: &'s mut usize,
    pub unsupported: &'s mut Vec<String>,
}
fn nv<'a>(n: Xml<'a>) -> Option<Xml<'a>> {
    n.children()
        .find(|v| v.is_element() && v.tag_name().name().starts_with("nv"))
}
pub(super) fn placeholder<'a>(n: Xml<'a>) -> Option<Xml<'a>> {
    child(child(nv(n)?, "nvPr")?, "ph")
}
fn role(kind: &str) -> &str {
    match kind {
        "ctrTitle" => "title",
        "subTitle" | "body" | "obj" | "pic" | "tbl" | "chart" | "dgm" | "media" | "clipArt" => {
            "body"
        }
        name => name,
    }
}
fn properties<'a>(n: Xml<'a>) -> Option<Xml<'a>> {
    child(n, "spPr").or_else(|| child(n, "grpSpPr"))
}
fn transform<'a>(n: Xml<'a>) -> Option<Xml<'a>> {
    child(properties(n).unwrap_or(n), "xfrm")
}
pub(super) fn is_template_artwork(n: Xml) -> bool {
    let n = content(n);
    // Converted templates can lose the ph tag while retaining an unplaced
    // slide-number field or a footer. A slide's fallback body rectangle
    // would otherwise stamp these fields on top of the actual body.
    placeholder(n).is_none()
        && (!tag(n, "sp")
            || transform(n)
                .and_then(|t| box_from(t, false, false))
                .is_some())
}
pub(super) fn fill_node<'a>(n: Xml<'a>) -> Option<Xml<'a>> {
    n.children().find(|c| {
        matches!(
            c.tag_name().name(),
            "solidFill" | "gradFill" | "noFill" | "pattFill" | "blipFill" | "grpFill"
        )
    })
}
fn id(n: Node) -> u32 {
    attr(n, "id").and_then(|s| s.parse().ok()).unwrap_or(0)
}
fn box_from(tr: Node, group: bool, nested: bool) -> Option<[f32; 4]> {
    let a = child(tr, if group { "chOff" } else { "off" })?;
    let b = child(tr, if group { "chExt" } else { "ext" })?;
    // A group may use tiny local units (e.g. 7000 units across the whole
    // slide). A 0.01pt floor there would turn a straight axis into a slope.
    let minimum = if group || nested { 1. / 12700. } else { 0.01 };
    Some([
        points(a, "x")?,
        points(a, "y")?,
        points(b, "cx")?.max(minimum),
        points(b, "cy")?.max(minimum),
    ])
}
pub(super) fn content<'a>(n: Xml<'a>) -> Xml<'a> {
    if !tag(n, "AlternateContent") {
        return n;
    }
    // Only one of Choice / Fallback may be emitted. Prefer native DrawingML
    // shapes over an embedded OLE fallback. Never execute OLE or ActiveX.
    let choices = || {
        n.children()
            .filter(Node::is_element)
            .flat_map(drawing_nodes)
    };
    choices()
        .find(|v| matches!(v.tag_name().name(), "sp" | "pic" | "grpSp" | "cxnSp"))
        .or_else(|| choices().next())
        .unwrap_or(n)
}
impl<'a> Canvas<'a, '_> {
    fn warn(&mut self, kind: &str) {
        if !self.unsupported.iter().any(|s| s == kind) && self.unsupported.len() < 32 {
            self.unsupported.push(kind.to_owned())
        }
    }
    fn spend(&mut self) -> Result<()> {
        ensure!(*self.remaining > 0, "演示文稿的对象数量超过限制");
        *self.remaining -= 1;
        Ok(())
    }
    fn ancestry(&self, source: Layer<'a>, node: Xml<'a>) -> (Vec<Xml<'a>>, String) {
        let Some(ph) = placeholder(node) else {
            return (vec![node], String::new());
        };
        let idx = attr(ph, "idx").unwrap_or("0");
        let mut kind = attr(ph, "type");
        let mut list = vec![node];
        for part in self
            .sources
            .iter()
            .rev()
            .skip_while(|l| l.path != source.path)
            .skip(1)
        {
            let Some(tree) = child(part.root, "cSld").and_then(|c| child(c, "spTree")) else {
                continue;
            };
            let level = tag(part.root, "sldMaster");
            let target = role(kind.unwrap_or("obj"));
            let mut candidates = drawing_nodes(tree).filter_map(|n| placeholder(n).map(|p| (n, p)));
            // Slide to layout uses idx. Layout to master uses role: a subtitle
            // may have the same role as a body, despite a different idx.
            let by_idx = |p: Xml| attr(p, "idx").unwrap_or("0") == idx;
            let by_kind = |p: Xml| role(attr(p, "type").unwrap_or("obj")) == target;
            let best = candidates
                .by_ref()
                .filter(|(_, p)| if level { by_kind(*p) } else { by_idx(*p) })
                .max_by_key(|(_, p)| if level { by_idx(*p) } else { by_kind(*p) });
            if let Some((base, p)) = best {
                kind = kind.or_else(|| attr(p, "type"));
                list.push(base);
            } else if !level && idx == "4294967295" {
                // Unassigned placeholder from legacy imports. A blank
                // layout supplies no title to inherit or align against.
                return (list, String::new());
            }
        }
        list.reverse();
        (list, kind.unwrap_or("obj").to_owned())
    }
    fn picture(&mut self, shape: &mut Shape, m: &mut Design, fill: Xml<'a>, ph: Option<u32>) {
        let Some(blip) = child(fill, "blip") else {
            return;
        };
        let Some(rid) = attr(blip, "embed") else {
            self.warn("外链图片");
            return;
        };
        let Some(part) = self
            .sources
            .iter()
            .copied()
            .chain(self.theme_part)
            .find(|p| p.root == fill.document().root_element())
        else {
            return;
        };
        let Some(path) = part.links.get(rid) else {
            self.warn("图片关系缺失");
            return;
        };
        if path.to_ascii_lowercase().ends_with(".wmf")
            && let Ok(data) = self.pkg.get(path)
            && let Some(group) = super::wmf::render(&data, [shape.w, shape.h], self.remaining)
        {
            m.group = Some(group);
            return;
        }
        let pic = self.pictures.entry(path.clone()).or_insert_with(|| {
            self.pkg
                .get(path)
                .ok()
                .and_then(|bytes| Picture::from_bytes(bytes).ok())
        });
        shape.image = pic.clone();
        if let Some(tones) = child(blip, "duotone")
            && let Some(pic) = &shape.image
        {
            let mut stops = tones
                .children()
                .filter(Node::is_element)
                .filter_map(|n| self.text.theme.resolve(n, ph));
            if let (Some(a), Some(b)) = (stops.next(), stops.next()) {
                // A single bitmap is often shared by the light and dark layouts.
                let key = format!("\0duotone:{}:{a:?}:{b:?}", pic.cache_id());
                if let Some(baked) = self
                    .pictures
                    .entry(key)
                    .or_insert_with(|| super::graphics::duotone(pic, a, b, self.remaining))
                {
                    shape.image = Some(baked.clone());
                }
            }
        }
        m.image_alpha = child(blip, "alphaModFix")
            .and_then(|n| fraction(n, "amt"))
            .map(|v| v.clamp(0., 1.));
        if let Some(tile) = child(fill, "tile")
            && let Some(pic) = shape.image.as_ref()
        {
            use std::hash::{DefaultHasher, Hash, Hasher};
            let mut hash = DefaultHasher::new();
            for path in &m.contours {
                path.fill.hash(&mut hash);
                path.vertices.len().hash(&mut hash);
                for vertex in &path.vertices {
                    vertex.map(f32::to_bits).hash(&mut hash);
                }
            }
            let key = format!(
                "\0tile:{}:{}:{}:{}:{}:{:?}:{}",
                pic.cache_id(),
                shape.w,
                shape.h,
                m.preset,
                raw(tile),
                m.image_alpha,
                hash.finish(),
            );
            if let Some(baked) = self.pictures.entry(key).or_insert_with(|| {
                super::graphics::tile(pic, m, [shape.w, shape.h], tile, self.remaining)
            }) {
                shape.image = Some(baked.clone());
                m.image_alpha = None;
            }
        }
        if shape.image.is_none() {
            self.warn("不支持的图片格式")
        }
        if let Some(rect) = child(fill, "srcRect") {
            m.crop = ["l", "t", "r", "b"].map(|k| fraction(rect, k).unwrap_or(0.).clamp(-10., 1.))
        }
        if let Some(rect) = child(fill, "stretch").and_then(|n| child(n, "fillRect")) {
            // Target insets apply after source cropping. Store the result as
            // one inverse mapping so the editor, thumbnails and PDF agree.
            let dest =
                ["l", "t", "r", "b"].map(|k| fraction(rect, k).unwrap_or(0.).clamp(-10., 1.));
            for i in 0..2 {
                let span = 1. - dest[i] - dest[i + 2];
                if span > 0.001 {
                    let scale = (1. - m.crop[i] - m.crop[i + 2]) / span;
                    m.crop[i] -= dest[i] * scale;
                    m.crop[i + 2] -= dest[i + 2] * scale;
                }
            }
        }
    }
    fn fill(&mut self, s: &mut Shape, d: &mut Design, n: Xml<'a>) {
        if tag(n, "blipFill") {
            self.picture(s, d, n, None);
            return;
        }
        if matches!(n.tag_name().name(), "fillRef" | "bgRef")
            && let Some(r) = self.text.theme.matrix(n)
            && tag(r, "blipFill")
        {
            self.picture(s, d, r, self.text.theme.color(n, None).map(|c| c.color));
            return;
        }
        d.paint = self.text.theme.paint(n, None);
        s.fill = d.paint.as_ref().map(|p| p.sample(0.5).color);
    }
    pub(super) fn background(&mut self) -> Option<Shape> {
        let bg = self
            .sources
            .iter()
            .rev()
            .find_map(|part| child(part.root, "cSld").and_then(|c| child(c, "bg")))?;
        let n = child(bg, "bgPr")
            .and_then(fill_node)
            .or_else(|| child(bg, "bgRef"))?;
        let mut s = Shape::textbox(0., 0., self.size[0], self.size[1], "");
        s.editable = false;
        let mut d = Design {
            locked: true,
            ..Default::default()
        };
        self.fill(&mut s, &mut d, n);
        s.design = Arc::new(d);
        Some(s)
    }
    fn outline(&self, chain: &[Xml]) -> Option<Outline> {
        let t = self.text.theme;
        let style = chain
            .iter()
            .rev()
            .find_map(|n| child(*n, "style").and_then(|s| child(s, "lnRef")));
        let c = style.and_then(|r| t.color(r, None));
        let default = style.and_then(|r| t.matrix(r));
        let levels: Vec<_> = chain
            .iter()
            .rev()
            .filter_map(|n| properties(*n).and_then(|p| child(p, "ln")))
            .chain(default)
            .collect();
        // An empty layout a:ln only inherits its properties. In particular
        // it must not override a master's a:noFill with a black stroke.
        let fill = levels.iter().find_map(|l| fill_node(*l));
        if fill.is_some_and(|n| tag(n, "noFill")) {
            return None;
        }
        let color = fill
            .and_then(|v| t.paint(v, c.map(|x| x.color)).map(|p| p.sample(0.5)))
            .or(c);
        let width = levels.iter().find_map(|l| points(*l, "w"));
        if levels.is_empty() || (fill.is_none() && width.is_none() && c.is_none()) {
            return None;
        }
        let width = width.unwrap_or(0.75);
        if width <= 0. {
            return None;
        }
        let arrow = |k| {
            levels
                .iter()
                .find_map(|l| child(*l, k))
                .and_then(|v| attr(v, "type"))
                .is_some_and(|v| v != "none")
        };
        Some(Outline {
            color: color.map_or(0, |c| c.color),
            alpha: color.map_or(1., |c| c.alpha),
            width,
            start_arrow: arrow("headEnd"),
            end_arrow: arrow("tailEnd"),
            dashed: levels
                .iter()
                .find_map(|l| child(*l, "prstDash"))
                .and_then(|v| attr(v, "val"))
                .is_some_and(|v| v != "solid"),
        })
    }
    pub(super) fn object(&mut self, src: Layer<'a>, outer: Xml<'a>, depth: u8) -> Result<Shape> {
        self.spend()?;
        ensure!(depth < 48, "幻灯片对象嵌套过深");
        let n = content(outer);
        let (chain, kind) = self.ancestry(src, n);
        let [width, height] = self.size;
        let title = role(&kind) == "title";
        let trans = chain
            .iter()
            .rev()
            .filter_map(|n| transform(*n))
            .collect::<Vec<_>>();
        let [x, y, w, h] = trans
            .iter()
            .find_map(|t| box_from(*t, false, depth > 0))
            .unwrap_or([
                width * 0.07,
                if title { height * 0.08 } else { height * 0.3 },
                width * 0.86,
                if title { height * 0.18 } else { height * 0.55 },
            ]);
        let mut shape = Shape::textbox(x, y, w, h, "");
        let meta = nv(n).and_then(|v| child(v, "cNvPr"));
        let mut d = Design {
            id: meta.map_or(0, id),
            jump: meta.and_then(|n| Jump::read(n, src.links)),
            name: meta
                .and_then(|m| attr(m, "name"))
                .unwrap_or_default()
                .to_string(),
            hidden: meta.and_then(|v| flag(v, "hidden")).unwrap_or(false),
            locked: !tag(src.root, "sld")
                || tag(outer, "AlternateContent")
                || tag(n, "contentPart"),
            placeholder: (!kind.is_empty()).then_some(kind.clone()),
            rotation: trans.iter().find_map(|n| number(*n, "rot")).unwrap_or(0.) / 60000.,
            flip_x: trans
                .iter()
                .find_map(|n| flag(*n, "flipH"))
                .unwrap_or(false),
            flip_y: trans
                .iter()
                .find_map(|n| flag(*n, "flipV"))
                .unwrap_or(false),
            ..Default::default()
        };
        shape.editable = tag(n, "sp") && !d.locked;
        if tag(n, "grpSp") {
            let space = trans
                .first()
                .and_then(|t| box_from(*t, true, true))
                .unwrap_or([0., 0., w, h]);
            let mut objects = Vec::new();
            for child in drawing_nodes(n) {
                objects.push(self.object(src, child, depth + 1)?);
            }
            d.group = Some(Group { space, objects });
        } else if tag(n, "graphicFrame") {
            if let Some(table) = desc(n, "tbl") {
                d.group = Some(self.table(table)?);
            } else if let Some(chart) = desc(n, "chart").and_then(rid)
                && let Some(path) = src.links.get(chart)
                && let Ok(xml) = self.pkg.xml(path)
                && let Some(g) =
                    super::charts::render(&xml, self.text.theme, [w, h], self.remaining)
            {
                d.group = Some(g);
            } else if !tag(src.root, "drawing")
                && let Some(ids) = desc(n, "relIds")
                && let Some(g) = super::graphics::diagram(self, src, ids, [w, h])
            {
                d.group = Some(g);
            } else if let Some(pic) = desc(n, "pic").and_then(|p| child(p, "blipFill")) {
                self.picture(&mut shape, &mut d, pic, None);
            } else {
                d.locked = true;
                self.warn(if desc(n, "chart").is_some() {
                    "图表"
                } else {
                    "SmartArt 或嵌入对象"
                });
            }
        } else {
            let preset = chain
                .iter()
                .rev()
                .find_map(|s| {
                    properties(*s)
                        .and_then(|p| child(p, "prstGeom"))
                        .and_then(|g| attr(g, "prst"))
                })
                .unwrap_or(if tag(n, "cxnSp") { "line" } else { "rect" });
            d.preset = preset.to_owned();
            shape.geom = match preset {
                "ellipse" => Geometry::Ellipse,
                "triangle" => Geometry::Triangle,
                "line" | "straightConnector1" | "lineInv" | "bentConnector2" | "bentConnector3"
                | "bentConnector4" | "bentConnector5" => Geometry::Line,
                _ => Geometry::Rect,
            };
            d.outline = self.outline(&chain);
            if let Some(pr) = properties(n).and_then(|p| child(p, "custGeom")) {
                d.contours = super::paths::read(pr, self.remaining)?;
                if d.contours.is_empty() {
                    self.warn("部分自定义路径")
                }
            }
            if let Some(fill) = chain.iter().rev().find_map(|v| {
                properties(*v)
                    .and_then(fill_node)
                    .or_else(|| child(*v, "style").and_then(|s| child(s, "fillRef")))
            }) {
                self.fill(&mut shape, &mut d, fill);
            }
            if shape.geom == Geometry::Line {
                shape.fill = d.outline.map(|o| o.color).or_else(|| {
                    let line = properties(n).and_then(|p| child(p, "ln"));
                    line.is_none_or(|l| child(l, "noFill").is_none())
                        .then_some(0x788383)
                });
                d.paint = None;
            }
            if let Some(pic) = child(n, "blipFill") {
                self.picture(&mut shape, &mut d, pic, None);
            }
            d.text = self.text.parse(&mut shape, &chain, &kind);
            if tag(n, "pic") || desc(n, "media").is_some() {
                shape.media = media::read_media(self.pkg, src.path, n);
                if shape.media.is_some() {
                    shape.editable = false;
                }
            }
        }
        shape.design = Arc::new(d);
        Ok(shape)
    }
    fn table(&mut self, tbl: Xml<'a>) -> Result<Group> {
        let mut cols = vec![0f32];
        if let Some(grid) = child(tbl, "tblGrid") {
            for col in grid.children().filter(|n| tag(*n, "gridCol")) {
                cols.push(cols.last().unwrap() + points(col, "w").unwrap_or(72.).max(0.01));
            }
        }
        let mut rows = vec![0f32];
        for r in tbl.children().filter(|n| tag(*n, "tr")) {
            rows.push(rows.last().unwrap() + points(r, "h").unwrap_or(28.).max(0.01));
        }
        let mut objects = vec![];
        let pr = child(tbl, "tblPr");
        let first = pr.and_then(|p| flag(p, "firstRow")).unwrap_or(false);
        let band = pr.and_then(|p| flag(p, "bandRow")).unwrap_or(false);
        let theme = self.text.theme;
        let accent = theme.value("accent1").unwrap_or(0x4472c4);
        for (ri, r) in tbl.children().filter(|n| tag(*n, "tr")).enumerate() {
            for (ci, c) in r.children().filter(|n| tag(*n, "tc")).enumerate() {
                if ci + 1 >= cols.len()
                    || flag(c, "hMerge") == Some(true)
                    || flag(c, "vMerge") == Some(true)
                {
                    continue;
                }
                self.spend()?;
                let span = |key: &str| {
                    attr(c, key)
                        .and_then(|s| s.parse::<usize>().ok())
                        .unwrap_or(1)
                        .clamp(1, 10000)
                };
                let x = cols[ci];
                let y = rows[ri];
                let w = cols[(ci + span("gridSpan")).min(cols.len() - 1)] - x;
                let h = rows[(ri + span("rowSpan")).min(rows.len() - 1)] - y;
                let mut s = Shape::textbox(x, y, w, h, "");
                s.editable = false;
                let mut d = Design {
                    locked: true,
                    ..Default::default()
                };
                let style = child(c, "tcPr");
                let header = first && ri == 0;
                if let Some(f) = style.and_then(fill_node) {
                    self.fill(&mut s, &mut d, f)
                } else {
                    s.fill = Some(if header {
                        accent
                    } else {
                        blend(
                            0xffffff,
                            accent,
                            if band && ri % 2 == 1 { 0.2 } else { 0.08 },
                        )
                    });
                }
                let line = style.and_then(|p| child(p, "lnB"));
                if line.is_none_or(|l| child(l, "noFill").is_none()) {
                    d.outline = Some(Outline {
                        width: line.and_then(|l| points(l, "w")).unwrap_or(1.),
                        color: line
                            .and_then(|l| theme.solid(l))
                            .map_or(0xffffff, |s| s.color),
                        alpha: 1.,
                        start_arrow: false,
                        end_arrow: false,
                        dashed: false,
                    });
                }
                d.text = self.text.parse(&mut s, &[c], "");
                if let Some(text) = d.text.as_mut() {
                    if header
                        && !c
                            .descendants()
                            .any(|n| tag(n, "rPr") && child(n, "solidFill").is_some())
                    {
                        s.style.color = 0xffffff;
                        s.style.bold = true;
                        text.base = s.style;
                        for run in text.paragraphs.iter_mut().flat_map(|p| p.runs.iter_mut()) {
                            run.style.color = 0xffffff;
                            run.style.bold = true;
                        }
                    }
                    if let Some(p) = style {
                        s.inset = [
                            points(p, "marL").unwrap_or(7.2),
                            points(p, "marT").unwrap_or(3.6),
                        ];
                        text.right = points(p, "marR").unwrap_or(7.2);
                        text.bottom = points(p, "marB").unwrap_or(3.6);
                        text.anchor = match attr(p, "anchor") {
                            Some("ctr") => Anchor::Center,
                            Some("b") => Anchor::Bottom,
                            _ => text.anchor,
                        };
                    }
                }
                s.design = Arc::new(d);
                objects.push(s);
            }
        }
        Ok(Group {
            space: [
                0.,
                0.,
                cols.last().copied().unwrap().max(1.),
                rows.last().copied().unwrap().max(1.),
            ],
            objects,
        })
    }
}
