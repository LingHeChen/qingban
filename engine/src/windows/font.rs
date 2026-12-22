//! Windows system faces for widgets and PDF text, with an offline
//! Simplified Chinese subset for installations lacking CJK fonts.
use anyhow::{Result, ensure};
use pdf_writer::Content;
use std::{path::PathBuf, sync::OnceLock};
use ttf_parser::{Face, GlyphId, Permissions};

const FALLBACK: &[u8] = include_bytes!("../../assets/windows/QingbanSansSC.ttf");

fn installed(names: &[&str]) -> Option<Vec<u8>> {
    let dir = PathBuf::from(std::env::var_os("WINDIR")?).join("Fonts");
    for name in names {
        if let Ok(data) = std::fs::read(dir.join(name))
            && let Ok(face) = Face::parse(&data, 0)
            && face.glyph_index('轻').is_some()
            && face.tables().glyf.is_some()
        {
            return Some(data);
        }
    }
    None
}
pub fn ui_font() -> &'static [u8] {
    static FONT: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    FONT.get_or_init(|| installed(&["msyh.ttc", "msyh.ttf", "simsun.ttc", "simhei.ttf"]))
        .as_deref()
        .unwrap_or(FALLBACK)
}
pub fn bold_font() -> &'static [u8] {
    static BOLD: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    BOLD.get_or_init(|| installed(&["msyhbd.ttc", "msyhbd.ttf", "simhei.ttf"]))
        .as_deref()
        .unwrap_or_else(|| ui_font())
}
fn embeddable(data: &'static [u8]) -> Option<Face<'static>> {
    let face = Face::parse(data, 0).ok()?;
    (face.tables().glyf.is_some()
        && face.is_subsetting_allowed()
        && face.is_outline_embedding_allowed()
        && matches!(
            face.permissions(),
            Some(Permissions::Installable | Permissions::Editable | Permissions::PreviewAndPrint)
        ))
    .then_some(face)
}

pub(super) fn export_face() -> &'static Face<'static> {
    static FACE: OnceLock<Face<'static>> = OnceLock::new();
    FACE.get_or_init(|| {
        embeddable(ui_font())
            .unwrap_or_else(|| Face::parse(FALLBACK, 0).expect("embedded Chinese font"))
    })
}

struct NamedFace {
    family: &'static str,
    file: &'static str,
    bytes: OnceLock<Option<Vec<u8>>>,
    face: OnceLock<Option<Face<'static>>>,
}
impl NamedFace {
    const fn new(family: &'static str, file: &'static str) -> Self {
        Self {
            family,
            file,
            bytes: OnceLock::new(),
            face: OnceLock::new(),
        }
    }
    fn get(&'static self) -> Option<&'static Face<'static>> {
        self.face
            .get_or_init(|| {
                let data = self.bytes.get_or_init(|| {
                    let path = PathBuf::from(std::env::var_os("WINDIR")?)
                        .join("Fonts")
                        .join(self.file);
                    std::fs::read(path).ok()
                });
                embeddable(data.as_deref()?)
            })
            .as_ref()
    }
}

/// Use the same face when fitting and painting each text run. Only these fixed
/// system filenames can be loaded. Never treat package font names as paths.
pub(super) fn select(
    family: Option<&'static str>,
    text: &str,
) -> (&'static str, &'static Face<'static>) {
    static FACES: [NamedFace; 10] = [
        NamedFace::new("FangSong", "simfang.ttf"),
        NamedFace::new("KaiTi", "simkai.ttf"),
        NamedFace::new("SimSun", "simsun.ttc"),
        NamedFace::new("Arial", "arial.ttf"),
        NamedFace::new("Courier New", "cour.ttf"),
        NamedFace::new("Times New Roman", "times.ttf"),
        NamedFace::new("Georgia", "georgia.ttf"),
        NamedFace::new("Verdana", "verdana.ttf"),
        NamedFace::new("Calibri", "calibri.ttf"),
        NamedFace::new("Cambria", "cambria.ttc"),
    ];
    if let Some(name) = family
        && let Some(font) = FACES
            .iter()
            .find(|f| f.family == name)
            .and_then(NamedFace::get)
        && text
            .chars()
            .all(|c| c.is_control() || font.glyph_index(c).is_some())
    {
        return (name, font);
    }
    ("QingbanSansSC", export_face())
}

pub(super) const LEADING: f32 = 1.32;

/// Measure and draw from the same line breaks, using point units.
pub(super) fn lines(
    face: &Face<'_>,
    text: &str,
    size: f32,
    width: f32,
    mut line: impl FnMut(f32, &[(GlyphId, char)], f32),
) -> f32 {
    if text.is_empty() {
        return 0.;
    }
    let mut y = 0.;
    let scale = size / face.units_per_em() as f32;
    let mut glyphs = Vec::new();
    let mut x = 0.;
    for c in text.chars() {
        if c == '\r' || c == '\0' {
            continue;
        }
        if c == '\n' {
            line(y, &glyphs, x);
            y += size * LEADING;
            x = 0.;
            glyphs.clear();
            continue;
        }
        let (ch, times) = if c == '\t' { (' ', 4) } else { (c, 1) };
        let gid = face.glyph_index(ch).unwrap_or_default();
        let advance = face.glyph_hor_advance(gid).unwrap_or(face.units_per_em()) as f32 * scale;
        for _ in 0..times {
            if x + advance > width && !glyphs.is_empty() {
                line(y, &glyphs, x);
                y += size * LEADING;
                x = 0.;
                glyphs.clear();
            }
            glyphs.push((gid, ch));
            x += advance;
        }
    }
    line(y, &glyphs, x);
    (y + size * LEADING).ceil()
}

// A FreeText annotation has its own appearance stream. Store a Unicode
// /Contents value and vector outlines, so even a reader without Chinese
// fonts displays the annotation in the correct position.
struct Outline<'a> {
    out: &'a mut Content,
    from: (f32, f32),
}
impl ttf_parser::OutlineBuilder for Outline<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.out.move_to(x, y);
        self.from = (x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.out.line_to(x, y);
        self.from = (x, y);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.out.cubic_to(
            (self.from.0 + 2. * x1) / 3.,
            (self.from.1 + 2. * y1) / 3.,
            (x + 2. * x1) / 3.,
            (y + 2. * y1) / 3.,
            x,
            y,
        );
        self.from = (x, y);
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.out.cubic_to(a, b, c, d, x, y);
        self.from = (x, y);
    }
    fn close(&mut self) {
        self.out.close_path();
    }
}
pub(super) fn annotation(
    text: &str,
    size: f32,
    max_width: f32,
    max_height: f32,
    rotate: i32,
) -> Result<(f32, f32, String)> {
    ensure!(
        text.chars().count() <= 4096,
        "单条文字批注请控制在 4096 个字符以内"
    );
    let face = export_face();
    let mut widest = 0f32;
    let width = (max_width - 6.).max(1.);
    let total = lines(face, text, size, width, |_, _, w| widest = widest.max(w));
    let w = (widest + 6.).min(max_width);
    let h = (total + 4.).min(max_height);
    let mut out = Content::new();
    // Counter-rotate text so a new note is upright in the current view.
    let matrix = match rotate.rem_euclid(4) {
        1 => [0., 1., -1., 0., h, 0.],
        2 => [-1., 0., 0., -1., w, h],
        3 => [0., -1., 1., 0., 0., w],
        _ => [1., 0., 0., 1., 0., 0.],
    };
    out.save_state()
        .transform(matrix)
        .set_fill_rgb(0.075, 0.224, 0.192);
    let k = size / face.units_per_em() as f32;
    lines(face, text, size, width, |dy, glyphs, _| {
        if dy > h {
            return;
        }
        let mut x = 3.;
        for &(id, _) in glyphs {
            out.save_state()
                .transform([k, 0., 0., k, x, h - 2. - size - dy]);
            let mut o = Outline {
                out: &mut out,
                from: (0., 0.),
            };
            if face.outline_glyph(id, &mut o).is_some() {
                out.fill_nonzero();
            }
            out.restore_state();
            x += face.glyph_hor_advance(id).unwrap_or_default() as f32 * k;
        }
    });
    out.restore_state();
    Ok((w, h, String::from_utf8(out.finish().into_vec())?))
}
