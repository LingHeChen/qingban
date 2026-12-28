//! Restrict text editing to a plain single-paragraph story, optionally with
//! PAGE/NUMPAGES fields. Never flatten drawings, references or tracked edits.
use super::*;

#[derive(Clone, Debug, PartialEq)]
pub struct PageBand {
    pub text: String,
    pub align: Align,
}
impl PageBand {
    pub const PAGE: &'static str = "{页码}";
    pub const COUNT: &'static str = "{总页数}";
    fn empty(i: usize) -> Self {
        Self {
            text: String::new(),
            align: if i == 0 { Align::Left } else { Align::Center },
        }
    }
}

const NAMES: [(&str, &str, &str); 2] = [
    ("header", "headerReference", "hdr"),
    ("footer", "footerReference", "ftr"),
];

fn path(pkg: &Package, s: Option<Node>, i: usize) -> Result<Option<String>> {
    let (kind, name, _) = NAMES[i];
    let Some(s) = s else {
        return Ok(None);
    };
    let mut refs = s.children().filter(|&n| tag(n, name));
    let Some(reference) = refs.next() else {
        return Ok(None);
    };
    ensure!(
        refs.next().is_none() && attr(reference, "type") == Some("default"),
        "不支持多个页眉页脚"
    );
    let id = rid(reference).context("缺少页眉页脚关系")?;
    let rels = pkg.xml(&rel_path(PART))?;
    let rel = Document::parse(&rels)?;
    let mut links = rel
        .root_element()
        .children()
        .filter(|n| attr(*n, "Id") == Some(id));
    let link = links.next().context("页眉页脚引用失效")?;
    ensure!(
        links.next().is_none()
            && attr(link, "Type") == Some(format!("{REL}/{kind}").as_str())
            && attr(link, "TargetMode") != Some("External"),
        "页眉页脚不是独立的本地内容"
    );
    let target = relative(PART, attr(link, "Target").context("缺少页眉页脚引用")?);
    ensure!(
        target.starts_with("word/") && target.ends_with(".xml") && target != PART,
        "页眉页脚目标无效"
    );
    Ok(Some(target))
}

fn editable_counter(instruction: &str) -> bool {
    if page_field(instruction).is_none() {
        return false;
    }
    let mut words = instruction.split_whitespace().skip(1);
    // Roman, alphabetic and other display switches cannot round-trip through
    // our decimal templates. Keep those stories in their original form.
    match words.next() {
        None => true,
        Some(r"\*") => {
            words
                .next()
                .is_some_and(|w| w.eq_ignore_ascii_case("MERGEFORMAT"))
                && words.next().is_none()
        }
        _ => false,
    }
}

fn plain<'a>(doc: &'a Document<'a>, i: usize) -> Result<Node<'a, 'a>> {
    let root = doc.root_element();
    let p = child(root, "p").context("缺少页眉页脚段落")?;
    ensure!(
        tag(root, NAMES[i].2)
            && root.children().filter(Node::is_element).count() == 1
            && root.tag_name().namespace() == Some(W)
            && p.lookup_namespace_uri(Some("w")) == Some(W)
            && p.descendants()
                .filter(Node::is_element)
                .all(|n| n.tag_name().namespace() == Some(W)),
        "复杂页眉页脚"
    );
    let mut instruction = String::new();
    let mut field = false;
    let mut separated = false;
    let mut format = None;
    for node in p.children().filter(Node::is_element) {
        if tag(node, "pPr") {
            continue;
        }
        if tag(node, "fldSimple") {
            ensure!(
                attr(node, "instr").is_some_and(editable_counter) && !field,
                "包含其他类型的域"
            );
            ensure!(
                node.children().filter(Node::is_element).all(|r| tag(r, "r")
                    && r.children()
                        .filter(Node::is_element)
                        .all(|n| tag(n, "rPr") || tag(n, "t"))),
                "复杂页码域"
            );
            continue;
        }
        ensure!(tag(node, "r"), "非纯文本页眉页脚");
        for el in node.children().filter(Node::is_element) {
            match el.tag_name().name() {
                "rPr" => (),
                "t" if !field => {
                    let style = child(node, "rPr").map_or("", raw);
                    ensure!(format.is_none_or(|f| f == style), "页眉页脚含多种字体格式");
                    format = Some(style);
                }
                "t" if separated => (),
                "fldChar" => match attr(el, "fldCharType") {
                    Some("begin") if !field => {
                        field = true;
                        instruction.clear();
                    }
                    Some("separate") if field && !separated && editable_counter(&instruction) => {
                        separated = true
                    }
                    Some("end") if separated => {
                        field = false;
                        separated = false;
                    }
                    _ => bail!("页眉页脚包含复杂域"),
                },
                "instrText" if field && !separated => instruction.push_str(el.text().unwrap_or("")),
                _ => bail!("页眉页脚包含图文或其他对象"),
            }
        }
    }
    ensure!(
        !field
            && !p.descendants().any(|n| n.is_element()
                && matches!(n.tag_name().name(), "pPrChange" | "rPrChange" | "sectPr")),
        "无法安全更改页眉页脚"
    );
    Ok(p)
}

pub(super) fn read(
    pkg: &Package,
    s: Option<Node>,
    section: &Section,
    i: usize,
) -> Result<PageBand> {
    let Some(path) = path(pkg, s, i)? else {
        return Ok(PageBand::empty(i));
    };
    let xml = pkg.xml(&path)?;
    let doc = Document::parse(&xml)?;
    let p = plain(&doc, i)?;
    let original = band_text(p);
    ensure!(
        !original.contains(PageBand::PAGE) && !original.contains(PageBand::COUNT),
        "存在同名页码标记"
    );
    let mut text = original
        .replace('\u{1}', PageBand::PAGE)
        .replace('\u{2}', PageBand::COUNT);
    ensure!(
        text.chars().count() <= 512 && !text.chars().any(char::is_control),
        "仅支持单行页眉页脚"
    );
    if text.trim().is_empty() {
        text.clear();
    }
    let align = section.bands[0][i].0.first().map_or_else(
        || match child(p, "pPr")
            .and_then(|pr| child(pr, "jc"))
            .and_then(|n| attr(n, "val"))
        {
            Some("right" | "end") => Align::Right,
            Some("center") => Align::Center,
            _ => Align::Left,
        },
        |line| line.style.run.align,
    );
    Ok(PageBand { text, align })
}

fn content(s: &str, props: &str) -> String {
    let mut rest = s;
    let mut result = String::new();
    while let Some(offset) = rest.find('{') {
        let tail = &rest[offset..];
        let Some((marker, instruction)) = [(PageBand::PAGE, "PAGE"), (PageBand::COUNT, "NUMPAGES")]
            .into_iter()
            .find(|(m, _)| tail.starts_with(m))
        else {
            let prefix = &rest[..offset + 1];
            result.push_str(&format!("<w:r>{props}{}</w:r>", text_nodes(prefix)));
            rest = &rest[offset + 1..];
            continue;
        };
        if offset > 0 {
            result.push_str(&format!(
                "<w:r>{props}{}</w:r>",
                text_nodes(&rest[..offset])
            ));
        }
        result.push_str(&format!(r#"<w:fldSimple w:instr=" {instruction} " w:dirty="true"><w:r>{props}<w:t>1</w:t></w:r></w:fldSimple>"#));
        rest = &tail[marker.len()..];
    }
    if !rest.is_empty() {
        result.push_str(&format!("<w:r>{props}{}</w:r>", text_nodes(rest)));
    }
    result
}

fn render(i: usize, old: &PageBand, band: &PageBand, source: Option<&str>) -> Result<String> {
    let jc = match band.align {
        Align::Left => "left",
        Align::Center => "center",
        Align::Right => "right",
    };
    let alignment = format!(r#"<w:jc w:val="{jc}"/>"#);
    if let Some(xml) = source {
        let doc = Document::parse(xml)?;
        let p = plain(&doc, i)?;
        let props = child(p, "pPr");
        let paragraph = if old.align == band.align && !band.text.is_empty() {
            props.map_or("", raw).to_owned()
        } else if let Some(pr) = props {
            let mut parts = String::new();
            let mut inserted = false;
            for el in pr.children().filter(Node::is_element) {
                if tag(el, "jc") {
                    continue;
                }
                if !inserted
                    && matches!(
                        el.tag_name().name(),
                        "rPr" | "outlineLvl" | "textDirection" | "textAlignment"
                    )
                {
                    parts.push_str(&alignment);
                    inserted = true;
                }
                parts.push_str(raw(el));
            }
            if !inserted {
                parts.push_str(&alignment);
            }
            wrap(pr, &parts)
        } else {
            format!("<w:pPr>{alignment}</w:pPr>")
        };
        // Preserve cached field values, field switches and run XML exactly
        // when only the paragraph alignment changes.
        if old.text == band.text && !raw(p).ends_with("/>") {
            let region = props.map_or_else(
                || {
                    let pos = p.range().start + raw(p).find('>').unwrap() + 1;
                    pos..pos
                },
                |pr| pr.range(),
            );
            return patch(xml, vec![(region, paragraph)]);
        }
        let rpr = p
            .descendants()
            .filter(|&n| tag(n, "r") && child(n, "t").is_some())
            .find_map(|r| child(r, "rPr"))
            .map_or("", raw);
        let body = content(&band.text, rpr);
        return patch(
            xml,
            vec![(p.range(), wrap(p, &format!("{paragraph}{body}")))],
        );
    }
    let root = NAMES[i].2;
    let body = content(&band.text, r#"<w:rPr><w:sz w:val="20"/></w:rPr>"#);
    Ok(format!(
        r#"<w:{root} xmlns:w="{W}"><w:p><w:pPr><w:spacing w:before="0" w:after="0"/>{alignment}</w:pPr>{body}</w:p></w:{root}>"#
    ))
}

pub(super) fn write(
    pkg: &Package,
    s: Option<Node>,
    old: &PageSetup,
    next: &PageSetup,
    changes: &mut Changes,
    updates: &mut Vec<(&'static str, String)>,
) -> Result<()> {
    let rel_file = rel_path(PART);
    let mut rels = if pkg.part_names().any(|p| p == rel_file) {
        pkg.xml(&rel_file)?
    } else {
        new_rels()
    };
    let mut types = pkg.xml(TYPES)?;
    for (i, &(kind, reference, _)) in NAMES.iter().enumerate() {
        if old.bands[i] == next.bands[i] {
            continue;
        }
        let original = old.bands[i]
            .as_ref()
            .context("复杂页眉页脚仅支持保留原内容")?;
        let band = next.bands[i].as_ref().context("无效的页眉页脚设置")?;
        if let Some(path) = path(pkg, s, i)? {
            let xml = render(i, original, band, Some(&pkg.xml(&path)?))?;
            changes.insert(path, xml.into_bytes());
        } else {
            let n = (1..=20_001)
                .find(|n| {
                    let path = format!("word/{kind}Qb{n}.xml");
                    !pkg.part_names().any(|p| p == path)
                        && !types.contains(&path)
                        && !rels.contains(&format!("rIdQb{kind}{n}"))
                })
                .context("页眉页脚资源过多")?;
            let id = format!("rIdQb{kind}{n}");
            let target = format!("{kind}Qb{n}.xml");
            let path = format!("word/{target}");
            add_rel(&mut rels, &id, kind, &target)?;
            add_type(
                &mut types,
                &path,
                &format!(
                    "application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml"
                ),
            )?;
            updates.push((
                reference,
                format!(
                    r#"<w:{reference} xmlns:w="{W}" xmlns:r="{REL}" w:type="default" r:id="{id}"/>"#
                ),
            ));
            changes.insert(path, render(i, original, band, None)?.into_bytes());
        }
    }
    if !updates.is_empty() {
        changes.insert(rel_file, rels.into_bytes());
        changes.insert(TYPES.into(), types.into_bytes());
    }
    Ok(())
}
