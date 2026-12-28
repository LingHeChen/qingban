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
    pub web: Option<&'a Relations>,
}
type Xml<'a> = Node<'a, 'a>;
pub(super) struct Canvas<'a, 's> {
    pub pkg: &'s Package,
    pub sources: &'s [Layer<'a>],
    pub theme_part: Option<Layer<'a>>,
    pub table_styles: Option<&'s str>,
    pub text: TextSource<'a, 's>,
    pub size: [f32; 2],
    pub pictures: &'s mut HashMap<String, Option<Picture>>,
    pub remaining: &'s mut usize,
    pub unsupported: &'s mut Vec<String>,
}
pub(super) fn nv<'a>(n: Xml<'a>) -> Option<Xml<'a>> {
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
pub(super) fn box_from(tr: Node, group: bool, nested: bool) -> Option<[f32; 4]> {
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
        .find(|v| {
            tag(*v, "graphicFrame")
                && child(*v, "graphic")
                    .and_then(|g| child(g, "graphicData"))
                    .is_some_and(|data| {
                        data.children()
                            .any(|c| tag(c, "chart") || tag(c, "tbl") || tag(c, "relIds"))
                    })
        })
        .or_else(|| {
            choices().find(|v| matches!(v.tag_name().name(), "sp" | "pic" | "grpSp" | "cxnSp"))
        })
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
        m.crop = graphics::image_crop(fill);
    }
    pub(super) fn fill(&mut self, s: &mut Shape, d: &mut Design, n: Xml<'a>) {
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
        let (level, bg) = self
            .sources
            .iter()
            .enumerate()
            .rev()
            .find_map(|(i, part)| Some((i, child(child(part.root, "cSld")?, "bg")?)))?;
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
        // An inherited background is defined by the master's or the layout's
        // own color mapping. A slide override can change its foreground only.
        if level + 1 < self.sources.len() && d.paint.is_some() {
            let parents: Vec<_> = self.sources[..=level].iter().map(|p| p.root).collect();
            let inherited = theme::Theme::new(self.text.theme.root, &parents);
            d.paint = inherited.paint(n, None);
            s.fill = d.paint.as_ref().map(|p| p.sample(0.5).color);
        }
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
        shape.metadata_read_only = meta.is_none() || tag(outer, "AlternateContent");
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
        shape.grouping = grouping::Grouping::read(outer, nv(n));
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
                if let Some(grid) = tables::read(self, table)? {
                    d.group = Some(grid.render()?);
                    d.graphic = Some(Arc::new(Graphic::Table(grid)));
                } else {
                    self.warn("表格结构");
                    d.locked = true;
                }
            } else if let Some(chart) = desc(n, "chart").and_then(rid)
                && let Some(path) = src.links.get(chart)
                && let Ok(xml) = self.pkg.xml(path)
                && let Some(data) = charts::read(&xml, self.text.theme, Some((self.pkg, path)))
                && let Ok(g) = data.render([w, h])
            {
                *self.remaining = self
                    .remaining
                    .checked_sub(g.objects.len())
                    .context("图表绘制项过多")?;
                d.graphic = Some(Arc::new(Graphic::chart(data)));
                d.group = Some(g);
            } else if !tag(src.root, "drawing")
                && let Some(ids) = desc(n, "relIds")
                && let Some((model, g)) = diagrams::read(self, src.links, ids, [w, h])
            {
                d.graphic = Some(Arc::new(Graphic::SmartArt(model)));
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
            if tag(outer, "AlternateContent") {
                if d.graphic.is_some() {
                    d.locked = !tag(src.root, "sld");
                } else if let Some(fallback) = child(outer, "Fallback").and_then(|alt| {
                    drawing_nodes(alt).find(|c| tag(*c, "pic") || tag(*c, "grpSp") || tag(*c, "sp"))
                }) {
                    // A damaged or unsupported chart can still have a usable
                    // picture. Only the native branch supports round-trip edits.
                    let mut preview = self.object(src, fallback, depth + 1)?;
                    Arc::make_mut(&mut preview.design).locked = true;
                    preview.editable = false;
                    preview.selection_lock = locks::SelectionLock::Fixed;
                    preview.metadata_read_only = true;
                    return Ok(preview);
                }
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
            } else if let Some((vertices, closed)) = properties(n)
                .and_then(|sp| child(sp, "prstGeom"))
                .and_then(|pr| drawingml::presets::path(pr, [w, h]))
            {
                let weight = vertices.len().div_ceil(32);
                *self.remaining = self.remaining.checked_sub(weight).context("对象路径过多")?;
                d.contours.push(Contour {
                    vertices,
                    closed,
                    fill: closed,
                    stroke: true,
                });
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
                shape.picture_locks = picture::Locks::read(n, pic);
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
        shape.read_link(n, meta, src.web);
        shape.read_footer(n);
        if tag(src.root, "sld") {
            shape.read_selection_lock(n);
        }
        Ok(shape)
    }
}
