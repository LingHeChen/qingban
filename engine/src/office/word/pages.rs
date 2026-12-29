//! Header and footer parts own their relationships. Resolve only package-local
//! targets, and keep these stories separate from editable body paragraphs.
use super::*;
mod setup;
pub use setup::{PageBand, PageSetup};

pub(super) fn pictures(
    p: Node,
    pkg: &Package,
    rels: &Relations,
    cache: &mut HashMap<String, Picture>,
) -> Vec<Picture> {
    p.descendants()
        .filter(|&n| tag(n, "blip") || tag(n, "imagedata"))
        .filter_map(|b| picture(b, pkg, rels, cache))
        .collect()
}

pub(super) fn picture(
    b: Node,
    pkg: &Package,
    rels: &Relations,
    cache: &mut HashMap<String, Picture>,
) -> Option<Picture> {
    let path = attr(b, "embed")
        .or_else(|| rid(b))
        .and_then(|id| rels.get(id))?;
    if !cache.contains_key(path) {
        cache.insert(
            path.clone(),
            pkg.get(path).and_then(Picture::from_bytes).ok()?,
        );
    }
    let mut pic = cache.get(path)?.clone();
    if let Some(ext) = b
        .ancestors()
        .find(|&n| tag(n, "inline") || tag(n, "anchor"))
        .and_then(|n| child(n, "extent"))
    {
        pic.width = (number(ext, "cx").unwrap_or(1270000.) / 12700.).clamp(1., 4096.);
        pic.height = (number(ext, "cy").unwrap_or(1270000.) / 12700.).clamp(1., 4096.);
    }
    Some(pic)
}

fn page_field(field: &str) -> Option<char> {
    match field.split_whitespace().next()? {
        code if code.eq_ignore_ascii_case("PAGE") => Some('\u{1}'),
        code if code.eq_ignore_ascii_case("NUMPAGES") => Some('\u{2}'),
        _ => None,
    }
}

// Handle both forms of Word fields. Never evaluate instructions from the
// package. All fields other than page counters display their cached result.
fn band_text(p: Node) -> String {
    let mut text = String::new();
    let mut field = String::new();
    let mut replace = false;
    let mut skip_to = 0;
    for node in p
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().namespace() == p.tag_name().namespace())
    {
        if node.range().start < skip_to {
            continue;
        }
        match node.tag_name().name() {
            "del" | "drawing" | "pict" | "txbxContent" => skip_to = node.range().end,
            "fldSimple" if !replace => {
                if let Some(code) = attr(node, "instr").and_then(page_field) {
                    text.push(code);
                    skip_to = node.range().end;
                }
            }
            _ if !node.parent().is_some_and(|r| tag(r, "r")) => (),
            "fldChar" => match attr(node, "fldCharType") {
                Some("begin") => {
                    field.clear();
                    replace = false;
                }
                Some("separate") => {
                    if let Some(code) = page_field(&field) {
                        text.push(code);
                        replace = true;
                    }
                }
                Some("end") => replace = false,
                _ => (),
            },
            "instrText" => field.push_str(node.text().unwrap_or("")),
            "t" | "tab" | "br" | "cr" if !replace => text.push_str(piece(node)),
            _ => (),
        }
    }
    text
}

struct BandLine {
    text: String,
    images: Vec<Picture>,
    style: ParagraphStyle,
}
#[derive(Default)]
struct Band(Vec<BandLine>);
impl Band {
    fn read(
        pkg: &Package,
        path: &str,
        styles: &Styles,
        cache: &mut HashMap<String, Picture>,
    ) -> Result<Self> {
        let xml = pkg.xml(path)?;
        let doc = Document::parse(&xml)?;
        ensure!(
            matches!(doc.root_element().tag_name().name(), "hdr" | "ftr"),
            "页眉页脚格式错误"
        );
        let rels = pkg.rels(path).unwrap_or_default();
        let mut lines = Vec::new();
        for p in doc.descendants().filter(|&n| paragraph(n)).take(256) {
            let mut style = styles.paragraph(p);
            if let Some(pr) = pieces(p)
                .next()
                .and_then(|n| n.parent())
                .and_then(|n| child(n, "rPr"))
            {
                styles.run(pr, &mut style.run, &mut style.fonts);
            }
            let images = pictures(p, pkg, &rels, cache);
            let text = band_text(p);
            if let Some(c) = text.chars().next() {
                style.run.font = style.fonts.at(c, style.run.font);
            }
            lines.push(BandLine {
                text,
                images,
                style,
            });
        }
        if lines.iter().all(|l| {
            l.text.trim().is_empty()
                && l.images.is_empty()
                && l.style.top.is_none()
                && l.style.bottom.is_none()
        }) {
            lines.clear();
        }
        Ok(Self(lines))
    }
    fn place(
        &self,
        x: f32,
        start: f32,
        w: f32,
        max_height: f32,
        footer: bool,
    ) -> (f32, Vec<PageItem>) {
        let mut items = vec![];
        let mut y = 0.;
        for line in &self.0 {
            let st = &line.style;
            let h = if line.text.is_empty() && !line.images.is_empty() {
                0.
            } else {
                st.run.size * 1.3
            };
            let mut height = h;
            let mut width = 0_f32;
            let mut pics = vec![];
            for pic in &line.images {
                let k = ((w - width) / pic.width)
                    .min(max_height / pic.height)
                    .min(1.);
                if k <= 0. {
                    break;
                }
                let (pw, ph) = (k * pic.width, k * pic.height);
                pics.push((pic, pw, ph));
                width += pw;
                height = height.max(ph);
            }
            let before = st.before.unwrap_or(0.) + st.top.map_or(0., |(r, s)| r.width + s);
            let after = st.after.unwrap_or(0.) + st.bottom.map_or(0., |(r, s)| r.width + s);
            if y + before + height + after > max_height + 0.01 {
                break;
            }
            if let Some((r, _)) = st.top {
                items.push(PageItem::rule([x, y, w, r.width], r.color));
            }
            y += before;
            let mut left = x + match st.run.align {
                Align::Center if line.text.is_empty() => (w - width) * 0.5,
                Align::Right if line.text.is_empty() => w - width,
                _ => 0.,
            };
            for (pic, pw, ph) in pics {
                items.push(PageItem {
                    rect: [left, y + height - ph, pw, ph],
                    content: PageContent::Image(pic.clone()),
                });
                left += pw;
            }
            if !line.text.is_empty() && w > width {
                items.push(PageItem {
                    rect: [left, y + height - h, w - width, h],
                    content: PageContent::Text(line.text.clone(), st.run),
                });
            }
            y += height;
            if let Some((r, space)) = st.bottom {
                items.push(PageItem::rule([x, y + space, w, r.width], r.color));
            }
            y += after;
        }
        let shift = if footer { start - y } else { start };
        for item in &mut items {
            item.rect[1] += shift;
        }
        (y, items)
    }
}

/// Settings of one section, including the three header/footer variants.
/// Their images and linked stories are shared between consecutive sections.
#[derive(Default)]
pub struct Section {
    pub page_size: Option<[f32; 2]>,
    pub margins: Option<[f32; 4]>,
    pub(super) grid: Option<f32>,
    columns: usize,
    space: f32,
    continuous: bool,
    bands: [[Arc<Band>; 2]; 3],
    first: bool,
    even: bool,
    distance: [f32; 2],
}

pub struct PageItem {
    pub rect: [f32; 4],
    pub content: PageContent,
}
pub enum PageContent {
    Image(Picture),
    Text(String, Style),
    Rule(u32),
}
impl PageItem {
    fn rule(rect: [f32; 4], color: u32) -> Self {
        Self {
            rect,
            content: PageContent::Rule(color),
        }
    }
}
pub struct PageLayout {
    pub(super) size: [f32; 2],
    /// Effective body margins in top, right, bottom, left order.
    pub margins: [f32; 4],
    pages: [Vec<PageItem>; 3],
    first: bool,
    even: bool,
}
impl PageLayout {
    pub fn items(&self, page: usize) -> &[PageItem] {
        self.items_in_section(page, 0)
    }
    pub fn items_in_section(&self, page: usize, first: usize) -> &[PageItem] {
        &self.pages[if page == first && self.first {
            1
        } else if page % 2 == 1 && self.even {
            2
        } else {
            0
        }]
    }
    pub fn text(text: &str, page: usize, count: usize) -> String {
        text.replace('\u{1}', &(page + 1).to_string())
            .replace('\u{2}', &count.to_string())
    }
}
impl Section {
    /// The current section ends at the paragraph carrying its sectPr.
    /// Only the final section gets its properties from the body element.
    pub fn ranges<'a>(&'a self, lines: &'a [Paragraph]) -> Vec<(Range<usize>, &'a Section)> {
        let mut result: Vec<(Range<usize>, &Section)> = vec![];
        let mut start = 0;
        for chunk in lines.split_inclusive(|p| p.section_end.is_some()) {
            if chunk.is_empty() {
                continue;
            }
            let end = start + chunk.len();
            let section = chunk
                .last()
                .and_then(|p| p.section_end.as_deref())
                .unwrap_or(self);
            if let Some((prev, previous)) = result.last_mut()
                && section.continuous
                && section.page_size == previous.page_size
                && section.margins == previous.margins
                && section.columns == previous.columns
                && section.space == previous.space
            {
                prev.end = end;
            } else {
                result.push((start..end, section));
            }
            start = end;
        }
        result
    }

    /// All positions in points. Limit the count for malformed narrow pages.
    pub fn columns(&self, width: f32) -> (usize, f32, f32) {
        let count = self
            .columns
            .clamp(1, 45)
            .min((width / 18.).floor().max(1.) as usize);
        let space = self.space.min(width / (2. * count as f32));
        let column = (width - space * (count - 1) as f32) / count as f32;
        (count, column, column + space)
    }
    pub(super) fn read(
        pkg: &Package,
        section: Option<Node>,
        styles: &Styles,
        rels: &Relations,
        cache: &mut HashMap<String, Picture>,
        previous: Option<&Self>,
    ) -> Self {
        let mut out = Self::default();
        if let Some(previous) = previous {
            out.bands = previous.bands.clone();
            out.page_size = previous.page_size;
            out.margins = previous.margins;
            out.distance = previous.distance;
        }
        let Some(s) = section else { return out };
        out.page_size = child(s, "pgSz")
            .and_then(|p| {
                let (mut w, mut h) = (number(p, "w")? / 20., number(p, "h")? / 20.);
                if attr(p, "orient") == Some("landscape") && w < h {
                    std::mem::swap(&mut w, &mut h);
                }
                ((144.0..=2880.0).contains(&w) && (144.0..=2880.0).contains(&h)).then_some([w, h])
            })
            .or(out.page_size);
        out.margins = child(s, "pgMar")
            .and_then(|n| {
                let edges = [
                    number(n, "top")?,
                    number(n, "right")?,
                    number(n, "bottom")?,
                    number(n, "left")?,
                ];
                Some(edges.map(|v| v.abs() / 20.))
            })
            .or(out.margins);
        out.continuous = child(s, "type").and_then(|t| attr(t, "val")) == Some("continuous");
        if let Some(cols) = child(s, "cols") {
            out.columns = number(cols, "num").unwrap_or(1.).clamp(1., 45.) as usize;
            out.space = (number(cols, "space").unwrap_or(720.) / 20.).clamp(0., 720.);
        }
        out.grid = child(s, "docGrid")
            .filter(|n| {
                matches!(
                    attr(*n, "type"),
                    Some("lines" | "linesAndChars" | "snapToChars")
                )
            })
            .and_then(|g| number(g, "linePitch"))
            .map(|v| v / 20.)
            .filter(|v| (1.0..=144.).contains(v));
        out.first = child(s, "titlePg").is_some_and(enabled);
        out.even = styles.even_odd;
        out.distance = ["header", "footer"].map(|attr| {
            child(s, "pgMar")
                .and_then(|n| number(n, attr))
                .unwrap_or(720.)
                .max(0.)
                / 20.
        });
        for n in s
            .children()
            .filter(|&n| tag(n, "headerReference") || tag(n, "footerReference"))
            .take(6)
        {
            let slot = match attr(n, "type") {
                Some("first") => 1,
                Some("even") => 2,
                _ => 0,
            };
            if let Some(path) = rid(n).and_then(|id| rels.get(id))
                && let Ok(band) = Band::read(pkg, path, styles, cache)
            {
                out.bands[slot][usize::from(tag(n, "footerReference"))] = Arc::new(band);
            }
        }
        out
    }

    pub fn layout(&self, [w, h]: [f32; 2], mut margins: [f32; 4]) -> PageLayout {
        let x = margins[3];
        let width = (w - x - margins[1]).max(1.);
        let mut pages = std::array::from_fn(|_| Vec::new());
        for (slot, pair) in self.bands.iter().enumerate() {
            if (slot == 1 && !self.first) || (slot == 2 && !self.even) {
                continue;
            }
            for (i, band) in pair.iter().enumerate() {
                if band.0.is_empty() {
                    continue;
                }
                let dist = self.distance[i].min(h * 0.25);
                let start = if i == 0 { dist } else { h - dist };
                let (height, items) =
                    band.place(x, start, width, (h * 0.45 - dist).max(0.), i == 1);
                if !items.is_empty()
                    && (dist + height).max(margins[i * 2]) + margins[(1 - i) * 2] <= h - 72.
                {
                    margins[i * 2] = margins[i * 2].max(dist + height);
                    pages[slot].extend(items);
                }
            }
        }
        PageLayout {
            size: [w, h],
            margins,
            pages,
            first: self.first,
            even: self.even,
        }
    }
}
