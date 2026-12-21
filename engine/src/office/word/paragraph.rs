use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum List {
    Bullet,
    Number,
}
const NUMBERING: &str = "word/numbering.xml";
const CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml";
pub(super) fn read_lists(pkg: &Package) -> HashMap<u32, List> {
    let mut lists = HashMap::new();
    if let Ok(text) = pkg.xml(NUMBERING)
        && let Ok(doc) = Document::parse(&text)
    {
        let mut types = HashMap::new();
        for a in doc
            .root_element()
            .children()
            .filter(|&n| tag(n, "abstractNum"))
        {
            if let Some(id) = attr(a, "abstractNumId")
                && let Some(fmt) = desc(a, "numFmt").and_then(|n| attr(n, "val"))
            {
                match fmt {
                    "bullet" => {
                        types.insert(id, List::Bullet);
                    }
                    "decimal" | "decimalZero" => {
                        types.insert(id, List::Number);
                    }
                    _ => {}
                }
            }
        }
        for n in doc.root_element().children().filter(|&n| tag(n, "num")) {
            if let Some(id) = attr(n, "numId").and_then(|s| s.parse().ok())
                && let Some(k) = child(n, "abstractNumId")
                    .and_then(|n| attr(n, "val"))
                    .and_then(|a| types.get(a))
            {
                lists.insert(id, *k);
            }
        }
    }
    lists
}
impl Paragraph {
    pub(super) fn read_paragraph_props(&mut self, pr: Node, lists: &HashMap<u32, List>) {
        if let Some(n) = child(pr, "numPr")
            .and_then(|n| child(n, "numId"))
            .and_then(|n| attr(n, "val"))
            .and_then(|s| s.parse().ok())
        {
            self.list = lists.get(&n).copied();
            self.list_id = Some(n);
        }
        if let Some(ind) = child(pr, "ind") {
            let left = number(ind, "left")
                .or_else(|| number(ind, "start"))
                .unwrap_or(0.);
            let hanging = if self.list.is_some() {
                number(ind, "hanging").unwrap_or(0.)
            } else {
                0.
            };
            self.indent = ((left - hanging) / 20.).clamp(0., 280.);
        }
        if let Some(sp) = child(pr, "spacing")
            && matches!(attr(sp, "lineRule"), None | Some("auto"))
            && let Some(line) = number(sp, "line")
        {
            self.line_spacing = (line / 240.).clamp(1., 3.);
        }
    }
    pub(super) fn paragraph_changed(&self, old: &Self) -> bool {
        self.style.align != old.style.align
            || self.indent != old.indent
            || self.before != old.before
            || self.after != old.after
            || self.line_spacing != old.line_spacing
            || self.list != old.list
            || self.page_break != old.page_break
    }
    pub fn inset(&self) -> f32 {
        if self.cell.is_some() {
            0.
        } else {
            self.indent + if self.list.is_some() { 20. } else { 0. }
        }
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
        Align::Left => "left",
        Align::Right => "right",
        Align::Center => "center",
    };
    let list_changed = orig.is_none_or(|o| p.list != o.list);
    let spacing = orig.is_none_or(|o| {
        o.line_spacing != p.line_spacing || o.before != p.before || o.after != p.after
    });
    let indent = orig.is_none_or(|o| o.indent != p.indent || list_changed);
    let page = orig.is_none_or(|o| o.page_break != p.page_break);
    let mut kept = Vec::<(u8, String)>::new();
    if let Some(pr) = old {
        for c in pr.children().filter(Node::is_element) {
            let order = match c.tag_name().name() {
                "jc" => continue,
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
    if page && p.page_break {
        kept.push((2, "<w:pageBreakBefore/>".into()));
    }
    if list_changed && let Some(id) = id {
        kept.push((
            3,
            format!(r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="{id}"/></w:numPr>"#),
        ));
    }
    if spacing {
        kept.push((
            5,
            format!(
                r#"<w:spacing w:before="{}" w:after="{}" w:line="{}" w:lineRule="auto"/>"#,
                (p.before * 20.).round(),
                (p.after * 20.).round(),
                (p.line_spacing * 240.).round()
            ),
        ));
    }
    if indent && (p.indent > 0. || p.list.is_some() || old.is_some()) {
        let hanging = if p.list.is_some() { 400 } else { 0 };
        kept.push((
            6,
            format!(
                r#"<w:ind w:left="{}" w:hanging="{hanging}"/>"#,
                (p.indent * 20.).round() as i32 + hanging
            ),
        ));
    }
    kept.push((7, format!(r#"<w:jc w:val="{align}"/>"#)));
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
        if !changed(line) {
            prev = line.list_id.map(|id| (kind, id));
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
