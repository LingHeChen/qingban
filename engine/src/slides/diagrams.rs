//! Adapt the shared diagram display list to the native vector painter.
//! Word and spreadsheet frames use this adapter as well as presentations.
use super::{
    drawing::Canvas,
    graphics::{block, caption, rule},
    text::TextSource,
    theme::Theme,
    *,
};

pub(super) fn render(model: &SmartArt, size: [f32; 2]) -> Result<Group> {
    let data = model.drawing(size)?;
    let mut objects = Vec::with_capacity(data.elements.len());
    for e in data.elements {
        let mut s = block(e.bounds, e.fill);
        let d = Arc::make_mut(&mut s.design);
        d.outline = e.stroke.map(|(c, w)| rule(c, w));
        if e.alpha < 1.
            && let Some(color) = e.fill
        {
            d.paint = Some(Paint::flat(Stop {
                at: 0.,
                color,
                alpha: e.alpha,
            }));
        }
        match e.geometry {
            smartart::Geometry::Box => {}
            smartart::Geometry::Ellipse => {
                s.geom = Geometry::Ellipse;
                d.preset = "ellipse".into();
            }
            smartart::Geometry::Path { points, closed } => d.contours.push(Contour {
                vertices: points,
                closed,
                fill: e.fill.is_some(),
                stroke: e.stroke.is_some(),
            }),
        }
        if let Some(i) = e.picture {
            s.image = model.nodes[i].picture().cloned();
        }
        if let Some(i) = e.node {
            caption(
                &mut s,
                &model.nodes[i].text,
                e.font_size,
                e.text_color,
                if e.left_align {
                    Align::Left
                } else {
                    Align::Center
                },
                "",
            );
            s.inset = e.inset;
        }
        objects.push(s);
    }
    Ok(Group {
        space: [0., 0., size[0], size[1]],
        objects,
    })
}
pub(super) fn revise(group: &Group, old: &SmartArt, model: &SmartArt) -> Result<Group> {
    model.validate()?;
    let mut group = group.clone();
    for (i, s) in group.objects.iter_mut().enumerate() {
        if model.changed_text(old, i)
            && let Some(text) = model.drawing_text(i)
        {
            if let Some(g) = Arc::make_mut(&mut s.design).group.as_mut() {
                if let Some(label) = g.objects.last_mut() {
                    label.text = text;
                    label.sync_text();
                }
            } else {
                s.text = text;
                s.sync_text();
            }
        }
    }
    Ok(group)
}
pub(super) fn read(
    canvas: &mut Canvas,
    links: &Relations,
    ids: Node,
    size: [f32; 2],
) -> Option<(SmartArt, Group)> {
    let t = canvas.text.theme;
    let palette = std::array::from_fn(|i| t.value(&format!("accent{}", i + 1)).unwrap_or(0x176d85));
    let mut model = smartart::read(canvas.pkg, links, ids, palette, &|n| {
        t.resolve(n, None).map(|s| s.color)
    })?;
    if let Some(path) = model.drawing_path()
        && let Some(group) = graphics::cached_diagram(canvas, path, size)
    {
        model.bind_frame(size, true);
        return Some((model, group));
    }
    model.bind_frame(size, false);
    let group = render(&model, size).ok()?;
    *canvas.remaining = canvas.remaining.checked_sub(group.objects.len())?;
    Some((model, group))
}

impl Shape {
    pub(in crate::office) fn drawing_frame(
        pkg: &Package,
        links: &Relations,
        n: Node,
        theme: Option<Node>,
        size: [f32; 2],
        budget: &mut usize,
    ) -> Option<Self> {
        let t = Theme::new(theme, &[]);
        let mut s = Self::textbox(0., 0., size[0], size[1], "");
        s.editable = false;
        let (data, group) = if tag(n, "relIds") {
            let mut canvas = Canvas {
                pkg,
                sources: &[],
                theme_part: None,
                table_styles: None,
                size,
                pictures: &mut HashMap::new(),
                remaining: budget,
                unsupported: &mut Vec::new(),
                text: TextSource {
                    theme: &t,
                    master: None,
                    presentation: None,
                    index: 0,
                },
            };
            let (model, group) = read(&mut canvas, links, n, size)?;
            (Graphic::SmartArt(model), group)
        } else {
            let path = links.get(rid(n)?)?;
            let xml = pkg.xml(path).ok()?;
            let c = charts::read(&xml, &t, Some((pkg, path)))?;
            let group = c.render(size).ok()?;
            *budget = budget.checked_sub(group.objects.len())?;
            (Graphic::chart(c), group)
        };
        let design = Arc::make_mut(&mut s.design);
        design.graphic = Some(Arc::new(data));
        design.group = Some(group);
        Some(s)
    }
}

impl Graphic {
    pub(in crate::office) fn track(&self, counts: &mut HashMap<String, usize>) {
        match self {
            Self::SmartArt(a) => {
                for p in a.paths() {
                    *counts.entry(p.clone()).or_default() += 1;
                }
            }
            Self::Chart(c) => {
                if let Some(p) = &c.source {
                    *counts.entry(p.clone()).or_default() += 1;
                }
            }
            Self::Table(_) => {}
        }
    }
    pub(in crate::office) fn store_part(
        &self,
        store: &mut drawingml::Store,
        original: Option<&Self>,
        size: [f32; 2],
    ) -> Result<Option<String>> {
        match self {
            Self::SmartArt(a) => smartart::store(store, a, size, original.is_some()),
            Self::Chart(c) => charts::store(
                store,
                c,
                match original {
                    Some(Self::Chart(old)) => Some(old),
                    _ => None,
                },
            ),
            Self::Table(_) => bail!("正文表格和电子表格请使用原生单元格"),
        }
    }
}

impl Shape {
    /// Hit testing uses normalized frame coordinates. Cached presentation
    /// IDs and generated vector elements both map to outline order.
    pub fn smart_node_at(&self, x: f32, y: f32) -> Option<usize> {
        let Graphic::SmartArt(model) = self.graphic()? else {
            return None;
        };
        let group = self.design.group.as_ref()?;
        let [l, t, w, h] = group.space;
        let (x, y) = (l + x * w, t + y * h);
        let found = group
            .objects
            .iter()
            .rposition(|s| x >= s.x && x <= s.x + s.w && y >= s.y && y <= s.y + s.h)?;
        if model.has_drawing() {
            model.node_for_shape(found)
        } else {
            model.drawing([w, h]).ok()?.elements.get(found)?.node
        }
    }
}
