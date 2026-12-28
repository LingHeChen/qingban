//! Resolve DOCX paragraph properties through docDefaults and basedOn before
//! applying direct formatting. Never put untrusted font names in a static cache.
use super::*;

pub(super) fn enabled(n: Node) -> bool {
    !matches!(attr(n, "val"), Some("false" | "0" | "none" | "off"))
}

use super::fonts::{Fonts, Theme};

// Read each known Latin face once. A fixed multiplier for all typefaces
// changes page breaks, particularly with narrower single-spaced fonts.
fn leading(font: Option<&'static str>) -> f32 {
    const WESTERN: [&str; 9] = [
        "Arial",
        "Courier New",
        "Times New Roman",
        "Georgia",
        "Verdana",
        "Calibri",
        "Cambria",
        "Carlito",
        "Caladea",
    ];
    let Some(i) = WESTERN.iter().position(|&f| Some(f) == font) else {
        return 1.3;
    };
    #[cfg(target_os = "macos")]
    {
        static RATIOS: std::sync::OnceLock<[f32; 9]> = std::sync::OnceLock::new();
        RATIOS.get_or_init(|| WESTERN.map(crate::native::line_ratio))[i]
    }
    #[cfg(windows)]
    {
        // Common Windows hhea ascent, descent and line gap, in em.
        [1.15, 1.133, 1.15, 1.136, 1.215, 1.22, 1.173, 1.22, 1.173][i]
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct TextMetrics {
    pub first: f32,
    pub first_chars: Option<f32>,
    pub complex_indents: bool,
    pub right: f32,
    pub grid: Option<f32>,
    pub snap: Option<bool>,
    pub line: Option<(f32, bool)>,
    pub justify: bool,
    pub explicit_spacing: bool,
    pub style_key: usize,
    pub contextual: bool,
    pub allow_orphan: bool,
    pub keep_lines: bool,
    pub keep_next: bool,
    pub split_break: bool,
    pub tab_interval: f32,
}
impl Paragraph {
    /// Point size of a visual line, shared by the desktop and PDF paginators.
    pub fn line_height(&self, size: f32) -> f32 {
        let m = self.metrics;
        let natural = (size * leading(self.style.font) * 20.).round() / 20.;
        if let Some((h, exact)) = m.line {
            return if exact { h } else { h.max(natural) };
        }
        if let Some(pitch) = m.grid
            && m.snap != Some(false)
        {
            let multiple = self.line_spacing;
            return ((natural / pitch - 0.001).ceil().max(1.) * pitch * multiple).max(1.);
        }
        if m.explicit_spacing || self.style.font.is_some() {
            (natural * self.line_spacing * 20.).round() / 20.
        } else {
            size * self.line_spacing.clamp(1.3, 4.)
        }
    }
    /// On a line grid, extra leading belongs below the base line box.
    /// Align small and large runs to one baseline, including fallback fonts.
    pub fn grid_baseline(&self, size: f32) -> Option<f32> {
        let m = self.metrics;
        let pitch = m
            .grid
            .filter(|_| m.snap != Some(false) && m.line.is_none())?;
        let grid = ((size * leading(self.style.font) / pitch - 0.001)
            .ceil()
            .max(1.)
            * pitch)
            .min(self.line_height(size));
        Some(grid * 0.5 + size * 0.44)
    }
    pub fn set_multiple_spacing(&mut self, value: f32) {
        self.line_spacing = value.clamp(0.5, 10.);
        self.metrics.line = None;
        self.metrics.explicit_spacing = true;
    }
    /// Adjacent paragraph spacing overlaps, including within a cell. A
    /// contextual paragraph suppresses its own space beside the same style.
    pub fn spacing_at(lines: &[Self], i: usize) -> (f32, f32) {
        let p = &lines[i];
        let same = |q: &Self| p.cell == q.cell && p.metrics.style_key == q.metrics.style_key;
        let mut before = p.before;
        if i > 0 {
            let prev = &lines[i - 1];
            if prev.cell == p.cell && !p.page_break {
                if prev.break_after() || (p.metrics.contextual && same(prev)) {
                    before = 0.;
                }
                if !prev.metrics.contextual || !same(prev) {
                    before = (before - prev.after).max(0.);
                }
            }
        }
        let after =
            if p.break_after() || (p.metrics.contextual && lines.get(i + 1).is_some_and(same)) {
                0.
            } else {
                p.after
            };
        (before, after)
    }
    pub fn keep_lines(&self) -> bool {
        self.metrics.keep_lines
    }
    pub fn widow_control(&self) -> bool {
        !self.metrics.allow_orphan
    }
    /// By default a terminal w:br type="page" leaves its paragraph
    /// mark on this page. The compatibility flag moves the mark too.
    pub fn break_after(&self) -> bool {
        !self.metrics.split_break
            && self.cell.is_none()
            && self.text.ends_with('\n')
            && self
                .page_splits
                .last()
                .is_some_and(|i| *i + 1 == self.text.chars().count())
    }
    pub fn tab_interval(&self) -> f32 {
        if self.metrics.tab_interval > 0. {
            self.metrics.tab_interval
        } else {
            36.
        }
    }
    pub fn page_break_at(&self, at: usize) -> bool {
        if at == 0 {
            self.page_break
        } else {
            self.page_splits.binary_search(&(at - 1)).is_ok()
        }
    }
    pub fn first_indent(&self) -> f32 {
        self.metrics
            .first_chars
            .map_or(self.metrics.first, |v| v * self.style.size)
    }
    pub fn right_indent(&self) -> f32 {
        self.metrics.right
    }
    pub fn justified(&self) -> bool {
        self.metrics.justify && self.style.align == Align::Left
    }
    pub fn largest_size(&self) -> f32 {
        self.runs
            .iter()
            .map(|r| r.style.size)
            .fold(self.style.size, f32::max)
    }
}

#[derive(Clone, Copy)]
pub struct TabStop {
    pub pos: f32,
    pub align: Align,
    pub leader: Option<char>,
}

impl TabStop {
    pub fn target(self, following: f32) -> f32 {
        self.pos
            - match self.align {
                Align::Left => 0.,
                Align::Center => following * 0.5,
                Align::Right => following,
            }
    }
}

#[derive(Clone, Default)]
pub(super) struct ParagraphStyle {
    pub tabs: Vec<TabStop>,
    pub run: Style,
    pub fonts: Fonts,
    pub metrics: TextMetrics,
    pub before: Option<f32>,
    pub after: Option<f32>,
    pub spacing: Option<f32>,
    pub left: Option<f32>,
    pub list_id: Option<u32>,
    pub list_level: usize,
    pub bottom: Option<(Rule, f32)>,
    pub top: Option<(Rule, f32)>,
    pub page_break: bool,
    pub outline: Option<u8>,
}

impl ParagraphStyle {
    pub fn apply(&mut self, pr: Node) {
        if let Some(level) = child(pr, "outlineLvl")
            .and_then(|n| attr(n, "val")?.parse::<u8>().ok())
            .filter(|&level| level <= 9)
        {
            self.outline = Some(level);
        }
        if let Some(tabs) = child(pr, "tabs") {
            for tab in tabs.children().filter(|&n| tag(n, "tab")).take(128) {
                let Some(pos) = number(tab, "pos").map(|n| n / 20.) else {
                    continue;
                };
                self.tabs.retain(|t| t.pos != pos);
                let align = match attr(tab, "val") {
                    Some("clear" | "bar") => continue,
                    Some("right" | "end" | "decimal") => Align::Right,
                    Some("center") => Align::Center,
                    _ => Align::Left,
                };
                let leader = match attr(tab, "leader") {
                    Some("dot" | "middleDot") => Some('.'),
                    Some("hyphen") => Some('-'),
                    Some("underscore" | "heavy") => Some('_'),
                    _ => None,
                };
                if self.tabs.len() < 128 {
                    self.tabs.push(TabStop { pos, align, leader });
                }
            }
            self.tabs.sort_by(|a, b| a.pos.total_cmp(&b.pos));
        }
        if let Some(num) = child(pr, "numPr") {
            if let Some(id) = child(num, "numId")
                .and_then(|n| attr(n, "val"))
                .and_then(|s| s.parse().ok())
            {
                self.list_id = Some(id);
            }
            if let Some(level) = child(num, "ilvl")
                .and_then(|n| attr(n, "val"))
                .and_then(|s| s.parse().ok())
            {
                self.list_level = level;
            }
        }
        if let Some(jc) = child(pr, "jc").and_then(|n| attr(n, "val")) {
            self.run.align = match jc {
                "center" => Align::Center,
                "right" | "end" => Align::Right,
                _ => Align::Left,
            };
            self.metrics.justify = matches!(jc, "both" | "distribute");
        }
        if let Some(sp) = child(pr, "spacing") {
            let twips = |name| number(sp, name).map(|n| (n / 20.).clamp(0., 720.));
            self.before = twips("before").or(self.before);
            self.after = twips("after").or(self.after);
            if let Some(line) = number(sp, "line") {
                match attr(sp, "lineRule") {
                    Some("atLeast" | "exact") => {
                        self.metrics.line = Some((
                            (line.abs() / 20.).clamp(1., 1440.),
                            attr(sp, "lineRule") == Some("exact"),
                        ))
                    }
                    _ => {
                        self.spacing = Some((line / 240.).clamp(0.5, 10.));
                        self.metrics.line = None;
                        self.metrics.explicit_spacing = true;
                    }
                }
            }
        }
        self.metrics.complex_indents |= child(pr, "bidi").is_some_and(enabled)
            || child(pr, "mirrorIndents").is_some_and(enabled);
        if let Some(ind) = child(pr, "ind") {
            // A physical ruler cannot round-trip character-based side indents,
            // negative margins or an extension it does not understand.
            self.metrics.complex_indents |= ind.attributes().any(|a| {
                let limit = match a.name() {
                    "left" | "right" | "start" | "end" | "firstLine" | "hanging" => 14_400,
                    "firstLineChars" | "hangingChars" => 10_000,
                    _ => return true,
                };
                !a.value().parse::<u32>().is_ok_and(|n| n <= limit)
            }) || ind.children().any(|n| n.is_element());
            let delta = |a, b| number(ind, a).or_else(|| number(ind, b).map(|v| -v));
            if let Some(v) = delta("firstLine", "hanging") {
                self.metrics.first = (v / 20.).clamp(-720., 720.);
                self.metrics.first_chars = None;
            }
            if let Some(v) = delta("firstLineChars", "hangingChars") {
                self.metrics.first_chars = Some((v / 100.).clamp(-100., 100.));
            }
            if let Some(v) = number(ind, "start").or_else(|| number(ind, "left")) {
                self.left = Some((v / 20.).clamp(0., 720.))
            }
            if let Some(v) = number(ind, "end").or_else(|| number(ind, "right")) {
                self.metrics.right = (v / 20.).clamp(0., 720.);
            }
        }
        if let Some(bdr) = child(pr, "pBdr") {
            for (side, target) in [("top", &mut self.top), ("bottom", &mut self.bottom)] {
                if let Some(b) = child(bdr, side) {
                    *target =
                        Rule::read(b).map(|r| (r, number(b, "space").unwrap_or(0.).clamp(0., 32.)));
                }
            }
        }
        if let Some(n) = child(pr, "contextualSpacing") {
            self.metrics.contextual = enabled(n);
        }
        if let Some(n) = child(pr, "widowControl") {
            self.metrics.allow_orphan = !enabled(n);
        }
        if let Some(n) = child(pr, "keepLines") {
            self.metrics.keep_lines = enabled(n);
        }
        if let Some(n) = child(pr, "keepNext") {
            self.metrics.keep_next = enabled(n);
        }
        if let Some(n) = child(pr, "snapToGrid") {
            self.metrics.snap = Some(enabled(n));
        }
        if let Some(n) = child(pr, "pageBreakBefore") {
            self.page_break = enabled(n);
        }
    }
}

/// Character styles are an overlay. Missing properties inherit from the
/// paragraph, while bold / italic in a style toggle the preceding setting.
#[derive(Default)]
struct Character {
    bold: bool,
    italic: bool,
    underline: Option<bool>,
    effects: effects::Overrides,
    size: Option<f32>,
    color: Option<u32>,
    fonts: Fonts,
}
impl Character {
    fn read(&mut self, pr: Node, theme: &Theme) {
        self.bold ^= child(pr, "b").is_some_and(enabled);
        self.italic ^= child(pr, "i").is_some_and(enabled);
        self.effects.read(pr);
        if let Some(u) = child(pr, "u") {
            self.underline = Some(enabled(u));
        }
        if let Some(size) = child(pr, "sz").and_then(|n| number(n, "val")) {
            self.size = Some((size / 2.).clamp(5., 180.));
        }
        self.color = child(pr, "color")
            .and_then(|n| attr(n, "val"))
            .and_then(rgb)
            .or(self.color);
        self.fonts.read(pr, theme);
    }
    fn apply(&self, st: &mut Style, fonts: &mut Fonts) {
        st.bold ^= self.bold;
        st.italic ^= self.italic;
        st.underline = self.underline.unwrap_or(st.underline);
        self.effects.apply(&mut st.effects);
        st.size = self.size.unwrap_or(st.size);
        st.color = self.color.unwrap_or(st.color);
        fonts.overlay(self.fonts);
    }
}

#[derive(Default)]
pub(super) struct Styles {
    characters: HashMap<String, Character>,
    theme: Theme,
    pub normal: ParagraphStyle,
    pub tables: HashMap<String, layout::TableStyle>,
    pub default_table: layout::TableStyle,
    pub by_id: HashMap<String, ParagraphStyle>,
    pub table_grid: bool,
    pub legacy_indent: bool,
    pub even_odd: bool,
    pub split_break: bool,
    pub small_fractions: bool,
    pub tab_interval: f32,
}

impl Styles {
    pub fn read(pkg: &Package) -> Self {
        let mut out = Self::default();
        let mut language = None;
        if let Ok(xml) = pkg.xml("word/settings.xml")
            && let Ok(d) = Document::parse(&xml)
        {
            let root = d.root_element();
            language = child(root, "themeFontLang")
                .and_then(|n| attr(n, "eastAsia"))
                .map(str::to_owned);
            out.small_fractions = child(root, "mathPr")
                .and_then(|pr| child(pr, "smallFrac"))
                .is_some_and(enabled);
            out.tab_interval = child(root, "defaultTabStop")
                .and_then(|n| number(n, "val"))
                .map_or(36., |v| (v / 20.).clamp(1., 720.));
            out.even_odd = child(root, "evenAndOddHeaders").is_some_and(enabled);
            if let Some(compat) = child(root, "compat") {
                out.split_break = child(compat, "splitPgBreakAndParaMark").is_some_and(enabled);
                out.table_grid = child(compat, "adjustLineHeightInTable").is_some_and(enabled);
                out.legacy_indent = compat.children().any(|n| {
                    tag(n, "compatSetting")
                        && attr(n, "name") == Some("compatibilityMode")
                        && number(n, "val").is_some_and(|mode| mode < 15.)
                });
            }
        }
        out.theme = Theme::read(pkg, language.as_deref());
        let Ok(xml) = pkg.xml("word/styles.xml") else {
            return out;
        };
        let Ok(d) = Document::parse(&xml) else {
            return out;
        };
        let root = d.root_element();
        let mut defaults = ParagraphStyle::default();
        defaults.run.color = 0;
        if let Some(p) = child(root, "docDefaults") {
            if let Some(pr) = desc(p, "rPr") {
                read_props(pr, &mut defaults.run);
                defaults.fonts.read(pr, &out.theme);
            }
            if let Some(pr) = desc(p, "pPr") {
                defaults.apply(pr);
            }
        }
        let styles: HashMap<_, _> = root
            .children()
            .filter(|&n| {
                tag(n, "style")
                    && matches!(attr(n, "type"), Some("paragraph" | "table" | "character"))
            })
            .filter_map(|n| Some((attr(n, "styleId")?, n)))
            .collect();
        out.normal = defaults.clone();
        let default = |n| matches!(attr(n, "default"), Some("1" | "true" | "on"));
        let normal_declared = styles
            .values()
            .any(|&n| attr(n, "type") == Some("paragraph") && default(n));
        for (&id, &style) in &styles {
            let mut chain = Vec::new();
            let mut next = Some(style);
            // Malformed documents can contain a cycle in the inheritance tree.
            while let Some(s) = next {
                if chain.len() == 32 || chain.contains(&s) {
                    break;
                }
                chain.push(s);
                next = child(s, "basedOn")
                    .and_then(|n| attr(n, "val"))
                    .and_then(|v| styles.get(v))
                    .copied()
                    .filter(|&s| attr(s, "type") == attr(style, "type"));
            }
            if attr(style, "type") == Some("character") {
                let mut value = Character::default();
                for s in chain.into_iter().rev() {
                    if let Some(pr) = child(s, "rPr") {
                        value.read(pr, &out.theme);
                    }
                }
                out.characters.insert(id.to_owned(), value);
                continue;
            }
            if attr(style, "type") == Some("table") {
                let mut table = layout::TableStyle::default();
                for s in chain.into_iter().rev() {
                    if let Some(pr) = child(s, "tblPr") {
                        table.apply(pr);
                    }
                }
                if default(style) {
                    out.default_table = table;
                }
                out.tables.insert(id.to_owned(), table);
                continue;
            }
            let mut value = defaults.clone();
            for s in chain.into_iter().rev() {
                if let Some(pr) = child(s, "pPr") {
                    value.apply(pr);
                }
                if let Some(pr) = child(s, "rPr") {
                    read_props(pr, &mut value.run);
                    value.fonts.read(pr, &out.theme);
                }
            }
            value.metrics.style_key = style.range().start;
            if default(style) || (id == "Normal" && !normal_declared) {
                out.normal = value.clone();
            }
            out.by_id.insert(id.to_owned(), value);
        }
        out
    }
    pub fn run(&self, pr: Node, st: &mut Style, fonts: &mut Fonts) {
        if let Some(style) = child(pr, "rStyle")
            .and_then(|n| attr(n, "val"))
            .and_then(|id| self.characters.get(id))
        {
            style.apply(st, fonts);
        }
        read_props(pr, st);
        fonts.read(pr, &self.theme);
    }
    pub fn paragraph(&self, p: Node) -> ParagraphStyle {
        let Some(pr) = child(p, "pPr") else {
            return self.normal.clone();
        };
        let mut style = child(pr, "pStyle")
            .and_then(|n| attr(n, "val"))
            .and_then(|v| self.by_id.get(v))
            .cloned()
            .unwrap_or_else(|| self.normal.clone());
        style.apply(pr);
        style
    }
}
