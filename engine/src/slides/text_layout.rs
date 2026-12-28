//! Text-box controls operate on the whole box. Only the properties explicitly
//! changed by the user are written, preserving the source paragraph cascade.
use super::*;

// Match the unchanged leading and trailing paragraphs after an insertion or
// deletion. The renderer and the XML writer must agree on their source rows.
pub(super) struct ParagraphMap {
    pub before: usize,
    after: usize,
    prefix: usize,
    suffix: usize,
}

impl ParagraphMap {
    pub fn new(old: &str, new: &str) -> Self {
        let before = old.split('\n').count();
        let after = new.split('\n').count();
        let prefix = old
            .split('\n')
            .zip(new.split('\n'))
            .take_while(|(a, b)| a == b)
            .count();
        let suffix = old
            .rsplit('\n')
            .zip(new.rsplit('\n'))
            .take(before.min(after) - prefix)
            .take_while(|(a, b)| a == b)
            .count();
        Self {
            before,
            after,
            prefix,
            suffix,
        }
    }
    pub fn original(&self, line: usize) -> Option<usize> {
        if line < self.prefix {
            Some(line)
        } else if line >= self.after - self.suffix && line < self.after {
            Some(self.before - (self.after - line))
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TextList {
    None,
    Bullet,
    Numbered,
}

impl TextList {
    fn margin(self, size: f32) -> f32 {
        let em = size.clamp(10., 100.);
        match self {
            Self::None => 0.,
            Self::Bullet => em * 0.95,
            Self::Numbered => em * 1.65,
        }
    }

    pub(super) fn apply(self, body: &mut RichText) {
        let margin = self.margin(body.base.size);
        for (i, p) in body.paragraphs.iter_mut().enumerate() {
            p.left = margin;
            p.indent = -margin;
            p.bullet_color = None;
            p.bullet_scale = 1.;
            p.bullet = match self {
                Self::None => None,
                Self::Bullet => Some("•".into()),
                Self::Numbered => Some(format!("{}.", i + 1)),
            };
        }
    }

    fn xml(self) -> &'static str {
        match self {
            Self::None => "<a:buNone/>",
            Self::Bullet => {
                r#"<a:buClrTx/><a:buSzTx/><a:buFont typeface="Arial"/><a:buChar char="•"/>"#
            }
            Self::Numbered => {
                r#"<a:buClrTx/><a:buSzTx/><a:buFontTx/><a:buAutoNum type="arabicPeriod"/>"#
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct TextBoxStyle {
    pub wrap: bool,
    pub anchor: Anchor,
    /// 100 means single line spacing; paragraph gaps are in points.
    pub line_percent: u16,
    pub before: f32,
    pub after: f32,
}
impl Default for TextBoxStyle {
    fn default() -> Self {
        Self {
            wrap: true,
            anchor: Anchor::Top,
            line_percent: 100,
            before: 0.,
            after: 0.,
        }
    }
}

impl TextBoxStyle {
    pub(super) fn same_body(self, other: Self) -> bool {
        self.wrap == other.wrap && self.anchor == other.anchor
    }
    pub(super) fn same_spacing(self, other: Self) -> bool {
        self.line_percent == other.line_percent
            && self.before == other.before
            && self.after == other.after
    }
    pub(super) fn anchor_xml(self) -> &'static str {
        match self.anchor {
            Anchor::Top => "t",
            Anchor::Center => "ctr",
            Anchor::Bottom => "b",
        }
    }
    pub(super) fn wrap_xml(self) -> &'static str {
        if self.wrap { "square" } else { "none" }
    }
    pub(super) fn body_xml(self, old: Self, n: Option<Node>) -> String {
        let mut fields = vec![];
        if old.anchor != self.anchor {
            fields.push(("anchor", self.anchor_xml().into()));
        }
        if old.wrap != self.wrap {
            fields.push(("wrap", self.wrap_xml().into()));
        }
        if let Some(node) = n {
            format!(
                "{}>{}</{}>",
                replace_attrs(node, &fields),
                contents(node),
                qname(node)
            )
        } else {
            let mut out = "<a:bodyPr".to_string();
            for (k, v) in fields {
                out.push_str(&format!(r#" {k}="{v}""#));
            }
            out.push_str("/>");
            out
        }
    }
    pub(super) fn paragraph_xml(
        self,
        old: Self,
        node: Option<Node>,
        align: Option<&str>,
        shape: &Shape,
    ) -> String {
        let mut attrs = vec![];
        if let Some(alignment) = align {
            attrs.push(("algn", alignment.to_owned()));
        }
        if let Some(list) = shape.list_override {
            let margin = (list.margin(shape.style.size) * 12700.).round() as i32;
            attrs.push(("marL", margin.to_string()));
            attrs.push(("indent", (-margin).to_string()));
            attrs.push(("lvl", "0".into()));
        }
        let mut xml = if let Some(n) = node {
            replace_attrs(n, &attrs)
        } else {
            let mut out = String::from("<a:pPr");
            for (k, v) in attrs {
                out.push_str(&format!(r#" {k}="{v}""#));
            }
            out
        };
        xml.push('>');
        // DrawingML fixes the order of line, before and after spacing. Preserve
        // any inherited measures that the user did not touch.
        for (name, changed, unit, value) in [
            (
                "lnSpc",
                old.line_percent != self.line_percent,
                "spcPct",
                u32::from(self.line_percent) * 1000,
            ),
            (
                "spcBef",
                old.before != self.before,
                "spcPts",
                (self.before * 100.).round() as u32,
            ),
            (
                "spcAft",
                old.after != self.after,
                "spcPts",
                (self.after * 100.).round() as u32,
            ),
        ] {
            if changed {
                xml.push_str(&format!(
                    r#"<a:{name}><a:{unit} val="{value}"/></a:{name}>"#
                ));
            } else if let Some(n) = node.and_then(|n| child(n, name)) {
                xml.push_str(raw(n));
            }
        }
        if let Some(list) = shape.list_override {
            xml.push_str(list.xml());
        }
        if let Some(n) = node {
            for e in n
                .children()
                .filter(|c| !matches!(c.tag_name().name(), "lnSpc" | "spcBef" | "spcAft"))
            {
                if shape.list_override.is_some()
                    && matches!(
                        e.tag_name().name(),
                        "buNone"
                            | "buChar"
                            | "buAutoNum"
                            | "buBlip"
                            | "buClr"
                            | "buClrTx"
                            | "buSzPct"
                            | "buSzPts"
                            | "buSzTx"
                            | "buFont"
                            | "buFontTx"
                    )
                {
                    continue;
                }
                xml.push_str(raw(e));
            }
        }
        xml.push_str(&format!("</{}>", node.map_or("a:pPr", qname)));
        xml
    }
}

impl Shape {
    pub fn text_list(&self) -> TextList {
        if let Some(mode) = self.list_override {
            return mode;
        }
        let marker = self
            .design
            .text
            .as_ref()
            .and_then(|b| b.paragraphs.first())
            .and_then(|p| p.bullet.as_deref());
        match marker {
            Some(s) if s.ends_with('.') || s.ends_with(')') => TextList::Numbered,
            Some(_) => TextList::Bullet,
            None => TextList::None,
        }
    }

    pub fn set_text_list(&mut self, mode: TextList) -> bool {
        if !self.editable || self.design.locked || self.list_override == Some(mode) {
            return false;
        }
        if self.rich_text().is_none() {
            let body = self.rebuilt_text();
            Arc::make_mut(&mut self.design).text = Some(body);
        }
        self.list_override = Some(mode);
        if let Some(body) = &mut Arc::make_mut(&mut self.design).text {
            mode.apply(body);
        }
        true
    }

    pub fn text_box_style(&self) -> TextBoxStyle {
        let mut style = TextBoxStyle::default();
        if let Some(body) = &self.design.text {
            style.wrap = body.wrap;
            style.anchor = body.anchor;
            if let Some(p) = body.paragraphs.first() {
                style.line_percent = (p.line_height * (100. / 1.2)).round() as u16;
                style.before = p.before;
                style.after = p.after;
            }
        }
        style
    }
    pub fn set_text_box_style(&mut self, style: TextBoxStyle) {
        let old = self.text_box_style();
        if !self.editable || self.design.locked || old == style {
            return;
        }
        if self.rich_text().is_none() {
            let body = self.rebuilt_text();
            Arc::make_mut(&mut self.design).text = Some(body);
        }
        let Some(body) = &mut Arc::make_mut(&mut self.design).text else {
            return;
        };
        body.wrap = style.wrap;
        body.anchor = style.anchor;
        for p in &mut body.paragraphs {
            if style.line_percent != old.line_percent {
                p.line_height = f32::from(style.line_percent.clamp(30, 600)) * 0.012;
            }
            if style.before != old.before && style.before.is_finite() {
                p.before = style.before.clamp(0., 4096.);
            }
            if style.after != old.after && style.after.is_finite() {
                p.after = style.after.clamp(0., 4096.);
            }
        }
    }
    /// New text boxes and newly inserted paragraphs have no imported run map.
    /// Keep the enclosing text axes, margins and paragraph defaults in use.
    pub(super) fn rebuilt_text(&self) -> RichText {
        let mut text = self.design.text.clone().unwrap_or_else(|| RichText {
            wrap: true,
            ..Default::default()
        });
        let old = std::mem::take(&mut text.paragraphs);
        let numbered = self.list_override.is_none()
            && !old.is_empty()
            && old.iter().enumerate().all(|(i, p)| {
                p.bullet
                    .as_deref()
                    .and_then(|b| b.strip_suffix('.'))
                    .and_then(|n| n.parse::<usize>().ok())
                    == Some(i + 1)
            });
        let map = ParagraphMap::new(&text.original, &self.text);
        let keep = text.base == self.style && map.before == old.len();
        text.original.clone_from(&self.text);
        text.base = self.style;
        let mut start = 0;
        for (i, line) in self.text.split('\n').enumerate() {
            let end = start + line.len();
            if keep && let Some(index) = map.original(i) {
                let mut p = old[index].clone();
                if let Some(offset) = p.runs.first().map(|run| run.range.start) {
                    for run in &mut p.runs {
                        run.range =
                            start + (run.range.start - offset)..start + (run.range.end - offset);
                    }
                }
                if numbered {
                    p.bullet = Some(format!("{}.", i + 1));
                }
                text.paragraphs.push(p);
                start = end + 1;
                continue;
            }
            let mut p = old
                .get(i)
                .or_else(|| old.last())
                .cloned()
                .unwrap_or_else(|| Paragraph {
                    runs: vec![],
                    align: self.style.align,
                    justify: false,
                    tab_interval: 72.,
                    tab_stops: vec![],
                    indent: 0.,
                    left: 0.,
                    right: 0.,
                    before: 0.,
                    after: 0.,
                    line_height: 1.2,
                    bullet: None,
                    bullet_color: None,
                    bullet_scale: 1.,
                    font_size: self.style.size,
                });
            let mut run = p.runs.first().cloned().unwrap_or_else(|| Run {
                range: start..end,
                style: self.style,
                latin: String::new(),
                east_asian: String::new(),
                alpha: 1.,
                strike: false,
                uppercase: false,
                symbol: false,
                highlight: None,
                field: None,
            });
            run.field = None;
            run.range = start..end;
            run.style = self.style;
            if let Some(face) = self.style.font {
                run.latin = face.into();
                run.east_asian = face.into();
            }
            p.font_size = self.style.size;
            if numbered {
                p.bullet = Some(format!("{}.", i + 1));
            }
            p.align = self.style.align;
            p.runs = vec![run];
            text.paragraphs.push(p);
            start = end + 1;
        }
        text
    }
}

pub(super) fn office_font(face: &'static str) -> &'static str {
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
