use super::*;

const STYLES: &[(BorderStyle, &str)] = &[
    (BorderStyle::Thin, "thin"),
    (BorderStyle::Medium, "medium"),
    (BorderStyle::Thick, "thick"),
    (BorderStyle::Double, "double"),
    (BorderStyle::Hair, "hair"),
    (BorderStyle::Dotted, "dotted"),
    (BorderStyle::Dashed, "dashed"),
    (BorderStyle::DashDot, "dashDot"),
    (BorderStyle::DashDotDot, "dashDotDot"),
    (BorderStyle::MediumDashed, "mediumDashed"),
    (BorderStyle::MediumDashDot, "mediumDashDot"),
    (BorderStyle::MediumDashDotDot, "mediumDashDotDot"),
    (BorderStyle::SlantDashDot, "slantDashDot"),
];

fn theme_colors(xml: &str) -> [u32; 12] {
    let mut colors = [
        0xffffff, 0, 0xeeece1, 0x1f497d, 0x4f81bd, 0xc0504d, 0x9bbb59, 0x8064a2, 0x4bacc6,
        0xf79646, 0x0000ff, 0x800080,
    ];
    if let Ok(doc) = Document::parse(xml)
        && let Some(scheme) = desc(doc.root_element(), "clrScheme")
    {
        for (c, name) in colors.iter_mut().zip([
            "lt1", "dk1", "lt2", "dk2", "accent1", "accent2", "accent3", "accent4", "accent5",
            "accent6", "hlink", "folHlink",
        ]) {
            if let Some(n) = child(scheme, name).and_then(|n| n.first_element_child())
                && let Some(rgb) = attr(n, "lastClr").or_else(|| attr(n, "val")).and_then(rgb)
            {
                *c = rgb;
            }
        }
    }
    colors
}

// Change HSL lightness while keeping hue and saturation, including grayscale.
fn tint(rgb: u32, t: f32) -> u32 {
    if t == 0. {
        return rgb;
    }
    let [r, g, b] = [16, 8, 0].map(|shift| ((rgb >> shift) & 255) as f32);
    let l = (r.max(g).max(b) + r.min(g).min(b)) * 0.5;
    let new = l * (1. - t.abs()) + 255. * t.max(0.);
    let k = new.min(255. - new) / l.min(255. - l).max(0.5);
    let [r, g, b] = [r, g, b].map(|c| ((c - l) * k + new).round().clamp(0., 255.) as u32);
    (r << 16) | (g << 8) | b
}

pub(in crate::office::sheet) fn read(root: Node, pkg: &Package) -> Vec<Borders> {
    let Some(entries) = child(root, "borders") else {
        return Vec::new();
    };
    let mut theme = None;
    let indexed: Vec<_> = child(root, "colors")
        .and_then(|n| child(n, "indexedColors"))
        .into_iter()
        .flat_map(|n| n.children().filter(Node::is_element))
        .take(64)
        .map(|n| attr(n, "rgb").and_then(rgb))
        .collect();
    let mut color = |node: Node| {
        let index = |name| attr(node, name).and_then(|s| s.parse::<usize>().ok());
        let c = if let Some(c) = attr(node, "rgb").and_then(rgb) {
            c
        } else if let Some(i) = index("theme") {
            let colors = theme.get_or_insert_with(|| {
                theme_colors(&pkg.xml("xl/theme/theme1.xml").unwrap_or_default())
            });
            colors.get(i).copied().unwrap_or(0)
        } else if let Some(i) = index("indexed") {
            indexed
                .get(i)
                .copied()
                .flatten()
                .or_else(|| INDEXED_COLORS.get(i).and_then(|s| rgb(s)))
                .unwrap_or(0)
        } else {
            0
        };
        tint(c, number(node, "tint").unwrap_or(0.).clamp(-1., 1.))
    };
    entries
        .children()
        .filter(|&n| tag(n, "border"))
        .map(|n| {
            let mut side = |name| {
                let node = child(n, name)?;
                let value = attr(node, "style")?;
                let style = STYLES.iter().find(|(_, s)| *s == value)?.0;
                Some(Border {
                    style,
                    color: child(node, "color").map(&mut color).unwrap_or(0),
                })
            };
            Borders {
                left: side("left").or_else(|| side("start")),
                right: side("right").or_else(|| side("end")),
                top: side("top"),
                bottom: side("bottom"),
            }
        })
        .collect()
}

/// Append shared border records. Never replace an existing record referenced
/// by other cells. Preserve untouched theme/indexed colors and diagonal XML.
pub(in crate::office::sheet) struct Table<'a> {
    root: Node<'a, 'a>,
    nodes: Vec<Node<'a, 'a>>,
    added: String,
    ids: HashMap<String, usize>,
    prefix: String,
}
impl<'a> Table<'a> {
    pub(in crate::office::sheet) fn new(root: Node<'a, 'a>) -> Self {
        let nodes = child(root, "borders")
            .into_iter()
            .flat_map(|n| n.children().filter(|&v| tag(v, "border")))
            .collect();
        let prefix = qname(root)
            .split_once(':')
            .map_or_else(String::new, |(p, _)| format!("{p}:"));
        Self {
            root,
            nodes,
            prefix,
            added: String::new(),
            ids: HashMap::new(),
        }
    }

    pub(in crate::office::sheet) fn id(
        &mut self,
        xf: Node,
        before: Borders,
        after: Borders,
    ) -> usize {
        let base = attr(xf, "borderId")
            .and_then(|n| n.parse::<usize>().ok())
            .unwrap_or(0);
        let source = self
            .nodes
            .get(base)
            .copied()
            .filter(|_| !matches!(attr(xf, "applyBorder"), Some("0" | "false")));
        let p = &self.prefix;
        let mut xml = source.map_or_else(|| format!("<{p}border>"), |n| format!("{}>", opening(n)));
        for (name, old, new) in [
            ("left", before.left, after.left),
            ("right", before.right, after.right),
            ("top", before.top, after.top),
            ("bottom", before.bottom, after.bottom),
        ] {
            if old == new
                && let Some(side) = source.and_then(|n| child(n, name))
            {
                xml.push_str(raw(side));
            } else if let Some(border) = new {
                let style = STYLES.iter().find(|(s, _)| *s == border.style).unwrap().1;
                let col = border.color & 0xffffff;
                xml.push_str(&format!(
                    r#"<{p}{name} style="{style}"><{p}color rgb="FF{col:06X}"/></{p}{name}>"#
                ));
            } else {
                xml.push_str(&format!("<{p}{name}/>"));
            }
        }
        if let Some(n) = source {
            for other in n.children().filter(Node::is_element) {
                if !matches!(
                    other.tag_name().name(),
                    "left" | "right" | "top" | "bottom" | "start" | "end"
                ) {
                    xml.push_str(raw(other));
                }
            }
        }
        xml.push_str(&format!(
            "</{}>",
            source.map_or_else(|| format!("{p}border"), |n| qname(n).to_owned())
        ));
        if let Some(&id) = self.ids.get(&xml) {
            return id;
        }
        if self.nodes.is_empty() && self.added.is_empty() {
            self.added.push_str(&format!("<{p}border/>"));
        }
        let id = self.nodes.len().max(1) + self.ids.len();
        self.added.push_str(&xml);
        self.ids.insert(xml, id);
        id
    }

    pub(in crate::office::sheet) fn finish(self, edits: &mut Vec<(Range<usize>, String)>) {
        if self.added.is_empty() {
            return;
        }
        let count = self.nodes.len().max(1) + self.ids.len();
        if let Some(n) = child(self.root, "borders") {
            let open = replace_attrs(n, &[("count", count.to_string())]);
            edits.push((
                n.range(),
                format!("{open}>{}{}</{}>", contents(n), self.added, qname(n)),
            ));
        } else {
            let at = child(self.root, "cellStyleXfs")
                .or_else(|| child(self.root, "cellXfs"))
                .unwrap()
                .range()
                .start;
            let p = self.prefix;
            edits.push((
                at..at,
                format!(r#"<{p}borders count="{count}">{}</{p}borders>"#, self.added),
            ));
        }
    }
}
