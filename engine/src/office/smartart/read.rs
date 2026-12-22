use super::*;
type Resolver<'a> = dyn Fn(Node) -> Option<u32> + 'a;
use std::collections::HashSet;

fn infer(id: &str, category: &str) -> SmartLayout {
    use SmartLayout::*;
    let token = id
        .rsplit('/')
        .next()
        .unwrap_or(id)
        .split('#')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if let Some(v) = SmartLayout::ALL.into_iter().find(|v| v.key() == token) {
        return v;
    }
    // Explicit Office layout ids take precedence over broad categories.
    // Many "list" templates actually contain groups, callouts and pictures.
    if let Some(kind) = match token.as_str() {
        "default" => Some(Blocks),
        "vlist5" | "bracketlist" => Some(BlockList),
        "vlist4" => Some(PictureBlocks),
        "plist2" => Some(PictureCaption),
        "list1" => Some(BoxList),
        "hierarchy4" => Some(BlockHierarchy),
        "horizontalmultilevelhierarchy" => Some(LevelHierarchy),
        "hlist3" => Some(TableList),
        "hlist1" | "lprocess2" => Some(Columns),
        "blist2" => Some(Cards),
        "picturestrips" => Some(PictureStrip),
        "cycle4" => Some(CycleMatrix),
        "cycle7" => Some(Bidirectional),
        "hprocess9" => Some(Continuous),
        "increasingarrowsprocess" => Some(Increasing),
        "arrow5" => Some(Inward),
        "process3" => Some(AccentProcess),
        _ => None,
    } {
        return kind;
    }
    if token.contains("venn") {
        Venn
    } else if token.contains("radial") || token.starts_with("gear") {
        Radial
    } else if token.contains("pyramid") || category == "pyramid" {
        Pyramid
    } else if token.contains("matrix") || category == "matrix" {
        Matrix
    } else if token.contains("cycle") || category == "cycle" {
        Cycle
    } else if token.starts_with("horizontal")
        && (token.contains("chart") || token.contains("hierarch"))
    {
        HorizontalTree
    } else if token.contains("hierarch") || token.contains("orgchart") || category == "hierarchy" {
        Hierarchy
    } else if token.contains("chevron") || token.starts_with("arrow") {
        Chevron
    } else if token.starts_with("vprocess") {
        VerticalProcess
    } else if token.contains("process") || category == "process" {
        Process
    } else if category == "relationship" {
        Venn
    } else {
        List
    }
}
fn text(body: Node) -> String {
    body.children()
        .filter(|p| tag(*p, "p"))
        .map(|p| {
            let mut s = String::new();
            for v in p.descendants().filter(Node::is_element) {
                if tag(v, "t") {
                    s.push_str(v.text().unwrap_or(""));
                }
                if tag(v, "br") {
                    s.push('\n');
                }
            }
            s
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn outline(root: Node, color: &Resolver) -> Option<(Vec<String>, Vec<SmartNode>)> {
    let mut root_id = "";
    let mut points = HashMap::new();
    let mut order = Vec::new();
    for p in child(root, "ptLst")?.children().filter(|p| tag(*p, "pt")) {
        let id = attr(p, "modelId")?;
        match attr(p, "type").unwrap_or("node") {
            "doc" => root_id = id,
            "node" | "asst" => {
                if order.len() >= MAX_NODES || points.insert(id, p).is_some() {
                    return None;
                }
                order.push(id);
            }
            _ => {}
        }
    }
    let mut edges: HashMap<&str, Vec<(usize, &str)>> = HashMap::new();
    let mut children = HashSet::new();
    if let Some(list) = child(root, "cxnLst") {
        for c in list
            .children()
            .filter(|c| tag(*c, "cxn") && attr(*c, "type").unwrap_or("parOf") == "parOf")
        {
            let (Some(from), Some(to)) = (attr(c, "srcId"), attr(c, "destId")) else {
                continue;
            };
            if points.contains_key(to)
                && (from == root_id || points.contains_key(from))
                && children.insert(to)
            {
                edges.entry(from).or_default().push((
                    attr(c, "srcOrd").and_then(|v| v.parse().ok()).unwrap_or(0),
                    to,
                ));
            }
        }
    }
    for v in edges.values_mut() {
        v.sort_by_key(|(i, _)| *i);
    }
    // Broken producers sometimes leave disconnected nodes or cycles. Visit
    // each data point at most once, without recursion or unbounded depth.
    let mut todo = order.iter().rev().map(|&id| (id, 0)).collect::<Vec<_>>();
    todo.extend(
        order
            .iter()
            .rev()
            .filter(|id| !children.contains(**id))
            .map(|&id| (id, 0)),
    );
    if let Some(roots) = edges.get(root_id) {
        todo.extend(roots.iter().rev().map(|&(_, id)| (id, 0)));
    }
    let mut nodes = vec![];
    let mut ids = vec![];
    while let Some((id, depth)) = todo.pop() {
        let Some(n) = points.remove(id) else {
            continue;
        };
        let mut node = SmartNode::new(child(n, "t").map(text).unwrap_or_default(), depth);
        node.assistant = attr(n, "type") == Some("asst");
        node.color = child(n, "spPr")
            .and_then(|p| child(p, "solidFill"))
            .and_then(|fill| fill.children().find_map(color));
        nodes.push(node);
        ids.push(id.to_owned());
        if let Some(sub) = edges.get(id) {
            todo.extend(
                sub.iter()
                    .rev()
                    .map(|&(_, id)| (id, (depth + 1).min(MAX_LEVEL))),
            );
        }
    }
    Some((ids, nodes))
}
fn bindings(
    data: Node,
    tree: Node,
    ids: &[String],
    nodes: &[SmartNode],
) -> Option<Vec<Vec<usize>>> {
    let mut labels: HashMap<&str, Vec<usize>> = HashMap::new();
    let index = ids
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect::<HashMap<_, _>>();
    for p in data
        .descendants()
        .filter(|p| tag(*p, "pt") && attr(*p, "type") == Some("pres"))
    {
        if let (Some(id), Some(i)) = (
            attr(p, "modelId"),
            child(p, "prSet")
                .and_then(|v| attr(v, "presAssocID"))
                .and_then(|v| index.get(v)),
        ) {
            labels.insert(id, vec![*i]);
        }
    }
    for c in data
        .descendants()
        .filter(|c| tag(*c, "cxn") && attr(*c, "type") == Some("presOf"))
    {
        if let (Some(to), Some(&i)) = (
            attr(c, "destId"),
            attr(c, "srcId").and_then(|k| index.get(k)),
        ) {
            let v = labels.entry(to).or_default();
            if !v.contains(&i) {
                v.push(i);
            }
        }
    }
    let mut result = vec![];
    let mut used = HashSet::new();
    let mut by_text: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, n) in nodes.iter().enumerate() {
        by_text.entry(n.text.trim()).or_default().push(i);
    }
    let mut visible = false;
    for n in shapes(tree) {
        let value = child(n, "txBody").map(text).unwrap_or_default();
        visible |= !value.trim().is_empty()
            || tag(n, "pic")
            || tag(n, "grpSp")
            || desc(n, "blip").is_some();
        let id = attr(n, "modelId").unwrap_or("");
        let mut refs = labels
            .get(id)
            .cloned()
            .unwrap_or_else(|| index.get(id).copied().into_iter().collect());
        let t = value.trim();
        if !t.is_empty() {
            if let Some(&i) = refs.iter().find(|&&i| nodes[i].text.trim() == t) {
                refs = vec![i];
            } else if let Some(list) = by_text.get(t)
                && let Some(&i) = list.iter().find(|i| !used.contains(*i)).or(list.first())
            {
                refs = vec![i];
            } else if let Some(lines) = t
                .lines()
                .map(|line| by_text.get(line.trim())?.first().copied())
                .collect::<Option<Vec<_>>>()
            {
                refs = lines;
            }
        } else if child(n, "txBody").is_none()
            || refs.iter().any(|&i| !nodes[i].text.trim().is_empty())
        {
            refs.clear();
        }
        used.extend(refs.iter().copied());
        result.push(refs);
    }
    (visible || nodes.iter().all(|n| n.text.is_empty()))
        .then_some(result)
        .filter(|v| !v.is_empty())
}
pub(super) fn shapes<'a>(tree: Node<'a, 'a>) -> impl Iterator<Item = Node<'a, 'a>> {
    tree.children().filter(|n| {
        matches!(
            n.tag_name().name(),
            "sp" | "pic" | "grpSp" | "cxnSp" | "graphicFrame" | "contentPart" | "AlternateContent"
        )
    })
}

pub(in crate::office) fn read(
    pkg: &Package,
    links: &Relations,
    ids: Node,
    palette: [u32; 6],
    color: &Resolver,
) -> Option<SmartArt> {
    let parts = ["dm", "lo", "qs", "cs"].map(|k| {
        attr(ids, k)
            .and_then(|r| links.get(r))
            .cloned()
            .unwrap_or_default()
    });
    let xml = pkg.xml(&parts[0]).ok()?;
    let doc = Document::parse(&xml).ok()?;
    let root = doc.root_element();
    let (ids, mut nodes) = outline(root, color)?;
    // Picture SmartArt stores images on presentation points associated with
    // data nodes, or occasionally directly on the data nodes themselves.
    if desc(root, "blip").is_some() {
        let links = pkg.rels(&parts[0]).unwrap_or_default();
        let index = ids
            .iter()
            .enumerate()
            .map(|(i, id)| (id.as_str(), i))
            .collect::<HashMap<_, _>>();
        let mut decoded = HashMap::new();
        let mut remaining = 64usize * 1024 * 1024;
        for pt in child(root, "ptLst")?.children().filter(|n| tag(*n, "pt")) {
            let Some(&i) = child(pt, "prSet")
                .and_then(|pr| attr(pr, "presAssocID"))
                .or_else(|| attr(pt, "modelId"))
                .and_then(|id| index.get(id))
            else {
                continue;
            };
            let Some(path) = child(pt, "spPr")
                .and_then(|p| desc(p, "blip"))
                .and_then(|b| attr(b, "embed"))
                .and_then(|id| links.get(id))
            else {
                continue;
            };
            let pic = decoded.entry(path).or_insert_with(|| {
                let size = usize::try_from(pkg.archive().by_name(path).ok()?.size()).ok()?;
                remaining = remaining.checked_sub(size)?;
                crate::Picture::from_bytes(pkg.get(path).ok()?).ok()
            });
            nodes[i].set_picture(pic.clone());
        }
    }
    let props = root
        .descendants()
        .find(|n| tag(*n, "pt") && attr(*n, "type") == Some("doc"))
        .and_then(|n| child(n, "prSet"));
    let layout_xml = pkg.xml(&parts[1]).unwrap_or_default();
    let lo = Document::parse(&layout_xml).ok();
    let name = lo
        .as_ref()
        .and_then(|d| attr(d.root_element(), "uniqueId"))
        .or_else(|| attr(props?, "loTypeId"))
        .unwrap_or_default();
    let cat = props.and_then(|n| attr(n, "loCatId")).unwrap_or_default();
    let mut model = SmartArt::new(infer(name, cat));
    model.nodes = nodes;
    model.background = child(root, "bg")
        .and_then(|p| child(p, "solidFill"))
        .and_then(|fill| fill.children().find_map(color));
    model.reverse = props
        .and_then(|n| desc(n, "dir"))
        .or_else(|| desc(root, "dir"))
        .and_then(|n| attr(n, "val"))
        == Some("rev");
    if let Some(v) = root
        .descendants()
        .find(|n| tag(*n, "rPr"))
        .and_then(|n| number(n, "sz"))
        .filter(|v| (300.0..=20000.).contains(v))
    {
        model.font_size = v / 100.;
    }
    model.palette = palette;
    let mut decoration = HashMap::new();
    if let Ok(xml) = pkg.xml(&parts[3])
        && let Ok(cs) = Document::parse(&xml)
    {
        let styles: HashMap<_, _> = cs
            .descendants()
            .filter(|n| tag(*n, "styleLbl"))
            .filter_map(|label| {
                let name = attr(label, "name")?;
                let fill = child(label, "fillClrLst")?;
                let values = fill
                    .children()
                    .filter_map(color)
                    .take(6)
                    .collect::<Vec<_>>();
                if values.is_empty() {
                    return None;
                }
                if matches!(name, "alignAccFollowNode1" | "fgImgPlace1" | "sibTrans2D1") {
                    decoration.insert(name.to_owned(), values[0]);
                }
                Some((name, values))
            })
            .collect();
        if let Some(v) = styles.get("node0").or_else(|| styles.get("node1")) {
            for (i, rgb) in model.palette.iter_mut().enumerate() {
                *rgb = v[i % v.len()];
            }
        }
        // A single SmartArt may use several independent lists of colors.
        // Resolve the presentation node's style and position, keeping explicit
        // formatting on data points and ignoring decorative picture slots.
        if !name.starts_with("urn:qingban:") {
            let index: HashMap<_, _> = ids
                .iter()
                .enumerate()
                .map(|(i, v)| (v.as_str(), i))
                .collect();
            let mut assigned = HashSet::new();
            for pt in child(root, "ptLst")?
                .children()
                .filter(|p| attr(*p, "type") == Some("pres"))
            {
                let Some(pr) = child(pt, "prSet") else {
                    continue;
                };
                let Some(&i) = attr(pr, "presAssocID").and_then(|v| index.get(v)) else {
                    continue;
                };
                let role = attr(pr, "presStyleLbl").unwrap_or_default();
                if !role.starts_with("node")
                    || assigned.contains(&i)
                    || model.nodes[i].color.is_some()
                {
                    continue;
                }
                let pos = attr(pr, "presStyleIdx")
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or_default();
                let fill = child(pt, "spPr")
                    .and_then(|n| child(n, "solidFill"))
                    .and_then(|s| s.children().find_map(color))
                    .or_else(|| styles.get(role).map(|v| v[pos % v.len()]));
                if let Some(rgb) = fill {
                    assigned.insert(i);
                    if model.color(i) != rgb {
                        model.nodes[i].color = Some(rgb);
                    }
                }
            }
        }
    }
    model.validate().ok()?;
    let drawing = desc(root, "dataModelExt")
        .and_then(|n| attr(n, "relId"))
        .and_then(|id| links.get(id))
        .cloned();
    let mut empty_cache = false;
    let bindings = drawing.as_deref().and_then(|part| {
        let xml = pkg.xml(part).ok()?;
        let cache = Document::parse(&xml).ok()?;
        let tree = desc(cache.root_element(), "spTree")?;
        empty_cache = shapes(tree).next().is_none();
        bindings(root, tree, &ids, &model.nodes)
    });
    model.source = Some(Arc::new(Original {
        size: None,
        parts,
        drawing,
        ids,
        empty_cache,
        decoration,
        base: model.clone(),
        cached: bindings.is_some(),
        bindings: bindings.unwrap_or_default(),
    }));
    Some(model)
}

impl SmartArt {
    /// Inspect the SmartArt diagrams owned by any DrawingML part, without
    /// opening the corresponding editor. Only package-internal links count.
    pub fn in_part(pkg: &Package, owner: &str) -> Result<Vec<Self>> {
        let xml = pkg.xml(owner)?;
        let doc = Document::parse(&xml)?;
        let links = pkg.rels(owner).unwrap_or_default();
        let resolve = |n: Node| {
            if tag(n, "srgbClr") {
                return u32::from_str_radix(attr(n, "val")?, 16).ok();
            }
            if tag(n, "schemeClr") {
                let index = attr(n, "val")?
                    .strip_prefix("accent")?
                    .parse::<usize>()
                    .ok()?
                    .checked_sub(1)?;
                return DEFAULT_COLORS.get(index).copied();
            }
            None
        };
        Ok(doc
            .descendants()
            .filter(|n| tag(*n, "relIds"))
            .filter_map(|ids| read(pkg, &links, ids, DEFAULT_COLORS, &resolve))
            .collect())
    }
}
