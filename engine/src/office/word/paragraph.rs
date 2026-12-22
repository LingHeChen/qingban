use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum List {
    Bullet,
    Number,
}
pub(super) const NUMBERING: &str = "word/numbering.xml";
const CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml";
impl Paragraph {
    pub(super) fn paragraph_changed(&self, old: &Self) -> bool {
        self.style.align != old.style.align
            || self.indent != old.indent
            || self.before != old.before
            || self.after != old.after
            || self.line_spacing != old.line_spacing
            || self.metrics.line != old.metrics.line
            || self.list != old.list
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
    let align_changed = orig.is_none_or(|o| o.style.align != p.style.align);
    let list_changed = orig.is_none_or(|o| p.list != o.list);
    let spacing = orig.is_none_or(|o| {
        o.line_spacing != p.line_spacing
            || o.metrics.line != p.metrics.line
            || o.before != p.before
            || o.after != p.after
    });
    let indent = orig.is_none_or(|o| o.indent != p.indent || list_changed);
    let page = orig.is_none_or(|o| o.page_break != p.page_break);
    let mut kept = Vec::<(u8, String)>::new();
    if let Some(pr) = old {
        for c in pr.children().filter(Node::is_element) {
            let order = match c.tag_name().name() {
                "jc" if align_changed => continue,
                "jc" => 7,
                "numPr" if list_changed => continue,
                "spacing" if spacing => continue,
                "ind" if indent => continue,
                "pageBreakBefore" if page => continue,
                "pStyle" => 0,
                "keepNext" | "keepLines" => 1,
                "pageBreakBefore" => 2,
                "numPr" => 3,
                "spacing" => 5,
                "ind" => 6,
                "rPr" | "sectPr" | "pPrChange" => 9,
                _ => 4,
            };
            kept.push((order, raw(c).into()));
        }
    }
    if page && (p.page_break || orig.is_some()) {
        kept.push((
            2,
            format!(r#"<w:pageBreakBefore w:val="{}"/>"#, p.page_break as u8),
        ));
    }
    if list_changed {
        if let Some(id) = id {
            let level = p.list_reference().map_or(0, |r| r.index);
            kept.push((
                3,
                format!(r#"<w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{id}"/></w:numPr>"#),
            ));
        } else if orig.is_some_and(|o| o.list.is_some()) {
            // Explicitly cancel numbering inherited from a paragraph style.
            kept.push((3, r#"<w:numPr><w:numId w:val="0"/></w:numPr>"#.into()));
        }
    }
    if spacing {
        let (line, rule) = match p.metrics.line {
            Some((h, true)) => (h * 20., "exact"),
            Some((h, false)) => (h * 20., "atLeast"),
            None => (p.line_spacing * 240., "auto"),
        };
        kept.push((
            5,
            format!(
                r#"<w:spacing w:before="{}" w:after="{}" w:line="{}" w:lineRule="{rule}"/>"#,
                (p.before * 20.).round(),
                (p.after * 20.).round(),
                line.round()
            ),
        ));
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
        kept.push((
            6,
            format!(
                r#"<w:ind w:left="{}" w:right="{}" w:{key}="{}"/>"#,
                (p.inset() * 20.).round(),
                (p.right_indent() * 20.).round(),
                amount.round()
            ),
        ));
    }
    if align_changed {
        kept.push((7, format!(r#"<w:jc w:val="{align}"/>"#)));
    }
    kept.sort_by_key(|v| v.0);
    let xml: String = kept.into_iter().map(|v| v.1).collect();
    format!("<w:pPr>{xml}</w:pPr>")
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
        |p: &Paragraph| p.list.is_some() && p.origin.is_none_or(|i| d.original[i].list != p.list);
    if !d.lines.iter().any(changed) {
        return Ok(ids);
    }
    let original = if d
        .pkg
        .rels(PART)
        .unwrap_or_default()
        .values()
        .any(|p| p == NUMBERING)
    {
        d.pkg.xml(NUMBERING)?
    } else {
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
    for (idx, line) in d.lines.iter().enumerate() {
        let Some(kind) = line.list else {
            prev = None;
            continue;
        };
        if let Some(r) = line.list_reference() {
            ids[idx] = Some(r.id);
            prev = Some((kind, r.id));
            continue;
        }
        if !changed(line) {
            prev = None;
            continue;
        }
        if let Some((k, id)) = prev
            && k == kind
        {
            ids[idx] = Some(id);
            continue;
        }
        next = next.checked_add(1).context("编号数量超出上限")?;
        let (fmt, text) = if kind == List::Bullet {
            ("bullet", "•")
        } else {
            ("decimal", "%1.")
        };
        defs.push_str(&format!(r#"<w:abstractNum w:abstractNumId="{next}"><w:multiLevelType w:val="singleLevel"/><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="{fmt}"/><w:lvlText w:val="{text}"/><w:lvlJc w:val="left"/></w:lvl></w:abstractNum>"#));
        nums.push_str(&format!(
            r#"<w:num w:numId="{next}"><w:abstractNumId w:val="{next}"/></w:num>"#
        ));
        ids[idx] = Some(next);
        prev = Some((kind, next));
    }
    let existing = contents(root);
    let at = child(root, "num").map_or(existing.len(), |n| {
        n.range().start - root.range().start - raw(root).find('>').unwrap() - 1
    });
    let xml = wrap(
        root,
        &format!("{}{defs}{}{nums}", &existing[..at], &existing[at..]),
    );
    changes.insert(NUMBERING.into(), xml.into_bytes());
    Ok(ids)
}
