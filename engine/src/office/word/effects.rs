//! Resolve missing run properties by inheritance, explicit "none" as a reset.
//! An unrelated edit must not turn an inherited effect into a direct override.
use super::*;
use crate::{FontScript, Highlight, Strike};

const COLORS: &[(Highlight, &str)] = &[
    (Highlight::None, "none"),
    (Highlight::Yellow, "yellow"),
    (Highlight::Green, "green"),
    (Highlight::Cyan, "cyan"),
    (Highlight::Magenta, "magenta"),
    (Highlight::Blue, "blue"),
    (Highlight::Red, "red"),
    (Highlight::DarkBlue, "darkBlue"),
    (Highlight::DarkCyan, "darkCyan"),
    (Highlight::DarkGreen, "darkGreen"),
    (Highlight::DarkMagenta, "darkMagenta"),
    (Highlight::DarkRed, "darkRed"),
    (Highlight::DarkYellow, "darkYellow"),
    (Highlight::DarkGray, "darkGray"),
    (Highlight::LightGray, "lightGray"),
    (Highlight::Black, "black"),
    (Highlight::White, "white"),
];

#[derive(Default)]
pub(super) struct Overrides {
    highlight: Option<Highlight>,
    strike: Option<Strike>,
    script: Option<FontScript>,
}
impl Overrides {
    pub(super) fn read(&mut self, pr: Node) {
        let val = |key| attr(child(pr, key)?, "val");
        if let Some(name) = val("highlight")
            && let Some(&(value, _)) = COLORS.iter().find(|(_, n)| *n == name)
        {
            self.highlight = Some(value);
        }
        let single = child(pr, "strike").map(enabled);
        let double = child(pr, "dstrike").map(enabled);
        if single.is_some() || double.is_some() {
            self.strike = Some(if double == Some(true) {
                Strike::Double
            } else if single == Some(true) {
                Strike::Single
            } else {
                Strike::None
            });
        }
        self.script = match val("vertAlign") {
            Some("superscript") => Some(FontScript::Superscript),
            Some("subscript") => Some(FontScript::Subscript),
            Some("baseline") => Some(FontScript::Baseline),
            _ => self.script,
        };
    }
    pub(super) fn apply(&self, effects: &mut FontEffects) {
        effects.highlight = self.highlight.unwrap_or(effects.highlight);
        effects.strike = self.strike.unwrap_or(effects.strike);
        effects.script = self.script.unwrap_or(effects.script);
    }
}

pub(super) fn replaced(prop: Node, old: FontEffects, new: FontEffects) -> bool {
    match prop.tag_name().name() {
        "highlight" => old.highlight != new.highlight,
        "strike" | "dstrike" => old.strike != new.strike,
        "vertAlign" => old.script != new.script,
        _ => false,
    }
}

pub(super) fn xml(old: FontEffects, new: FontEffects) -> (&'static str, String, &'static str) {
    let strike = if old.strike == new.strike {
        ""
    } else {
        match new.strike {
            Strike::Single => "<w:strike/>",
            Strike::Double => "<w:dstrike/>",
            Strike::None if old.strike == Strike::Double => r#"<w:dstrike w:val="0"/>"#,
            Strike::None => r#"<w:strike w:val="0"/>"#,
        }
    };
    let highlight = if old.highlight == new.highlight {
        String::new()
    } else {
        let (_, color) = COLORS
            .iter()
            .find(|(color, _)| *color == new.highlight)
            .expect("all highlight names");
        format!(r#"<w:highlight w:val="{color}"/>"#)
    };
    let script = if old.script == new.script {
        ""
    } else {
        match new.script {
            FontScript::Baseline => r#"<w:vertAlign w:val="baseline"/>"#,
            FontScript::Superscript => r#"<w:vertAlign w:val="superscript"/>"#,
            FontScript::Subscript => r#"<w:vertAlign w:val="subscript"/>"#,
        }
    };
    (strike, highlight, script)
}

/// A change to decoration alone must not rewrite unrelated properties such
/// as theme colors, patterned underlines, complex-script fonts or languages.
pub(super) fn edited_props(pr: Option<Node>, source: Style, new: Style) -> String {
    if (Style {
        align: new.align,
        effects: new.effects,
        ..source
    }) != new
    {
        return run_props(pr, new, source.font != new.font, source.effects);
    }
    if source.effects == new.effects {
        return pr.map_or("", raw).to_owned();
    }
    // Insert only the changed elements, retaining the original relative order
    // of all other children, including extensions and comments.
    let (strike, highlight, script) = xml(source.effects, new.effects);
    let mut pending = [(1, strike), (3, highlight.as_str()), (5, script)];
    let mut inner = String::new();
    for c in pr.into_iter().flat_map(|p| p.children()) {
        if c.is_element() {
            let rank = match c.tag_name().name() {
                "rStyle" | "rFonts" | "b" | "bCs" | "i" | "iCs" | "caps" | "smallCaps" => 0,
                "strike" | "dstrike" => 1,
                "outline" | "shadow" | "emboss" | "imprint" | "noProof" | "snapToGrid"
                | "vanish" | "webHidden" | "color" | "spacing" | "w" | "kern" | "position"
                | "sz" | "szCs" => 2,
                "highlight" => 3,
                "u" | "effect" | "bdr" | "shd" | "fitText" => 4,
                "vertAlign" => 5,
                _ => 6,
            };
            for (k, element) in &mut pending {
                if *k <= rank {
                    inner.push_str(element);
                    *element = "";
                }
            }
            if replaced(c, source.effects, new.effects) {
                continue;
            }
        }
        inner.push_str(raw(c));
    }
    for (_, element) in pending {
        inner.push_str(element);
    }
    pr.map_or_else(|| format!("<w:rPr>{inner}</w:rPr>"), |p| wrap(p, &inner))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Body, Kind};

    fn read(bytes: Vec<u8>) -> Result<Word> {
        let Body::Word(doc) = Body::read(Kind::Word, bytes)? else {
            unreachable!()
        };
        Ok(doc)
    }
    #[test]
    fn word_effects_spans_and_table_roundtrip_keep_unrelated_styles() -> Result<()> {
        let mut d = read(Kind::Word.template().to_vec())?;
        assert!(std::mem::size_of::<Style>() <= 32);
        d.paste_paragraphs(0, 0..0, "H2O 与 x2");
        let p = &mut d.lines[0];
        let base = p.style;
        p.format(0..3, base, Style { bold: true, ..base });
        p.change_effects(1..2, |f| f.script = FontScript::Subscript);
        p.change_effects(7..8, |f| f.script = FontScript::Superscript);
        p.change_effects(1..7, |f| f.highlight = Highlight::Yellow);
        p.change_effects(4..5, |f| f.strike = Strike::Single);
        let table = d.table(0, TableAction::Insert { rows: 1, cols: 2 })?;
        let p = &mut d.lines[table];
        p.text = "表格文字".into();
        p.change_effects(0..2, |f| {
            f.strike = Strike::Double;
            f.highlight = Highlight::Cyan;
        });
        let mut d = read(d.bytes()?)?;
        let p = &mut d.lines[0];
        assert!(p.style_at(0).bold && p.style_at(1).bold && !p.style_at(4).bold);
        assert_eq!(p.style_at(1).effects.script, FontScript::Subscript);
        assert_eq!(p.style_at(7).effects.script, FontScript::Superscript);
        assert_eq!(p.style_at(1).size, base.size);
        assert_eq!(p.style_at(4).effects.strike, Strike::Single);
        assert_eq!(p.style_at(4).effects.highlight, Highlight::Yellow);
        assert!(p.change_effects(0..8, |f| f.highlight = Highlight::None));
        assert!(p.change_effects(1..2, |f| f.script = FontScript::Baseline));
        let d = read(d.bytes()?)?;
        let p = &d.lines[0];
        assert_eq!(p.text, "H2O 与 x2");
        assert_eq!(p.style_at(1).effects, FontEffects::default());
        assert!(p.style_at(1).bold);
        assert_eq!(p.style_at(4).effects.strike, Strike::Single);
        assert_eq!(p.style_at(7).effects.script, FontScript::Superscript);
        let p = &d.lines[table];
        assert_eq!(p.text, "表格文字");
        assert!(p.cell.is_some());
        assert_eq!(p.style_at(0).effects.strike, Strike::Double);
        assert_eq!(p.style_at(0).effects.highlight, Highlight::Cyan);
        assert_eq!(p.style_at(2).effects, FontEffects::default());
        Ok(())
    }
    #[test]
    fn word_effects_only_patch_the_intended_properties() -> Result<()> {
        let pkg = Package::new(Kind::Word.template().to_vec())?;
        let props = r#"<w:rFonts w:ascii="Georgia" w:eastAsia="宋体"/><w:color w:val="123456" w:themeColor="accent1"/><w:szCs w:val="28"/>"#;
        let underline = r#"<w:u w:val="double" w:color="445566"/>"#;
        let xml = format!(
            r#"<w:document xmlns:w="{W}"><w:body><w:p><w:r><w:rPr>{props}{underline}</w:rPr><w:t>保留原格式</w:t></w:r></w:p></w:body></w:document>"#
        );
        let mut d = read(pkg.save(Changes::from([(PART.into(), xml.into_bytes())]))?)?;
        d.lines[0].change_effects(1..3, |effects| effects.highlight = Highlight::Green);
        let d = read(d.bytes()?)?;
        let xml = d.pkg.xml(PART)?;
        assert_eq!(xml.matches(props).count(), 3);
        assert_eq!(xml.matches(underline).count(), 3);
        assert_eq!(xml.matches("<w:highlight ").count(), 1);
        assert_eq!(d.lines[0].style_at(0).effects.highlight, Highlight::None);
        assert_eq!(d.lines[0].style_at(1).effects.highlight, Highlight::Green);
        Ok(())
    }
}
