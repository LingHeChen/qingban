use super::*;

pub(super) fn targets<'a>(doc: &'a Document<'a>) -> HashMap<&'a str, &'a str> {
    let kind = format!("{REL}/hyperlink");
    let mut out = HashMap::new();
    for rel in doc
        .root_element()
        .children()
        .filter(|&el| tag(el, "Relationship"))
    {
        if attr(rel, "Type") == Some(kind.as_str())
            && attr(rel, "TargetMode") == Some("External")
            && let (Some(id), Some(target)) = (attr(rel, "Id"), attr(rel, "Target"))
        {
            out.entry(id).and_modify(|s| *s = "").or_insert(target);
        }
    }
    out
}

pub(super) fn inspect(n: Node, span: TextSpan, rels: &HashMap<&str, &str>) -> Hyperlink {
    let ext = n.attribute((REL, "id"));
    let anchor = n.attribute((W, "anchor"));
    let target = match (ext, anchor) {
        (Some(id), None) => rels.get(id).copied().unwrap_or_default().into(),
        (None, Some(name)) => format!("#{name}"),
        _ => String::new(),
    };
    let editable = !target.is_empty()
        && n.parent().is_some_and(word_paragraph)
        && n.ancestors()
            .all(|a| !matches!(a.tag_name().name(), "sdt" | "del" | "ins"))
        && attr(n, "docLocation").is_none()
        && n.children().filter(Node::is_element).all(|r| {
            tag(r, "r")
                && r.children()
                    .filter(Node::is_element)
                    .all(|t| matches!(t.tag_name().name(), "t" | "rPr" | "br" | "tab" | "cr"))
        });
    Hyperlink {
        span,
        target,
        editable,
        node: n.range(),
    }
}

fn attribute(body: Node, target: &str, rels: &mut String) -> Result<String> {
    ensure!(
        !target.is_empty() && target.len() <= 4096 && !target.chars().any(char::is_control),
        "请输入有效链接"
    );
    if let Some(bookmark) = target.strip_prefix('#') {
        ensure!(
            !bookmark.is_empty()
                && body
                    .descendants()
                    .any(|n| tag(n, "bookmarkStart") && attr(n, "name") == Some(bookmark)),
            "目标书签不存在"
        );
        return Ok(format!(r#"w:anchor="{}""#, esc(bookmark)));
    }
    let Some((scheme, rest)) = target.split_once("://") else {
        bail!("请使用 http、https 或文档内书签")
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    ensure!(
        (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
            && !authority.is_empty()
            && !authority.contains('@')
            && !target.chars().any(|ch| ch.is_whitespace() || ch == '\\'),
        "仅支持不含账号信息的 http 或 https 网页"
    );
    let id = (1..=100_000)
        .map(|i| format!("rIdQbLink{i}"))
        .find(|id| !rels.contains(id))
        .context("文档链接过多")?;
    let entry = format!(
        r#"<Relationship Id="{id}" Type="{REL}/hyperlink" Target="{}" TargetMode="External"/>"#,
        esc(target)
    );
    *rels = append_xml(rels, &entry)?;
    Ok(format!(r#"r:id="{id}""#))
}

pub(super) fn opening(body: Node, target: &str, rels: &mut String) -> Result<String> {
    let a = attribute(body, target, rels)?;
    Ok(format!(r#"<w:hyperlink xmlns:r="{REL}" {a}>"#))
}

pub(super) fn edit(
    body: Node,
    link: &Hyperlink,
    target: Option<&str>,
    rels: &mut String,
) -> Result<Splices> {
    ensure!(link.editable, "此链接包含复杂内容，暂不修改");
    let n = body
        .descendants()
        .find(|n| n.range() == link.node && tag(*n, "hyperlink"))
        .context("链接位置已变化")?;
    let a = n
        .attribute_node((REL, "id"))
        .or_else(|| n.attribute_node((W, "anchor")))
        .context("未找到链接目标")?;
    let old = a.range();
    let value = if let Some(target) = target {
        let attr = attribute(body, target, rels)?;
        let mut head = super::super::opening(n).to_owned();
        let base = n.range().start;
        head.replace_range(old.start - base..old.end - base, "");
        if attr.starts_with("r:") && n.lookup_namespace_uri(Some("r")).is_none() {
            head.push_str(&format!(r#" xmlns:r="{REL}""#));
        } else if attr.starts_with("r:") {
            ensure!(
                n.lookup_namespace_uri(Some("r")) == Some(REL),
                "原文档的链接命名空间有冲突"
            );
        }
        format!("{head} {attr}>{}</{}>", contents(n), qname(n))
    } else {
        contents(n).to_owned()
    };
    if a.namespace() == Some(REL)
        && !body
            .document()
            .descendants()
            .filter(Node::is_element)
            .flat_map(|e| e.attributes())
            .any(|b| b.range() != old && b.value() == a.value())
    {
        // A relationship may be shared by unrelated clicks. Remove only a
        // unique relationship that the body no longer references.
        let xml = Document::parse(rels)?;
        let mut refs = xml
            .root_element()
            .children()
            .filter(|&r| attr(r, "Id") == Some(a.value()));
        if let Some(r) = refs.next()
            && refs.next().is_none()
        {
            *rels = patch(rels, vec![(r.range(), String::new())])?;
        }
    }
    Ok(vec![(n.range(), value)])
}

pub(super) fn bookmark(body: Node, span: TextSpan, name: &str) -> Result<Splices> {
    ensure!(
        name.chars().count() <= 40
            && name.starts_with(char::is_alphabetic)
            && name.chars().all(|c| c == '_' || c.is_alphanumeric()),
        "书签应以文字开头，可含数字或下划线，最多 40 字"
    );
    let mut max_id = 0u32;
    for n in body
        .descendants()
        .filter(|&n| tag(n, "bookmarkStart") || tag(n, "bookmarkEnd"))
    {
        ensure!(
            !attr(n, "name").is_some_and(|v| v.eq_ignore_ascii_case(name)),
            "该书签名已存在"
        );
        max_id = max_id.max(
            attr(n, "id")
                .and_then(|s| s.parse().ok())
                .unwrap_or_default(),
        );
    }
    let id = max_id.checked_add(1).context("书签编号已用尽")?;
    mark_range(
        body,
        span,
        &format!(r#"<w:bookmarkStart w:id="{id}" w:name="{}"/>"#, esc(name)),
        &format!(r#"<w:bookmarkEnd w:id="{id}"/>"#),
    )
}
