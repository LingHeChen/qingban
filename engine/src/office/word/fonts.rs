//! Word selects a typeface for each character within a single run. Resolve
//! the four rFonts slots independently so overriding one leaves the others
//! inherited. Only known local families are used, never font file paths.
use super::*;
// These CJK faces are optional downloads on macOS. Pick the fallback once
// for both GPUI and printing if the requested family isn't installed.
#[cfg(target_os = "macos")]
fn fangsong() -> &'static str {
    static FACE: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    FACE.get_or_init(|| {
        if crate::native::font_available("STFangsong") {
            "STFangsong"
        } else {
            "Songti SC"
        }
    })
}
#[cfg(windows)]
fn fangsong() -> &'static str {
    "FangSong"
}

pub(super) fn family(fonts: Node) -> Option<&'static str> {
    let name = attr(fonts, "eastAsia")
        .or_else(|| attr(fonts, "ascii"))
        .or_else(|| attr(fonts, "hAnsi"))?;
    known(name)
}

pub(crate) fn known(name: &str) -> Option<&'static str> {
    let name = name.split(';').next()?.trim().to_ascii_lowercase();
    Some(match name.as_str() {
        "宋体" | "simsun" | "新宋体" | "nsimsun" | "华文宋体" | "stsong" | "songti sc" => {
            if cfg!(windows) {
                "SimSun"
            } else {
                "Songti SC"
            }
        }
        "仿宋" | "仿宋_gb2312" | "华文仿宋" | "fangsong" | "stfangsong" => fangsong(),
        "楷体" | "楷体_gb2312" | "华文楷体" | "kaiti" | "stkaiti" | "kaiti sc" => {
            if cfg!(windows) { "KaiTi" } else { "Kaiti SC" }
        }
        "微软雅黑" | "microsoft yahei" | "黑体" | "simhei" | "等线" | "dengxian"
        | "pingfang sc" => {
            if cfg!(windows) {
                "Microsoft YaHei"
            } else {
                "PingFang SC"
            }
        }
        "times new roman" | "times" => "Times New Roman",
        "arial" => "Arial",
        "courier new" => "Courier New",
        "georgia" => "Georgia",
        "verdana" => "Verdana",
        "calibri" | "calibri light" => office_font(0),
        "cambria" => office_font(1),
        _ => return None,
    })
}

#[cfg(target_os = "macos")]
fn office_font(i: usize) -> &'static str {
    static FACES: std::sync::OnceLock<[&str; 2]> = std::sync::OnceLock::new();
    FACES.get_or_init(|| {
        [
            ["Calibri", "Carlito", "Arial"],
            ["Cambria", "Caladea", "Times New Roman"],
        ]
        .map(|candidates| {
            candidates
                .into_iter()
                .find(|name| crate::native::font_available(name))
                .unwrap_or(candidates[2])
        })
    })[i]
}
#[cfg(windows)]
fn office_font(i: usize) -> &'static str {
    ["Calibri", "Cambria"][i]
}

type Face = Option<&'static str>;
#[derive(Default)]
pub(super) struct Theme {
    major: [Face; 3],
    minor: [Face; 3],
}
impl Theme {
    pub(super) fn read(pkg: &Package, language: Option<&str>) -> Self {
        let Ok(xml) = pkg.xml("word/theme/theme1.xml") else {
            return Self::default();
        };
        let Ok(d) = Document::parse(&xml) else {
            return Self::default();
        };
        let Some(scheme) = desc(d.root_element(), "fontScheme") else {
            return Self::default();
        };
        let script = match language.unwrap_or("").to_ascii_lowercase().as_str() {
            "zh-cn" | "zh-sg" | "zh-hans" => "Hans",
            "zh-tw" | "zh-hk" | "zh-mo" | "zh-hant" => "Hant",
            "ja-jp" => "Jpan",
            "ko-kr" => "Hang",
            _ => "",
        };
        let family = |kind| {
            let Some(set) = child(scheme, kind) else {
                return [None; 3];
            };
            let face = |item: Node| attr(item, "typeface").and_then(known);
            let east = child(set, "ea").and_then(face).or_else(|| {
                set.children()
                    .find(|&n| tag(n, "font") && attr(n, "script") == Some(script))
                    .and_then(face)
            });
            [
                child(set, "latin").and_then(face),
                east,
                child(set, "cs").and_then(face),
            ]
        };
        Self {
            major: family("majorFont"),
            minor: family("minorFont"),
        }
    }
    fn resolve(&self, slot: &str) -> Face {
        let (fonts, key) = if let Some(slot) = slot.strip_prefix("major") {
            (self.major, slot)
        } else {
            (self.minor, slot.strip_prefix("minor")?)
        };
        match key {
            "Ascii" | "HAnsi" => fonts[0],
            "EastAsia" => fonts[1],
            "Bidi" => fonts[2],
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Fonts {
    ascii: Face,
    latin: Face,
    east: Face,
    complex: Face,
    force_complex: Option<bool>,
}
impl Fonts {
    pub(super) fn overlay(&mut self, value: Self) {
        self.ascii = value.ascii.or(self.ascii);
        self.latin = value.latin.or(self.latin);
        self.east = value.east.or(self.east);
        self.complex = value.complex.or(self.complex);
        self.force_complex = value.force_complex.or(self.force_complex);
    }
    pub(super) fn read(&mut self, pr: Node, theme: &Theme) {
        if let Some(cs) = child(pr, "cs") {
            self.force_complex = Some(enabled(cs));
        }
        let Some(n) = child(pr, "rFonts") else { return };
        let slot = |direct, themed| {
            attr(n, themed)
                .and_then(|s| theme.resolve(s))
                .or_else(|| attr(n, direct).and_then(known))
        };
        self.overlay(Self {
            ascii: slot("ascii", "asciiTheme"),
            latin: slot("hAnsi", "hAnsiTheme"),
            east: slot("eastAsia", "eastAsiaTheme"),
            complex: slot("cs", "cstheme"),
            force_complex: None,
        });
    }
    pub(super) fn at(self, c: char, fallback: Face) -> Face {
        let latin = self.latin.or(self.ascii);
        let chosen = if self.force_complex == Some(true) {
            self.complex
        } else {
            match c as u32 {
                0..=0x7f => self.ascii.or(latin),
                0x590..=0x8ff | 0xfb1d..=0xfdff | 0xfe70..=0xfeff => self.complex,
                0x1100..=0x11ff
                | 0x2e80..=0xa4cf
                | 0xac00..=0xd7af
                | 0xf900..=0xfaff
                | 0xfe10..=0xfe6f
                | 0xff00..=0xffef
                | 0x20000..=0x323af => self.east,
                _ => latin,
            }
        };
        chosen.or(fallback).or(self.east).or(latin).or(self.complex)
    }
}

/// Display only the common local families. Resolve the same names for editing,
/// reading and printing, so a missing optional font never requires a download.
pub fn editor_fonts() -> &'static [(&'static str, &'static str)] {
    static FONTS: std::sync::OnceLock<Vec<(&str, &str)>> = std::sync::OnceLock::new();
    FONTS.get_or_init(|| {
        let mut out = Vec::new();
        for label in [
            "微软雅黑",
            "宋体",
            "楷体",
            "仿宋",
            "Arial",
            "Times New Roman",
            "Courier New",
            "Georgia",
            "Verdana",
            "Calibri",
            "Cambria",
        ] {
            if let Some(face) = known(label)
                && !out.iter().any(|&(_, f)| f == face)
            {
                out.push((label, face));
            }
        }
        out
    })
}

/// For an explicit font change use a portable Office name in all script slots.
/// Unmodified runs still keep their original per-script names and theme IDs.
pub(crate) fn portable(face: &str) -> &str {
    match face {
        "PingFang SC" => "Microsoft YaHei",
        "Songti SC" => "SimSun",
        "Kaiti SC" => "KaiTi",
        "STFangsong" => "FangSong",
        "Carlito" => "Calibri",
        "Caladea" => "Cambria",
        other => other,
    }
}

pub(super) fn xml(face: &'static str) -> String {
    let face = esc(portable(face));
    format!(r#"<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}" w:cs="{face}"/>"#)
}
