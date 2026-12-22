//! Non-editable DrawingML objects. The original XML and embedded workbooks
//! remain in the package. All coordinates here are expressed in points.
use super::super::slides::Slide;
use super::*;

#[derive(Clone)]
pub enum Graphic {
    Chart(Arc<Slide>),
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

pub(super) struct Graphics {
    charts: HashMap<(String, u32, u32), Option<Arc<Slide>>>,
    pub notes: notes::Notes,
    budget: usize,
    small_fractions: bool,
    metrics: std::cell::OnceCell<Option<crate::native::Writer>>,
}

impl Graphics {
    pub fn new(small_fractions: bool) -> Self {
        Self {
            charts: HashMap::new(),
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
        for object in p.descendants().filter(|&n| {
            (tag(n, "chart")
                || tag(n, "oMath")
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
            let Some(path) = rid(object).and_then(|id| rels.get(id)) else {
                continue;
            };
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
            let key = (path.clone(), size[0].to_bits(), size[1].to_bits());
            let cached = self.charts.entry(key).or_insert_with(|| {
                let xml = pkg.xml(path).ok()?;
                let theme = pkg.xml("word/theme/theme1.xml").ok();
                let doc = theme.as_deref().and_then(|xml| Document::parse(xml).ok());
                let root = doc.as_ref().map(|d| d.root_element());
                Slide::chart(&xml, root, size, &mut self.budget).map(Arc::new)
            });
            if let Some(scene) = cached {
                line.drawings.push(Drawing {
                    at,
                    size,
                    content: Graphic::Chart(scene.clone()),
                    align: line.style.align,
                });
            }
        }
    }
}

impl Drawing {
    pub fn on_baseline(&self) -> bool {
        matches!(self.content, Graphic::Chart(_) | Graphic::Image(_))
    }
}

impl Paragraph {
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
