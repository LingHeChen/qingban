//! Headless document, analysis and printing engine for the GPUI application.
//! Window management and opening paths belong to the desktop host.
#[cfg(feature = "engine")]
pub mod analysis;
pub mod clean;
pub mod compare;
pub mod export;
mod font_effects;
pub use font_effects::{FontEffects, FontScript, Highlight, Strike};
mod word_boundaries;
pub use word_boundaries::word_range;
pub mod markdown;
#[cfg_attr(not(feature = "media-ffmpeg"), path = "media_disabled.rs")]
pub mod media;
#[cfg(target_os = "macos")]
pub mod native;
#[cfg(windows)]
#[path = "windows/mod.rs"]
pub mod native;
pub mod office;
pub mod pdf_edit;
mod pdf_source;
pub mod printing;
pub mod recovery;
mod text_file;

use anyhow::{Context, Result, ensure};
use native::Pdf;
use office::{Package, sheet::Book, slides::Deck, word::Word};
use std::{io::Write, path::Path, sync::Arc};

/// Share one optimized worksheet scanner between the asynchronous and
/// synchronous UI paths. Only visits that match the query cross this boundary.
pub fn find_cells(
    book: &Book,
    query: &str,
    cancelled: &std::sync::atomic::AtomicBool,
    emit: &mut dyn FnMut(usize, office::sheet::Coord) -> bool,
) -> Result<()> {
    book.find_cells(query, cancelled, emit)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Word,
    Slides,
    Sheet,
    Pdf,
    Markdown,
    Csv,
}
impl Kind {
    pub const ALL: [Self; 6] = [
        Self::Word,
        Self::Sheet,
        Self::Slides,
        Self::Pdf,
        Self::Markdown,
        Self::Csv,
    ];
    pub fn ext(self) -> &'static str {
        match self {
            Self::Word => "docx",
            Self::Slides => "pptx",
            Self::Sheet => "xlsx",
            Self::Pdf => "pdf",
            Self::Markdown => "md",
            Self::Csv => "csv",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Word => "文字文档",
            Self::Slides => "演示文稿",
            Self::Sheet => "电子表格",
            Self::Pdf => "PDF 文档",
            Self::Markdown => "Markdown",
            Self::Csv => "CSV 表格",
        }
    }
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?;
        if ext.eq_ignore_ascii_case("markdown") {
            return Some(Self::Markdown);
        }
        Self::ALL
            .into_iter()
            .find(|k| ext.eq_ignore_ascii_case(k.ext()))
    }
    pub fn template(self) -> &'static [u8] {
        match self {
            Self::Word => include_bytes!("../assets/blank.docx"),
            Self::Slides => include_bytes!("../assets/blank.pptx"),
            Self::Sheet => include_bytes!("../assets/blank.xlsx"),
            Self::Pdf => include_bytes!("../assets/blank.pdf"),
            Self::Markdown | Self::Csv => b"",
        }
    }
    pub fn example(self) -> (&'static str, &'static [u8]) {
        match self {
            Self::Word => (
                "山野来信 · 活动企划.docx",
                include_bytes!("../assets/example.docx"),
            ),
            Self::Slides => (
                "山野来信 · 分享会.pptx",
                include_bytes!("../assets/example.pptx"),
            ),
            Self::Sheet => (
                "活动预算与支出.xlsx",
                include_bytes!("../assets/example.xlsx"),
            ),
            Self::Pdf => ("徒步手册.pdf", include_bytes!("../assets/example.pdf")),
            Self::Markdown => (
                "山野来信 · 行前笔记.md",
                include_bytes!("../assets/example.md"),
            ),
            Self::Csv => ("报名对账明细.csv", include_bytes!("../assets/example.csv")),
        }
    }
}

#[derive(Clone)]
pub enum Body {
    Word(Word),
    Slides(Deck),
    Sheet(Book),
    Pdf(Pdf),
    Markdown(markdown::Markdown),
}
impl Body {
    pub fn kind(&self) -> Kind {
        match self {
            Self::Word(_) => Kind::Word,
            Self::Slides(_) => Kind::Slides,
            Self::Sheet(b) => b.kind(),
            Self::Markdown(_) => Kind::Markdown,
            Self::Pdf(_) => Kind::Pdf,
        }
    }
    pub fn open(path: &Path) -> Result<Self> {
        if office::legacy::target(path).is_some() {
            let import = office::legacy::import(path, &Default::default())?;
            return Self::read(import.kind, import.bytes);
        }
        let kind = Kind::from_path(path)
            .context("支持 DOC、DOCX、PPT、PPTX、XLS、XLSX、PDF、Markdown 和 CSV 文件")?;
        if matches!(kind, Kind::Sheet | Kind::Csv) {
            return Ok(Self::Sheet(Book::open(path, &Default::default())?));
        }
        if kind == Kind::Pdf {
            return Pdf::open(path).map(Self::Pdf);
        }
        Self::read(kind, read_document(path)?)
    }
    pub fn read(kind: Kind, data: Vec<u8>) -> Result<Self> {
        if kind == Kind::Markdown {
            return Ok(Self::Markdown(markdown::Markdown::read(data)?));
        }
        if kind == Kind::Csv {
            return Ok(Self::Sheet(Book::csv(data, &Default::default())?));
        }
        if kind == Kind::Pdf {
            #[cfg(windows)]
            let pdf = Pdf::from_vec(data)?;
            #[cfg(target_os = "macos")]
            let pdf = Pdf::read(&data)?;
            return Ok(Self::Pdf(pdf));
        }
        let pkg = if kind == Kind::Sheet {
            Package::workbook(data)?
        } else {
            Package::new(data)?
        };
        Ok(match kind {
            Kind::Word => Self::Word(Word::read(pkg)?),
            Kind::Slides => Self::Slides(Deck::read(pkg)?),
            Kind::Sheet => Self::Sheet(Book::read(pkg)?),
            Kind::Pdf | Kind::Markdown | Kind::Csv => unreachable!(),
        })
    }
    pub fn bytes(&self) -> Result<Vec<u8>> {
        match self {
            Self::Word(d) => d.bytes(),
            Self::Slides(d) => d.bytes(),
            Self::Sheet(d) => d.bytes(),
            Self::Pdf(d) => d.bytes(),
            Self::Markdown(d) => d.bytes(),
        }
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        self.stage(path)?.persist(path).map_err(|e| e.error)?;
        Ok(())
    }

    /// Write and sync a sibling temporary file. The desktop checks for
    /// concurrent changes after serialization, immediately before publishing.
    pub fn stage(&self, path: &Path) -> Result<tempfile::NamedTempFile> {
        ensure!(
            Kind::from_path(path) == Some(self.kind()),
            "文件后缀与内容不符"
        );
        if let Self::Sheet(book) = self {
            return book.stage(path);
        }
        if let Self::Pdf(pdf) = self
            && let Some(page) = pdf.unaltered_source()
        {
            return stage_file(path, false, |out| page.copy_source_to(out, path));
        }
        stage_bytes(path, &self.bytes()?, self.kind() == Kind::Markdown)
    }
}
fn read_document(path: &Path) -> Result<Vec<u8>> {
    use std::io::Read;
    const MAX_SIZE: u64 = 256 * 1024 * 1024;
    let file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    ensure!(len <= MAX_SIZE, "文件超过 256 MiB，无法以轻量模式打开");
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(MAX_SIZE + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= MAX_SIZE as usize,
        "文件超过 256 MiB，无法以轻量模式打开"
    );
    Ok(bytes)
}

pub fn atomic_save(path: &Path, bytes: &[u8]) -> Result<()> {
    stage_bytes(path, bytes, false)?
        .persist(path)
        .map_err(|e| e.error)?;
    Ok(())
}

/// Stage an already serialized document, including a verified PDF copy.
pub fn stage_bytes(
    path: &Path,
    bytes: &[u8],
    allow_empty: bool,
) -> Result<tempfile::NamedTempFile> {
    stage_file(path, allow_empty, |f| Ok(f.write_all(bytes)?))
}

fn stage_file(
    path: &Path,
    allow_empty: bool,
    write: impl FnOnce(&mut std::fs::File) -> Result<()>,
) -> Result<tempfile::NamedTempFile> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    write(file.as_file_mut())?;
    ensure!(
        allow_empty || file.as_file().metadata()?.len() > 0,
        "文件写入失败"
    );
    if let Ok(meta) = path.metadata() {
        file.as_file().set_permissions(meta.permissions())?;
    }
    file.as_file().sync_all()?;
    Ok(file)
}

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Style {
    /// Resolved family for runs with an explicit, known Office font.
    pub font: Option<&'static str>,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub effects: FontEffects,
    pub color: u32,
    pub align: Align,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            font: None,
            size: 12.,
            bold: false,
            italic: false,
            underline: false,
            effects: FontEffects::default(),
            color: 0x222b35,
            align: Align::Left,
        }
    }
}
#[derive(Clone)]
pub struct Picture {
    id: u64,
    pub bytes: Arc<[u8]>,
    pub width: f32,
    pub height: f32,
}
impl Picture {
    // Clones across undo states and slides share the same decoded texture.
    pub fn cache_id(&self) -> u64 {
        self.id
    }
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self> {
        let (w, h) = image::ImageReader::new(std::io::Cursor::new(&bytes))
            .with_guessed_format()?
            .into_dimensions()?;
        ensure!(
            w > 0 && h > 0 && u64::from(w) * u64::from(h) <= 40_000_000,
            "图片过大或尺寸不正确"
        );
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_PICTURE: AtomicU64 = AtomicU64::new(1);
        Ok(Self {
            id: NEXT_PICTURE.fetch_add(1, Ordering::Relaxed),
            bytes: bytes.into(),
            width: w as f32 * 0.75,
            height: h as f32 * 0.75,
        })
    }
    pub fn from_path(path: &Path) -> Result<Self> {
        ensure!(
            path.metadata()?.len() < 32 * 1024 * 1024,
            "图片请控制在 32 MB 以内"
        );
        Self::import(std::fs::read(path)?, false)
    }
    /// A clipboard entry may consist of only a header. Check that it decodes
    /// before making an undo state that would save the damaged image.
    pub fn from_clipboard(bytes: Vec<u8>) -> Result<Self> {
        Self::import(bytes, true)
    }
    fn import(bytes: Vec<u8>, check_pixels: bool) -> Result<Self> {
        ensure!(bytes.len() < 32 * 1024 * 1024, "图片请控制在 32 MB 以内");
        let mut img = Self::from_bytes(bytes)?;
        let native = matches!(
            image::guess_format(&img.bytes)?,
            image::ImageFormat::Png | image::ImageFormat::Jpeg
        );
        if !native || check_pixels {
            let pixels = image::load_from_memory(&img.bytes)?;
            if native {
                return Ok(img);
            }
            let mut out = std::io::Cursor::new(Vec::new());
            pixels.write_to(&mut out, image::ImageFormat::Png)?;
            ensure!(out.position() < 32 * 1024 * 1024, "转换后的图片超过 32 MB");
            img.bytes = out.into_inner().into();
        }
        Ok(img)
    }
    pub fn extension(&self) -> &'static str {
        if self.bytes.starts_with(&[0xff, 0xd8]) {
            "jpeg"
        } else {
            "png"
        }
    }
}
