use super::*;
const CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml";
const DEFAULT_PART: &str = "word/comments.xml";

#[derive(Default)]
struct RangeInfo {
    start: Option<(usize, usize)>,
    end: Option<(usize, usize)>,
    reference: Option<(usize, usize)>,
    duplicate: bool,
}
#[derive(Default)]
pub(super) struct Ranges(HashMap<i64, RangeInfo>);
impl Ranges {
    pub(super) fn add(&mut self, n: Node, at: (usize, usize)) {
        if let Some(id) = attr(n, "id").and_then(|s| s.parse().ok()) {
            let entry = self.0.entry(id).or_default();
            let field = match n.tag_name().name() {
                "commentRangeStart" => &mut entry.start,
                "commentRangeEnd" => &mut entry.end,
                "commentReference" => &mut entry.reference,
                _ => return,
            };
            entry.duplicate |= field.replace(at).is_some();
        }
    }
}

fn path(rels: &Document) -> Result<Option<String>> {
    let kind = format!("{REL}/comments");
    let mut matches = rels
        .root_element()
        .children()
        .filter(|&n| attr(n, "Type") == Some(kind.as_str()));
    let Some(rel) = matches.next() else {
        return Ok(None);
    };
    ensure!(
        matches.next().is_none() && attr(rel, "TargetMode") != Some("External"),
        "批注关系不唯一"
    );
    let path = relative(PART, attr(rel, "Target").context("缺少批注文件目标")?);
    ensure!(
        path.starts_with("word/") && path.ends_with(".xml") && path != PART,
        "批注目标无效"
    );
    Ok(Some(path))
}
fn complex(pkg: &Package) -> bool {
    pkg.part_names().any(|n| {
        n.starts_with("word/commentsExtended")
            || n.starts_with("word/commentsIds")
            || n.starts_with("word/commentsExtensible")
    })
}
fn plain(note: Node) -> bool {
    let ps: Vec<_> = note.children().filter(Node::is_element).collect();
    let [p] = ps.as_slice() else { return false };
    if !word_paragraph(*p)
        || p.descendants().any(|n| {
            n.is_element()
                && (n.tag_name().namespace() != Some(W)
                    || matches!(n.tag_name().name(), "rPrChange" | "pPrChange" | "sectPr"))
        })
    {
        return false;
    }
    let mut format = None;
    for r in p.children().filter(Node::is_element) {
        if tag(r, "pPr") {
            continue;
        }
        if !tag(r, "r") {
            return false;
        }
        for t in r.children().filter(Node::is_element) {
            if matches!(t.tag_name().name(), "t" | "br" | "tab" | "cr") {
                let props = child(r, "rPr").map_or("", raw);
                if format.replace(props).is_some_and(|pr| pr != props) {
                    return false;
                }
            } else if !tag(t, "rPr") && !tag(t, "annotationRef") {
                return false;
            }
        }
    }
    format.is_some()
}

pub(super) fn read(
    pkg: &Package,
    rels: &Document,
    ranges: &Ranges,
    out: &mut Review,
) -> Result<()> {
    out.comments_read_only = complex(pkg);
    let Some(file) = path(rels)? else {
        out.comments_read_only |=
            pkg.part_names().any(|p| p == DEFAULT_PART) || !ranges.0.is_empty();
        return Ok(());
    };
    let xml = pkg.xml(&file)?;
    let doc = Document::parse(&xml)?;
    let root = doc.root_element();
    ensure!(root.has_tag_name((W, "comments")), "批注文件不完整");
    let mut ids = std::collections::HashSet::new();
    for n in root.children().filter(|&n| tag(n, "comment")) {
        let id = attr(n, "id").context("缺少批注编号")?.parse::<i64>()?;
        ensure!(ids.insert(id), "批注编号重复");
        let mut span = None;
        let mut editable = false;
        if let Some(m) = ranges.0.get(&id) {
            span = m
                .start
                .or(m.reference)
                .map(|a| TextSpan::new(a, m.end.unwrap_or(a)));
            editable = !out.comments_read_only
                && !m.duplicate
                && m.reference.is_some()
                && m.start.is_some() == m.end.is_some()
                && plain(n);
        }
        let text = n
            .descendants()
            .filter(|&n| word_paragraph(n))
            .map(|p| pieces(p).map(piece).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        out.comments.push(Comment {
            id,
            span,
            author: attr(n, "author").unwrap_or_default().into(),
            text,
            editable,
        });
    }
    Ok(())
}

fn validate(s: &str) -> Result<()> {
    ensure!(
        !s.trim().is_empty()
            && s.chars().count() <= 4096
            && !s.chars().any(|c| c.is_control() && c != '\n' && c != '\t'),
        "批注应为 1 至 4096 字"
    );
    Ok(())
}

pub(super) fn insert(
    pkg: &Package,
    body: Node,
    rels: &mut String,
    changes: &mut Changes,
    span: TextSpan,
    author: &str,
    text: &str,
) -> Result<Splices> {
    validate(text)?;
    ensure!(
        author.chars().count() <= 64 && !author.chars().any(char::is_control),
        "批注作者最多 64 字"
    );
    ensure!(!complex(pkg), "包含批注回复或扩展信息，当前仅可查看");
    let filename = path(&Document::parse(rels)?)?;
    let (path, xml) = if let Some(path) = filename {
        let xml = pkg.xml(&path)?;
        (path, xml)
    } else {
        ensure!(
            !pkg.part_names().any(|p| p == DEFAULT_PART)
                && !body.descendants().any(|n| tag(n, "commentReference")),
            "原有批注关系异常，已保留原文档"
        );
        let mut types = pkg.xml(TYPES)?;
        ensure!(
            !types.contains(DEFAULT_PART),
            "批注类型已经存在，已保留原文档"
        );
        let id = (1..=20_001)
            .map(|n| format!("rIdQbComments{n}"))
            .find(|id| !rels.contains(id))
            .context("批注关系过多")?;
        add_rel(rels, &id, "comments", "comments.xml")?;
        add_type(&mut types, DEFAULT_PART, CONTENT_TYPE)?;
        changes.insert(TYPES.to_owned(), types.into_bytes());
        (
            DEFAULT_PART.to_owned(),
            format!(r#"<w:comments xmlns:w="{W}"/>"#),
        )
    };
    let doc = Document::parse(&xml)?;
    let root = doc.root_element();
    ensure!(root.has_tag_name((W, "comments")), "批注文件无效");
    let mut ids = std::collections::HashSet::new();
    for n in root.children().filter(|&n| tag(n, "comment")) {
        let id = attr(n, "id").context("批注编号缺失")?.parse::<i64>()?;
        ensure!(ids.insert(id), "文档批注编号重复");
    }
    for n in body.descendants().filter(|&n| {
        tag(n, "commentReference") || tag(n, "commentRangeStart") || tag(n, "commentRangeEnd")
    }) {
        if let Some(id) = attr(n, "id").and_then(|s| s.parse::<i64>().ok()) {
            ids.insert(id);
        }
    }
    let id = (0..=ids.len() as i64)
        .find(|i| !ids.contains(i))
        .context("批注编号已用尽")?;
    let note = format!(
        r#"<w:comment xmlns:w="{W}" w:id="{id}" w:author="{}"><w:p><w:r><w:annotationRef/></w:r><w:r>{}</w:r></w:p></w:comment>"#,
        esc(author),
        text_nodes(text)
    );
    changes.insert(path, append_xml(&xml, &note)?.into_bytes());
    mark_range(
        body,
        span,
        &format!(r#"<w:commentRangeStart w:id="{id}"/>"#),
        &format!(r#"<w:commentRangeEnd w:id="{id}"/><w:r><w:commentReference w:id="{id}"/></w:r>"#),
    )
}

pub(super) fn change(
    pkg: &Package,
    body: Node,
    rels: &str,
    changes: &mut Changes,
    id: i64,
    text: Option<&str>,
) -> Result<Splices> {
    let path = path(&Document::parse(rels)?)?.context("批注已移除")?;
    let xml = pkg.xml(&path)?;
    let doc = Document::parse(&xml)?;
    let has_id = |n: Node| attr(n, "id").and_then(|v| v.parse::<i64>().ok()) == Some(id);
    let n = doc
        .root_element()
        .children()
        .find(|&n| tag(n, "comment") && has_id(n))
        .context("找不到批注")?;
    ensure!(plain(n), "仅支持编辑普通文字批注");
    let mut edits = Vec::new();
    let note = if let Some(text) = text {
        validate(text)?;
        ensure!(
            n.lookup_namespace_uri(Some("w")) == Some(W),
            "批注命名空间不受支持"
        );
        let p = child(n, "p").context("缺少批注段落")?;
        let mut pieces = pieces(p);
        let first = pieces.next().context("不支持此批注的结构")?;
        let mut replacements = vec![(first.range(), text_nodes(text))];
        replacements.extend(pieces.map(|n| (n.range(), String::new())));
        patch(&xml, replacements)?
    } else {
        let mut anchors = [0; 3];
        for el in body
            .descendants()
            .filter(|&n| n.is_element() && n.tag_name().namespace() == Some(W) && has_id(n))
        {
            let index = match el.tag_name().name() {
                "commentRangeStart" => 0,
                "commentRangeEnd" => 1,
                "commentReference" => 2,
                _ => continue,
            };
            ensure!(
                !el.ancestors().any(|a| matches!(
                    a.tag_name().name(),
                    "sdt" | "ins" | "del" | "txbxContent" | "drawing"
                )),
                "批注标记包含修订或特殊对象"
            );
            anchors[index] += 1;
            let range = if index == 2
                && let Some(parent) = el.parent().filter(|&r| {
                    tag(r, "r")
                        && r.children()
                            .filter(Node::is_element)
                            .all(|n| tag(n, "rPr") || n == el)
                }) {
                parent.range()
            } else {
                el.range()
            };
            edits.push((range, String::new()));
        }
        ensure!(
            matches!(anchors, [1, 1, 1] | [0, 0, 1]),
            "批注锚点不完整，已保留原文档"
        );
        patch(&xml, vec![(n.range(), String::new())])?
    };
    changes.insert(path, note.into_bytes());
    Ok(edits)
}
