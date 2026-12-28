//! Resolve a face for rendering, while writing only the edited pieces of
//! the original font. A bold toggle must retain themes, script and charset.
use super::*;

pub(super) fn index(xf: Node, named: &[Node]) -> usize {
    let parent = attr(xf, "xfId")
        .and_then(|s| s.parse::<usize>().ok())
        .and_then(|i| named.get(i));
    let font = |n: Node| attr(n, "fontId").and_then(|s| s.parse::<usize>().ok());
    let direct = if matches!(attr(xf, "applyFont"), Some("false" | "0")) {
        None
    } else {
        font(xf)
    };
    direct
        .or_else(|| parent.and_then(|n| font(*n)))
        .unwrap_or(0)
}

pub(super) fn read(n: Node, fmt: &mut Format) {
    let on = |key| {
        child(n, key)
            .is_some_and(|v| !matches!(attr(v, "val"), Some("0" | "false" | "off" | "none")))
    };
    fmt.font = child(n, "name")
        .and_then(|f| attr(f, "val"))
        .and_then(super::super::word::known_font);
    fmt.bold = on("b");
    fmt.italic = on("i");
    fmt.underline = on("u");
    fmt.size = child(n, "sz")
        .and_then(|n| number(n, "val"))
        .filter(|f| f.is_finite())
        .unwrap_or(11.)
        .clamp(1., 409.);
    if let Some(value) = child(n, "color").and_then(|v| attr(v, "rgb")).and_then(rgb) {
        fmt.color = value;
    }
}

pub(super) fn changed(original: Option<Node>, old: Format, next: Format) -> Result<Option<String>> {
    let mut updates = Vec::<(&str, Option<String>)>::new();
    if old.font != next.font {
        updates.push((
            "name",
            Some(esc(super::super::word::portable_font(
                next.font.unwrap_or("Calibri"),
            ))),
        ));
        for tag in ["charset", "scheme", "family"] {
            updates.push((tag, None));
        }
    }
    for (key, a, b) in [
        ("b", old.bold, next.bold),
        ("i", old.italic, next.italic),
        ("u", old.underline, next.underline),
    ] {
        if a != b {
            updates.push((
                key,
                b.then(|| {
                    if key == "u" {
                        "single".into()
                    } else {
                        "1".into()
                    }
                }),
            ));
        }
    }
    if old.color != next.color {
        updates.push(("color", Some(format!("FF{:06X}", next.color & 0xffffff))));
    }
    if old.size != next.size {
        ensure!(
            (1.0..=409.).contains(&next.size),
            "字号必须介于 1 和 409 磅之间"
        );
        updates.push(("sz", Some(next.size.to_string())));
    }
    if updates.is_empty() {
        return Ok(None);
    }
    let node = original.context("缺少原单元格字体记录，无法保留其他字体属性")?;
    let root = qname(node);
    let prefix = root.strip_suffix("font").unwrap_or("");
    let tag = |name: &str, val: Option<String>| match val {
        Some(v) if name == "color" => format!(r#"<{prefix}color rgb="{v}"/>"#),
        Some(v) => format!(r#"<{prefix}{name} val="{v}"/>"#),
        None => String::new(),
    };
    let mut body = String::new();
    // Extension data belongs at the end of the font element.
    let mut extra = String::new();
    for c in node.children().filter(Node::is_element) {
        let key = c.tag_name().name();
        if c.tag_name().namespace() == node.tag_name().namespace()
            && let Some(i) = updates.iter().position(|(k, _)| *k == key)
        {
            let (name, value) = updates.remove(i);
            body.push_str(&tag(name, value));
        } else if key == "extLst" {
            extra.push_str(raw(c));
        } else {
            body.push_str(raw(c));
        }
    }
    for (name, val) in updates {
        body.push_str(&tag(name, val));
    }
    body.push_str(&extra);
    Ok(Some(wrap(node, &body)))
}
