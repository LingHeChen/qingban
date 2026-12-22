//! PresentationML paragraph cascade. Keep real paragraph and run boundaries
//! for effects, while retaining the flat UTF-8 text expected by the editor.
use super::{
    theme::{Theme, flag, fraction},
    *,
};

#[derive(Clone)]
struct Face {
    st: Style,
    latin: String,
    asian: String,
    alpha: f32,
    strike: bool,
    uppercase: bool,
    symbol: bool,
    highlight: Option<u32>,
}
impl Face {
    fn apply(&mut self, n: Node, t: &Theme) {
        if let Some(sz) = number(n, "sz") {
            self.st.size = (sz / 100.).clamp(1., 480.)
        }
        self.st.bold = flag(n, "b").unwrap_or(self.st.bold);
        self.st.italic = flag(n, "i").unwrap_or(self.st.italic);
        if let Some(u) = attr(n, "u") {
            self.st.underline = u != "none";
        }
        if let Some(s) = attr(n, "strike") {
            self.strike = s != "noStrike";
        }
        if let Some(cap) = attr(n, "cap") {
            self.uppercase = matches!(cap, "all" | "small");
        }
        if let Some(family) = child(n, "sym").and_then(|f| attr(f, "typeface")) {
            self.symbol = family.eq_ignore_ascii_case("Symbol");
        }
        if let Some(c) = t.solid(n).or_else(|| {
            // The text shaper accepts a single foreground color. Preserve
            // legibility for gradient WordArt and outline-only lettering.
            child(n, "gradFill")
                .and_then(|g| t.paint(g, None))
                .map(|p| p.sample(0.5))
        }) {
            self.st.color = c.color;
            self.alpha = c.alpha;
        }
        if child(n, "noFill").is_some() {
            if let Some(c) = child(n, "ln").and_then(|l| t.solid(l)) {
                self.st.color = c.color;
                self.alpha = c.alpha;
            } else {
                self.alpha = 0.
            }
        }
        if let Some(c) = child(n, "highlight").and_then(|v| t.color(v, None)) {
            self.highlight = Some(c.color);
        }
        for (key, asian, slot) in [
            ("latin", false, &mut self.latin),
            ("ea", true, &mut self.asian),
        ] {
            if let Some(name) = child(n, key)
                .and_then(|v| attr(v, "typeface"))
                .filter(|v| !v.is_empty())
            {
                *slot = t.font(name, asian)
            }
        }
    }
}
/// Office symbol fonts use byte codes in the Unicode private-use range.
/// Map common list markers so they also work on machines without Wingdings.
fn marker<'a>(text: &'a str, family: &str) -> &'a str {
    let symbol = family.eq_ignore_ascii_case("Wingdings");
    match text {
        "v" if symbol => "❖",
        "\u{f076}" => "❖",
        "\u{f07d}" => "▸",
        "\u{f0a7}" => "▪",
        "\u{f0a8}" | "\u{f0fa}" => "▫",
        "\u{f0fc}" => "✓",
        "\u{f0d8}" => "➢",
        "\u{f02d}" => "–",
        "\u{f0ae}" => "→",
        _ if matches!(text.chars().next(), Some('\u{f000}'..='\u{f0ff}')) => "•",
        _ => text,
    }
}
fn spacing(n: Node, kind: &str, em: f32) -> Option<f32> {
    let v = child(n, kind)?;
    if let Some(size) = child(v, "spcPts").and_then(|u| number(u, "val")) {
        return Some((size / 100.).clamp(0., 4096.));
    }
    Some(em * fraction(child(v, "spcPct")?, "val")?.clamp(0., 10.))
}
fn fallback_body<'a>(shape: Node<'a, 'a>) -> Option<Node<'a, 'a>> {
    child(shape, "txBody")
}
fn list_properties<'a>(n: Node<'a, 'a>, level: usize, dst: &mut Vec<Node<'a, 'a>>) {
    dst.extend(child(n, "defPPr"));
    dst.extend(child(n, &format!("lvl{}pPr", level + 1)));
}
pub(super) struct TextSource<'a, 't> {
    pub theme: &'t Theme<'a>,
    pub presentation: Option<Node<'a, 'a>>,
    pub master: Option<Node<'a, 'a>>,
    pub index: usize,
}

impl<'a> TextSource<'a, '_> {
    pub fn parse(&self, shape: &mut Shape, chain: &[Node<'a, 'a>], kind: &str) -> Option<RichText> {
        let node = *chain.last()?;
        let body = fallback_body(node)?;
        let theme = self.theme;
        let title = matches!(kind, "title" | "ctrTitle");
        let body_style = matches!(
            kind,
            "body" | "obj" | "subTitle" | "pic" | "tbl" | "chart" | "dgm" | "media" | "clipArt"
        );
        let face = Face {
            st: Style {
                color: theme.value("tx1").unwrap_or(0),
                size: if title { 36. } else { 18. },
                ..Style::default()
            },
            latin: theme.font(if title { "+mj-lt" } else { "+mn-lt" }, false),
            asian: theme.font(if title { "+mj-ea" } else { "+mn-ea" }, true),
            alpha: 1.,
            strike: false,
            uppercase: false,
            symbol: false,
            highlight: None,
        };
        let mut model = RichText {
            wrap: true,
            right: 7.2,
            bottom: 3.6,
            ..Default::default()
        };
        shape.inset = [7.2, 3.6];
        let mut scale = 1.;
        let mut reduce = 0.;
        for &n in chain {
            let Some(pr) = fallback_body(n).and_then(|b| child(b, "bodyPr")) else {
                continue;
            };
            shape.inset[0] = points(pr, "lIns").unwrap_or(shape.inset[0]);
            shape.inset[1] = points(pr, "tIns").unwrap_or(shape.inset[1]);
            model.right = points(pr, "rIns").unwrap_or(model.right);
            model.bottom = points(pr, "bIns").unwrap_or(model.bottom);
            if let Some(vert) = attr(pr, "vert") {
                model.direction = match vert {
                    "vert" => TextDirection::Down,
                    "vert270" => TextDirection::Up,
                    _ => TextDirection::Horizontal,
                };
            }
            if let Some(degrees) = number(pr, "rot") {
                model.rotation = degrees / 60000.;
            }
            if let Some(anchor) = attr(pr, "anchor") {
                model.anchor = match anchor {
                    "ctr" | "just" | "dist" => Anchor::Center,
                    "b" => Anchor::Bottom,
                    _ => Anchor::Top,
                };
            }
            if let Some(w) = attr(pr, "wrap") {
                model.wrap = w != "none"
            }
            if let Some(fit) = child(pr, "normAutofit") {
                model.grow = false;
                model.fit = true;
                scale = fraction(fit, "fontScale").unwrap_or(1.).clamp(0.1, 1.);
                reduce = fraction(fit, "lnSpcReduction").unwrap_or(0.).clamp(0., 0.8);
            } else if child(pr, "noAutofit").is_some() || child(pr, "spAutoFit").is_some() {
                model.grow = child(pr, "spAutoFit").is_some();
                model.fit = false;
                scale = 1.;
                reduce = 0.;
            }
        }
        let mut counters = [0u32; 9];
        let mut chosen = None;
        let mut first_empty = None;
        for (idx, p) in body.children().filter(|n| tag(*n, "p")).enumerate() {
            let pp = child(p, "pPr");
            let level = pp
                .and_then(|e| attr(e, "lvl")?.parse::<usize>().ok())
                .unwrap_or(0)
                .min(8);
            let mut cascade = Vec::with_capacity(9);
            if let Some(def) = self.presentation.and_then(|n| child(n, "defaultTextStyle")) {
                list_properties(def, level, &mut cascade);
            }
            let style = if title {
                "titleStyle"
            } else if body_style {
                "bodyStyle"
            } else {
                "otherStyle"
            };
            if let Some(def) = self
                .master
                .and_then(|n| child(n, "txStyles"))
                .and_then(|n| child(n, style))
            {
                list_properties(def, level, &mut cascade);
            }
            for &n in chain {
                // Shape style supersedes the presentation/master defaults,
                // then its own list, paragraph and run properties win.
                cascade.extend(child(n, "style").and_then(|s| child(s, "fontRef")));
                if let Some(ls) = fallback_body(n).and_then(|body| child(body, "lstStyle")) {
                    list_properties(ls, level, &mut cascade);
                }
            }
            cascade.extend(pp);
            let mut st = face.clone();
            let mut para = Paragraph {
                runs: vec![],
                align: Align::Left,
                justify: false,
                tab_interval: 72.,
                tab_stops: vec![],
                indent: 0.,
                left: 0.,
                right: 0.,
                before: 0.,
                after: 0.,
                line_height: 1.20,
                bullet: None,
                bullet_color: None,
                bullet_scale: 1.,
                font_size: st.st.size,
            };
            let mut bullet = None;
            let mut bullet_font = "";
            let mut bullet_points = None;
            for &pr in &cascade {
                if tag(pr, "fontRef") {
                    if let Some(c) = theme.color(pr, None) {
                        st.st.color = c.color;
                        st.alpha = c.alpha;
                    }
                    if let Some(idx @ ("major" | "minor")) = attr(pr, "idx") {
                        let major = idx == "major";
                        st.latin = theme.font(if major { "+mj-lt" } else { "+mn-lt" }, false);
                        st.asian = theme.font(if major { "+mj-ea" } else { "+mn-ea" }, true);
                    }
                    continue;
                }
                if let Some(a) = attr(pr, "algn") {
                    para.justify = matches!(a, "just" | "justLow");
                    para.align = match a {
                        "ctr" => Align::Center,
                        "r" => Align::Right,
                        _ => Align::Left,
                    };
                }
                if let Some(interval) = points(pr, "defTabSz").filter(|n| *n > 0.) {
                    para.tab_interval = interval;
                }
                if let Some(list) = child(pr, "tabLst") {
                    para.tab_stops = list
                        .children()
                        .filter(|t| tag(*t, "tab"))
                        .filter_map(|t| points(t, "pos"))
                        .filter(|&n| n > 0.)
                        .take(128)
                        .collect();
                    para.tab_stops.sort_by(f32::total_cmp);
                    para.tab_stops.dedup();
                }
                para.left = points(pr, "marL").unwrap_or(para.left);
                para.right = points(pr, "marR").unwrap_or(para.right);
                para.indent = points(pr, "indent").unwrap_or(para.indent);
                if child(pr, "buClrTx").is_some() {
                    para.bullet_color = None;
                } else if let Some(c) = child(pr, "buClr").and_then(|n| theme.color(n, None)) {
                    para.bullet_color = Some(c.color);
                }
                if child(pr, "buFontTx").is_some() {
                    bullet_font = "";
                } else if let Some(family) = child(pr, "buFont").and_then(|v| attr(v, "typeface")) {
                    bullet_font = family;
                }
                if child(pr, "buSzTx").is_some() {
                    bullet_points = None;
                    para.bullet_scale = 1.;
                } else if let Some(n) = child(pr, "buSzPct").and_then(|v| fraction(v, "val")) {
                    bullet_points = None;
                    para.bullet_scale = n.clamp(0.25, 4.);
                } else if let Some(n) = child(pr, "buSzPts").and_then(|v| number(v, "val")) {
                    bullet_points = Some((n / 100.).clamp(1., 480.) * scale);
                }
                if let Some(b) = pr.children().find(|n| {
                    matches!(
                        n.tag_name().name(),
                        "buNone" | "buChar" | "buAutoNum" | "buBlip"
                    )
                }) {
                    bullet = Some(b);
                }
                if let Some(d) = child(pr, "defRPr") {
                    st.apply(d, theme)
                }
            }
            st.st.align = para.align;
            if idx > 0 {
                shape.text.push('\n')
            }
            let mut size = 0f32;
            for r in p
                .children()
                .filter(|n| matches!(n.tag_name().name(), "r" | "fld" | "br"))
            {
                let mut f = st.clone();
                if let Some(pr) = child(r, "rPr") {
                    f.apply(pr, theme)
                }
                let start = shape.text.len();
                let field = tag(r, "fld").then(|| attr(r, "type").unwrap_or("").to_owned());
                if tag(r, "br") {
                    shape.text.push('\n')
                } else if field.as_deref() == Some("slidenum") {
                    shape.text.push_str(&self.index.to_string())
                } else {
                    for t in r.children().filter(|t| tag(*t, "t")) {
                        shape.text.push_str(t.text().unwrap_or_default());
                    }
                }
                let end = shape.text.len();
                if end == start {
                    if tag(node, "tc") && child(r, "rPr").is_some() {
                        f.st.size *= scale;
                        first_empty.get_or_insert(f.st);
                    }
                    continue;
                }
                f.st.size *= scale;
                if !shape.text[start..end].trim().is_empty() {
                    chosen.get_or_insert(f.st);
                    // Imported titles often end in a series of empty breaks
                    // with the original master size. Those runs must not
                    // enlarge every preceding line (or its list marker).
                    size = size.max(f.st.size);
                }
                para.runs.push(Run {
                    range: start..end,
                    style: f.st,
                    symbol: f.symbol || f.latin.eq_ignore_ascii_case("Symbol"),
                    latin: f.latin,
                    east_asian: f.asian,
                    alpha: f.alpha,
                    strike: f.strike,
                    uppercase: f.uppercase,
                    highlight: f.highlight,
                    field,
                });
            }
            if para.runs.is_empty()
                && let Some(e) = child(p, "endParaRPr")
            {
                st.apply(e, theme)
            }
            st.st.size *= scale;
            first_empty.get_or_insert(st.st);
            if size == 0. {
                size = para.runs.first().map_or(st.st.size, |r| r.style.size);
            }
            para.font_size = size;
            if let Some(pts) = bullet_points {
                para.bullet_scale = pts / size;
            }
            for pr in cascade {
                para.before = spacing(pr, "spcBef", size).unwrap_or(para.before);
                para.after = spacing(pr, "spcAft", size).unwrap_or(para.after);
                if let Some(height) = spacing(pr, "lnSpc", size * 1.20) {
                    para.line_height = (height / size).clamp(0.32, 8.);
                }
            }
            para.line_height *= 1. - reduce;
            counters[level + 1..].fill(0);
            if let Some(b) = bullet {
                match b.tag_name().name() {
                    "buAutoNum" => {
                        let x = &mut counters[level];
                        if *x == 0 {
                            *x = attr(b, "startAt").and_then(|s| s.parse().ok()).unwrap_or(1);
                        } else {
                            *x = x.saturating_add(1);
                        }
                        let k = attr(b, "type").unwrap_or("arabicPeriod");
                        let mut text = if k.starts_with("alpha") {
                            let c = if k.starts_with("alphaLc") { b'a' } else { b'A' };
                            char::from(c + ((x.saturating_sub(1)) % 26) as u8).to_string()
                        } else {
                            x.to_string()
                        };
                        if k.ends_with("ParenBoth") {
                            text.insert(0, '(')
                        }
                        text.push(if k.contains("Paren") { ')' } else { '.' });
                        para.bullet = Some(text);
                    }
                    "buChar" => {
                        para.bullet =
                            Some(marker(attr(b, "char").unwrap_or("•"), bullet_font).to_owned());
                    }
                    "buBlip" => para.bullet = Some("•".to_string()),
                    _ => counters[level] = 0,
                }
            }
            model.paragraphs.push(para);
        }
        shape.style = chosen.or(first_empty).unwrap_or(face.st);
        model.base = shape.style;
        model.original = shape.text.clone();
        Some(model)
    }
}
