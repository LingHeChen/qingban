//! Presentation model. Slide-owned objects are the only editable shapes. The
//! inherited display list stays out of object indices, undo deltas and saves.
use super::*;
mod background;
pub use background::SlideBackground;
mod builds;
mod charts;
pub use charts::{
    BarShape, Binning, Chart, ChartAxis, ChartGrouping, ChartKind, ChartLabels, ChartSeries,
    ChartView3D, Legend, PieDetail, PieSplit,
};
pub(super) use charts::{chart_area, chart_range};
mod clipboard;
mod custom;
pub use custom::CustomShow;
mod diagrams;
pub use clipboard::ObjectBlock;
mod drawing;
mod effects;
mod fonts;
pub use fonts::FontUsage;
mod footer;
pub use footer::{FooterReport, SlideFooter};
mod frame;
mod graphics;
mod grouping;
pub use super::smartart::{SmartArt, SmartLayout, SmartNode};
mod tables;
pub use frame::Graphic;
pub use tables::{SlideTable, TableCell, TableSpan};
mod handout;
mod keyframes;
mod layout;
mod links;
mod locks;
pub use layout::SlideLayout;
mod loader;
mod model;
mod paths;
mod pattern;
mod picture;
pub use pattern::Pattern;
pub use picture::PictureFit;
mod program;
mod raster;
mod reuse;
mod sections;
pub use raster::{TextPiece, raster_text, raster_text_scaled};
pub use reuse::ReuseSource;
pub use sections::Section;
mod revise;
mod splice;
mod text;
mod text_layout;
pub use text_layout::{TextBoxStyle, TextList};
mod theme;
mod timing;
mod wmf;
mod write;
use crate::{Align, Picture, Style};
pub use builds::{Build, BuildKind, BuildStart};
pub use keyframes::{Keyframes, TransformSample};
pub use model::*;
pub use timing::*;
mod media;
mod playback;
pub use media::{Media, MediaKind, MediaSource, MediaStart, PlaybackSettings};

const PART: &str = "ppt/presentation.xml";
const SLIDE_TYPE: &str = "application/vnd.openxmlformats-officedocument.presentationml.slide+xml";
const BLANK: &str = r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>"#;
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Geometry {
    Rect,
    Ellipse,
    Triangle,
    Line,
}
#[derive(Clone)]
pub struct Shape {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub text: String,
    pub style: Style,
    pub fill: Option<u32>,
    pub geom: Geometry,
    pub image: Option<Picture>,
    pub media: Option<Media>,
    pub editable: bool,
    pub inset: [f32; 2],
    pub design: Arc<Design>,
    grouping: grouping::Grouping,
    picture_locks: picture::Locks,
    // AlternateContent has multiple native/fallback branches. Refuse to
    // change only one branch's name or visibility.
    metadata_read_only: bool,
    selection_lock: locks::SelectionLock,
    footer: Option<footer::Stamp>,
    link: links::State,
    // None preserves the full original bullet hierarchy, including master
    // inheritance. Some(TextList::None) explicitly clears that hierarchy.
    list_override: Option<TextList>,
    // Only explicit document-wide substitutions override a resolved script
    // family without changing the formatting of the surrounding text box.
    font_edit: bool,
    // Preorder within the original native shape tree. This stays valid when
    // a child is ungrouped and then grouped with objects from a different tree.
    origin: Option<usize>,
    // Selected native fragments can outlive their source deck on the clipboard.
    detached: Option<Arc<clipboard::Detached>>,
    // Copies refer to the same source XML and relationships. Only their
    // non-visual IDs and internal connectors are remapped when saved.
    replica: Option<Arc<HashMap<u32, u32>>>,
}
impl Shape {
    pub fn textbox(x: f32, y: f32, w: f32, h: f32, text: &str) -> Self {
        Self {
            x,
            y,
            w,
            h,
            text: text.into(),
            style: Style {
                size: 24.,
                ..Default::default()
            },
            fill: None,
            geom: Geometry::Rect,
            image: None,
            editable: true,
            media: None,
            inset: [0., 0.],
            design: Arc::default(),
            grouping: Default::default(),
            picture_locks: Default::default(),
            metadata_read_only: false,
            selection_lock: Default::default(),
            footer: None,
            link: links::State::default(),
            list_override: None,
            font_edit: false,
            origin: None,
            detached: None,
            replica: None,
        }
    }
    pub fn image(pic: Picture, w: f32, h: f32) -> Self {
        let scale = (w * 0.7 / pic.width).min(h * 0.7 / pic.height).min(1.);
        let (iw, ih) = (pic.width * scale, pic.height * scale);
        Self {
            image: Some(pic),
            editable: false,
            ..Self::textbox((w - iw) / 2., (h - ih) / 2., iw, ih, "")
        }
    }
    fn rect(&self) -> [f32; 4] {
        [self.x, self.y, self.w, self.h]
    }
}
#[derive(Clone)]
struct Source {
    path: String,
    id: String,
    rel: String,
    shapes: Vec<Shape>,
    background: u32,
    scene: Arc<Scene>,
    builds: Arc<Vec<Build>>,
    max_id: u32,
    can_append: bool,
    can_auto: bool,
}
#[derive(Clone)]
pub struct Slide {
    identity: u64,
    original: Option<Arc<Source>>,
    // A new page inherits its layout before it has a part in the package.
    template: Option<Arc<Scene>>,
    copy: bool,
    pub scene: Arc<Scene>,
    builds: Arc<Vec<Build>>,
    background_edit: background::Edit,
    pub background: u32,
    pub shapes: Vec<Shape>,
}
impl Slide {
    pub fn blank() -> Self {
        Self {
            identity: links::identity(),
            original: None,
            template: None,
            copy: true,
            scene: Arc::default(),
            builds: Arc::default(),
            background_edit: background::Edit::Original,
            background: 0xffffff,
            shapes: vec![],
        }
    }
    pub fn duplicate(&self) -> Self {
        Self {
            identity: links::identity(),
            copy: true,
            ..self.clone()
        }
    }
}
#[derive(Clone)]
pub struct Deck {
    pkg: Package,
    shows: Arc<custom::Shows>,
    sections: Arc<sections::Sections>,
    picture_parts: Arc<HashMap<u64, String>>,
    first_number: usize,
    pub slides: Vec<Slide>,
    pub width: f32,
    pub height: f32,
}
fn drawing_nodes<'a>(tree: Node<'a, 'a>) -> impl Iterator<Item = Node<'a, 'a>> {
    tree.children().filter(|n| {
        n.is_element()
            && matches!(
                n.tag_name().name(),
                "sp" | "pic"
                    | "cxnSp"
                    | "grpSp"
                    | "graphicFrame"
                    | "contentPart"
                    | "AlternateContent"
            )
    })
}
fn points(n: Node, name: &str) -> Option<f32> {
    number(n, name).map(|v| (v / 12700.).clamp(-32000., 32000.))
}
