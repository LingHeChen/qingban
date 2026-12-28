//! Small, copyable character attributes. Keeping these on Style means run
//! splitting, text edits, the format painter and undo share one representation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FontEffects {
    pub highlight: Highlight,
    pub strike: Strike,
    pub script: FontScript,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Strike {
    #[default]
    None,
    Single,
    Double,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FontScript {
    #[default]
    Baseline,
    Superscript,
    Subscript,
}

impl FontScript {
    /// Return the drawn size and baseline displacement in the same units as
    /// the source font size. Preserve the original size in editable documents.
    pub fn metrics(self, size: f32) -> (f32, f32) {
        match self {
            Self::Baseline => (size, 0.),
            Self::Superscript => (size * 0.65, -size * 0.33),
            Self::Subscript => (size * 0.65, size * 0.16),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Highlight {
    #[default]
    None,
    Yellow,
    Green,
    Cyan,
    Magenta,
    Blue,
    Red,
    DarkBlue,
    DarkCyan,
    DarkGreen,
    DarkMagenta,
    DarkRed,
    DarkYellow,
    DarkGray,
    LightGray,
    Black,
    White,
}

impl Highlight {
    pub fn rgb(self) -> Option<u32> {
        Some(match self {
            Self::None => return None,
            Self::Yellow => 0xffff00,
            Self::Green => 0x00ff00,
            Self::Cyan => 0x00ffff,
            Self::Magenta => 0xff00ff,
            Self::Blue => 0x0000ff,
            Self::Red => 0xff0000,
            Self::DarkBlue => 0x000080,
            Self::DarkCyan => 0x008080,
            Self::DarkGreen => 0x008000,
            Self::DarkMagenta => 0x800080,
            Self::DarkRed => 0x800000,
            Self::DarkYellow => 0x808000,
            Self::DarkGray => 0x808080,
            Self::LightGray => 0xc0c0c0,
            Self::Black => 0,
            Self::White => 0xffffff,
        })
    }
}

impl FontEffects {
    pub(crate) fn update(&mut self, old: Self, new: Self) {
        if old.highlight != new.highlight {
            self.highlight = new.highlight;
        }
        if old.strike != new.strike {
            self.strike = new.strike;
        }
        if old.script != new.script {
            self.script = new.script;
        }
    }
}
