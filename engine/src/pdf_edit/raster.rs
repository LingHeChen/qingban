//! Render the current crop box, rotation, notes and edited content through the
//! same platform renderer as the PDF viewer. Native pages stay on one thread.
use super::*;
use image::{
    ExtendedColorType, ImageEncoder,
    codecs::{
        jpeg::{JpegEncoder, PixelDensity},
        png::{CompressionType, FilterType, PngEncoder},
    },
};
use std::{
    fs::File,
    io::{self, BufWriter, Write},
    path::Path,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

const MAX_EDGE: usize = 4096;
const MAX_JOINED_PIXELS: usize = 32_000_000;
const MAX_HEIGHT: usize = 65_500;

impl Page {
    fn requested_width(&self, dpi: u16) -> usize {
        (self.size()[0] * (f32::from(dpi) / 72.)).round().max(1.) as usize
    }

    /// Keep preview, export estimates and the native allocation identical.
    pub(crate) fn render_size(&self, width: usize) -> [usize; 2] {
        let [w, h] = self.size();
        let scale = (width as f32 / w).min(MAX_EDGE as f32 / w.max(h));
        [w, h].map(|n| (n * scale).round().max(1.) as usize)
    }
}

/// Pages are zero-based, unique and in the current document order.
/// A missing JPEG quality selects lossless PNG.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageExport {
    pub pages: Vec<usize>,
    pub joined: bool,
    pub dpi: u16,
    pub jpeg: Option<u8>,
    pub grayscale: bool,
}

pub struct ImageRenderer {
    pdf: Pdf,
    // A print preview renders only the chosen pages. Retain their original
    // numbers for filenames and navigation, even for a disjoint range.
    printed: Option<Vec<usize>>,
}

pub struct PreviewTile {
    pub output_size: [usize; 2],
    pub size: [usize; 2],
    pub rgba: Vec<u8>,
}

pub struct ImagePreview {
    pub tiles: Vec<PreviewTile>,
    pub output_size: [usize; 2],
    pub capped: bool,
}

impl SearchSource {
    /// Construct this on the worker, never on the editor thread.
    pub fn image_renderer(self, stop: &AtomicBool) -> Result<ImageRenderer> {
        let pdf = self.comparison_pdf(stop)?;
        ensure!(pdf.printable(), "此 PDF 限制打印，无法输出为图片");
        Ok(ImageRenderer { pdf, printed: None })
    }
}

fn active(stop: &AtomicBool) -> Result<()> {
    ensure!(!stop.load(Ordering::Relaxed), "已取消图片导出");
    Ok(())
}

struct Layout {
    sizes: Vec<[usize; 2]>,
    joined_size: [usize; 2],
    capped: bool,
}

impl ImageRenderer {
    /// Open a reviewed, in-memory print result on the image worker. No
    /// intermediate file, re-pagination or second formula evaluation.
    pub fn from_print(data: Vec<u8>, pages: Vec<usize>, stop: &AtomicBool) -> Result<Self> {
        active(stop)?;
        ensure!(
            data.len() <= 256 * 1024 * 1024,
            "所选打印内容超过 256 MiB，请分批导出"
        );
        ensure!(
            !pages.is_empty()
                && pages.len() <= crate::printing::MAX_OUTPUT_PAGES
                && pages.last() != Some(&usize::MAX)
                && pages.windows(2).all(|p| p[0] < p[1]),
            "请按打印预览页码重新选择范围"
        );
        let pdf = transaction::reopen(data)?;
        active(stop)?;
        ensure!(
            pdf.pages.len() == pages.len(),
            "生成的页面与预览页数不符，请重新选择页码"
        );
        ensure!(
            pdf.printable() && pdf.pages.iter().all(Page::copyable),
            "该内容限制输出为图片"
        );
        Ok(Self {
            pdf,
            printed: Some(pages),
        })
    }

    fn page(&self, index: usize) -> Result<&Page> {
        let at = match &self.printed {
            Some(numbers) => numbers
                .binary_search(&index)
                .ok()
                .context("页码不在已选打印范围内")?,
            None => index,
        };
        self.pdf.pages.get(at).context("页码已变化，请重新选择")
    }

    fn layout(&self, plan: &ImageExport, stop: &AtomicBool) -> Result<Layout> {
        let limit = crate::printing::MAX_OUTPUT_PAGES;
        ensure!(
            (1..=limit).contains(&plan.pages.len()),
            "请选择 1 至 {limit} 页"
        );
        ensure!(
            plan.pages.windows(2).all(|pair| pair[0] < pair[1]),
            "请按文档页序输出，每页只选一次"
        );
        ensure!((72..=300).contains(&plan.dpi), "请选择 72 至 300 DPI");
        ensure!(
            plan.jpeg.is_none_or(|q| (1..=100).contains(&q)),
            "JPG 品质应在 1 至 100 之间"
        );
        let mut sizes = Vec::with_capacity(plan.pages.len());
        let mut width = 0;
        let mut height = 0;
        let mut capped = false;
        for &index in &plan.pages {
            active(stop)?;
            let page = self.page(index)?;
            ensure!(page.copyable(), "第 {} 页限制复制", index + 1);
            let [w, h] = page.size();
            let scale = f32::from(plan.dpi) / 72.;
            capped |= (w.max(h) * scale).round() > MAX_EDGE as f32;
            let size = page.render_size(page.requested_width(plan.dpi));
            sizes.push(size);
            width = width.max(size[0]);
            height += size[1];
            if plan.joined {
                ensure!(
                    height <= MAX_HEIGHT && height * width <= MAX_JOINED_PIXELS,
                    "长图过大，请降低清晰度、减少页数或改用逐页输出"
                );
            }
        }
        Ok(Layout {
            sizes,
            joined_size: [width, height],
            capped,
        })
    }

    /// Only rasterise one page in separate mode. For a long preview use
    /// individual, small textures so the GPU never receives a giant strip.
    pub fn preview(
        &self,
        plan: &ImageExport,
        at: usize,
        stop: &AtomicBool,
    ) -> Result<ImagePreview> {
        let layout = self.layout(plan, stop)?;
        let (range, output_size) = if plan.joined {
            (0..plan.pages.len(), layout.joined_size)
        } else {
            let size = *layout.sizes.get(at).context("预览页已变化")?;
            (at..at + 1, size)
        };
        let [width, height] = output_size;
        let scale = (448. / width as f32)
            .min((2_000_000. / (width * height) as f32).sqrt())
            .min(1.);
        let mut tiles = Vec::with_capacity(range.len());
        for i in range {
            active(stop)?;
            let page = self.page(plan.pages[i])?;
            let actual = layout.sizes[i];
            let (size, mut rgba) =
                page.render((actual[0] as f32 * scale).round().max(1.) as usize)?;
            if plan.grayscale {
                for px in rgba.chunks_exact_mut(4) {
                    let gray = luma(px);
                    px[..3].fill(gray);
                }
            }
            tiles.push(PreviewTile {
                output_size: actual,
                size,
                rgba,
            });
        }
        active(stop)?;
        Ok(ImagePreview {
            tiles,
            output_size,
            capped: layout.capped,
        })
    }

    pub fn stage(
        &self,
        folder: &Path,
        plan: &ImageExport,
        stop: &AtomicBool,
        completed: &AtomicUsize,
    ) -> Result<PageFiles> {
        let layout = self.layout(plan, stop)?;
        ensure!(folder.is_dir(), "请选择有效的输出目录");
        let stage = tempfile::Builder::new()
            .prefix(".qingban-pictures-")
            .tempdir_in(folder)
            .context("无法创建临时目录，请检查写入权限")?;
        let largest = self
            .printed
            .as_deref()
            .and_then(|p| p.last())
            .map_or(self.pdf.pages.len(), |p| p + 1);
        let digits = largest.to_string().len().max(3);
        let ext = if plan.jpeg.is_some() { "jpg" } else { "png" };
        let channels = if plan.grayscale { 1 } else { 3 };
        let [width, height] = layout.joined_size;
        let mut strip = Vec::new();
        if plan.joined {
            let bytes = width * height * channels;
            strip
                .try_reserve_exact(bytes)
                .context("内存不足，请降低清晰度或改用逐页输出")?;
            strip.resize(bytes, 255);
        }
        let mut top = 0;
        for (i, &index) in plan.pages.iter().enumerate() {
            active(stop)?;
            let ordinal = index + 1;
            let page = self.page(index)?;
            let (size, mut rgba) = page
                .render(page.requested_width(plan.dpi))
                .with_context(|| format!("无法渲染第 {ordinal} 页"))?;
            ensure!(
                size == layout.sizes[i],
                "第 {ordinal} 页尺寸已变化，已停止输出"
            );
            active(stop)?;
            let [w, h] = size;
            // PDFKit and PDFium render onto white. Pack in place before
            // copying into the strip so we never keep multiple full pages.
            let rgb = pack(&mut rgba, plan.grayscale);
            if plan.joined {
                let x = (width - w) / 2;
                for (y, row) in rgb.chunks_exact(w * channels).enumerate() {
                    let start = ((top + y) * width + x) * channels;
                    strip[start..start + row.len()].copy_from_slice(row);
                }
                top += h;
            } else {
                let path = stage.path().join(format!("{ordinal:0digits$}.{ext}"));
                encode(&path, plan, rgb, size, stop)
                    .with_context(|| format!("无法输出第 {ordinal} 页"))?;
            }
            completed.store(i + 1, Ordering::Relaxed);
        }
        if plan.joined {
            active(stop)?;
            encode(
                &stage.path().join(format!("长图.{ext}")),
                plan,
                &strip,
                layout.joined_size,
                stop,
            )
            .context("无法写入长图")?;
        }
        active(stop)?;
        Ok(PageFiles {
            stage,
            suffix: if plan.joined { "长图" } else { "图片" },
        })
    }
}

fn luma(px: &[u8]) -> u8 {
    ((77 * u32::from(px[0]) + 150 * u32::from(px[1]) + 29 * u32::from(px[2]) + 128) >> 8) as u8
}

fn pack(pixels: &mut [u8], grayscale: bool) -> &[u8] {
    let n = pixels.len() / 4;
    if grayscale {
        for i in 0..n {
            pixels[i] = luma(&pixels[4 * i..4 * i + 3]);
        }
        &pixels[..n]
    } else {
        for i in 0..n {
            pixels.copy_within(4 * i..4 * i + 3, 3 * i);
        }
        &pixels[..3 * n]
    }
}

struct Cancellable<'a> {
    out: File,
    stop: &'a AtomicBool,
}
impl Write for Cancellable<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.stop.load(Ordering::Relaxed) {
            return Err(io::Error::other("已取消图片导出"));
        }
        self.out.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

fn encode(
    path: &Path,
    plan: &ImageExport,
    bytes: &[u8],
    [w, h]: [usize; 2],
    stop: &AtomicBool,
) -> Result<()> {
    active(stop)?;
    let mut file = BufWriter::new(Cancellable {
        out: File::create_new(path)?,
        stop,
    });
    let color = if plan.grayscale {
        ExtendedColorType::L8
    } else {
        ExtendedColorType::Rgb8
    };
    let (w, h) = (w as u32, h as u32);
    if let Some(quality) = plan.jpeg {
        let mut writer = JpegEncoder::new_with_quality(&mut file, quality);
        writer.set_pixel_density(PixelDensity::dpi(plan.dpi));
        writer.write_image(bytes, w, h, color)?;
    } else {
        PngEncoder::new_with_quality(&mut file, CompressionType::Fast, FilterType::Sub)
            .write_image(bytes, w, h, color)?;
    }
    file.flush()?;
    drop(file);
    active(stop)?;
    ensure!(
        image::image_dimensions(path)? == (w, h),
        "无法重新读取图片尺寸"
    );
    Ok(())
}
