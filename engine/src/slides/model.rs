use super::*;

/// One immutable description per source shape, shared by history snapshots.
#[derive(Clone, Default)]
pub struct Design {
    pub id: u32,
    pub jump: Option<Jump>,
    pub name: String,
    pub placeholder: Option<String>,
    pub hidden: bool,
    pub rotation: f32,
    pub flip_x: bool,
    pub flip_y: bool,
    pub preset: String,
    pub outline: Option<Outline>,
    pub paint: Option<Paint>,
    /// Fraction cropped from the left, top, right, bottom of the source image.
    pub crop: [f32; 4],
    pub image_alpha: Option<f32>,
    pub text: Option<RichText>,
    pub group: Option<Group>,
    /// Native data and a derived display list share a lifetime in the undo history.
    pub graphic: Option<Arc<Graphic>>,
    pub contours: Vec<Contour>,
    pub locked: bool,
}
/// Native jumps use package parts, pending edits use stable slide identities.
/// Web destinations require explicit confirmation in the desktop client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Jump {
    Part(String),
    Slide(u64),
    Web(String),
    Previous,
    Next,
    First,
    Last,
    Back,
    End,
}
impl Jump {
    pub(super) fn read(meta: Node, links: &Relations) -> Option<Self> {
        let link = child(meta, "hlinkClick")?;
        let action = attr(link, "action")?;
        if action == "ppaction://hlinksldjump" {
            return Some(Self::Part(links.get(rid(link)?)?.clone()));
        }
        Some(
            match action.strip_prefix("ppaction://hlinkshowjump?jump=")? {
                "previousslide" => Self::Previous,
                "nextslide" => Self::Next,
                "firstslide" => Self::First,
                "lastslide" => Self::Last,
                "lastslideviewed" => Self::Back,
                "endshow" => Self::End,
                _ => return None,
            },
        )
    }
}
impl Deck {
    pub fn linked_slide(&self, path: &str) -> Option<usize> {
        self.slides
            .iter()
            .enumerate()
            .filter(|(_, s)| s.original.as_ref().is_some_and(|o| o.path == path))
            .min_by_key(|(_, s)| s.copy)
            .map(|(i, _)| i)
    }
}

#[derive(Clone)]
pub struct Group {
    /// The child coordinate space. Resizing never rewrites children.
    pub space: [f32; 4],
    pub objects: Vec<Shape>,
}
#[derive(Clone)]
pub struct Contour {
    /// Coordinates relative to the untransformed object box.
    pub vertices: Vec<[f32; 2]>,
    pub closed: bool,
    pub fill: bool,
    pub stroke: bool,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outline {
    pub color: u32,
    pub alpha: f32,
    pub width: f32,
    pub start_arrow: bool,
    pub end_arrow: bool,
    pub dashed: bool,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    pub at: f32,
    pub color: u32,
    pub alpha: f32,
}
#[derive(Clone, Debug)]
pub struct Paint {
    pub stops: Vec<Stop>,
    /// For pattern fills the two stops are background and foreground.
    pub pattern: Option<Pattern>,
    pub angle: f32,
    pub radial: bool,
    /// Center in the object's local coordinates (not necessarily its center).
    pub focus: [f32; 2],
    pub scaled: bool,
}
impl Paint {
    pub fn solid(color: u32) -> Self {
        Self::flat(Stop {
            at: 0.,
            color,
            alpha: 1.,
        })
    }
    pub(super) fn flat(stop: Stop) -> Self {
        Self {
            stops: vec![stop],
            angle: 0.,
            pattern: None,
            radial: false,
            focus: [0.5, 0.5],
            scaled: false,
        }
    }
    pub fn direction(&self, w: f32, h: f32) -> f32 {
        if self.scaled && w > 0. && h > 0. {
            let (sin, cos) = self.angle.to_radians().sin_cos();
            (sin * h).atan2(cos * w).to_degrees()
        } else {
            self.angle
        }
    }
    /// Single-channel axes need only one texel. Keep alpha straight for both
    /// the GPUI atlas and the PDF fallback for transparent gradient stops.
    pub fn rgba(&self, width: f32, height: f32) -> ([usize; 2], Vec<u8>) {
        if let Some(pattern) = self.pattern {
            return pattern.raster(self, [width, height], None, 0., [false; 2]);
        }
        let angle = self.direction(width, height);
        let aspect = width / height;
        let (sn, cs) = angle.to_radians().sin_cos();
        let d = sn.abs() + cs.abs() * aspect;
        let radius = 0.5 * aspect.hypot(1.);
        let w = if cs.abs() < 0.0001 && !self.radial {
            1
        } else {
            256
        };
        let h = if sn.abs() < 0.0001 && !self.radial {
            1
        } else {
            256
        };
        let mut rgba = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            let b = (y as f32 + 0.5) / h as f32 - 0.5;
            for x in 0..w {
                let a = (x as f32 + 0.5) / w as f32 - 0.5;
                let offset = if self.radial {
                    ((a + 0.5 - self.focus[0]) * aspect).hypot(b + 0.5 - self.focus[1]) / radius
                } else {
                    0.5 + (cs * a * aspect + sn * b) / d
                };
                let stop = self.sample(offset);
                let [_, red, green, blue] = stop.color.to_be_bytes();
                rgba.extend_from_slice(&[red, green, blue, (stop.alpha * 255.).round() as u8]);
            }
        }
        ([w, h], rgba)
    }
    pub fn sample(&self, t: f32) -> Stop {
        let t = self.pattern.map_or(t, |tile| tile.coverage());
        let i = self.stops.partition_point(|s| s.at < t);
        let Some(&end) = self.stops.get(i) else {
            return *self.stops.last().expect("color stop");
        };
        if i == 0 {
            return end;
        }
        let start = self.stops[i - 1];
        let u = ((t - start.at) / (end.at - start.at).max(0.00001)).clamp(0., 1.);
        Stop {
            at: t,
            color: blend(start.color, end.color, u),
            alpha: start.alpha + (end.alpha - start.alpha) * u,
        }
    }
}
pub fn blend(a: u32, b: u32, t: f32) -> u32 {
    let channel = |s: u32| {
        let v = ((a >> s) & 255) as f32;
        (v + (((b >> s) & 255) as f32 - v) * t)
            .round()
            .clamp(0., 255.) as u32
    };
    (channel(16) << 16) | (channel(8) << 8) | channel(0)
}
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    #[default]
    Top,
    Center,
    Bottom,
}
#[derive(Clone, Default)]
pub struct RichText {
    pub original: String,
    pub base: Style,
    pub paragraphs: Vec<Paragraph>,
    pub anchor: Anchor,
    pub right: f32,
    pub bottom: f32,
    pub wrap: bool,
    pub fit: bool,
    pub grow: bool,
    /// Local text axes can differ from the shape's axes. DrawingML's
    /// bodyPr@rot is additive and does not change line breaking.
    pub direction: TextDirection,
    pub rotation: f32,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextDirection {
    #[default]
    Horizontal,
    Down,
    Up,
}
impl RichText {
    pub fn angle(&self) -> f32 {
        self.rotation
            + match self.direction {
                TextDirection::Horizontal => 0.,
                TextDirection::Down => 90.,
                TextDirection::Up => -90.,
            }
    }
    /// Return the unrotated line box in shape coordinates. Insets belong
    /// to the original physical sides, including asymmetric margins.
    pub fn line_box(&self, [x, y, w, h]: [f32; 4], inset: [f32; 2], scale: f32) -> [f32; 4] {
        let [l, t] = inset.map(|v| v * scale);
        let (r, b) = (self.right * scale, self.bottom * scale);
        match self.direction {
            TextDirection::Horizontal => [x + l, y + t, w - l - r, h - t - b],
            TextDirection::Down => [
                x + (w - h) * 0.5 + t,
                y + (h - w) * 0.5 + r,
                h - t - b,
                w - l - r,
            ],
            TextDirection::Up => [
                x + (w - h) * 0.5 + b,
                y + (h - w) * 0.5 + l,
                h - t - b,
                w - l - r,
            ],
        }
    }
}
#[derive(Clone)]
pub struct Paragraph {
    pub runs: Vec<Run>,
    pub align: Align,
    pub justify: bool,
    /// Tab positions are measured from the text area's left edge, in points.
    pub tab_interval: f32,
    pub tab_stops: Vec<f32>,
    pub indent: f32,
    pub left: f32,
    pub right: f32,
    pub before: f32,
    pub after: f32,
    pub line_height: f32,
    pub bullet: Option<String>,
    pub bullet_color: Option<u32>,
    pub bullet_scale: f32,
    pub font_size: f32,
}
#[derive(Clone)]
pub struct Run {
    pub range: Range<usize>,
    pub style: Style,
    pub latin: String,
    pub east_asian: String,
    pub alpha: f32,
    pub strike: bool,
    pub uppercase: bool,
    pub symbol: bool,
    pub highlight: Option<u32>,
    pub field: Option<String>,
}
impl Run {
    /// Convert characters after slicing the source. Neither display-only
    /// capitalization nor old Symbol glyphs may shift the next run's range.
    pub fn display<'a>(&self, text: &'a str) -> std::borrow::Cow<'a, str> {
        let mut result = std::borrow::Cow::Borrowed(text);
        if self.symbol && text.chars().any(|c| ('\u{f020}'..='\u{f0ff}').contains(&c)) {
            result = std::borrow::Cow::Owned(text.chars().map(symbol_glyph).collect());
        }
        if self.uppercase && result.chars().any(char::is_lowercase) {
            return result.to_uppercase().into();
        }
        result
    }
}

// Common mathematical glyphs from Adobe Symbol. Office stores the byte in
// U+F0xx. Do not treat ordinary ASCII or other private fonts as Symbol.
// https://www.unicode.org/Public/MAPPINGS/VENDORS/ADOBE/symbol.txt
fn symbol_glyph(c: char) -> char {
    match c as u32 {
        0xf020 => ' ',
        0xf022 => '∀',
        0xf024 => '∃',
        0xf02d => '−',
        0xf05c => '∴',
        0xf0a3 => '≤',
        0xf0a5 => '∞',
        0xf0ab => '↔',
        0xf0ac..=0xf0af => char::from_u32(c as u32 - 0xf0ac + 0x2190).unwrap(),
        0xf0b0 => '°',
        0xf0b1 => '±',
        0xf0b3 => '≥',
        0xf0b4 => '×',
        0xf0b6 => '∂',
        0xf0b7 => '•',
        0xf0b8 => '÷',
        0xf0b9 => '≠',
        0xf0ba => '≡',
        0xf0bb => '≈',
        0xf0c6 => '∅',
        0xf0c7 => '∩',
        0xf0c8 => '∪',
        0xf0ce => '∈',
        0xf0cf => '∉',
        0xf0d0 => '∠',
        0xf0d1 => '∇',
        0xf0d5 => '∏',
        0xf0d6 => '√',
        0xf0d7 => '⋅',
        0xf0d8 => '¬',
        0xf0d9 => '∧',
        0xf0da => '∨',
        0xf0db => '⇔',
        0xf0dc..=0xf0df => char::from_u32(c as u32 - 0xf0dc + 0x21d0).unwrap(),
        0xf0e5 => '∑',
        0xf0f2 => '∫',
        _ => c,
    }
}

#[derive(Clone, Default)]
pub struct Scene {
    pub master: Option<String>,
    pub layout: Option<String>,
    pub theme: Option<String>,
    pub backdrop: Option<Shape>,
    pub underlay: Vec<Shape>,
    /// When showMasterSp is false, keep inherited art out of every paint,
    /// print and hit-test path while allowing the user to restore it.
    pub suppressed_underlay: Option<Vec<Shape>>,
    /// Static package images for legacy controls outside the drawing tree.
    pub posters: Vec<Shape>,
    pub notes: String,
    pub notes_read_only: bool,
    pub hidden: bool,
    pub transition: Transition,
    pub animation: Animation,
    pub unsupported: Vec<String>,
}

impl Slide {
    pub fn has_template_art(&self) -> bool {
        !self.scene.underlay.is_empty()
            || self
                .scene
                .suppressed_underlay
                .as_ref()
                .is_some_and(|a| !a.is_empty())
    }
    pub fn set_template_art_hidden(&mut self, hidden: bool) {
        if self.scene.suppressed_underlay.is_some() == hidden {
            return;
        }
        let scene = Arc::make_mut(&mut self.scene);
        if hidden {
            scene.suppressed_underlay = Some(std::mem::take(&mut scene.underlay));
        } else {
            scene.underlay = scene.suppressed_underlay.take().unwrap_or_default();
        }
    }
    pub(super) fn source_scene(&self) -> Option<&Scene> {
        self.original
            .as_ref()
            .map(|o| o.scene.as_ref())
            .or(self.template.as_deref())
    }
    pub(super) fn source_background(&self) -> u32 {
        self.original
            .as_ref()
            .map(|o| o.background)
            .or_else(|| self.template.as_ref()?.backdrop.as_ref()?.fill)
            .unwrap_or(0xffffff)
    }
    pub fn visual_objects(&self) -> impl Iterator<Item = &Shape> {
        self.backdrop()
            .into_iter()
            .chain(&self.scene.underlay)
            .chain(&self.scene.posters)
            .chain(&self.shapes)
            .filter(|s| !s.design.hidden)
    }
    pub fn notes(&self) -> &str {
        &self.scene.notes
    }
}
/// Presets which can be created, rotated, hit-tested and written natively.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BasicShape {
    Rectangle,
    Rounded,
    Ellipse,
    Triangle,
    Diamond,
    Hexagon,
    Arrow,
}
impl BasicShape {
    pub fn preset(self) -> &'static str {
        match self {
            Self::Rectangle => "rect",
            Self::Rounded => "roundRect",
            Self::Ellipse => "ellipse",
            Self::Triangle => "triangle",
            Self::Diamond => "diamond",
            Self::Hexagon => "hexagon",
            Self::Arrow => "rightArrow",
        }
    }
}
impl Shape {
    pub fn solid(kind: BasicShape, [x, y, w, h]: [f32; 4], color: u32) -> Self {
        let mut object = Self::textbox(x, y, w, h, "");
        object.fill = Some(color & 0xffffff);
        object.geom = match kind {
            BasicShape::Ellipse => Geometry::Ellipse,
            BasicShape::Triangle => Geometry::Triangle,
            _ => Geometry::Rect,
        };
        Arc::make_mut(&mut object.design).preset = kind.preset().into();
        object
    }
    pub fn can_fill(&self) -> bool {
        !self.design.locked && self.can_store_fill()
    }
    pub(super) fn can_store_fill(&self) -> bool {
        self.editable
            && (!self.design.locked || self.object_locked())
            && self.geom != Geometry::Line
            && self.image.is_none()
            && self.media.is_none()
            && self.design.group.is_none()
    }
    pub fn set_fill(&mut self, color: Option<u32>) {
        if self.can_fill() {
            self.fill = color.map(|v| v & 0xffffff);
            Arc::make_mut(&mut self.design).paint = None;
        }
    }
    pub fn rich_text(&self) -> Option<&RichText> {
        self.design
            .text
            .as_ref()
            .filter(|r| r.original == self.text && r.base == self.style)
    }
    pub fn shape_id(&self) -> u32 {
        self.design.id
    }
    pub fn can_edit_metadata(&self) -> bool {
        !self.metadata_read_only && !self.design.locked && self.media.is_none()
    }
    pub fn set_object_hidden(&mut self, hidden: bool) -> bool {
        if !self.can_toggle_visibility() || self.design.hidden == hidden {
            return false;
        }
        Arc::make_mut(&mut self.design).hidden = hidden;
        if let Some(stamp) = self.footer.as_mut() {
            stamp.omit_first = false;
            stamp.all = false;
        }
        true
    }
    pub(super) fn visibility_attr(&self) -> &'static str {
        if self.design.hidden {
            r#" hidden="1""#
        } else {
            ""
        }
    }
    pub fn object_name(&self) -> &str {
        let m = &self.design;
        if !m.name.is_empty() {
            &m.name
        } else if let Some(data) = self.graphic() {
            data.label()
        } else if m.group.is_some() {
            "组合"
        } else if self.media.is_some() {
            "媒体"
        } else if self.image.is_some() {
            "图片"
        } else if self.editable {
            "文本框"
        } else {
            "图形"
        }
    }
}

pub fn preset_vertices(k: &str) -> &'static [[f32; 2]] {
    match k {
        "triangle" => &[[0.5, 0.], [1., 1.], [0., 1.]],
        "rtTriangle" => &[[0., 0.], [1., 1.], [0., 1.]],
        "diamond" => &[[0.5, 0.], [1., 0.5], [0.5, 1.], [0., 0.5]],
        "parallelogram" => &[[0.2, 0.], [1., 0.], [0.8, 1.], [0., 1.]],
        "trapezoid" => &[[0., 0.], [1., 0.], [0.8, 1.], [0.2, 1.]],
        "hexagon" => &[
            [0.25, 0.],
            [0.75, 0.],
            [1., 0.5],
            [0.75, 1.],
            [0.25, 1.],
            [0., 0.5],
        ],
        "pentagon" => &[[0.5, 0.], [1., 0.38], [0.8, 1.], [0.2, 1.], [0., 0.38]],
        "homePlate" => &[[0., 0.], [0.9, 0.], [1., 0.5], [0.9, 1.], [0., 1.]],
        "chevron" => &[
            [0., 0.],
            [0.72, 0.],
            [1., 0.5],
            [0.72, 1.],
            [0., 1.],
            [0.28, 0.5],
        ],
        "rightArrow" | "leftArrow" | "stripedRightArrow" => &[
            [0., 0.25],
            [0.66, 0.25],
            [0.66, 0.],
            [1., 0.5],
            [0.66, 1.],
            [0.66, 0.75],
            [0., 0.75],
        ],
        "upArrow" | "downArrow" => &[
            [0.25, 1.],
            [0.25, 0.34],
            [0., 0.34],
            [0.5, 0.],
            [1., 0.34],
            [0.75, 0.34],
            [0.75, 1.],
        ],
        _ => &[[0., 0.], [1., 0.], [1., 1.], [0., 1.]],
    }
}

/// Even-odd point test in shape-local coordinates. Also used for the texture
/// clip so a fill and its click target share the same silhouette.
pub fn inside_polygon(points: &[[f32; 2]], [x, y]: [f32; 2]) -> bool {
    let Some(&last) = points.last() else {
        return false;
    };
    let [mut a, mut b] = last;
    let mut inside = false;
    for &[c, d] in points {
        if (b > y) != (d > y) && x < (c - a) * (y - b) / (d - b) + a {
            inside = !inside
        }
        a = c;
        b = d;
    }
    inside
}
