//! Anchored pictures. Coordinates and text exclusions are in
//! document points until the editor scales them to the viewport.
use super::*;
#[derive(Clone)]
pub struct Floating {
    pic: Picture,
    horizontal: Axis,
    vertical: Axis,
    space: [f32; 4],
    wrap: bool,
    side: Side,
}
#[derive(Clone, Copy)]
enum Reference {
    Page,
    Margin,
    /// The current column horizontally, or the paragraph origin vertically.
    Flow,
}

#[derive(Clone, Copy)]
struct Axis {
    reference: Reference,
    offset: f32,
    align: f32,
}

impl Axis {
    fn read(anchor: Node, horizontal: bool) -> Option<Self> {
        let node = child(anchor, if horizontal { "positionH" } else { "positionV" })?;
        let reference = match attr(node, "relativeFrom")? {
            "page" => Reference::Page,
            "margin" => Reference::Margin,
            "column" if horizontal => Reference::Flow,
            "paragraph" | "line" if !horizontal => Reference::Flow,
            _ => return None,
        };
        let (offset, align) = if let Some(n) = child(node, "posOffset") {
            (n.text()?.trim().parse::<i32>().ok()? as f32 / 12700., 0.)
        } else {
            let align = match (horizontal, child(node, "align")?.text()?.trim()) {
                (true, "left") | (false, "top") => 0.,
                (_, "center") => 0.5,
                (true, "right") | (false, "bottom") => 1.,
                _ => return None,
            };
            (0., align)
        };
        Some(Self {
            reference,
            offset,
            align,
        })
    }

    fn position(self, paper: f32, [near, far]: [f32; 2], flow: [f32; 2], extent: f32) -> f32 {
        let [start, span] = match self.reference {
            Reference::Page => [0., paper],
            Reference::Margin => [near, paper - near - far],
            Reference::Flow => flow,
        };
        start + self.offset + (span - extent) * self.align
    }
}
#[derive(Clone, Copy)]
enum Side {
    Both,
    Left,
    Right,
    Largest,
    Neither,
}

#[derive(Clone)]
pub struct PlacedImage {
    pub rect: [f32; 4],
    pub pic: Picture,
    exclude: Option<[f32; 4]>,
}

impl Floating {
    pub(super) fn read(b: Node, pic: &Picture) -> Option<Self> {
        let anchor = b.ancestors().find(|&n| tag(n, "anchor"))?;
        let horizontal = Axis::read(anchor, true)?;
        let vertical = Axis::read(anchor, false)?;
        let gap = |name| (number(anchor, name).unwrap_or(0.) / 12700.).clamp(0., 2880.);
        let wrap = anchor.children().find(|&n| {
            tag(n, "wrapSquare")
                || tag(n, "wrapTight")
                || tag(n, "wrapThrough")
                || tag(n, "wrapTopAndBottom")
        });
        let side = match wrap.and_then(|n| attr(n, "wrapText")) {
            Some("left") => Side::Left,
            Some("right") => Side::Right,
            Some("largest") => Side::Largest,
            _ if wrap.is_some_and(|n| tag(n, "wrapTopAndBottom")) => Side::Neither,
            _ => Side::Both,
        };
        Some(Self {
            pic: pic.clone(),
            horizontal,
            vertical,
            space: [gap("distT"), gap("distR"), gap("distB"), gap("distL")],
            wrap: wrap.is_some(),
            side,
        })
    }
    pub fn place(&self, left: f32, top: f32, width: f32) -> PlacedImage {
        self.place_at([left, top, width], top, None)
    }
    fn place_at(
        &self,
        [left, top, width]: [f32; 3],
        paragraph_y: f32,
        page: Option<&PageLayout>,
    ) -> PlacedImage {
        let [w, h] = page.map_or([left * 2. + width, top * 2.], |p| p.size);
        let [mt, mr, mb, ml] = page.map_or([top, left, top, left], |p| p.margins);
        let x = self
            .horizontal
            .position(w, [ml, mr], [left, width], self.pic.width);
        let y = self
            .vertical
            .position(h, [mt, mb], [paragraph_y, 0.], self.pic.height);
        let [t, r, b, l] = self.space;
        let rect = [x, y, self.pic.width, self.pic.height];
        let exclude = self.wrap.then(|| {
            let (mut start, mut end) = (x - l, x + self.pic.width + r);
            let prefer_left = start - left >= left + width - end;
            match self.side {
                Side::Left => end = left + width,
                Side::Right => start = left,
                Side::Largest if prefer_left => end = left + width,
                Side::Largest => start = left,
                Side::Neither => {
                    start = left;
                    end = left + width;
                }
                Side::Both => {}
            }
            [start, y - t, end, y + self.pic.height + b]
        });
        PlacedImage {
            rect,
            pic: self.pic.clone(),
            exclude,
        }
    }
}

#[derive(Clone, Default)]
pub struct Exclusions(Vec<[f32; 4]>);
impl Paragraph {
    /// Resolve anchors against the destination frame. Do not commit them to
    /// the page until the paragraph's keep and break rules have been applied.
    pub fn anchors(
        &self,
        existing: &[PlacedImage],
        column: [f32; 3],
        y: f32,
    ) -> (Vec<PlacedImage>, Exclusions) {
        self.anchors_on_page(existing, column, y, None)
    }

    /// Use the actual sheet size and margins for Word alignment. Offsets
    /// relative to a paragraph must move with it after pagination.
    pub fn anchors_on_page(
        &self,
        existing: &[PlacedImage],
        column: [f32; 3],
        y: f32,
        page: Option<&PageLayout>,
    ) -> (Vec<PlacedImage>, Exclusions) {
        let added: Vec<_> = self
            .floating
            .iter()
            .map(|p| p.place_at(column, y, page))
            .collect();
        let cuts = Exclusions::new(existing.iter().chain(&added), column[0] + self.inset(), y);
        (added, cuts)
    }
}

impl Exclusions {
    pub fn new<'a>(images: impl IntoIterator<Item = &'a PlacedImage>, x: f32, y: f32) -> Self {
        let mut cuts: Vec<_> = images
            .into_iter()
            .filter_map(|im| im.exclude)
            .filter(|&[_, _, r, b]| b > y && r > x)
            .take(128)
            .map(|[l, t, r, b]| [l - x, t - y, r - x, b - y])
            .collect();
        cuts.sort_by(|a, b| a[0].total_cmp(&b[0]));
        Self(cuts)
    }
    pub fn scaled(&self, s: f32) -> Self {
        Self(self.0.iter().map(|c| c.map(|v| v * s)).collect())
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// Return the free interval for this pen, plus the next pen to try on
    /// this line. No insertion is made in the underlying string.
    pub fn slot(&self, mut x: f32, y: f32, w: f32, h: f32) -> (f32, f32, Option<f32>) {
        for &[l, t, r, b] in &self.0 {
            if t >= y + h - 0.01 || b <= y + 0.01 || r <= x + 0.01 || l >= w {
                continue;
            }
            if l > x + 0.01 {
                return (x, l, (r + h < w).then_some(r));
            }
            x = x.max(r);
        }
        (x, w, None)
    }
}
