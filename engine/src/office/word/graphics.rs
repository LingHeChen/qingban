//! DrawingML frames are anchored to a paragraph. Equations and note
//! references keep their own inline layout and original source.
use super::super::slides::Slide;
use super::*;

#[derive(Clone)]
pub enum Graphic {
    Chart(DrawingObject),
    SmartArt(DrawingObject),
    Equation(Arc<Slide>),
    Image(Picture),
    Reference(Arc<Note>),
}
#[derive(Clone)]
pub struct Drawing {
    pub at: usize,
    pub size: [f32; 2],
    pub content: Graphic,
    pub align: Align,
}

// A nested text box may hold a graphic twice: in mc:Choice and in its
// VML fallback. Import a single native object, retaining both XML branches.
fn frame_in(p: Node, n: Node) -> bool {
    (tag(n, "chart") || tag(n, "relIds"))
        && !n.ancestors().take_while(|&a| a != p).any(|a| {
            tag(a, "del")
                || tag(a, "Fallback")
                    && a.parent().is_some_and(|alt| {
                        alt.children()
                            .filter(|v| tag(*v, "Choice"))
                            .any(|v| desc(v, "chart").is_some() || desc(v, "relIds").is_some())
                    })
        })
}
pub(super) struct Graphics {
    pub notes: notes::Notes,
    budget: usize,
    small_fractions: bool,
    metrics: std::cell::OnceCell<Option<crate::native::Writer>>,
}

impl Graphics {
    pub fn new(small_fractions: bool) -> Self {
        Self {
            notes: Default::default(),
            budget: 200_000,
            small_fractions,
            metrics: Default::default(),
        }
    }
    pub fn read(
        &mut self,
        p: Node,
        pkg: &Package,
        rels: &Relations,
        line: &mut Paragraph,
        pictures: &mut HashMap<String, Picture>,
    ) {
        let mut text = pieces(p).peekable();
        let mut at = 0;
        let mut frame = 0;
        let mut rendered = std::collections::HashSet::new();
        for object in p.descendants().filter(|&n| {
            frame_in(p, n)
                || (tag(n, "oMath")
                    || tag(n, "blip")
                    || tag(n, "imagedata")
                    || tag(n, "footnoteReference")
                    || tag(n, "endnoteReference"))
                    && !n
                        .ancestors()
                        .take_while(|&a| a != p)
                        .any(|a| tag(a, "del") || tag(a, "txbxContent"))
        }) {
            while let Some(run) = text.next_if(|r| r.range().start < object.range().start) {
                at += piece(run).chars().count();
            }
            if tag(object, "footnoteReference") || tag(object, "endnoteReference") {
                if let Some(note) = self.notes.reference(object, at, line.style) {
                    line.drawings.push(note);
                }
                continue;
            }
            if tag(object, "blip") || tag(object, "imagedata") {
                if object.ancestors().take_while(|n| *n != p).any(|a| {
                    tag(a, "Fallback") && a.parent().is_some_and(|alt| rendered.contains(&alt.id()))
                }) {
                    continue;
                }
                if let Some(pic) = pages::picture(object, pkg, rels, pictures) {
                    line.images.push(pic.clone());
                    if line.cell.is_none()
                        && let Some(f) = Floating::read(object, &pic)
                    {
                        line.floating.push(f);
                        continue;
                    }
                    line.drawings.push(Drawing {
                        at,
                        size: [pic.width, pic.height],
                        content: Graphic::Image(pic),
                        align: line.style.align,
                    });
                }
                continue;
            }
            if self.budget == 0 {
                continue;
            }
            if tag(object, "oMath") {
                if let Some(metrics) = self
                    .metrics
                    .get_or_init(|| crate::native::Writer::new().ok())
                    && let Some(d) = math::layout(
                        object,
                        at,
                        line.style,
                        metrics,
                        &mut self.budget,
                        self.small_fractions,
                    )
                {
                    line.drawings.push(d);
                }
                continue;
            }
            let slot = frame;
            frame += 1;
            let Some(ext) = object
                .ancestors()
                .find(|&n| tag(n, "inline") || tag(n, "anchor"))
                .and_then(|n| child(n, "extent"))
            else {
                continue;
            };
            let (Some(cx), Some(cy)) = (number(ext, "cx"), number(ext, "cy")) else {
                continue;
            };
            let size = [cx, cy].map(|v| (v / 12700.).clamp(1., 4096.));
            let theme = pkg.xml("word/theme/theme1.xml").ok();
            let doc = theme.as_deref().and_then(|xml| Document::parse(xml).ok());
            let root = doc.as_ref().map(|d| d.root_element());
            if let Some(obj) =
                DrawingObject::read((pkg, rels), object, root, size, slot, &mut self.budget)
            {
                for a in object
                    .ancestors()
                    .take_while(|n| *n != p)
                    .filter(|n| tag(*n, "Choice"))
                {
                    if let Some(alt) = a.parent() {
                        rendered.insert(alt.id());
                    }
                }
                let content = if tag(object, "relIds") {
                    Graphic::SmartArt(obj)
                } else {
                    Graphic::Chart(obj)
                };
                line.drawings.push(Drawing {
                    at,
                    size,
                    content,
                    align: line.style.align,
                });
            }
        }
    }
}

impl Drawing {
    pub fn on_baseline(&self) -> bool {
        matches!(
            self.content,
            Graphic::Chart(_) | Graphic::SmartArt(_) | Graphic::Image(_)
        )
    }
}

impl Paragraph {
    /// Inline pictures follow the live paragraph alignment. A display equation
    /// can instead specify its own justification in m:oMathParaPr.
    pub fn inline_alignment(&self) -> Align {
        if self.text.is_empty()
            && let Some(d) = self.drawings.first()
            && !matches!(d.content, Graphic::Image(_))
        {
            return d.align;
        }
        self.style.align
    }

    /// Non-Word exports can provide standalone images without run anchors.
    pub fn block_images(&self) -> &[Picture] {
        if !self.floating.is_empty()
            || self
                .drawings
                .iter()
                .any(|d| matches!(d.content, Graphic::Image(_)))
        {
            &[]
        } else {
            &self.images
        }
    }
}

impl Drawing {
    pub fn object(&self) -> Option<&DrawingObject> {
        match &self.content {
            Graphic::Chart(o) | Graphic::SmartArt(o) => Some(o),
            _ => None,
        }
    }
    fn object_mut(&mut self) -> Result<&mut DrawingObject> {
        match &mut self.content {
            Graphic::Chart(o) | Graphic::SmartArt(o) => Ok(o),
            _ => bail!("请选择图表或 SmartArt"),
        }
    }
    pub fn update_object(&mut self, value: slides::Graphic) -> Result<()> {
        self.object_mut()?.update(value)
    }
    pub fn resize_object(&mut self, size: [f32; 2]) -> Result<()> {
        self.object_mut()?.resize(size)?;
        self.size = size;
        Ok(())
    }
}
impl Word {
    pub fn insert_graphic(&mut self, i: usize, graphic: slides::Graphic) -> Result<usize> {
        let p = self.lines.get(i).context("请选择正文段落")?;
        ensure!(
            p.cell.is_none() && !p.toc && !p.has_revisions(),
            "请在表格与目录外插入图形"
        );
        let [_, r, _, l] = self.margins.unwrap_or([72.; 4]);
        let width = (self.page_size.unwrap_or([595., 842.])[0] - l - r).clamp(72., 460.);
        let size = [width, width * 0.58];
        let art = matches!(graphic, slides::Graphic::SmartArt(_));
        let obj = DrawingObject::new(graphic, size)?;
        let content = if art {
            Graphic::SmartArt(obj)
        } else {
            Graphic::Chart(obj)
        };
        let d = Drawing {
            at: 0,
            size,
            content,
            align: Align::Center,
        };
        self.lines.insert(
            i + 1,
            Paragraph {
                drawings: vec![d],
                style: Style {
                    align: Align::Center,
                    ..Default::default()
                },
                simple: false,
                ..Default::default()
            },
        );
        if i + 2 == self.lines.len() {
            self.lines.push(Paragraph::default());
        }
        Ok(i + 1)
    }
    pub fn remove_graphic(&mut self, i: usize, j: usize) -> Result<()> {
        let p = self.lines.get_mut(i).context("请选择正文段落")?;
        ensure!(
            p.drawings.get(j).and_then(Drawing::object).is_some(),
            "请选择图表或 SmartArt"
        );
        p.drawings.remove(j);
        if p.drawings.is_empty()
            && p.origin.is_none()
            && p.text.is_empty()
            && p.images.is_empty()
            && self.lines.len() > 1
        {
            self.lines.remove(i);
        }
        Ok(())
    }
}

pub(super) fn new_content(
    p: &Paragraph,
    id: &mut u64,
    store: &mut drawingml::Store,
) -> Result<String> {
    let mut xml = String::new();
    for object in p.drawings.iter().filter_map(Drawing::object) {
        let data = object.save(store)?.context("新增图形缺少数据关系")?;
        let [w, h] = object.size().map(|v| (v * 12700.).round() as i64);
        let name = object.graphic().label();
        *id += 1;
        xml.push_str(&format!(r#"<w:r><w:drawing xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="{w}" cy="{h}"/><wp:docPr id="{id}" name="{name} {id}"/><wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect="1"/></wp:cNvGraphicFramePr><a:graphic>{data}</a:graphic></wp:inline></w:drawing></w:r>"#));
    }
    Ok(xml)
}
pub(super) fn update_content(
    p: Node,
    orig: &Paragraph,
    line: &Paragraph,
    text: &mut String,
    store: &mut drawingml::Store,
) -> Result<()> {
    let mut frames = orig.drawings.iter().filter_map(Drawing::object).peekable();
    if frames.peek().is_none() {
        return Ok(());
    }
    let nodes = p
        .descendants()
        .filter(|&n| frame_in(p, n))
        .collect::<Vec<_>>();
    let mut cursor = 0;
    for old in frames {
        let i = old.index().context("缺少图形位置")?;
        let node = nodes.get(i).copied().context("未找到原始图形")?;
        let object = line
            .drawings
            .iter()
            .filter_map(Drawing::object)
            .find(|o| o.index() == Some(i));
        let drawing = node
            .ancestors()
            .find(|n| tag(*n, "drawing"))
            .context("图形缺少锚点")?;
        // Remove a single-frame compatibility wrapper together with its
        // preview. Otherwise an older bitmap would reappear after deletion.
        let drawing = if object.is_none() {
            drawing
                .ancestors()
                .take_while(|a| *a != p)
                .find(|a| {
                    tag(*a, "AlternateContent")
                        && a.descendants().filter(|&c| frame_in(p, c)).count() == 1
                        && !a
                            .descendants()
                            .any(|c| tag(c, "t") && c.text().is_some_and(|v| !v.trim().is_empty()))
                })
                .unwrap_or(drawing)
        } else {
            drawing
        };
        let original = raw(drawing);
        let offset = cursor
            + text[cursor..]
                .find(original)
                .context("段落编辑与图形定位冲突")?;
        let replacement = if let Some(o) = object {
            if !o.changed() {
                cursor = offset + original.len();
                continue;
            }
            let mut edits = vec![];
            let base = drawing.range().start;
            let local = |n: Node| n.range().start - base..n.range().end - base;
            if let Some(data) = o.save(store)? {
                let frame = node
                    .ancestors()
                    .find(|n| tag(*n, "graphicData"))
                    .context("图形数据不存在")?;
                edits.push((local(frame), data));
            }
            if o.size() != old.size()
                && let Some(ext) = desc(drawing, "extent")
            {
                let [w, h] = o.size().map(|v| ((v * 12700.).round() as i64).to_string());
                edits.push((
                    local(ext),
                    format!("{}/>", replace_attrs(ext, &[("cx", w), ("cy", h)])),
                ));
            }
            patch(original, edits)?
        } else {
            String::new()
        };
        text.replace_range(offset..offset + original.len(), &replacement);
        cursor = offset + replacement.len();
    }
    Ok(())
}
