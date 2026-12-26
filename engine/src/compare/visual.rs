//! Stable, read-only page snapshots. Native page handles are opened on and
//! confined to the worker thread. Only the requested pair needs full rasters.
mod align;
mod export;
mod layout;
mod pixels;
use super::*;
use crate::{
    native::{Page, Pdf},
    office::Package,
    printing,
};
pub use align::align;
pub(super) use align::ordered;
pub use export::export_pdf;

pub enum Input {
    Pdf(SearchSource),
    Word {
        source: Arc<printing::Source>,
        settings: Box<printing::Settings>,
        extra: Box<(Package, Vec<Option<usize>>)>,
    },
}

pub struct Prepared {
    pub text: Result<Document>,
    pub book: Result<Book>,
}

pub struct WordBook {
    pub(super) source: Arc<printing::Source>,
    pub(super) plan: printing::Plan,
    pub(super) package: Package,
    pub(super) origins: Vec<Option<usize>>,
}

pub enum Book {
    Pdf(Pdf),
    Word(Box<WordBook>),
}

impl Input {
    pub fn capture(body: &Body) -> Result<Self> {
        Ok(match body {
            Body::Word(doc) => Self::Word {
                source: printing::Source::capture(body, None, Default::default())?,
                settings: Box::new(printing::Settings::for_body(body)),
                extra: Box::new(doc.comparison_source()),
            },
            Body::Pdf(pdf) => Self::Pdf(Source::pdf(pdf)?),
            _ => bail!("请选择 Word 或 PDF 文件"),
        })
    }

    /// Failure to extract text from a scan must never disable page comparison.
    pub fn prepare(self, stop: &AtomicBool) -> Result<Prepared> {
        check(stop)?;
        Ok(match self {
            Self::Pdf(input) => {
                let pdf = input.comparison_pdf(stop)?;
                Prepared {
                    text: Document::pdf(&pdf, stop),
                    book: Ok(Book::Pdf(pdf)),
                }
            }
            Self::Word {
                source,
                settings,
                extra,
            } => {
                let printing::Source::Word(lines, _) = source.as_ref() else {
                    bail!("无法读取 Word 结构")
                };
                let text = Source::word(lines).and_then(|s| s.read(stop));
                let (package, origins) = *extra;
                let book = printing::Plan::create(source.clone(), *settings, String::new(), stop)
                    .map(|plan| {
                        Book::Word(Box::new(WordBook {
                            source,
                            plan,
                            package,
                            origins,
                        }))
                    });
                Prepared { text, book }
            }
        })
    }
}

pub(super) fn check(stop: &AtomicBool) -> Result<()> {
    ensure!(!stop.load(Relaxed), "已取消比对");
    Ok(())
}

impl Book {
    pub fn pages(&self) -> usize {
        match self {
            Self::Pdf(pdf) => pdf.pages.len(),
            Self::Word(w) => w.plan.pages(),
        }
    }
    pub fn printable(&self) -> bool {
        match self {
            Self::Pdf(pdf) => pdf.printable(),
            Self::Word(_) => true,
        }
    }
    pub fn page(&self, index: usize, stop: &AtomicBool) -> Result<Page> {
        check(stop)?;
        ensure!(index < self.pages(), "页码超出文档范围");
        match self {
            Self::Pdf(pdf) => Ok(pdf.pages[index].clone()),
            Self::Word(w) => {
                let data = w.plan.render(&[index], stop, |_| {})?;
                Pdf::read(&data)?
                    .pages
                    .into_iter()
                    .next()
                    .context("Word 页面为空")
            }
        }
    }
    pub fn word_part(&self, page: usize) -> Option<usize> {
        let Self::Word(w) = self else { return None };
        let end = w.origins.len();
        if end == 0 {
            return None;
        }
        let (mut lo, mut hi) = (0, end);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if w.plan.start_page(mid) < page {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        Some(if lo < end && w.plan.start_page(lo) == page {
            lo
        } else {
            lo.saturating_sub(1)
        })
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct Pair {
    pub pages: [Option<usize>; 2],
    /// An explicit reorder, not a shift caused by an insertion.
    pub moved: bool,
}

impl Pair {
    pub fn label(self) -> String {
        match self.pages {
            [Some(a), Some(b)] if a == b => format!("第 {} 页", a + 1),
            [Some(a), Some(b)] => format!("原第 {} 页 → 第 {} 页", a + 1, b + 1),
            [Some(a), None] => format!("原第 {} 页", a + 1),
            [None, Some(b)] => format!("修订第 {} 页", b + 1),
            _ => String::new(),
        }
    }
}

/// All bounds are in points, relative to the top-left of a common canvas.
#[derive(Clone, Debug)]
pub struct Region {
    pub rect: [f32; 4],
    pub pixels: usize,
    /// Draw a box only where that document actually contains changed ink.
    pub visible: [bool; 2],
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    pub bounds: Option<[usize; 4]>,
    pub grid: Vec<[usize; 2]>,
    /// Broad, flat fills in reading order. An untagged PDF may preserve
    /// table shading even when it has no grid lines or table semantics.
    pub fills: Vec<u32>,
    pub bands: usize,
    pub columns: usize,
    pub header: bool,
    pub footer: bool,
}

#[derive(Clone, Debug)]
pub struct Summary {
    pub pair: Pair,
    pub sizes: [Option<[f32; 2]>; 2],
    pub parts: [Option<usize>; 2],
    pub canvas: [f32; 2],
    pub regions: Vec<Region>,
    pub layouts: [Option<Layout>; 2],
}

impl Summary {
    pub fn resized(&self) -> bool {
        matches!(self.sizes,[Some(a),Some(b)] if (a[0]-b[0]).abs()>0.5 || (a[1]-b[1]).abs()>0.5)
    }
    pub fn changed(&self) -> bool {
        self.pair.moved
            || self.pair.pages.contains(&None)
            || !self.regions.is_empty()
            || self.resized()
    }
    pub fn description(&self) -> String {
        match self.pair.pages {
            [None, Some(_)] => "新增页".into(),
            [Some(_), None] => "删除页".into(),
            _ => {
                let mut out = Vec::new();
                if self.pair.moved {
                    out.push("页序调整".into());
                }
                if self.resized() {
                    out.push("尺寸变化".into());
                }
                if !self.regions.is_empty() {
                    out.push(format!("{} 处变化", self.regions.len()));
                }
                if out.is_empty() {
                    "页面一致".into()
                } else {
                    out.join(" · ")
                }
            }
        }
    }
    pub fn summary(&self) -> String {
        let mut line = format!("{}    {}", self.pair.label(), self.description());
        if self.resized() {
            for [w, h] in self.sizes.into_iter().flatten() {
                let _ = write!(line, "    {w:.1} × {h:.1} pt");
            }
        }
        if !self.regions.is_empty() {
            let [w, h] = self.canvas;
            let mut zones = [false; 9];
            for r in &self.regions {
                let [x, y, rw, rh] = r.rect;
                let col = (((x + rw / 2.) / w * 3.) as usize).min(2);
                let row = (((y + rh / 2.) / h * 3.) as usize).min(2);
                zones[row * 3 + col] = true;
            }
            let mut labels = Vec::new();
            for (i, name) in [
                "左上", "上部", "右上", "左侧", "中部", "右侧", "左下", "下部", "右下",
            ]
            .into_iter()
            .enumerate()
            {
                if zones[i] {
                    labels.push(name);
                }
            }
            let _ = write!(line, "    {}", labels.join("、"));
        }
        line
    }
}

pub struct Raster {
    pub size: [usize; 2],
    pub rgba: Vec<u8>,
}
pub struct Frame {
    pub summary: Summary,
    pub images: [Option<Raster>; 2],
    mask: Vec<u8>,
    stride: usize,
}

impl Frame {
    pub fn render(books: &[Book; 2], pair: Pair, stop: &AtomicBool) -> Result<Self> {
        let [a, b] = pair.pages;
        let pages = [
            a.map(|i| books[0].page(i, stop)).transpose()?,
            b.map(|i| books[1].page(i, stop)).transpose()?,
        ];
        let sizes = pages.each_ref().map(|p| p.as_ref().map(Page::size));
        let canvas =
            std::array::from_fn(|i| sizes.iter().flatten().map(|s| s[i]).fold(0f32, f32::max));
        let longest = canvas[0].max(canvas[1]);
        ensure!(longest.is_finite() && longest > 0., "无法确定页面大小");
        let scale = 1600. / longest;
        let mut images = [None, None];
        for (i, p) in pages.into_iter().enumerate() {
            check(stop)?;
            if let Some(p) = p {
                let (size, rgba) = p.render((p.size()[0] * scale).round().max(1.) as usize)?;
                images[i] = Some(Raster { size, rgba });
            }
        }
        let mut summary = Summary {
            pair,
            sizes,
            parts: std::array::from_fn(|s| pair.pages[s].and_then(|i| books[s].word_part(i))),
            canvas,
            regions: vec![],
            layouts: [None, None],
        };
        let (mask, stride) = pixels::compare(&images, &mut summary, stop)?;
        Ok(Self {
            summary,
            images,
            mask,
            stride,
        })
    }

    /// Blend the changed ink, leaving the rest of the page untouched.
    /// The UI and the export use the same markings.
    pub fn marked(&self, side: usize) -> Option<Raster> {
        let raw = self.images.get(side)?.as_ref()?;
        if self.mask.is_empty() || self.summary.regions.is_empty() {
            return None;
        }
        let mut rgba = raw.rgba.clone();
        let accent = if side == 0 {
            [221u16, 52, 48]
        } else {
            [0, 146, 108]
        };
        for (row, mask) in rgba
            .chunks_exact_mut(4 * raw.size[0])
            .zip(self.mask.chunks_exact(self.stride))
        {
            for (pixel, &ink) in row.chunks_exact_mut(4).zip(mask) {
                // Never paint the opposite document's missing letters into blank paper.
                if ink == 0 || pixel[..3].iter().all(|v| *v >= 198) {
                    continue;
                }
                let weight = 27;
                for k in 0..3 {
                    pixel[k] =
                        ((u16::from(pixel[k]) * (100 - weight) + accent[k] * weight) / 100) as u8;
                }
            }
        }
        Some(Raster {
            size: raw.size,
            rgba,
        })
    }
}
