//! Numeric DrawingML channels for compound entrances (e.g. a turning,
//! compressing paragraph). Never execute a formula embedded in a document.
//! Only offsets in page units and scale factors relative to a shape are read.
use super::{theme::fraction, *};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Property {
    X,
    Y,
    Width,
    Height,
    Rotation,
    Opacity,
}
#[derive(Clone, Debug)]
struct Track {
    property: Property,
    delay: f64,
    duration: f64,
    accel: f32,
    decel: f32,
    discrete: bool,
    values: Vec<(f32, f32)>,
}
#[derive(Clone, Debug)]
pub struct Keyframes {
    tracks: Vec<Track>,
    pub(super) duration: f64,
}
#[derive(Clone, Copy, Debug)]
pub struct TransformSample {
    pub shift: [f32; 2],
    pub scale: [f32; 2],
    pub rotation: f32,
    pub opacity: f32,
}

pub(super) fn eased(x: f32, accel: f32, decel: f32) -> f32 {
    let v = 1. / (1. - (accel + decel) * 0.5).max(0.5);
    if accel > 0. && x < accel {
        0.5 * v * x * x / accel
    } else if decel > 0. && x > 1. - decel {
        1. - 0.5 * v * (1. - x).powi(2) / decel
    } else {
        v * (x - accel * 0.5)
    }
}

impl Property {
    fn value(self, raw: &str) -> Option<f32> {
        fn finite(s: &str) -> Option<f32> {
            s.trim().parse::<f32>().ok().filter(|v| v.is_finite())
        }
        let s = raw.trim();
        let v = match self {
            Self::X | Self::Y => {
                let base = if self == Self::X { "#ppt_x" } else { "#ppt_y" };
                let offset = s.strip_prefix(base)?.trim();
                match offset {
                    "" => 0.,
                    _ if offset.starts_with(['+', '-']) => finite(offset)?.clamp(-10., 10.),
                    _ => return None,
                }
            }
            Self::Width | Self::Height => {
                if finite(s) == Some(0.) {
                    return Some(0.);
                }
                let base = if self == Self::Width {
                    "#ppt_w"
                } else {
                    "#ppt_h"
                };
                let factor = s.strip_prefix(base)?.trim();
                if factor.is_empty() {
                    1.
                } else {
                    finite(factor.strip_prefix('*')?)?.clamp(0., 30.)
                }
            }
            Self::Rotation => finite(s)?.clamp(-3600., 3600.),
            Self::Opacity => finite(s)?.clamp(0., 1.),
        };
        Some(v)
    }
}
impl Track {
    fn decode(n: Node, exit: bool) -> Option<Self> {
        let timing = child(child(n, "cBhvr")?, "cTn")?;
        let delay = child(timing, "stCondLst")
            .and_then(|l| child(l, "cond"))
            .and_then(|v| number(v, "delay"))
            .unwrap_or(0.)
            .clamp(0., 120000.) as f64
            / 1000.;
        let duration = number(timing, "dur")?.clamp(1., 120000.) as f64 / 1000.;
        let accel = fraction(timing, "accel").unwrap_or(0.).clamp(0., 1.);
        let decel = fraction(timing, "decel")
            .unwrap_or(0.)
            .clamp(0., 1. - accel);
        let discrete = attr(n, "calcmode") == Some("discrete");
        let (property, values) = if tag(n, "animEffect") && attr(n, "filter") == Some("fade") {
            let out = attr(n, "transition").map_or(exit, |v| v == "out");
            let (from, to) = if out { (1., 0.) } else { (0., 1.) };
            (Property::Opacity, vec![(0., from), (1., to)])
        } else if tag(n, "anim") {
            let field = match desc(n, "attrName")?.text()?.trim() {
                "ppt_x" => Property::X,
                "ppt_y" => Property::Y,
                "ppt_w" => Property::Width,
                "ppt_h" => Property::Height,
                "style.rotation" => Property::Rotation,
                "style.opacity" => Property::Opacity,
                _ => return None,
            };
            let mut points = Vec::new();
            for entry in child(n, "tavLst")?.children().filter(|v| tag(*v, "tav")) {
                if attr(entry, "fmla").is_some() || points.len() >= 256 {
                    return None;
                }
                let time = fraction(entry, "tm")?.clamp(0., 1.);
                let raw = child(entry, "val")?.children().find(Node::is_element)?;
                points.push((time, field.value(attr(raw, "val")?)?));
            }
            if points.len() < 2 {
                return None;
            }
            points.sort_by(|a, b| a.0.total_cmp(&b.0));
            (field, points)
        } else {
            return None;
        };
        Some(Self {
            property,
            delay,
            duration,
            accel,
            decel,
            discrete,
            values,
        })
    }

    fn sample(&self, time: f64) -> Option<f32> {
        if time < self.delay {
            return None;
        }
        let t = ((time - self.delay) / self.duration).clamp(0., 1.) as f32;
        let u = eased(t, self.accel, self.decel);
        let i = self.values.partition_point(|(x, _)| *x <= u);
        let (x, start) = self.values[i.saturating_sub(1)];
        if i == 0 || self.discrete || i == self.values.len() {
            return Some(start);
        }
        let (y, end) = self.values[i];
        Some(start + (end - start) * (u - x) / (y - x))
    }
}
impl Keyframes {
    pub(super) fn decode(n: Node, phase: Phase) -> Option<Self> {
        let list = child(n, "childTnLst")?;
        if !list.children().any(|v| tag(v, "anim")) {
            return None;
        }
        let mut tracks = vec![];
        let mut duration = 0f64;
        let mut compound = false;
        for v in list.children().filter(Node::is_element) {
            if tag(v, "set")
                && desc(v, "attrName").and_then(|a| a.text()) == Some("style.visibility")
            {
                continue;
            }
            if tracks.len() >= 64 {
                return None;
            }
            let track = Track::decode(v, phase == Phase::Exit)?;
            compound |= track.delay > 0.
                || track.values.len() > 2
                || matches!(
                    track.property,
                    Property::Rotation | Property::X | Property::Y | Property::Opacity
                );
            duration = duration.max(track.delay + track.duration);
            tracks.push(track);
        }
        // Keep the compact paths for simple zoom and fly presets.
        if !compound || duration == 0. {
            return None;
        }
        tracks.sort_by(|a, b| a.delay.total_cmp(&b.delay));
        Some(Self { tracks, duration })
    }

    /// Sample independent timing curves. Later segments take over only once
    /// their start time is reached. The other channels keep their last value.
    pub fn sample(&self, progress: f32) -> TransformSample {
        let mut current = TransformSample {
            shift: [0.; 2],
            scale: [1.; 2],
            rotation: 0.,
            opacity: 1.,
        };
        let time = self.duration * progress.clamp(0., 1.) as f64;
        for track in &self.tracks {
            let Some(v) = track.sample(time) else {
                continue;
            };
            match track.property {
                Property::X => current.shift[0] = v,
                Property::Y => current.shift[1] = v,
                Property::Width => current.scale[0] = v,
                Property::Height => current.scale[1] = v,
                Property::Rotation => current.rotation = v,
                Property::Opacity => current.opacity = v,
            }
        }
        current
    }
}
