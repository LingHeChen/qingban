//! One editable graphic frame per DrawingML object. The same display list
//! feeds the editor, slide show, thumbnails, handouts and PDF.
use super::*;

#[derive(Clone)]
pub enum Graphic {
    Table(SlideTable),
    Chart(Box<Chart>),
    SmartArt(SmartArt),
}

impl Graphic {
    pub fn chart(value: Chart) -> Self {
        Self::Chart(Box::new(value))
    }
    pub fn label(&self) -> &'static str {
        match self {
            Self::Table(_) => "表格",
            Self::Chart(_) => "图表",
            Self::SmartArt(_) => "SmartArt",
        }
    }
    fn render(&self, _size: [f32; 2]) -> Result<Group> {
        match self {
            Self::Table(table) => table.render(),
            Self::Chart(chart) => chart.render(_size),
            Self::SmartArt(a) => diagrams::render(a, _size),
        }
    }
}

impl Shape {
    pub fn graphic(&self) -> Option<&Graphic> {
        self.design.graphic.as_deref()
    }

    pub fn from_graphic([x, y, w, h]: [f32; 4], data: Graphic) -> Result<Self> {
        ensure!(
            [x, y, w, h].iter().all(|n| n.is_finite()) && w > 0. && h > 0.,
            "图形尺寸无效"
        );
        let mut frame = Shape::textbox(x, y, w, h, "");
        frame.editable = false;
        frame.set_graphic(data)?;
        Ok(frame)
    }

    /// Validate and build the whole display list before committing. An error
    /// must leave both the drawing and its editable data unchanged.
    pub fn set_graphic(&mut self, data: Graphic) -> Result<()> {
        ensure!(
            !self.design.locked && !self.editable && self.image.is_none() && self.media.is_none(),
            "对象不可编辑"
        );
        ensure!(
            self.graphic()
                .is_none_or(|g| std::mem::discriminant(g) == std::mem::discriminant(&data)),
            "图形类型不匹配"
        );
        let display = if let (Some(Graphic::SmartArt(old)), Graphic::SmartArt(model), Some(group)) =
            (self.graphic(), &data, &self.design.group)
            && model.same_drawing(old)
        {
            diagrams::revise(group, old, model)?
        } else {
            data.render([self.w, self.h])?
        };
        let design = Arc::make_mut(&mut self.design);
        design.group = Some(display);
        design.graphic = Some(Arc::new(data));
        Ok(())
    }
}

pub(super) fn emu(n: f32) -> i64 {
    (f64::from(n) * 12700.).round() as i64
}

pub(super) fn frame_xml(shape: &Shape, id: u64, data: &str) -> String {
    let label = shape.graphic().map_or("对象", Graphic::label);
    let name = if shape.design.name.is_empty() {
        format!("{label} {id}")
    } else {
        esc(&shape.design.name)
    };
    let rot = (shape.design.rotation.rem_euclid(360.) * 60000.).round() as i64;
    format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{id}" name="{name}"{}/><p:cNvGraphicFramePr><a:graphicFrameLocks noGrp="1"{}/></p:cNvGraphicFramePr><p:nvPr/></p:nvGraphicFramePr><p:xfrm rot="{rot}"><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></p:xfrm><a:graphic>{data}</a:graphic></p:graphicFrame>"#,
        shape.visibility_attr(),
        if shape.object_locked() {
            r#" noSelect="1""#
        } else {
            ""
        },
        emu(shape.x),
        emu(shape.y),
        emu(shape.w).max(1),
        emu(shape.h).max(1)
    )
}

pub(super) use super::drawingml::Store;
pub(super) fn owners(deck: &Deck) -> HashMap<String, usize> {
    let mut counts = HashMap::new();
    fn visit(s: &Shape, counts: &mut HashMap<String, usize>) {
        if let Some(Graphic::Chart(c)) = s.graphic() {
            if let Some(p) = &c.source {
                *counts.entry(p.clone()).or_default() += 1;
            }
        } else if let Some(Graphic::SmartArt(a)) = s.graphic() {
            for p in a.paths() {
                *counts.entry(p.clone()).or_default() += 1;
            }
        } else if let Some(g) = &s.design.group {
            for child in &g.objects {
                visit(child, counts);
            }
        }
    }
    for slide in &deck.slides {
        for s in slide
            .visual_objects()
            .chain(slide.shapes.iter().filter(|s| s.design.hidden))
            .chain(slide.scene.suppressed_underlay.iter().flatten())
        {
            visit(s, &mut counts);
        }
    }
    for (name, n) in counts.clone() {
        if name.starts_with("ppt/charts/")
            && let Ok(links) = deck.pkg.rels(&name)
        {
            for workbook in links.values().filter(|p| {
                p.starts_with("ppt/embeddings/Workbook") || p.starts_with("ppt/charts/QbColors")
            }) {
                *counts.entry(workbook.clone()).or_default() += n;
            }
        }
    }
    counts
}
pub(super) fn prepare(
    slide: &Slide,
    src: &str,
    store: &mut Store,
) -> Result<HashMap<usize, String>> {
    let mut out = HashMap::new();
    if !slide.shapes.iter().any(|s| s.graphic().is_some()) {
        return Ok(out);
    }
    let doc = Document::parse(src)?;
    let tree = desc(doc.root_element(), "spTree").context("缺少画布")?;
    let sources = slide.source_objects(tree)?;
    for (i, s) in slide.shapes.iter().enumerate() {
        let Some(graphic) = &s.design.graphic else {
            continue;
        };
        let detached = s
            .detached
            .as_ref()
            .map(|src| Document::parse(&src.xml))
            .transpose()?;
        let pair = s.origin.and_then(|j| sources.get(j)).copied().or_else(|| {
            Some((
                detached.as_ref()?.root_element(),
                &s.detached.as_ref()?.original,
            ))
        });
        let old = pair.map(|(_, shape)| shape);
        let source = pair.map(|(node, _)| node);
        let resized = old.is_some_and(|o| o.w != s.w || o.h != s.h);
        let changed = old
            .and_then(|o| o.design.graphic.as_ref())
            .is_none_or(|v| !Arc::ptr_eq(v, graphic));
        let size = [s.w, s.h];
        let value = match &**graphic {
            Graphic::Table(table) if changed || resized => {
                let prev = match old.and_then(Shape::graphic) {
                    Some(Graphic::Table(t)) => source.and_then(|n| desc(n, "tbl")).map(|n| (n, t)),
                    _ => None,
                };
                tables::xml(table, size, prev)?
            }
            Graphic::Chart(chart) if changed || s.replica.is_some() || slide.copy => {
                let prev = match old.and_then(Shape::graphic) {
                    Some(Graphic::Chart(t)) => Some(t.as_ref()),
                    _ => None,
                };
                let Some(xml) = charts::store(store, chart, prev)? else {
                    continue;
                };
                xml
            }
            Graphic::SmartArt(model) if changed || s.replica.is_some() || slide.copy || resized => {
                let Some(xml) = smartart::store(
                    store,
                    model,
                    size,
                    old.is_some() && s.replica.is_none() && !slide.copy,
                )?
                else {
                    continue;
                };
                xml
            }
            _ => continue,
        };
        out.insert(i, value);
    }
    Ok(out)
}
