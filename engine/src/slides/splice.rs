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
pub(super) fn movement(n: Node, original: &Shape, s: &Shape, ops: &mut Edits) -> Result<()> {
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
    let mut fields = vec![];
    if s.design.rotation != original.design.rotation {
        fields.push((
            "rot",
            ((s.design.rotation.rem_euclid(360.) * 60000.).round() as u32).to_string(),
        ));
    }
    if s.design.flip_x != original.design.flip_x {
        fields.push(("flipH", (s.design.flip_x as u8).to_string()));
    }
    if s.design.flip_y != original.design.flip_y {
        fields.push(("flipV", (s.design.flip_y as u8).to_string()));
    }
    let opening = tr.map_or_else(
        || {
            let mut value = format!("<{name}");
            for (key, v) in &fields {
                value.push_str(&format!(" {key}=\"{v}\""));
            }
            value
        },
        |t| replace_attrs(t, &fields),
    );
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
fn format_props(
    existing: Option<Node>,
    old: Style,
    new: Style,
    changes: [Option<&str>; 2],
) -> String {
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
    let uniform = new
        .font
        .filter(|_| old.font != new.font)
        .map(text_layout::office_font);
    let mut fonts = changes.map(|slot| slot.or(uniform));
    let change_font = fonts.iter().any(Option::is_some);
    if old.color != new.color || change_font {
        let mut fill = (old.color != new.color).then(|| {
            format!(
                r#"<a:solidFill><a:srgbClr val="{:06X}"/></a:solidFill>"#,
                new.color
            )
        });
        for n in existing
            .into_iter()
            .flat_map(|pr| pr.children())
            .filter(Node::is_element)
        {
            let name = n.tag_name().name();
            if name != "ln"
                && let Some(value) = fill.take()
            {
                body.push_str(&value);
            }
            if old.color != new.color
                && matches!(
                    name,
                    "noFill" | "solidFill" | "gradFill" | "blipFill" | "pattFill" | "grpFill"
                )
            {
                continue;
            }
            if name == "ea" {
                fonts::add_slot(&mut body, "latin", &mut fonts[0]);
            }
            if matches!(name, "latin" | "ea")
                && let Some(face) = fonts[usize::from(name == "ea")].take()
            {
                body.push_str(&replace_attrs(n, &[("typeface", face.to_owned())]));
                body.push_str(&raw(n)[opening(n).len()..]);
                continue;
            }
            if matches!(
                name,
                "cs" | "sym" | "hlinkClick" | "hlinkMouseOver" | "rtl" | "extLst"
            ) {
                fonts::add_slot(&mut body, "latin", &mut fonts[0]);
                fonts::add_slot(&mut body, "ea", &mut fonts[1]);
            }
            body.push_str(raw(n));
        }
        if let Some(value) = fill {
            body.push_str(&value);
        }
        fonts::add_slot(&mut body, "latin", &mut fonts[0]);
        fonts::add_slot(&mut body, "ea", &mut fonts[1]);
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
fn run_edits(
    p: Node,
    prior: Option<&Paragraph>,
    paragraph: &Paragraph,
    orig: &Shape,
    s: &Shape,
    ops: &mut Edits,
) -> Option<()> {
    let mut runs = paragraph.runs.iter().enumerate();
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
        let (index, run) = runs.next()?;
        if tag(r, "fld") != run.field.is_some() {
            return None;
        }
        let value = s.text.get(run.range.clone())?;
        // Only refresh managed footer caches. A live field embedded in
        // an ordinary paragraph must retain the author's raw XML.
        if !tag(r, "fld") || s.footer.is_some() {
            if let Some(t) = t {
                if t.text() != Some(value) {
                    ops.push((t.range(), wrap(t, &esc(value))));
                }
            } else if numbered {
                ops.push((
                    r.range(),
                    wrap(r, &format!("{}<a:t>{}</a:t>", contents(r), esc(value))),
                ));
                continue;
            } else {
                return None;
            }
        }
        let fonts = s.font_edits(prior.and_then(|p| p.runs.get(index)), Some(run));
        if orig.style != s.style || fonts.iter().any(Option::is_some) {
            let prop = child(r, "rPr");
            let at = inner_start(r);
            ops.push((
                prop.map_or(at..at, |n| n.range()),
                format_props(prop, orig.style, s.style, fonts),
            ));
        }
    }
    if runs.next().is_some() {
        return None;
    }
    Some(())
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
    let old = orig.text_box_style();
    let layout = s.text_box_style();
    if !old.same_body(layout) {
        let pr = child(body, "bodyPr");
        let at = inner_start(body);
        ops.push((pr.map_or(at..at, |n| n.range()), layout.body_xml(old, pr)));
    }
    let align = (orig.style.align != s.style.align).then(|| align(s.style.align));
    let mut paragraphs = after.paragraphs.iter();
    for (paragraph_index, p) in body.children().filter(|n| tag(*n, "p")).enumerate() {
        let paragraph = paragraphs.next()?;
        let prior = before.paragraphs.get(paragraph_index);
        if align.is_some() || !old.same_spacing(layout) || s.list_override.is_some() {
            if raw(p).ends_with("/>") {
                return None;
            }
            let pr = child(p, "pPr");
            let at = inner_start(p);
            ops.push((
                pr.map_or(at..at, |n| n.range()),
                layout.paragraph_xml(old, pr, align, s),
            ));
        }
        run_edits(p, prior, paragraph, orig, s, &mut ops)?;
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
    let layout = s.text_box_style();
    let old = orig.text_box_style();
    let pr = child(body, "bodyPr");
    if layout.same_body(old) {
        if let Some(n) = pr {
            inner.push_str(raw(n));
        }
    } else {
        inner.push_str(&layout.body_xml(old, pr));
    }
    if let Some(n) = child(body, "lstStyle") {
        inner.push_str(raw(n));
    }
    let ps = body.children().filter(|p| tag(*p, "p")).collect::<Vec<_>>();
    let align = (orig.style.align != s.style.align).then(|| align(s.style.align));
    // Keep exact runs, fields and links in unchanged leading/trailing paragraphs
    // when an edit inserts a line in the middle of rich text.
    let map = text_layout::ParagraphMap::new(&orig.text, &s.text);
    for (i, line) in s.text.split('\n').enumerate() {
        let matched = map.original(i);
        if let Some(index) = matched
            && ps.len() == map.before
            && orig.style == s.style
            && old.same_spacing(layout)
            && s.list_override.is_none()
        {
            let mut changes = Vec::new();
            if s.font_edit
                && let Some(p) = s.rich_text().and_then(|t| t.paragraphs.get(i))
                && let Some(prior) = orig.rich_text().and_then(|t| t.paragraphs.get(index))
                && run_edits(ps[index], Some(prior), p, orig, s, &mut changes).is_some()
                && let Ok(xml) = relative_edits(ps[index], changes)
            {
                inner.push_str(&xml);
            } else {
                inner.push_str(raw(ps[index]));
            }
            continue;
        }
        let p = ps.get(matched.unwrap_or(i)).or_else(|| ps.last()).copied();
        let pp = p.and_then(|p| child(p, "pPr"));
        let rp = p.and_then(|p| desc(p, "rPr"));
        let para = if align.is_some() || !old.same_spacing(layout) || s.list_override.is_some() {
            layout.paragraph_xml(old, pp, align, s)
        } else {
            pp.map(raw).unwrap_or_default().to_string()
        };
        let prev = orig
            .rich_text()
            .and_then(|t| t.paragraphs.get(matched.unwrap_or(i)))
            .and_then(|p| p.runs.first());
        let next = s
            .rich_text()
            .and_then(|t| t.paragraphs.get(i))
            .and_then(|p| p.runs.first());
        let run = format_props(rp, orig.style, s.style, s.font_edits(prev, next));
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
    if original.text == s.text
        && !s.font_edit
        && original.style == s.style
        && original.text_box_style() == s.text_box_style()
        && original.list_override == s.list_override
    {
        return Ok(raw(body).into());
    }
    if let Some(edits) = update_rich(body, original, s) {
        relative_edits(body, edits)
    } else {
        Ok(paragraphs(body, original, s))
    }
}

// Editing a nested text box must not regenerate the group wrapper, its local
// transforms or the siblings' native drawing parts.
fn text_edits(n: Node, original: &Shape, s: &Shape, ops: &mut Edits) -> Result<()> {
    if s.is_group() {
        if Arc::ptr_eq(&original.design, &s.design) {
            return Ok(());
        }
        let old = &original
            .design
            .group
            .as_ref()
            .context("原始组合不存在")?
            .objects;
        let current = &s.design.group.as_ref().context("组合不存在")?.objects;
        ensure!(old.len() == current.len(), "原始组合的对象数量不匹配");
        let mut nodes = drawing_nodes(n);
        for (before, child_shape) in old.iter().zip(current) {
            let child_node = nodes.next().context("组内对象不存在")?;
            ensure!(before.origin == child_shape.origin, "组内对象编号不匹配");
            text_edits(child_node, before, child_shape, ops)?;
        }
    } else if original.text != s.text
        || s.font_edit
        || original.footer_field() != s.footer_field()
        || original.style != s.style
        || original.text_box_style() != s.text_box_style()
        || original.list_override != s.list_override
    {
        if let Some(body) = child(n, "txBody") {
            let text = if original.footer_field() != s.footer_field() {
                s.replace_footer_run(body)?
            } else {
                edited_body(body, original, s)?
            };
            ops.push((body.range(), text));
        } else {
            let at = child(n, "extLst").map_or_else(
                || n.range().start + raw(n).rfind("</").unwrap_or(0),
                |c| c.range().start,
            );
            ops.push((at..at, super::write::text_xml(s)));
        }
    }
    Ok(())
}
pub(super) fn rewrite(
    n: Node,
    original: &Shape,
    s: &Shape,
    graphic: Option<&str>,
    new_image: Option<&str>,
) -> Result<String> {
    let root = n;
    let n = if original.graphic().is_some() {
        drawing::content(root)
    } else {
        root
    };
    let mut ops = vec![];
    if new_image.is_some() || s.can_store_crop() && s.design.crop != original.design.crop {
        ops.push(picture::edit(n, s, new_image)?);
    }
    if let Some(xml) = graphic {
        let data = child(n, "graphic")
            .and_then(|g| child(g, "graphicData"))
            .context("图形数据缺失")?;
        ops.push((data.range(), xml.to_owned()));
    }
    if s.detached.is_some() && original.design.placeholder.is_some()
        || s.rect() != original.rect()
        || s.design.rotation != original.design.rotation
        || s.design.flip_x != original.design.flip_x
        || s.design.flip_y != original.design.flip_y
    {
        movement(n, original, s, &mut ops)?;
        if root != n
            && let Some(backup) = child(root, "Fallback").and_then(|a| drawing_nodes(a).next())
            && backup != n
            && (tag(backup, "pic") || tag(backup, "sp"))
            && child(backup, "spPr")
                .and_then(|p| child(p, "xfrm"))
                .is_some()
        {
            movement(backup, original, s, &mut ops)?;
        }
    }
    if s.object_locked() != original.object_locked() {
        ops.push(locks::edit(n, s.object_locked())?);
    }
    if s.can_store_fill()
        && (s.fill != original.fill || s.design.paint.is_none() && original.design.paint.is_some())
    {
        fill(n, s, &mut ops)?;
    }
    if s.design.name != original.design.name || s.design.hidden != original.design.hidden {
        let nv = drawing::nv(n)
            .and_then(|node| child(node, "cNvPr"))
            .context("此对象没有可编辑的名称或可见性")?;
        let mut attribute = |key: &str, value: &str| {
            if let Some(old) = nv.attribute_node(key) {
                let range = old.range_value();
                let mut escaped = esc(value);
                if nv.document().input_text().as_bytes()[range.start - 1] == b'\'' {
                    escaped = escaped.replace('\'', "&apos;");
                }
                ops.push((range, escaped));
            } else {
                let at = nv.range().start + opening(nv).len();
                ops.push((at..at, format!(r#" {key}="{}""#, esc(value))));
            }
        };
        if s.design.name != original.design.name {
            attribute("name", &s.design.name);
        }
        if s.design.hidden != original.design.hidden {
            ensure!(s.can_toggle_visibility(), "此对象不支持修改显示状态");
            attribute("hidden", if s.design.hidden { "1" } else { "0" });
        }
    }
    if original.footer != s.footer {
        ops.push(s.footer_marker_edit(n)?);
    }
    text_edits(n, original, s, &mut ops)?;
    if let Some(ids) = &s.replica {
        for e in root.descendants().filter(Node::is_element) {
            if matches!(e.tag_name().name(), "cNvPr" | "stCxn" | "endCxn") {
                if let Some(id) = e.attribute_node("id")
                    && let Some(value) = id.value().parse::<u32>().ok().and_then(|n| ids.get(&n))
                {
                    ops.push((id.range_value(), value.to_string()));
                } else if s.detached.is_some() && !tag(e, "cNvPr") {
                    // Detach an endpoint outside the copied selection so a
                    // same-numbered object on another page cannot capture it.
                    ops.push((e.range(), String::new()));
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
