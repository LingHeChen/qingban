//! Page/margin positioned pictures. Coordinates and text exclusions are in
//! document points until the editor scales them to the viewport.
use super::*;
#[derive(Clone)]
pub struct Floating {
    pic: Picture,
    offset: [f32; 2],
    from_margin: [bool; 2],
    space: [f32; 4],
    wrap: bool,
    side: Side,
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
        let axis = |name| {
            let n = child(anchor, name)?;
            let from_margin = match attr(n, "relativeFrom")? {
                "page" => false,
                "margin" | "column" => true,
                _ => return None,
            };
            let pos = child(n, "posOffset")?.text()?.parse::<i32>().ok()? as f32 / 12700.;
            Some((pos, from_margin))
        };
        let (x, left) = axis("positionH")?;
        let (y, top) = axis("positionV")?;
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
            offset: [x, y],
            from_margin: [left, top],
            space: [gap("distT"), gap("distR"), gap("distB"), gap("distL")],
            wrap: wrap.is_some(),
            side,
        })
    }
    pub fn place(&self, left: f32, top: f32, width: f32) -> PlacedImage {
        let [dx, dy] = self.offset;
        let x = if self.from_margin[0] { dx + left } else { dx };
        let y = if self.from_margin[1] { dy + top } else { dy };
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
        [left, top, width]: [f32; 3],
        y: f32,
    ) -> (Vec<PlacedImage>, Exclusions) {
        let added: Vec<_> = self
            .floating
            .iter()
            .map(|p| p.place(left, top, width))
            .collect();
        let cuts = Exclusions::new(existing.iter().chain(&added), left + self.inset(), y);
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
