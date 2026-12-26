//! Trusted local TrueType sources only. No path or font program supplied by
//! a PDF enters this code. Large system collections are loaded on first use.
use super::{TextStyle, Typeface};
use std::sync::OnceLock;
use ttf_parser::{Face, Permissions};

#[cfg(target_os = "macos")]
type Bytes = memmap2::Mmap;
#[cfg(windows)]
type Bytes = std::borrow::Cow<'static, [u8]>;

struct File {
    name: &'static str,
    data: OnceLock<Option<Bytes>>,
    #[cfg(windows)]
    built_in: Option<fn() -> &'static [u8]>,
}

impl File {
    const fn new(name: &'static str) -> Self {
        Self {
            name,
            data: OnceLock::new(),
            #[cfg(windows)]
            built_in: None,
        }
    }

    #[cfg(target_os = "macos")]
    fn read(&self) -> Option<Bytes> {
        let path = std::path::Path::new("/System/Library/Fonts").join(self.name);
        let file = std::fs::File::open(path).ok()?;
        // SAFETY: all file names are constants under macOS's read-only
        // system volume. The OS cannot replace their contents in place.
        unsafe { memmap2::Mmap::map(&file) }.ok()
    }

    #[cfg(windows)]
    fn read(&self) -> Option<Bytes> {
        if let Some(get) = self.built_in {
            return Some(Bytes::Borrowed(get()));
        }
        let dir = std::path::PathBuf::from(std::env::var_os("WINDIR")?).join("Fonts");
        std::fs::read(dir.join(self.name)).ok().map(Bytes::Owned)
    }
}

pub(super) struct Source {
    file: File,
    pub index: u32,
    face: OnceLock<Option<Face<'static>>>,
}

impl Source {
    const fn new(name: &'static str, index: u32) -> Self {
        Self {
            file: File::new(name),
            index,
            face: OnceLock::new(),
        }
    }

    #[cfg(windows)]
    const fn shared(get: fn() -> &'static [u8]) -> Self {
        Self {
            file: File {
                name: "",
                built_in: Some(get),
                data: OnceLock::new(),
            },
            index: 0,
            face: OnceLock::new(),
        }
    }

    pub fn get(&'static self) -> Option<&'static Face<'static>> {
        self.face
            .get_or_init(|| {
                let bytes = self.file.data.get_or_init(|| self.file.read()).as_deref()?;
                let face = Face::parse(bytes, self.index).ok()?;
                (face.tables().glyf.is_some()
                    && face.is_subsetting_allowed()
                    && face.is_outline_embedding_allowed()
                    && matches!(
                        face.permissions(),
                        Some(
                            Permissions::Installable
                                | Permissions::Editable
                                | Permissions::PreviewAndPrint
                        )
                    ))
                .then_some(face)
            })
            .as_ref()
    }
}

const fn latin(mac: &'static str, win: &'static str) -> Source {
    Source::new(if cfg!(windows) { win } else { mac }, 0)
}

// Regular, bold, italic and bold italic. Prefer actual faces over stroking
// or slanting glyph outlines when both are available.
static SANS: [Source; 4] = [
    latin("Supplemental/Arial.ttf", "arial.ttf"),
    latin("Supplemental/Arial Bold.ttf", "arialbd.ttf"),
    latin("Supplemental/Arial Italic.ttf", "ariali.ttf"),
    latin("Supplemental/Arial Bold Italic.ttf", "arialbi.ttf"),
];
static SERIF: [Source; 4] = [
    latin("Supplemental/Times New Roman.ttf", "times.ttf"),
    latin("Supplemental/Times New Roman Bold.ttf", "timesbd.ttf"),
    latin("Supplemental/Times New Roman Italic.ttf", "timesi.ttf"),
    latin(
        "Supplemental/Times New Roman Bold Italic.ttf",
        "timesbi.ttf",
    ),
];
static MONO: [Source; 4] = [
    latin("Supplemental/Courier New.ttf", "cour.ttf"),
    latin("Supplemental/Courier New Bold.ttf", "courbd.ttf"),
    latin("Supplemental/Courier New Italic.ttf", "couri.ttf"),
    latin("Supplemental/Courier New Bold Italic.ttf", "courbi.ttf"),
];

#[cfg(target_os = "macos")]
mod local {
    use super::Source;
    pub static DEFAULT: Source = Source::new("Supplemental/Arial Unicode.ttf", 0);
    pub static SANS: Source = Source::new("STHeiti Light.ttc", 1);
    pub static BOLD: Source = Source::new("STHeiti Medium.ttc", 1);
    pub static SERIF: Source = Source::new("Supplemental/Songti.ttc", 6);
    pub static SERIF_BOLD: Source = Source::new("Supplemental/Songti.ttc", 1);
    pub static FALLBACK: Source = Source::new("Helvetica.ttc", 0);
}

#[cfg(windows)]
mod local {
    use super::Source;
    pub static DEFAULT: Source = Source::shared(crate::native::ui_font);
    pub use DEFAULT as SANS;
    pub static BOLD: Source = Source::shared(crate::native::bold_font);
    pub static SERIF: Source = Source::new("simsun.ttc", 0);
    pub use SERIF as SERIF_BOLD;
    pub static FALLBACK: Source =
        Source::shared(|| include_bytes!("../../../assets/windows/QingbanSansSC.ttf"));
}

pub(super) const COUNT: usize = 6;

pub(super) fn sources(style: TextStyle) -> [&'static Source; COUNT] {
    let family = match style.face {
        Typeface::Auto | Typeface::Sans => &SANS,
        Typeface::Serif => &SERIF,
        Typeface::Mono => &MONO,
    };
    let variant = usize::from(style.bold) + usize::from(style.italic) * 2;
    let cjk = match (style.face, style.bold) {
        (Typeface::Serif, true) => &local::SERIF_BOLD,
        (Typeface::Serif, false) => &local::SERIF,
        (_, true) => &local::BOLD,
        _ => &local::SANS,
    };
    let mut list = [
        &family[variant],
        &family[0],
        cjk,
        &local::DEFAULT,
        &local::SANS,
        &local::FALLBACK,
    ];
    // Keep the original default metrics for pre-style editing records.
    if style.face == Typeface::Auto && variant == 0 {
        list.swap(0, 3);
    }
    list
}
