use super::*;
use crate::{
    Align, Style,
    office::{
        Package,
        word::{Graphic, List, Paragraph, body_paragraphs},
    },
    printing::Source,
};
use roxmltree::{Document as Xml, Node};
use std::collections::HashSet;
use visual::WordBook;

fn tag(n: Node, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name
}
fn child<'a>(n: Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    n.children().find(|v| tag(*v, name))
}
fn attr<'a>(n: Node<'a, 'a>, name: &str) -> Option<&'a str> {
    n.attributes().find(|a| a.name() == name).map(|a| a.value())
}
fn val<'a>(n: Node<'a, 'a>, name: &str) -> Option<&'a str> {
    attr(child(n, name)?, "val")
}
fn text(n: Node) -> String {
    n.descendants()
        .filter(|&v| tag(v, "t") || tag(v, "delText") || tag(v, "instrText"))
        .filter_map(|v| v.text())
        .collect()
}

fn level(p: Node) -> Option<u8> {
    val(child(p, "pPr")?, "outlineLvl")?
        .parse::<u8>()
        .ok()
        .filter(|&n| n < 9)
        .map(|n| n + 1)
}
fn heading(id: &str) -> Option<u8> {
    let v = id.to_ascii_lowercase();
    v.strip_prefix("heading")
        .or_else(|| v.strip_prefix("标题"))?
        .trim()
        .parse::<u8>()
        .ok()
        .filter(|n| (1..=9).contains(n))
}
fn styles(package: &Package) -> HashMap<String, u8> {
    let Ok(data) = package.xml("word/styles.xml") else {
        return HashMap::new();
    };
    let Ok(xml) = Xml::parse(&data) else {
        return HashMap::new();
    };
    let mut out = HashMap::new();
    let mut inherited = vec![];
    for style in xml.root_element().children().filter(|&s| tag(s, "style")) {
        let Some(id) = attr(style, "styleId") else {
            continue;
        };
        if let Some(h) = level(style)
            .or_else(|| heading(id))
            .or_else(|| val(style, "name").and_then(heading))
        {
            out.insert(id.to_owned(), h);
        } else if let Some(parent) = val(style, "basedOn") {
            inherited.push((id, parent));
        }
    }
    for _ in 0..16 {
        let len = out.len();
        for &(id, parent) in &inherited {
            if let Some(&n) = out.get(parent) {
                out.entry(id.to_owned()).or_insert(n);
            }
        }
        if len == out.len() {
            break;
        }
    }
    out
}

fn face(s: Style) -> String {
    let mut name = format!("{} {} pt", s.font.unwrap_or("默认字体"), s.size);
    if s.bold {
        name.push_str(" 粗体");
    }
    if s.italic {
        name.push_str(" 斜体");
    }
    if s.underline {
        name.push_str(" 下划线");
    }
    let _ = write!(name, " #{:06X}", s.color & 0xffffff);
    name
}

fn paragraph(
    p: &Paragraph,
    node: Option<Node>,
    levels: &HashMap<String, u8>,
    i: usize,
    page: usize,
    inv: &mut Inventory,
) {
    let props = node.and_then(|n| child(n, "pPr"));
    let style = props.and_then(|n| val(n, "pStyle")).unwrap_or("Normal");
    let depth = node
        .and_then(level)
        .or_else(|| levels.get(style).copied())
        .or_else(|| heading(style));
    let title = short(&p.text, 68);
    let key = fingerprint(p.text.trim());
    if let Some(h) = depth {
        inv.add(
            Category::Outline,
            "大纲",
            Entry::new(format!("{h} 级 · {title}"))
                .key(key)
                .value((h, key))
                .at(page, Some(i)),
        );
    }
    let list = match p.list {
        Some(List::Bullet) => "项目符号",
        Some(List::Number) => "编号",
        None => "",
    };
    let num = props
        .and_then(|n| child(n, "numPr"))
        .and_then(|n| val(n, "ilvl"))
        .and_then(|v| v.parse::<u32>().ok());
    let mut role = if let Some(h) = depth {
        format!("{h} 级标题")
    } else if !list.is_empty() || num.is_some() {
        format!(
            "{} {} 级",
            if list.is_empty() { "列表" } else { list },
            num.unwrap_or(0).saturating_add(1)
        )
    } else if p.text.is_empty() && p.images.is_empty() && p.drawings.is_empty() {
        "空段".to_owned()
    } else {
        "正文".to_owned()
    };
    if p.page_break {
        role.push_str(" · 段前分页");
    }
    if !p.page_splits.is_empty() {
        let _ = write!(role, " · {} 个分页符", p.page_splits.len());
    }
    let align = match p.style.align {
        Align::Center => "居中",
        Align::Right => "右对齐",
        _ if p.justified() => "两端对齐",
        _ => "左对齐",
    };
    let mut layout = format!(
        "{role} · {align} · 缩进 {} pt · 段距 {}/{} · 行距 {:.2}",
        p.indent, p.before, p.after, p.line_spacing
    );
    if !p.tabs.is_empty() {
        layout.push_str(" · 制表位");
        for tab in &p.tabs {
            let align = match tab.align {
                Align::Left => "左",
                Align::Right => "右",
                Align::Center => "中",
            };
            let _ = write!(
                layout,
                " {align}{:.1}{}",
                tab.pos,
                tab.leader.unwrap_or(' ')
            );
        }
    }
    if style != "Normal" {
        let _ = write!(layout, " · {style}");
    }
    if let Some(props) = props {
        for (key, name) in [
            ("keepNext", "与下段同页"),
            ("keepLines", "段中不分页"),
            ("widowControl", "孤行控制"),
        ] {
            if let Some(n) = child(props, key)
                && !matches!(attr(n, "val"), Some("0" | "false" | "off"))
            {
                let _ = write!(layout, " · {name}");
            }
        }
    }
    let kind = if !list.is_empty() || num.is_some() {
        "列表项"
    } else {
        "段落"
    };
    let cell = p
        .cell
        .map(|c| format!("单元格 {} / {} · ", c.col + 1, c.cols))
        .unwrap_or_default();
    inv.add(
        Category::Body,
        kind,
        Entry::new(format!("{title}   {cell}{layout}"))
            .key(key)
            .value((&layout, &cell, style))
            .at(page, Some(i)),
    );
    let mut formats = vec![];
    let mut hasher = DefaultHasher::new();
    let mut starts = Vec::new();
    let mut previous = None;
    let mut start = 0;
    for r in &p.runs {
        if previous == Some(r.style) {
            start = r.end;
            continue;
        }
        previous = Some(r.style);
        if formats.len() < 6 {
            formats.push(face(r.style));
        }
        starts.push(start);
        start = r.end;
        (
            r.style.font,
            r.style.size.to_bits(),
            r.style.bold,
            r.style.italic,
            r.style.underline,
            r.style.color,
        )
            .hash(&mut hasher);
    }
    if formats.is_empty() {
        formats.push(face(p.style));
    }
    let desc = formats.join(" / ");
    let mut entry = Entry::new(format!("{title}   {desc}"))
        .key(key)
        .value((hasher.finish(), &desc))
        .at(page, Some(i));
    if starts.len() > 1 {
        entry.boundaries = Some(fingerprint(&starts));
        let offsets = starts
            .iter()
            .take(6)
            .map(|n| (n + 1).to_string())
            .collect::<Vec<_>>()
            .join("、");
        entry.detail = short(&format!("{title} · 各样式起始字符 {offsets} · {desc}"), 260);
    }
    inv.add(Category::Body, "文字样式", entry);
}

fn table(n: Node, page: usize, i: usize, inv: &mut Inventory) {
    let mut shape = Vec::new();
    let mut cols = 0;
    let mut merged = 0;
    let mut rules = DefaultHasher::new();
    let mut widths = vec![];
    if let Some(grid) = child(n, "tblGrid") {
        for cell in grid.children().filter(|&v| tag(v, "gridCol")) {
            widths.push(attr(cell, "w").unwrap_or(""));
        }
        cols = widths.len();
    }
    for row in n.children().filter(|&v| tag(v, "tr")) {
        let mut cells = vec![];
        let mut count = 0usize;
        for c in row.children().filter(|&v| tag(v, "tc")) {
            let pr = child(c, "tcPr");
            let span = pr
                .and_then(|p| val(p, "gridSpan"))
                .and_then(|v| v.parse::<u16>().ok())
                .unwrap_or(1)
                .max(1);
            let down = pr
                .and_then(|p| child(p, "vMerge"))
                .map(|n| attr(n, "val").unwrap_or("continue"));
            count += usize::from(span);
            if span > 1 || down == Some("restart") {
                merged += 1;
            }
            cells.push((span, down));
        }
        shape.push(cells);
        cols = cols.max(count);
    }
    let mut fills = vec![];
    let mut borders = vec![];
    let mut header = false;
    for v in n.descendants().filter(|&v| {
        v.is_element()
            && matches!(
                v.tag_name().name(),
                "tblStyle"
                    | "shd"
                    | "trHeight"
                    | "vAlign"
                    | "tcW"
                    | "tblW"
                    | "tblHeader"
                    | "top"
                    | "bottom"
                    | "left"
                    | "right"
                    | "insideV"
                    | "insideH"
                    | "tblCellSpacing"
                    | "tblLayout"
                    | "tblInd"
                    | "cantSplit"
                    | "jc"
                    | "start"
                    | "end"
            )
            && v.parent().is_some_and(|p| {
                matches!(
                    p.tag_name().name(),
                    "tblPr" | "trPr" | "tcPr" | "tblBorders" | "tcBorders" | "tcMar" | "tblCellMar"
                )
            })
    }) {
        if tag(v, "shd")
            && let Some(value) = attr(v, "fill")
            && value != "auto"
            && fills.len() < 5
            && !fills.contains(&value)
        {
            fills.push(value);
        }
        if tag(v, "tblHeader") {
            header = true;
        }
        if v.parent()
            .is_some_and(|p| tag(p, "tcBorders") || tag(p, "tblBorders"))
            && let Some(kind) = attr(v, "val").filter(|k| !matches!(*k, "nil" | "none"))
            && borders.len() < 3
        {
            let name = match kind {
                "single" => "实线",
                "double" => "双线",
                "dashed" => "虚线",
                "dotted" => "点线",
                _ => kind,
            };
            let mut edge = name.to_owned();
            if let Some(size) = attr(v, "sz").and_then(|s| s.parse::<u16>().ok()) {
                let _ = write!(edge, " {}pt", f32::from(size) / 8.);
            }
            if let Some(color) = attr(v, "color").filter(|s| *s != "auto") {
                let _ = write!(edge, " #{color}");
            }
            if !borders.contains(&edge) {
                borders.push(edge);
            }
        }
        v.tag_name().name().hash(&mut rules);
        for a in v.attributes() {
            (a.name(), a.value()).hash(&mut rules);
        }
    }
    let marker = n
        .descendants()
        .find(|&v| tag(v, "t"))
        .and_then(|v| v.text())
        .unwrap_or("");
    let mut label = format!("{} 行 × {} 列", shape.len(), cols);
    if merged > 0 {
        let _ = write!(label, " · {merged} 组合并");
    }
    if !widths.is_empty() {
        let values = widths
            .iter()
            .take(8)
            .filter_map(|v| v.parse::<u32>().ok())
            .map(|n| format!("{:.1}", n as f32 / 20.))
            .collect::<Vec<_>>();
        if !values.is_empty() {
            let _ = write!(label, " · 列宽 {} pt", values.join("/"));
        }
    }
    if !marker.is_empty() {
        let _ = write!(label, " · {}", short(marker, 32));
    }
    inv.add(
        Category::Tables,
        "表格结构",
        Entry::new(label)
            .key(marker)
            .value((&shape, &widths))
            .at(page, Some(i)),
    );
    let key = rules.finish();
    let mut label = child(n, "tblPr")
        .and_then(|p| val(p, "tblStyle"))
        .unwrap_or("默认表格")
        .to_owned();
    if !fills.is_empty() {
        let _ = write!(label, " · 底纹 #{}", fills.join("、#"));
    }
    if !borders.is_empty() {
        let _ = write!(label, " · 边框 {}", borders.join("、"));
    }
    if header {
        label.push_str(" · 重复表头");
    }
    inv.add(
        Category::Tables,
        "表格格式",
        Entry::new(label).key(marker).value(key).at(page, Some(i)),
    );
}

fn stories(package: &Package, inv: &mut Inventory, stop: &AtomicBool) -> Result<()> {
    if let Ok(core) = package.xml("docProps/core.xml")
        && let Ok(doc) = Xml::parse(&core)
    {
        for (key, name) in [
            ("title", "文档标题"),
            ("subject", "主题"),
            ("creator", "作者"),
            ("keywords", "关键词"),
            ("description", "文档说明"),
            ("category", "类别"),
            ("language", "文档语言"),
        ] {
            if let Some(value) = child(doc.root_element(), key)
                .and_then(|v| v.text())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                inv.add(Category::Properties, name, Entry::new(value));
            }
        }
    }
    if let Ok(custom) = package.xml("docProps/custom.xml")
        && let Ok(doc) = Xml::parse(&custom)
    {
        for n in doc
            .root_element()
            .children()
            .filter(|&v| tag(v, "property"))
            .take(MAX_ITEMS)
        {
            if let Some(key) = attr(n, "name") {
                let value = n
                    .descendants()
                    .filter(Node::is_text)
                    .filter_map(|v| v.text())
                    .collect::<Vec<_>>()
                    .join("、");
                inv.add(
                    Category::Properties,
                    "自定义属性",
                    Entry::new(format!("{key} · {value}")).key(key),
                );
            }
        }
    }
    let mut names: Vec<_> = package
        .part_names()
        .filter(|v| v.starts_with("word/"))
        .collect();
    names.sort_unstable();
    for name in names {
        visual::check(stop)?;
        let local = &name[5..];
        if local.starts_with("embeddings/") && !local.ends_with('/') {
            let bytes = package.get(name)?;
            let id = fingerprint(&bytes);
            inv.add(
                Category::Objects,
                "嵌入文件",
                Entry::new(format!(
                    "{local} · {} 字节 · {:06X}",
                    bytes.len(),
                    id & 0xffffff
                ))
                .key(local)
                .value(id),
            );
            continue;
        }
        let kind = if local.starts_with("header") {
            "页眉"
        } else if local.starts_with("footer") {
            "页脚"
        } else if matches!(local, "comments.xml" | "footnotes.xml" | "endnotes.xml") {
            "注释"
        } else if local.starts_with("charts/chart") {
            "图表数据"
        } else if local.starts_with("diagrams/data") {
            "SmartArt 数据"
        } else {
            continue;
        };
        if !local.ends_with(".xml") {
            continue;
        }
        let data = package.xml(name)?;
        let xml = Xml::parse(&data)?;
        if kind == "注释" {
            for v in xml.root_element().children().filter(|n| n.is_element()) {
                let kind = match v.tag_name().name() {
                    "comment" => "批注",
                    "footnote" => "脚注",
                    "endnote" => "尾注",
                    _ => continue,
                };
                if attr(v, "type").is_some_and(|v| v != "normal") {
                    continue;
                }
                let author = attr(v, "author").unwrap_or("");
                inv.add(
                    Category::Review,
                    kind,
                    Entry::new(format!("{author} {}", text(v))),
                );
            }
        } else {
            let band = matches!(kind, "页眉" | "页脚");
            let mut hash = DefaultHasher::new();
            let mut description = String::new();
            for node in xml.descendants().filter(Node::is_element) {
                let name = node.tag_name().name();
                name.hash(&mut hash);
                for a in node.attributes().filter(|a| {
                    !a.name().starts_with("rsid") && !matches!(a.name(), "paraId" | "textId" | "id")
                }) {
                    (a.name(), a.value()).hash(&mut hash);
                }
                if let Some(v) = node.text().filter(|v| !v.trim().is_empty()) {
                    v.hash(&mut hash);
                    if description.len() < 200 {
                        description.push_str(&short(v, 80));
                    }
                }
            }
            let value = hash.finish();
            inv.add(
                if band {
                    Category::Pages
                } else {
                    Category::Graphics
                },
                kind,
                Entry::new(format!(
                    "{description} · {local} · {:06X}",
                    value & 0xffffff
                ))
                .key(local)
                .value(value),
            );
        }
    }
    Ok(())
}

fn section_details(section: Node, links: &HashMap<&str, &str>) -> String {
    let mut details = Vec::new();
    if let Some(v) = val(section, "type") {
        details.push(
            match v {
                "continuous" => "连续分节",
                "nextColumn" => "下一栏",
                "nextPage" => "下一页",
                "evenPage" => "偶数页",
                "oddPage" => "奇数页",
                _ => v,
            }
            .to_owned(),
        );
    }
    if child(section, "titlePg")
        .is_some_and(|n| !matches!(attr(n, "val"), Some("0" | "false" | "off")))
    {
        details.push("首页不同".into());
    }
    if let Some(cols) = child(section, "cols")
        && let Some(space) = attr(cols, "space").and_then(|s| s.parse::<u32>().ok())
    {
        details.push(format!("栏距 {:.1} pt", space as f32 / 20.));
    }
    if let Some(num) = child(section, "pgNumType") {
        let start = attr(num, "start").unwrap_or("续前节");
        let kind = attr(num, "fmt").unwrap_or("decimal");
        details.push(format!("页码 {start} · {kind}"));
    }
    for reference in section
        .children()
        .filter(|n| tag(*n, "headerReference") || tag(*n, "footerReference"))
    {
        let kind = if tag(reference, "headerReference") {
            "页眉"
        } else {
            "页脚"
        };
        let which = match attr(reference, "type") {
            Some("even") => "偶数页",
            Some("first") => "首页",
            _ => "",
        };
        if let Some(target) = attr(reference, "id").and_then(|id| links.get(id)) {
            details.push(format!("{which}{kind} {target}"));
        }
    }
    details.sort();
    details.join(" · ")
}

fn placement(n: Node) -> String {
    let mut out = vec![];
    for (kind, name) in [("positionH", "水平"), ("positionV", "垂直")] {
        if let Some(axis) = child(n, kind) {
            let origin = match attr(axis, "relativeFrom").unwrap_or("") {
                "page" => "纸张",
                "margin" => "页边距",
                "column" => "栏",
                "paragraph" => "段落",
                s => s,
            };
            if let Some(value) = child(axis, "posOffset")
                .and_then(|p| p.text())
                .and_then(|s| s.parse::<i64>().ok())
            {
                out.push(format!("{name} {origin} {:.1} pt", value as f64 / 12700.));
            } else if let Some(align) = child(axis, "align").and_then(|p| p.text()) {
                out.push(format!("{name} {origin} {align}"));
            }
        }
    }
    for (tag, label) in [
        ("wrapSquare", "四周环绕"),
        ("wrapTight", "紧密环绕"),
        ("wrapThrough", "穿越环绕"),
        ("wrapTopAndBottom", "上下环绕"),
        ("wrapNone", "无环绕"),
    ] {
        if child(n, tag).is_some() {
            out.push(label.to_owned());
        }
    }
    if matches!(attr(n, "behindDoc"), Some("1" | "true")) {
        out.push("衬于文字下方".into());
    }
    out.join(" · ")
}

pub(super) fn collect(book: &WordBook, inv: &mut Inventory, stop: &AtomicBool) -> Result<()> {
    let Source::Word(lines, last) = book.source.as_ref() else {
        bail!("缺少 Word 内容")
    };
    let levels = styles(&book.package);
    let data = book.package.xml("word/document.xml")?;
    let xml = Xml::parse(&data)?;
    let body = child(xml.root_element(), "body").context("找不到 Word 正文")?;
    let nodes: Vec<_> = body_paragraphs(body).collect();
    let mut links = HashMap::new();
    let rels = book
        .package
        .xml("word/_rels/document.xml.rels")
        .unwrap_or_default();
    let rels = Xml::parse(&rels).ok();
    if let Some(ref rels) = rels {
        for r in rels.root_element().children().filter(Node::is_element) {
            if let (Some(id), Some(target)) = (attr(r, "Id"), attr(r, "Target")) {
                links.insert(id, target);
            }
        }
    }
    for (range, section) in last.ranges(lines) {
        let i = range.start;
        let page = book.plan.start_page(i);
        let [w, h] = book.plan.page_size(page);
        let (columns, _, _) = section.columns(w);
        let m = section.margins.map_or_else(
            || "默认页边距".into(),
            |[t, r, b, l]| format!("边距 上{t:.1} 右{r:.1} 下{b:.1} 左{l:.1}"),
        );
        let label = format!("{columns} 栏 · {w:.1} × {h:.1} pt · {m}");
        inv.add(
            Category::Outline,
            "分节",
            Entry::new(label).at(page, Some(i)),
        );
    }
    // Print layout may combine adjacent continuous sections. Keep their
    // boundaries and header/footer assignments visible to the reviewer.
    let mut section_start = 0;
    let mut section = |node: Node, end: usize, inv: &mut Inventory| {
        let detail = section_details(node, &links);
        let page = book.plan.start_page(section_start);
        let entry = Entry::new(if detail.is_empty() {
            "默认分节".into()
        } else {
            detail
        })
        .at(page, Some(section_start));
        inv.add(Category::Outline, "分节设置", entry);
        section_start = end;
    };
    let mut images = HashMap::new();
    let mut seen = HashSet::new();
    for (i, p) in lines.iter().enumerate() {
        visual::check(stop)?;
        if inv.n > MAX_ITEMS {
            break;
        }
        let page = book.plan.start_page(i);
        let node = book
            .origins
            .get(i)
            .copied()
            .flatten()
            .and_then(|k| nodes.get(k))
            .copied();
        paragraph(p, node, &levels, i, page, inv);
        if let Some(n) = node {
            if let Some(s) = child(n, "pPr").and_then(|pr| child(pr, "sectPr")) {
                section(s, i + 1, inv);
            }
            for t in n.ancestors().filter(|&n| tag(n, "tbl")) {
                if seen.insert(t.range().start) {
                    table(t, page, i, inv);
                }
            }
            for v in n.descendants().filter(Node::is_element) {
                let (group, kind, label) = match v.tag_name().name() {
                    "bookmarkStart" => {
                        let Some(name) = attr(v, "name").filter(|&s| s != "_GoBack") else {
                            continue;
                        };
                        (Category::Outline, "书签", name.to_owned())
                    }
                    "hyperlink" => {
                        if let Some(url) = attr(v, "id").and_then(|id| links.get(id)) {
                            (Category::Objects, "外部链接", url.to_string())
                        } else if let Some(name) = attr(v, "anchor") {
                            (Category::Objects, "文内链接", name.to_owned())
                        } else {
                            continue;
                        }
                    }
                    "ins" | "del" | "moveFrom" | "moveTo" => (
                        Category::Review,
                        "修订标记",
                        format!(
                            "{} · {} {}",
                            v.tag_name().name(),
                            attr(v, "author").unwrap_or(""),
                            text(v)
                        ),
                    ),
                    "txbxContent" => (Category::Graphics, "文本框", text(v)),
                    "anchor" => (Category::Graphics, "浮动对象", placement(v)),
                    "prstGeom" => (
                        Category::Graphics,
                        "形状",
                        attr(v, "prst").unwrap_or("自定义").to_owned(),
                    ),
                    "docPr" => {
                        let alt = [attr(v, "title"), attr(v, "descr")]
                            .into_iter()
                            .flatten()
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                            .join(" · ");
                        if alt.is_empty() {
                            continue;
                        }
                        (Category::Graphics, "替代文字", alt)
                    }
                    "oMath" => (Category::Graphics, "公式内容", text(v)),
                    "sdtPr" => {
                        let label = val(v, "alias")
                            .or_else(|| val(v, "tag"))
                            .unwrap_or("未命名控件");
                        (Category::Objects, "内容控件", label.to_owned())
                    }
                    "fldSimple" | "instrText" => (
                        Category::Objects,
                        "域",
                        attr(v, "instr")
                            .or_else(|| v.text())
                            .unwrap_or("")
                            .to_owned(),
                    ),
                    _ => continue,
                };
                inv.add(group, kind, Entry::new(label).at(page, Some(i)));
            }
        }
        for pic in &p.images {
            let id = *images
                .entry(pic.cache_id())
                .or_insert_with(|| fingerprint(&pic.bytes));
            let label = format!(
                "{:.1} × {:.1} pt · 图像 {:06X}",
                pic.width,
                pic.height,
                id & 0xffffff
            );
            inv.add(
                Category::Graphics,
                "图片",
                Entry::new(label)
                    .key(id)
                    .value((id, pic.width.to_bits(), pic.height.to_bits()))
                    .at(page, Some(i)),
            );
        }
        for d in &p.drawings {
            let kind = match d.content {
                Graphic::Chart(_) => "图表",
                Graphic::SmartArt(_) => "SmartArt",
                Graphic::Equation(_) => "公式",
                _ => continue,
            };
            inv.add(
                Category::Graphics,
                kind,
                Entry::new(format!("{kind} · {:.1} × {:.1} pt", d.size[0], d.size[1]))
                    .at(page, Some(i)),
            );
        }
    }
    if let Some(s) = child(body, "sectPr") {
        section(s, lines.len(), inv);
    }
    stories(&book.package, inv, stop)
}
