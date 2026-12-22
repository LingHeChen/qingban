//! Edit only the requested parts of a source object. In particular, preserve
//! theme inheritance, field markup, child space, crops and connector IDs.
use super::*;
type Edits = Vec<(Range<usize>, String)>;
fn relative_edits(n: Node, edits: Edits) -> Result<String> {
    let start = n.range().start;
    patch(
        raw(n),
        edits
            .into_iter()
            .map(|(r, v)| (r.start - start..r.end - start, v))
            .collect(),
    )
}
fn movement(n: Node, original: &Shape, s: &Shape, rotated: bool, ops: &mut Edits) -> Result<()> {
    let graphic = tag(n, "graphicFrame");
    let pr = if graphic {
        n
    } else {
        child(n, "spPr")
            .or_else(|| child(n, "grpSpPr"))
            .context("此对象缺少形状属性")?
    };
    let tr = child(pr, "xfrm");
    let name = if graphic { "p:xfrm" } else { "a:xfrm" };
    let rot = ((s.design.rotation.rem_euclid(360.) * 60000.).round() as u32).to_string();
    let opening = if rotated {
        tr.map_or_else(
            || format!("<{name} rot=\"{rot}\""),
            |t| replace_attrs(t, &[("rot", rot.clone())]),
        )
    } else {
        tr.map_or_else(|| format!("<{name}"), |t| opening(t).to_owned())
    };
    let name = tr.map_or(name, qname);
    // Preserve the exact source EMUs for unedited axes. A connector can
    // have zero extent even though its interactive box has a small floor.
    let emu = |part, axis, old: f32, v: f32| {
        if old == v
            && let Some(n) = tr.and_then(|t| child(t, part))
            && let Some(value) = attr(n, axis).and_then(|s| s.parse::<i64>().ok())
        {
            return value;
        }
        (v as f64 * 12700.).round() as i64
    };
    let coords = format!(
        r#"<a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/>"#,
        emu("off", "x", original.x, s.x),
        emu("off", "y", original.y, s.y),
        emu("ext", "cx", original.w, s.w),
        emu("ext", "cy", original.h, s.h)
    );
    let rest: String = tr
        .into_iter()
        .flat_map(|t| t.children())
        .filter(|c| !matches!(c.tag_name().name(), "off" | "ext"))
        .map(raw)
        .collect();
    let value = format!("{opening}>{coords}{rest}</{name}>");
    if let Some(tr) = tr {
        ops.push((tr.range(), value))
    } else if graphic {
        let pos = child(n, "graphic").context("图形框结构异常")?.range().start;
        ops.push((pos..pos, value))
    } else if raw(pr).ends_with("/>") {
        ops.push((pr.range(), wrap(pr, &value)))
    } else {
        let at = pr.range().start + raw(pr).find('>').context("无法写入变换")? + 1;
        ops.push((at..at, value));
    }
    Ok(())
}

// A placeholder can inherit both transform and paint via an empty <p:spPr/>.
// Merge simultaneous edits and keep the OOXML order: xfrm, geometry, fill,
// outline, effects. Never flatten the inherited master to change one object.
fn fill(n: Node, s: &Shape, ops: &mut Edits) -> Result<()> {
    let pr = child(n, "spPr").context("无法写入形状填充")?;
    let xml = super::write::fill_xml(s.fill);
    if let Some(old) = super::drawing::fill_node(pr) {
        ops.push((old.range(), xml))
    } else if raw(pr).ends_with("/>") {
        if let Some((_, value)) = ops.iter_mut().find(|(r, _)| *r == pr.range()) {
            let at = value.rfind("</").context("缺少形状结束标记")?;
            value.insert_str(at, &xml);
        } else {
            ops.push((pr.range(), wrap(pr, &xml)));
        }
    } else {
        let end = pr.range().start + raw(pr).rfind("</").context("缺少形状结束标记")?;
        let at = pr
            .children()
            .find(|v| {
                v.is_element() && !matches!(v.tag_name().name(), "xfrm" | "prstGeom" | "custGeom")
            })
            .map_or(end, |v| v.range().start);
        if let Some((_, value)) = ops.iter_mut().find(|(r, _)| *r == (at..at)) {
            value.push_str(&xml);
        } else {
            ops.push((at..at, xml));
        }
    }
    Ok(())
}
fn format_props(existing: Option<Node>, old: Style, new: Style) -> String {
    let mut attrs = vec![];
    if old.size != new.size {
        attrs.push(("sz", ((new.size * 100.).round() as u32).to_string()));
    }
    if old.bold != new.bold {
        attrs.push(("b", (new.bold as u8).to_string()));
    }
    if old.italic != new.italic {
        attrs.push(("i", (new.italic as u8).to_string()));
    }
    if old.underline != new.underline {
        attrs.push(("u", if new.underline { "sng" } else { "none" }.to_string()));
    }
    let tag_name = existing.map_or("a:rPr", qname);
    let mut begin = existing.map_or_else(|| format!("<{tag_name}"), |n| replace_attrs(n, &attrs));
    if existing.is_none() {
        for (k, v) in attrs {
            begin.push_str(&format!(" {k}=\"{v}\""));
        }
    }
    let mut body = String::new();
    if old.color != new.color {
        let fill = format!(
            r#"<a:solidFill><a:srgbClr val="{:06X}"/></a:solidFill>"#,
            new.color
        );
        for n in existing
            .into_iter()
            .flat_map(|pr| pr.children())
            .filter(|c| tag(*c, "ln"))
        {
            body.push_str(raw(n));
        }
        body.push_str(&fill);
        for n in existing
            .into_iter()
            .flat_map(|pr| pr.children())
            .filter(Node::is_element)
        {
            if !matches!(
                n.tag_name().name(),
                "ln" | "noFill" | "solidFill" | "gradFill" | "blipFill" | "pattFill" | "grpFill"
            ) {
                body.push_str(raw(n));
            }
        }
    } else if let Some(n) = existing {
        body.push_str(contents(n));
    }
    format!("{begin}>{body}</{tag_name}>")
}
fn align(a: Align) -> &'static str {
    match a {
        Align::Left => "l",
        Align::Center => "ctr",
        Align::Right => "r",
    }
}
fn inner_start(n: Node) -> usize {
    let end = opening(n).len();
    n.range().start + end + raw(n)[end..].find('>').unwrap_or(0) + 1
}
fn update_rich(body: Node, orig: &Shape, s: &Shape) -> Option<Edits> {
    let before = orig.design.text.as_ref()?;
    let revised;
    let after = if let Some(styled) = s.rich_text() {
        styled
    } else {
        revised = before.revised(&s.text, s.style)?;
        &revised
    };
    let mut ops = vec![];
    let mut paragraphs = after.paragraphs.iter();
    for p in body.children().filter(|n| tag(*n, "p")) {
        let paragraph = paragraphs.next()?;
        if s.style.align != orig.style.align {
            let al = align(s.style.align);
            if let Some(pr) = child(p, "pPr") {
                ops.push((
                    pr.range(),
                    format!(
                        "{}>{}</{}>",
                        replace_attrs(pr, &[("algn", al.to_owned())]),
                        contents(pr),
                        qname(pr)
                    ),
                ));
            } else if !raw(p).ends_with("/>") {
                let at = inner_start(p);
                ops.push((at..at, format!("<a:pPr algn=\"{al}\"/>")));
            }
        }
        let mut runs = paragraph.runs.iter();
        for r in p
            .children()
            .filter(|r| matches!(r.tag_name().name(), "r" | "fld" | "br"))
        {
            if tag(r, "br") {
                runs.next()?;
                continue;
            }
            let t = child(r, "t");
            let numbered = tag(r, "fld") && attr(r, "type") == Some("slidenum");
            if !numbered && t.and_then(|n| n.text()).is_none_or(str::is_empty) {
                continue;
            }
            let run = runs.next()?;
            let value = s.text.get(run.range.clone())?;
            if !tag(r, "fld") {
                let t = t?;
                if t.text() != Some(value) {
                    ops.push((t.range(), wrap(t, &esc(value))));
                }
            }
            if orig.style != s.style {
                let prop = child(r, "rPr");
                let at = inner_start(r);
                ops.push((
                    prop.map_or(at..at, |n| n.range()),
                    format_props(prop, orig.style, s.style),
                ));
            }
        }
        if runs.next().is_some() {
            return None;
        }
    }
    if paragraphs.next().is_some() {
        return None;
    }
    Some(ops)
}

// Preserve the source body properties and paragraph defaults when the user
// adds or removes line breaks, reusing the closest run as the new default.
pub(super) fn paragraphs(body: Node, orig: &Shape, s: &Shape) -> String {
    let mut inner = String::new();
    for n in body
        .children()
        .filter(|n| matches!(n.tag_name().name(), "bodyPr" | "lstStyle"))
    {
        inner.push_str(raw(n));
    }
    let ps = body.children().filter(|p| tag(*p, "p")).collect::<Vec<_>>();
    for (i, line) in s.text.split('\n').enumerate() {
        let p = ps.get(i).or_else(|| ps.last()).copied();
        let pp = p.and_then(|p| child(p, "pPr"));
        let rp = p.and_then(|p| desc(p, "rPr"));
        let para = if orig.style.align != s.style.align {
            let a = align(s.style.align);
            pp.map_or_else(
                || format!("<a:pPr algn=\"{a}\"/>"),
                |p| {
                    format!(
                        "{}>{}</{}>",
                        replace_attrs(p, &[("algn", a.to_string())]),
                        contents(p),
                        qname(p)
                    )
                },
            )
        } else {
            pp.map(raw).unwrap_or_default().to_string()
        };
        let run = format_props(rp, orig.style, s.style);
        inner.push_str(&format!(
            "<a:p>{para}<a:r>{run}<a:t>{}</a:t></a:r></a:p>",
            esc(line)
        ));
    }
    if let Some(ext) = child(body, "extLst") {
        inner.push_str(raw(ext));
    }
    wrap(body, &inner)
}
pub(super) fn edited_body(body: Node, original: &Shape, s: &Shape) -> Result<String> {
    if original.text == s.text && original.style == s.style {
        return Ok(raw(body).into());
    }
    if let Some(edits) = update_rich(body, original, s) {
        relative_edits(body, edits)
    } else {
        Ok(paragraphs(body, original, s))
    }
}

pub(super) fn rewrite(
    n: Node,
    original: &Shape,
    s: &Shape,
    graphic: Option<&str>,
) -> Result<String> {
    let root = n;
    let n = if original.graphic().is_some() {
        drawing::content(root)
    } else {
        root
    };
    let mut ops = vec![];
    if let Some(xml) = graphic {
        let data = child(n, "graphic")
            .and_then(|g| child(g, "graphicData"))
            .context("图形数据缺失")?;
        ops.push((data.range(), xml.to_owned()));
    }
    let rotated = s.design.rotation != original.design.rotation;
    if s.rect() != original.rect() || rotated {
        movement(n, original, s, rotated, &mut ops)?;
        if root != n
            && let Some(backup) = child(root, "Fallback").and_then(|a| drawing_nodes(a).next())
            && backup != n
            && (tag(backup, "pic") || tag(backup, "sp"))
            && child(backup, "spPr")
                .and_then(|p| child(p, "xfrm"))
                .is_some()
        {
            movement(backup, original, s, rotated, &mut ops)?;
        }
    }
    if s.can_fill()
        && (s.fill != original.fill || s.design.paint.is_none() && original.design.paint.is_some())
    {
        fill(n, s, &mut ops)?;
    }
    if s.design.name != original.design.name {
        let nv = desc(n, "cNvPr").context("此对象没有可编辑名称")?;
        let name = esc(&s.design.name);
        if let Some(old) = nv.attribute_node("name") {
            ops.push((old.range_value(), name));
        } else {
            let at = nv.range().start + opening(nv).len();
            ops.push((at..at, format!(r#" name="{name}""#)));
        }
    }
    if original.text != s.text || original.style != s.style {
        if let Some(body) = child(n, "txBody") {
            if let Some(edits) = update_rich(body, original, s) {
                ops.extend(edits);
            } else {
                ops.push((body.range(), paragraphs(body, original, s)))
            }
        } else {
            let at = child(n, "extLst").map_or_else(
                || n.range().start + raw(n).rfind("</").unwrap_or(0),
                |c| c.range().start,
            );
            ops.push((at..at, super::write::text_xml(s)));
        }
    }
    if let Some(ids) = &s.replica {
        for e in root.descendants().filter(Node::is_element) {
            if matches!(e.tag_name().name(), "cNvPr" | "stCxn" | "endCxn") {
                if let Some(id) = e.attribute_node("id")
                    && let Some(value) = id.value().parse::<u32>().ok().and_then(|n| ids.get(&n))
                {
                    ops.push((id.range_value(), value.to_string()));
                }
            } else if tag(e, "creationId") && e.ancestors().any(|a| tag(a, "cNvPr")) {
                ops.push((e.range(), String::new()));
            }
        }
    }
    relative_edits(root, ops)
}

pub(super) fn remove_targets(root: Node, deleted: &std::collections::HashSet<&str>) -> Edits {
    if deleted.is_empty() {
        return vec![];
    }
    let mut removals = vec![];
    for target in root
        .descendants()
        .filter(|n| n.is_element() && attr(*n, "spid").is_some_and(|id| deleted.contains(id)))
    {
        if !target.ancestors().any(|a| tag(a, "timing")) {
            continue;
        }
        let behavior = target.ancestors().find(|n| {
            matches!(
                n.tag_name().name(),
                "audio"
                    | "video"
                    | "anim"
                    | "animEffect"
                    | "animMotion"
                    | "animRot"
                    | "animScale"
                    | "animClr"
                    | "set"
                    | "cmd"
                    | "cond"
            )
        });
        let sequence = target.ancestors().find(|a| {
            tag(*a, "cTn")
                && attr(*a, "presetClass").is_some()
                && a.descendants()
                    .filter(|v| tag(*v, "spTgt"))
                    .all(|v| attr(v, "spid").is_some_and(|id| deleted.contains(id)))
        });
        let trigger = target.ancestors().find(|a| tag(*a, "cond")).and_then(|n| {
            n.ancestors()
                .find(|a| attr(*a, "nodeType") == Some("interactiveSeq"))
        });
        let outer = trigger
            .or(sequence)
            .and_then(|n| n.parent())
            .filter(|n| matches!(n.tag_name().name(), "seq" | "par"));
        removals.push(outer.or(behavior).unwrap_or(target).range());
    }
    removals.sort_by_key(|r| (r.start, std::cmp::Reverse(r.end)));
    let mut end = 0;
    removals
        .into_iter()
        .filter_map(|r| {
            if r.start >= end {
                end = r.end;
                Some((r, String::new()))
            } else {
                None
            }
        })
        .collect()
}
