//! Resolve scheme colors in the context of this slide, including the two
//! independent color maps and placeholder colors in the theme style matrix.
use super::*;

#[derive(Clone)]
pub(super) struct Theme<'a> {
    pub root: Option<Node<'a, 'a>>,
    colors: HashMap<String, u32>,
    aliases: HashMap<String, String>,
}

pub(super) fn fraction(n: Node, key: &str) -> Option<f32> {
    let v = attr(n, key)?;
    let value = if let Some(percent) = v.strip_suffix('%') {
        percent.parse::<f32>().ok()? / 100.
    } else {
        v.parse::<f32>().ok()? / 100000.
    };
    value.is_finite().then_some(value.clamp(-100., 100.))
}
pub(super) fn flag(n: Node, k: &str) -> Option<bool> {
    match attr(n, k)? {
        "true" | "on" | "1" => Some(true),
        "false" | "off" | "0" => Some(false),
        _ => None,
    }
}
fn bytes(c: u32) -> [f32; 3] {
    [
        ((c >> 16) & 255) as f32,
        ((c >> 8) & 255) as f32,
        (c & 255) as f32,
    ]
    .map(|x| x / 255.)
}
fn pack(rgb: [f32; 3]) -> u32 {
    let [r, g, b] = rgb.map(|x| (x.clamp(0., 1.) * 255.).round() as u32);
    (r << 16) | (g << 8) | b
}
// DrawingML tint/shade mix with white/black in linear RGB. Multiplying
// encoded components directly makes illustrated themes much too dark.
fn linear(x: f32) -> f32 {
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}
fn srgb(x: f32) -> f32 {
    if x <= 0.0031308 {
        x * 12.92
    } else {
        1.055 * x.powf(1. / 2.4) - 0.055
    }
}
/// Apply a DrawingML tint when a built-in style omits the XML colour node.
pub(super) fn tint(rgb: u32, amount: f32) -> u32 {
    pack(bytes(rgb).map(|v| srgb(1. - (1. - linear(v)) * amount)))
}
fn hsl(rgb: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = rgb;
    let hi = r.max(g).max(b);
    let lo = r.min(g).min(b);
    let d = hi - lo;
    let l = (hi + lo) / 2.;
    if d < 0.000001 {
        return [0., 0., l];
    }
    let hue = if r == hi {
        (g - b) / d
    } else if g == hi {
        (b - r) / d + 2.
    } else {
        (r - g) / d + 4.
    };
    [hue.rem_euclid(6.) / 6., d / (1. - (2. * l - 1.).abs()), l]
}
fn from_hsl([h, s, l]: [f32; 3]) -> [f32; 3] {
    let c = (1. - (2. * l - 1.).abs()) * s;
    let h = h.rem_euclid(1.) * 6.;
    let x = c * (1. - (h.rem_euclid(2.) - 1.).abs());
    let v = match h as u8 {
        0 => [c, x, 0.],
        1 => [x, c, 0.],
        2 => [0., c, x],
        3 => [0., x, c],
        4 => [x, 0., c],
        _ => [c, 0., x],
    };
    v.map(|channel| channel + l - c / 2.)
}
fn preset(name: &str) -> Option<u32> {
    Some(match name {
        "white" => 0xffffff,
        "black" => 0,
        "red" => 0xff0000,
        "blue" => 0xff,
        "yellow" => 0xffff00,
        "green" => 0x008000,
        "lime" => 0x00ff00,
        "orange" => 0xffa500,
        "gray" => 0x808080,
        "ltGray" => 0xd3d3d3,
        "dkGray" => 0xa9a9a9,
        "navy" => 0x80,
        "purple" => 0x800080,
        "magenta" | "fuchsia" => 0xff00ff,
        "cyan" | "aqua" => 0xffff,
        "teal" => 0x008080,
        "pink" => 0xffc0cb,
        "silver" => 0xc0c0c0,
        "gold" => 0xffd700,
        "maroon" => 0x800000,
        "violet" => 0xee82ee,
        "brown" => 0xa52a2a,
        _ => return None,
    })
}
fn direct(c: Node) -> Option<u32> {
    match c.tag_name().name() {
        "srgbClr" | "sysClr" => rgb(attr(c, "lastClr").or_else(|| attr(c, "val"))?),
        "prstClr" => preset(attr(c, "val")?),
        "scrgbClr" => Some(pack(
            [fraction(c, "r")?, fraction(c, "g")?, fraction(c, "b")?].map(srgb),
        )),
        "hslClr" => Some(pack(from_hsl([
            number(c, "hue")? / 21600000.,
            fraction(c, "sat")?,
            fraction(c, "lum")?,
        ]))),
        _ => None,
    }
}
pub(super) fn modify(c: Node, base: u32) -> Stop {
    let mut rgba = bytes(base);
    let mut alpha = 1.;
    for v in c.children().filter(Node::is_element) {
        let k = v.tag_name().name();
        let x = fraction(v, "val").unwrap_or(0.);
        match k {
            "alpha" => alpha = x,
            "alphaOff" => alpha += x,
            "alphaMod" => alpha *= x,
            "tint" => rgba = rgba.map(|ch| srgb(1. - (1. - linear(ch)) * x)),
            "shade" => rgba = rgba.map(|ch| srgb(linear(ch) * x)),
            "gamma" => rgba = rgba.map(srgb),
            "invGamma" => rgba = rgba.map(linear),
            "inv" => rgba = rgba.map(|ch| 1. - ch),
            "gray" => rgba = [rgba[0] * 0.22 + rgba[1] * 0.72 + rgba[2] * 0.06; 3],
            "lumMod" | "lumOff" | "satMod" | "satOff" | "hueOff" | "hueMod" | "lum" | "sat"
            | "hue" | "comp" => {
                let mut a = hsl(rgba);
                let i = if k.starts_with("lum") {
                    2
                } else if k.starts_with("sat") {
                    1
                } else {
                    0
                };
                if k.ends_with("Mod") {
                    a[i] *= x
                } else if k == "comp" {
                    a[0] += 0.5
                } else {
                    let val = if i == 0 {
                        number(v, "val").unwrap_or(0.) / 21600000.
                    } else {
                        x
                    };
                    if k.ends_with("Off") {
                        a[i] += val
                    } else {
                        a[i] = val
                    }
                }
                a[1] = a[1].clamp(0., 1.);
                a[2] = a[2].clamp(0., 1.);
                rgba = from_hsl(a);
            }
            _ => {}
        }
        rgba = rgba.map(|ch| ch.clamp(0., 1.));
    }
    Stop {
        color: pack(rgba),
        at: 0.,
        alpha: alpha.clamp(0., 1.),
    }
}
impl<'a> Theme<'a> {
    pub fn new(root: Option<Node<'a, 'a>>, sources: &[Node]) -> Self {
        let mut colors = HashMap::<String, _>::from([
            ("dk1".into(), 0),
            ("lt1".into(), 0xffffff),
            ("dk2".into(), 0x1f497d),
            ("lt2".into(), 0xeeece1),
            ("accent1".into(), 0x4f81bd),
            ("accent2".into(), 0xc0504d),
            ("accent3".into(), 0x9bbb59),
            ("accent4".into(), 0x8064a2),
            ("accent5".into(), 0x4bacc6),
            ("accent6".into(), 0xf79646),
            ("hlink".into(), 0x0000ff),
            ("folHlink".into(), 0x800080),
        ]);
        if let Some(scheme) = root.and_then(|t| desc(t, "clrScheme")) {
            for k in scheme.children().filter(Node::is_element) {
                if let Some(n) = k.children().find(Node::is_element)
                    && let Some(color) = direct(n)
                {
                    colors.insert(k.tag_name().name().to_string(), modify(n, color).color);
                }
            }
        }
        let mut aliases = HashMap::from([
            ("tx1".into(), "dk1".into()),
            ("tx2".into(), "dk2".into()),
            ("bg1".into(), "lt1".into()),
            ("bg2".into(), "lt2".into()),
        ]);
        for source in sources {
            if let Some(map) = child(*source, "clrMap").or_else(|| {
                child(*source, "clrMapOvr").and_then(|m| child(m, "overrideClrMapping"))
            }) {
                for attr in map.attributes() {
                    aliases.insert(attr.name().to_string(), attr.value().to_string());
                }
            }
        }
        Self {
            root,
            colors,
            aliases,
        }
    }
    // Charts are separate parts. Their c:clrMapOvr carries the map directly,
    // unlike p:clrMapOvr which contains a:overrideClrMapping.
    pub fn chart_map(&self, root: Node) -> Self {
        let mut result = self.clone();
        if let Some(map) = child(root, "clrMapOvr") {
            for a in map.attributes() {
                result.aliases.insert(a.name().into(), a.value().into());
            }
        }
        result
    }
    pub fn value(&self, name: &str) -> Option<u32> {
        self.colors
            .get(self.aliases.get(name).map_or(name, String::as_str))
            .copied()
    }
    pub fn color(&self, n: Node, placeholder: Option<u32>) -> Option<Stop> {
        let c = n.children().find(|n| {
            matches!(
                n.tag_name().name(),
                "srgbClr" | "schemeClr" | "scrgbClr" | "prstClr" | "sysClr" | "hslClr"
            )
        })?;
        self.resolve(c, placeholder)
    }
    pub fn resolve(&self, c: Node, placeholder: Option<u32>) -> Option<Stop> {
        let color = if tag(c, "schemeClr") {
            match attr(c, "val")? {
                "phClr" => placeholder?,
                k => self.value(k)?,
            }
        } else {
            direct(c)?
        };
        Some(modify(c, color))
    }
    pub fn solid(&self, n: Node) -> Option<Stop> {
        self.color(child(n, "solidFill")?, None)
    }
    pub fn matrix(&self, r: Node) -> Option<Node<'a, 'a>> {
        let idx = attr(r, "idx")?.parse::<usize>().ok()?;
        let (section, base) = match r.tag_name().name() {
            "lnRef" => ("lnStyleLst", 1),
            "fillRef" | "bgRef" if idx >= 1001 => ("bgFillStyleLst", 1001),
            "fillRef" | "bgRef" => ("fillStyleLst", 1),
            _ => return None,
        };
        desc(self.root?, section)?
            .children()
            .filter(Node::is_element)
            .nth(idx.checked_sub(base)?)
    }
    pub fn paint(&self, n: Node, ph: Option<u32>) -> Option<Paint> {
        if matches!(n.tag_name().name(), "fillRef" | "bgRef") {
            let c = self.color(n, ph);
            let idx = attr(n, "idx");
            if matches!(idx, Some("0" | "1000")) {
                return None;
            }
            return self
                .matrix(n)
                .and_then(|m| self.paint(m, c.map(|v| v.color)))
                .or_else(|| c.map(Paint::flat));
        }
        if tag(n, "gradFill") {
            let mut stops = child(n, "gsLst")?
                .children()
                .filter(|c| tag(*c, "gs"))
                .take(64)
                .filter_map(|c| {
                    Some(Stop {
                        at: fraction(c, "pos")?.clamp(0., 1.),
                        ..self.color(c, ph)?
                    })
                })
                .collect::<Vec<_>>();
            if stops.is_empty() {
                return None;
            }
            stops.sort_by(|a, b| a.at.total_cmp(&b.at));
            let angle = child(n, "lin")
                .and_then(|l| number(l, "ang"))
                .unwrap_or_default()
                / 60000.;
            let path = child(n, "path");
            let focus = path
                .and_then(|p| child(p, "fillToRect"))
                .map_or([0.5; 2], |n| {
                    [("l", "r"), ("t", "b")].map(|(l, r)| {
                        ((1. + fraction(n, l).unwrap_or(0.) - fraction(n, r).unwrap_or(0.)) / 2.)
                            .clamp(-5., 5.)
                    })
                });
            return Some(Paint {
                stops,
                pattern: None,
                angle,
                radial: path.is_some(),
                focus,
                scaled: child(n, "lin")
                    .and_then(|n| flag(n, "scaled"))
                    .unwrap_or(false),
            });
        }
        if tag(n, "pattFill") {
            let color = |key, default| {
                child(n, key)
                    .and_then(|v| self.color(v, ph))
                    .unwrap_or(Stop {
                        at: 0.,
                        color: default,
                        alpha: 1.,
                    })
            };
            let mut paint = Paint::flat(color("bgClr", 0xffffff));
            paint.stops.push(Stop {
                at: 1.,
                ..color("fgClr", 0)
            });
            paint.pattern = Some(Pattern::new(attr(n, "prst").unwrap_or("pct50")));
            return Some(paint);
        }
        if !tag(n, "solidFill") {
            return None;
        }
        self.color(n, ph).map(Paint::flat)
    }
    pub fn font(&self, name: &str, asian: bool) -> String {
        if !name.starts_with('+') {
            return name.to_owned();
        }
        let major = name.starts_with("+mj");
        let Some(family) = self
            .root
            .and_then(|r| desc(r, if major { "majorFont" } else { "minorFont" }))
        else {
            return String::new();
        };
        let mut value = child(family, if asian { "ea" } else { "latin" })
            .and_then(|n| attr(n, "typeface"))
            .unwrap_or_default();
        if asian && value.is_empty() {
            value = family
                .children()
                .find(|c| attr(*c, "script") == Some("Hans"))
                .and_then(|n| attr(n, "typeface"))
                .unwrap_or_default();
        }
        value.to_string()
    }
}
