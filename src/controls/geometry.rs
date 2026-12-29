//! Document-space points use logical pixels. A location translates by a
//! displacement; subtracting locations gives a displacement. Convert to GPUI
//! once at the edge so cell and page arithmetic stays subpixel accurate.
use std::ops::{Add, AddAssign, Div, Mul, Neg, Range, Sub, SubAssign};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Location {
    pub x: f32,
    pub y: f32,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Delta {
    pub x: f32,
    pub y: f32,
}

pub const fn pos2(x: f32, y: f32) -> Location {
    Location { x, y }
}
pub const fn vec2(x: f32, y: f32) -> Delta {
    Delta { x, y }
}

impl Location {
    pub const ZERO: Self = pos2(0., 0.);
    pub fn to_vec2(self) -> Delta {
        vec2(self.x, self.y)
    }
    pub fn point(self) -> gpui::Point<gpui::Pixels> {
        gpui::point(gpui::px(self.x), gpui::px(self.y))
    }
}
impl Delta {
    pub const ZERO: Self = vec2(0., 0.);
    pub const fn splat(v: f32) -> Self {
        vec2(v, v)
    }
    pub fn max(self, b: Self) -> Self {
        vec2(self.x.max(b.x), self.y.max(b.y))
    }
    pub fn min(self, b: Self) -> Self {
        vec2(self.x.min(b.x), self.y.min(b.y))
    }
}
impl Sub for Location {
    type Output = Delta;
    fn sub(self, b: Self) -> Delta {
        vec2(self.x - b.x, self.y - b.y)
    }
}
macro_rules! displacement_ops {
    ($ty:ty) => {
        impl Add<Delta> for $ty {
            type Output = Self;
            fn add(self, v: Delta) -> Self {
                Self {
                    x: self.x + v.x,
                    y: self.y + v.y,
                }
            }
        }
        impl Sub<Delta> for $ty {
            type Output = Self;
            fn sub(self, v: Delta) -> Self {
                Self {
                    x: self.x - v.x,
                    y: self.y - v.y,
                }
            }
        }
        impl AddAssign<Delta> for $ty {
            fn add_assign(&mut self, v: Delta) {
                *self = *self + v;
            }
        }
        impl SubAssign<Delta> for $ty {
            fn sub_assign(&mut self, v: Delta) {
                *self = *self - v;
            }
        }
    };
}
displacement_ops!(Location);
displacement_ops!(Delta);
impl Mul<f32> for Delta {
    type Output = Self;
    fn mul(self, k: f32) -> Self {
        vec2(self.x * k, self.y * k)
    }
}
impl Div<f32> for Delta {
    type Output = Self;
    fn div(self, k: f32) -> Self {
        vec2(self.x / k, self.y / k)
    }
}
impl Neg for Delta {
    type Output = Self;
    fn neg(self) -> Self {
        vec2(-self.x, -self.y)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub min: Location,
    pub max: Location,
}
impl Rect {
    #[cfg(test)]
    pub const EVERYTHING: Self = Self {
        min: pos2(-f32::MAX, -f32::MAX),
        max: pos2(f32::MAX, f32::MAX),
    };
    pub fn from_min_max(min: Location, max: Location) -> Self {
        Self { min, max }
    }
    pub fn from_min_size(min: Location, size: Delta) -> Self {
        Self {
            min,
            max: min + size,
        }
    }
    pub fn from_center_size(center: Location, size: Delta) -> Self {
        Self::from_min_size(center - size * 0.5, size)
    }
    pub fn left(self) -> f32 {
        self.min.x
    }
    pub fn top(self) -> f32 {
        self.min.y
    }
    pub fn bottom(self) -> f32 {
        self.max.y
    }
    pub fn right(self) -> f32 {
        self.max.x
    }
    pub fn size(self) -> Delta {
        self.max - self.min
    }
    pub fn width(self) -> f32 {
        self.max.x - self.min.x
    }
    pub fn height(self) -> f32 {
        self.max.y - self.min.y
    }
    pub fn x_range(self) -> Range<f32> {
        self.min.x..self.max.x
    }
    pub fn center(self) -> Location {
        self.min + self.size() * 0.5
    }
    pub fn center_bottom(self) -> Location {
        pos2(self.center().x, self.max.y)
    }
    pub fn center_top(self) -> Location {
        pos2(self.center().x, self.min.y)
    }
    pub fn right_center(self) -> Location {
        pos2(self.max.x, self.center().y)
    }
    pub fn left_center(self) -> Location {
        pos2(self.min.x, self.center().y)
    }
    pub fn right_bottom(self) -> Location {
        self.max
    }
    pub fn right_top(self) -> Location {
        pos2(self.max.x, self.min.y)
    }
    pub fn left_top(self) -> Location {
        self.min
    }
    pub fn left_bottom(self) -> Location {
        pos2(self.min.x, self.max.y)
    }
    pub fn is_positive(self) -> bool {
        self.width() > 0. && self.height() > 0.
    }
    pub fn contains(self, p: Location) -> bool {
        self.min.x <= p.x && p.x <= self.max.x && self.min.y <= p.y && p.y <= self.max.y
    }
    pub fn contains_rect(self, other: Self) -> bool {
        self.contains(other.min) && self.contains(other.max)
    }
    pub fn expand2(self, by: Delta) -> Self {
        Self {
            min: self.min - by,
            max: self.max + by,
        }
    }
    pub fn shrink2(self, by: Delta) -> Self {
        self.expand2(-by)
    }
    pub fn expand(self, by: f32) -> Self {
        self.expand2(Delta::splat(by))
    }
    pub fn shrink(self, by: f32) -> Self {
        self.expand(-by)
    }
    pub fn translate(self, by: Delta) -> Self {
        Self {
            min: self.min + by,
            max: self.max + by,
        }
    }
    pub fn intersect(self, r: Self) -> Self {
        Self {
            min: pos2(self.min.x.max(r.min.x), self.min.y.max(r.min.y)),
            max: pos2(self.max.x.min(r.max.x), self.max.y.min(r.max.y)),
        }
    }
    pub fn intersects(self, r: Self) -> bool {
        self.intersect(r).is_positive()
    }
    pub fn distance_sq_to_pos(self, p: Location) -> f32 {
        let dx = (self.min.x - p.x).max(p.x - self.max.x).max(0.);
        let dy = (self.min.y - p.y).max(p.y - self.max.y).max(0.);
        dx * dx + dy * dy
    }
    pub fn bounds(self) -> gpui::Bounds<gpui::Pixels> {
        gpui::Bounds::new(
            self.min.point(),
            gpui::size(gpui::px(self.width()), gpui::px(self.height())),
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Min,
    Center,
    Max,
}
impl Align {
    pub fn offset(self, space: f32) -> f32 {
        match self {
            Self::Min => 0.,
            Self::Center => space * 0.5,
            Self::Max => space,
        }
    }
    pub fn align_size_within_range(self, width: f32, space: Range<f32>) -> Range<f32> {
        let x = space.start + self.offset(space.end - space.start - width);
        x..x + width
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Align2(pub Align, pub Align);
impl Align2 {
    pub const LEFT_TOP: Self = Self(Align::Min, Align::Min);
    pub const LEFT_CENTER: Self = Self(Align::Min, Align::Center);
    pub const RIGHT_CENTER: Self = Self(Align::Max, Align::Center);
    pub const CENTER_BOTTOM: Self = Self(Align::Center, Align::Max);
    pub const CENTER_CENTER: Self = Self(Align::Center, Align::Center);
    pub fn origin(self, anchor: Location, size: Delta) -> Location {
        anchor - vec2(self.0.offset(size.x), self.1.offset(size.y))
    }
}

/// Document colors have one fixed RGBA. Interface colors carry their light
/// and dark variants through layout, blending and clipping. Never infer a
/// theme from a numeric color that may have come from the user's file.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Hash)]
pub struct Ink(pub u32, u32);
impl Ink {
    pub const WHITE: Self = Self::fixed(0xffff_ffff);
    pub const BLACK: Self = Self::fixed(0x0000_00ff);
    pub const TRANSPARENT: Self = Self::fixed(0);
    pub const PANEL: Self = Self::pair(0xffffff, 0x202528);
    pub const fn fixed(rgba: u32) -> Self {
        Self(rgba, rgba)
    }
    pub const fn pair(light: u32, dark: u32) -> Self {
        Self((light << 8) | 255, (dark << 8) | 255)
    }
    pub const fn pair_rgba(light: u32, dark: u32) -> Self {
        Self(light, dark)
    }
    pub const fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Self::fixed(u32::from_be_bytes([r, g, b, 255]))
    }
    pub const fn from_black_alpha(a: u8) -> Self {
        Self::fixed(a as u32)
    }
    pub const fn from_white_alpha(a: u8) -> Self {
        Self::fixed(0xffffff00 | a as u32)
    }
    pub fn fade(self, alpha: f32) -> Self {
        let fade = |c: u32| c & 0xffffff00 | ((c & 255) as f32 * alpha).round() as u8 as u32;
        Self(fade(self.0), fade(self.1))
    }
    pub fn mix(self, other: Self, f: f32) -> Self {
        let blend = |left: u32, right: u32| {
            let mut a = left.to_be_bytes();
            for (x, y) in a.iter_mut().zip(right.to_be_bytes()) {
                *x = (*x as f32 * (1. - f) + y as f32 * f).round() as u8;
            }
            u32::from_be_bytes(a)
        };
        Self(blend(self.0, other.0), blend(self.1, other.1))
    }
    pub fn rgba(self) -> u32 {
        if dark() { self.1 } else { self.0 }
    }
    pub fn native(self) -> gpui::Hsla {
        gpui::rgba(self.rgba()).into()
    }
    pub fn visible(self) -> bool {
        self.rgba() & 255 != 0
    }
}

thread_local! {
    // Only GPUI's UI thread shapes glyphs and paints. The application has
    // one appearance shared by its native shell, editors and popovers.
    static DARK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
pub(crate) fn dark() -> bool {
    DARK.get()
}
pub(crate) fn set_dark(on: bool) -> bool {
    DARK.replace(on) != on
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stroke {
    pub width: f32,
    pub color: Ink,
}
impl Stroke {
    pub const NONE: Self = Self {
        width: 0.,
        color: Ink::TRANSPARENT,
    };
    pub const fn new(width: f32, color: Ink) -> Self {
        Self { width, color }
    }
}
#[derive(Clone, Copy)]
pub enum StrokeKind {
    Inside,
    Middle,
    Outside,
}

impl Div for Delta {
    type Output = Self;
    fn div(self, r: Self) -> Self {
        vec2(self.x / r.x, self.y / r.y)
    }
}
impl Mul for Delta {
    type Output = Self;
    fn mul(self, r: Self) -> Self {
        vec2(self.x * r.x, self.y * r.y)
    }
}
impl Rect {
    pub fn union(self, r: Self) -> Self {
        Self::from_min_max(
            pos2(self.min.x.min(r.min.x), self.min.y.min(r.min.y)),
            pos2(self.max.x.max(r.max.x), self.max.y.max(r.max.y)),
        )
    }
}
#[cfg(test)]
impl Delta {
    pub fn to_pos2(self) -> Location {
        pos2(self.x, self.y)
    }
}
#[cfg(all(test, feature = "mcp"))]
impl Ink {
    pub fn r(self) -> u8 {
        self.0.to_be_bytes()[0]
    }
    pub fn g(self) -> u8 {
        self.0.to_be_bytes()[1]
    }
    pub fn b(self) -> u8 {
        self.0.to_be_bytes()[2]
    }
}
