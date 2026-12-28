use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum List {
    Bullet,
    Number,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum LineSpacing {
    Multiple(f32),
    Exactly(f32),
    AtLeast(f32),
}
pub(super) const NUMBERING: &str = "word/numbering.xml";
const CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml";
impl Paragraph {
    pub fn line_rule(&self) -> LineSpacing {
        match self.metrics.line {
            Some((n, true)) => LineSpacing::Exactly(n),
            Some((n, false)) => LineSpacing::AtLeast(n),
            None => LineSpacing::Multiple(self.line_spacing),
        }
    }
    pub fn set_line_rule(&mut self, rule: LineSpacing) {
        match rule {
            LineSpacing::Multiple(v) => self.set_multiple_spacing(v),
            LineSpacing::Exactly(n) | LineSpacing::AtLeast(n) => {
                self.metrics.line =
                    Some((n.clamp(1., 720.), matches!(rule, LineSpacing::Exactly(_))));
                self.metrics.explicit_spacing = true;
            }
        }
    }
    pub fn first_indent_chars(&self) -> f32 {
        self.metrics
            .first_chars
            .unwrap_or_else(|| self.metrics.first / self.style.size.max(1.))
    }
    /// Negative values create a hanging indent measured in characters.
    pub fn set_first_indent_chars(&mut self, value: f32) {
        let value = value.clamp(-100., 100.);
        self.metrics.first_chars = Some(value);
        self.metrics.first = 0.;
        if value < 0. {
            self.indent = self.indent.max((-value * self.style.size).min(720.));
        }
    }
    /// A ruler position is physical, even when the source used character units.
    /// Leave the original units intact until the user moves the first-line handle.
    pub fn set_first_indent_points(&mut self, value: f32) {
        self.metrics.first_chars = None;
        self.metrics.first = value.clamp(-720., 720.);
    }
    pub fn set_right_indent(&mut self, value: f32) {
        self.metrics.right = value.clamp(0., 720.);
    }
    pub fn set_justified(&mut self, value: bool) {
        if value {
            self.style.align = Align::Left;
            for r in &mut self.runs {
                r.style.align = Align::Left;
            }
        }
        self.metrics.justify = value;
    }
    pub fn keep_next(&self) -> bool {
        self.metrics.keep_next
    }
    pub fn set_keep_next(&mut self, value: bool) {
        self.metrics.keep_next = value;
    }
    pub fn set_keep_lines(&mut self, value: bool) {
        self.metrics.keep_lines = value;
    }
    pub fn set_widow_control(&mut self, value: bool) {
        self.metrics.allow_orphan = !value;
    }
    fn indent_changed(&self, old: &Self) -> bool {
        self.indent != old.indent
            || self.metrics.first != old.metrics.first
            || self.metrics.first_chars != old.metrics.first_chars
            || self.metrics.right != old.metrics.right
    }
    /// Prefer explicit and inherited outline levels. Older Qingban documents
    /// used only the font size to identify headings in the sidebar.
    pub fn heading_level(&self) -> Option<u8> {
        match self.outline {
            Some(9) => None,
            Some(level) => Some(level + 1),
            None if self.style.size >= 22. => Some(1),
            None if self.style.size >= 16. => Some(2),
            None => None,
        }
    }
    pub fn set_heading_level(&mut self, level: Option<u8>) {
        self.outline = Some(level.map_or(9, |l| l.clamp(1, 9) - 1));
    }
    pub(super) fn paragraph_changed(&self, old: &Self) -> bool {
        self.style.align != old.style.align
            || self.outline != old.outline
            || self.indent_changed(old)
            || self.justified() != old.justified()
            || self.keep_next() != old.keep_next()
            || self.keep_lines() != old.keep_lines()
            || self.widow_control() != old.widow_control()
            || self.before != old.before
            || self.after != old.after
            || self.line_spacing != old.line_spacing
            || self.metrics.line != old.metrics.line
            || self.list_changed(old)
            || self.page_break != old.page_break
    }
    pub fn marker(&self, index: usize) -> String {
        match self.list {
            Some(List::Number) => format!("{index}."),
            Some(List::Bullet) => "•".into(),
            None => String::new(),
        }
    }
}
pub(super) fn paragraph_props(
    old: Option<Node>,
    orig: Option<&Paragraph>,
    p: &Paragraph,
    id: Option<u32>,
) -> String {
    let align = match p.style.align {
        Align::Left if p.justified() => "both",
        Align::Left => "left",
        Align::Right => "right",
        Align::Center => "center",
    };
    let align_changed =
        orig.is_none_or(|o| o.style.align != p.style.align || o.justified() != p.justified());
    let list_changed = orig.is_none_or(|o| p.list_changed(o));
    let spacing = orig.is_none_or(|o| {
        o.line_spacing != p.line_spacing
            || o.metrics.line != p.metrics.line
            || o.before != p.before
            || o.after != p.after
    });
    let indent = orig.is_none_or(|o| p.indent_changed(o) || list_changed);
    let page = orig.is_none_or(|o| o.page_break != p.page_break);
    let outline = orig.is_none_or(|o| o.outline != p.outline);
    let toggles = [
        (
            "keepNext",
            p.keep_next(),
            orig.is_some_and(Paragraph::keep_next),
        ),
        (
            "keepLines",
            p.keep_lines(),
            orig.is_some_and(Paragraph::keep_lines),
        ),
        (
            "widowControl",
            p.widow_control(),
            orig.is_none_or(Paragraph::widow_control),
        ),
    ];
    // Existing and new properties must use the same ordering. For example,
    // changing keepNext alone must not move it behind an inherited keepLines,
    // or append widowControl after numbering in a list.
    let mut kept = Vec::<(u8, String)>::new();
    let mut put = |name: &str, xml: String| {
        let order = match name {
            "pStyle" => 0,
            "keepNext" => 1,
            "keepLines" => 2,
            "pageBreakBefore" => 3,
            "framePr" => 4,
            "widowControl" => 5,
            "numPr" => 6,
            "spacing" => 8,
            "ind" => 9,
            "contextualSpacing" | "mirrorIndents" | "suppressOverlap" => 10,
            "jc" => 11,
            "textDirection" | "textAlignment" | "textboxTightWrap" => 12,
            "outlineLvl" => 13,
            "divId" | "cnfStyle" => 14,
            "rPr" | "sectPr" | "pPrChange" => 15,
            _ => 7,
        };
        kept.push((order, xml));
    };
    if let Some(pr) = old {
        for c in pr.children().filter(Node::is_element) {
            let name = c.tag_name().name();
            let replace = match name {
                "jc" => align_changed,
                "numPr" => list_changed,
                "spacing" => spacing,
                "ind" => indent,
                "pageBreakBefore" => page,
                "outlineLvl" => outline,
                _ => toggles
                    .iter()
                    .any(|&(key, new, old)| new != old && tag(c, key)),
            };
            if !replace {
                put(name, raw(c).into());
            }
        }
    }
    for (key, new, old) in toggles {
        if new != old {
            put(key, format!(r#"<w:{key} w:val="{}"/>"#, new as u8));
        }
    }
    if page && (p.page_break || orig.is_some()) {
        put(
            "pageBreakBefore",
            format!(r#"<w:pageBreakBefore w:val="{}"/>"#, p.page_break as u8),
        );
    }
    if list_changed {
        if let Some(id) = id {
            let level = p.list_reference().map_or(0, |r| r.index);
            put(
                "numPr",
                format!(r#"<w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{id}"/></w:numPr>"#),
            );
        } else if orig.is_some_and(|o| o.list.is_some()) {
            // Explicitly cancel numbering inherited from a paragraph style.
            put("numPr", r#"<w:numPr><w:numId w:val="0"/></w:numPr>"#.into());
        }
    }
    if spacing {
        let (line, rule) = match p.metrics.line {
            Some((h, true)) => (h * 20., "exact"),
            Some((h, false)) => (h * 20., "atLeast"),
            None => (p.line_spacing * 240., "auto"),
        };
        put(
            "spacing",
            format!(
                r#"<w:spacing w:before="{}" w:after="{}" w:line="{}" w:lineRule="{rule}"/>"#,
                (p.before * 20.).round(),
                (p.after * 20.).round(),
                line.round()
            ),
        );
    }
    if indent
        && (p.inset() != 0. || p.first_indent() != 0. || p.right_indent() != 0. || old.is_some())
    {
        let (key, amount) = if p.list.is_some() {
            ("hanging", (p.inset() - p.indent) * 20.)
        } else if let Some(n) = p.metrics.first_chars {
            (
                if n < 0. {
                    "hangingChars"
                } else {
                    "firstLineChars"
                },
                n.abs() * 100.,
            )
        } else {
            let n = p.first_indent();
            (if n < 0. { "hanging" } else { "firstLine" }, n.abs() * 20.)
        };
        put(
            "ind",
            format!(
                r#"<w:ind w:left="{}" w:right="{}" w:{key}="{}"/>"#,
                (p.inset() * 20.).round(),
                (p.right_indent() * 20.).round(),
                amount.round()
            ),
        );
    }
    if align_changed {
        put("jc", format!(r#"<w:jc w:val="{align}"/>"#));
    }
    if outline && let Some(level) = p.outline {
        put("outlineLvl", format!(r#"<w:outlineLvl w:val="{level}"/>"#));
    }
    kept.sort_by_key(|v| v.0);
    let xml: String = kept.into_iter().map(|v| v.1).collect();
    old.map_or_else(|| format!("<w:pPr>{xml}</w:pPr>"), |pr| wrap(pr, &xml))
}

/// Clone only the chosen instance, retaining the abstract style and any
/// custom level overrides. The original number and all its users are intact.
fn restarted(root: Node, source: u32, id: u32) -> Result<String> {
    let num = root
        .children()
        .find(|&n| tag(n, "num") && attr(n, "numId").and_then(|s| s.parse().ok()) == Some(source))
        .context("原编号实例不可用")?;
    let attr = num
        .attributes()
        .find(|a| a.name() == "numId")
        .context("缺少原编号")?;
    let local = |r: Range<usize>| r.start - num.range().start..r.end - num.range().start;
    let mut edits = vec![(local(attr.range_value()), id.to_string())];
    let start = r#"<w:startOverride w:val="1"/>"#;
    if let Some(lvl) = num
        .children()
        .find(|&n| tag(n, "lvlOverride") && super::attr(n, "ilvl") == Some("0"))
    {
        if let Some(old) = child(lvl, "startOverride") {
            edits.push((local(old.range()), start.into()));
        } else {
            edits.push((
                local(lvl.range()),
                wrap(lvl, &format!("{start}{}", contents(lvl))),
            ));
        }
    } else {
        let pos = child(num, "abstractNumId")
            .context("原编号缺少样式")?
            .range()
            .end;
        edits.push((
            local(pos..pos),
            format!(r#"<w:lvlOverride w:ilvl="0">{start}</w:lvlOverride>"#),
        ));
    }
    patch(raw(num), edits)
}

/// Add independent numbering definitions only for newly created lists. The
/// existing numbering part and IDs are retained for every untouched paragraph.
pub(super) fn prepare_lists(
    d: &Word,
    changes: &mut Changes,
    rels: &mut String,
    types: &mut String,
) -> Result<Vec<Option<u32>>> {
    let mut ids = vec![None; d.lines.len()];
    let changed =
        |p: &Paragraph| p.list.is_some() && p.origin.is_none_or(|i| p.list_changed(&d.original[i]));
    if !d.lines.iter().any(changed) {
        return Ok(ids);
    }
    let linked = {
        let rel_doc = Document::parse(rels)?;
        let mut targets = rel_doc
            .root_element()
            .children()
            .filter(|&r| attr(r, "Type").is_some_and(|kind| kind.ends_with("/numbering")));
        let target = targets.next();
        ensure!(
            targets.next().is_none(),
            "文档包含多套编号关系，原定义已保留"
        );
        if let Some(r) = target {
            ensure!(
                attr(r, "TargetMode") != Some("External")
                    && attr(r, "Target").is_some_and(|t| relative(PART, t) == NUMBERING),
                "文档包含自定义编号关系，原定义已保留"
            );
        }
        target.is_some()
    };
    let original = if linked {
        d.pkg.xml(NUMBERING)?
    } else {
        ensure!(
            !d.pkg.part_names().any(|p| p == NUMBERING),
            "编号文件缺少文档关系，原定义已保留"
        );
        let mut id = 1;
        while rels.contains(&format!("rIdQBNum{id}")) {
            id += 1;
        }
        add_rel(rels, &format!("rIdQBNum{id}"), "numbering", "numbering.xml")?;
        add_type(types, NUMBERING, CONTENT_TYPE)?;
        format!(r#"<w:numbering xmlns:w="{W}"></w:numbering>"#)
    };
    let doc = Document::parse(&original)?;
    let root = doc.root_element();
    ensure!(tag(root, "numbering"), "编号定义无效，已保留原文档");
    let mut next = root
        .children()
        .filter(Node::is_element)
        .filter_map(|n| {
            attr(n, "abstractNumId")
                .or_else(|| attr(n, "numId"))?
                .parse::<u32>()
                .ok()
        })
        .max()
        .unwrap_or(0);
    let mut defs = String::new();
    let mut nums = String::new();
    let mut prev = None;
    let mut assigned = HashMap::new();
    let mut templates = [None; 2];
    for (idx, line) in d.lines.iter().enumerate() {
        let Some(kind) = line.list else {
            prev = None;
            continue;
        };
        let instance = line.list_reference().map(|r| r.id);
        let existing = match instance {
            Some(numbering::Instance::Native(id)) => Some(id),
            Some(key) => assigned.get(&key).copied(),
            None => prev.filter(|(k, _)| *k == kind).map(|(_, id)| id),
        };
        let id = if let Some(id) = existing {
            id
        } else {
            next = next.checked_add(1).context("编号数量超出上限")?;
            if let Some(numbering::Instance::Restart(_, source)) = instance {
                nums.push_str(&restarted(root, source, next)?);
            } else {
                let template =
                    *templates[usize::from(kind == List::Bullet)].get_or_insert_with(|| {
                        defs.push_str(&numbering::default_xml(kind, next));
                        next
                    });
                nums.push_str(&format!(
                    r#"<w:num w:numId="{next}"><w:abstractNumId w:val="{template}"/></w:num>"#
                ));
            }
            if let Some(key) = instance {
                assigned.insert(key, next);
            }
            next
        };
        ids[idx] = Some(id);
        prev = Some((kind, id));
    }
    if nums.is_empty() {
        return Ok(ids);
    }
    let existing = contents(root);
    let offset = |n: Node| n.range().start - root.range().start - raw(root).find('>').unwrap() - 1;
    let end = child(root, "numIdMacAtCleanup").map_or(existing.len(), offset);
    let at = child(root, "num").map_or(end, offset);
    ensure!(at <= end, "编号定义顺序异常");
    let xml = wrap(
        root,
        &format!(
            "{}{defs}{}{nums}{}",
            &existing[..at],
            &existing[at..end],
            &existing[end..]
        ),
    );
    Document::parse(&xml).context("编号定义无效，已保留原文档")?;
    changes.insert(NUMBERING.into(), xml.into_bytes());
    Ok(ids)
}

#[cfg(test)]
mod formatting_tests {
    use super::*;
    use crate::{Body, Kind};

    #[test]
    fn word_formatting_preserves_neighbor_fonts_and_exact_paragraph_metrics() {
        let read = |bytes| {
            let Body::Word(doc) = Body::read(Kind::Word, bytes).unwrap() else {
                unreachable!()
            };
            doc
        };
        let mut d = read(Kind::Word.template().to_vec());
        d.lines[0].text = "Hello 世界!".into();
        let old = d.lines[0].style;
        d.lines[0].format(
            0..0,
            old,
            Style {
                font: Some("Arial"),
                ..old
            },
        );
        let mut d = read(d.bytes().unwrap());
        let p = &mut d.lines[0];
        let old = p.style;
        let song = editor_fonts()
            .iter()
            .find(|(name, _)| *name == "宋体")
            .unwrap()
            .1;
        p.format(
            6..8,
            old,
            Style {
                font: Some(song),
                ..old
            },
        );
        p.set_first_indent_chars(-2.);
        p.set_right_indent(14.);
        p.set_line_rule(LineSpacing::Exactly(21.));
        p.before = 9.;
        p.after = 12.;
        p.set_keep_next(true);
        p.set_keep_lines(true);
        p.set_justified(true);
        p.set_widow_control(false);
        let mut d = read(d.bytes().unwrap());
        let p = &mut d.lines[0];
        assert_eq!(p.style_at(0).font, Some("Arial"));
        assert_eq!(p.style_at(6).font, Some(song));
        assert_eq!(p.style_at(8).font, Some("Arial"));
        assert_eq!(p.first_indent_chars(), -2.);
        assert_eq!(p.right_indent(), 14.);
        assert_eq!(p.line_rule(), LineSpacing::Exactly(21.));
        assert_eq!((p.before, p.after), (9., 12.));
        assert!(p.keep_next() && p.keep_lines() && p.justified() && !p.widow_control());
        p.set_line_rule(LineSpacing::Multiple(1.5));
        p.set_first_indent_chars(0.);
        p.set_justified(false);
        p.set_keep_next(false);
        let d = read(d.bytes().unwrap());
        let p = &d.lines[0];
        let xml = d.pkg.xml(PART).unwrap();
        assert!(xml.find("<w:keepNext").unwrap() < xml.find("<w:keepLines").unwrap());
        assert!(xml.find("<w:keepLines").unwrap() < xml.find("<w:widowControl").unwrap());
        assert!(!p.justified() && !p.keep_next());
        assert_eq!(p.first_indent(), 0.);
        assert_eq!(p.line_rule(), LineSpacing::Multiple(1.5));
        assert_eq!(p.style_at(7).font, Some(song));
    }
}
