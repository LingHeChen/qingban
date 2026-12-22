use super::*;
mod paragraph;
mod rich;
mod table;
use crate::{Align, Picture, Style};
pub use paragraph::List;
use paragraph::paragraph_props;
pub use rich::Run;
pub use table::TableAction;
const PART: &str = "word/document.xml";
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TableCell {
    pub row: usize,
    pub col: usize,
    pub cols: usize,
}
/// One shared layout for an entire Word table. Widths are relative weights.
pub(crate) struct TableFormat {
    pub widths: Vec<f32>,
    pub headers: Vec<usize>,
}
impl TableFormat {
    fn read(tbl: Node) -> Self {
        let mut widths: Vec<_> = child(tbl, "tblGrid")
            .into_iter()
            .flat_map(|g| g.children())
            .filter(|&n| tag(n, "gridCol"))
            .map(|n| number(n, "w").unwrap_or(0.))
            .collect();
        if widths
            .iter()
            .any(|w| !w.is_finite() || *w <= 0. || *w > 1_000_000.)
        {
            widths.clear()
        }
        let headers = tbl
            .children()
            .filter(|&n| tag(n, "tr"))
            .take_while(|&r| {
                child(r, "trPr")
                    .and_then(|pr| child(pr, "tblHeader"))
                    .is_some_and(|flag| !matches!(attr(flag, "val"), Some("0" | "false" | "off")))
            })
            .map(|r| r.range().start)
            .collect();
        Self { widths, headers }
    }
}
#[derive(Clone)]
pub struct Paragraph {
    pub text: String,
    pub style: Style,
    pub runs: Vec<Run>,
    pub indent: f32,
    pub line_spacing: f32,
    pub list: Option<List>,
    list_id: Option<u32>,
    pub cell: Option<TableCell>,
    pub(crate) table_format: Option<Arc<TableFormat>>,
    pub images: Vec<Picture>,
    pub before: f32,
    pub after: f32,
    pub page_break: bool,
    // Character offsets of explicit page breaks, which the editor displays as newlines.
    pub(crate) page_splits: Vec<usize>,
    origin: Option<usize>,
    simple: bool,
}
impl Default for Paragraph {
    fn default() -> Self {
        Self {
            text: String::new(),
            style: Style::default(),
            runs: vec![],
            indent: 0.,
            line_spacing: 1.55,
            list: None,
            list_id: None,
            cell: None,
            table_format: None,
            images: vec![],
            before: 0.,
            after: 7.,
            page_break: false,
            page_splits: Vec::new(),
            origin: None,
            simple: true,
        }
    }
}
#[derive(Clone)]
pub struct Word {
    pkg: Package,
    original: Rc<Vec<Paragraph>>,
    pub lines: Vec<Paragraph>,
    /// Final section, in points. Settings in print preview never rewrite the document.
    pub page_size: Option<[f32; 2]>,
    pub margins: Option<[f32; 4]>,
}
fn paragraph(n: Node) -> bool {
    tag(n, "p")
        && n.tag_name()
            .namespace()
            .is_some_and(|ns| ns.contains("wordprocessingml"))
        && !n
            .ancestors()
            .skip(1)
            .any(|a| tag(a, "p") || tag(a, "del") || tag(a, "txbxContent"))
}
fn pieces<'a>(p: Node<'a, 'a>) -> impl Iterator<Item = Node<'a, 'a>> {
    p.descendants().filter(move |n| {
        n.is_element()
            && n.tag_name().namespace() == p.tag_name().namespace()
            && matches!(n.tag_name().name(), "t" | "br" | "tab" | "cr")
            && n.parent().is_some_and(|r| tag(r, "r"))
            && !n
                .ancestors()
                .take_while(|a| *a != p)
                .any(|a| tag(a, "drawing") || tag(a, "pict") || tag(a, "del"))
    })
}
fn piece<'a>(n: Node<'a, 'a>) -> &'a str {
    match n.tag_name().name() {
        "tab" => "\t",
        "cr" | "br" => "\n",
        _ => n.text().unwrap_or(""),
    }
}
fn read_props(r: Node, st: &mut Style) {
    let flag = |name: &str, old: bool| {
        child(r, name)
            .map(|v| !matches!(attr(v, "val"), Some("false" | "0" | "none" | "off")))
            .unwrap_or(old)
    };
    st.bold = flag("b", st.bold);
    st.italic = flag("i", st.italic);
    st.underline = flag("u", st.underline);
    if let Some(v) = child(r, "sz").and_then(|n| number(n, "val")) {
        st.size = (v / 2.).clamp(5., 180.)
    }
    if let Some(c) = child(r, "color").and_then(|n| attr(n, "val")).and_then(rgb) {
        st.color = c
    }
}
fn get_styles(pkg: &Package) -> HashMap<String, Style> {
    let mut styles = HashMap::new();
    if let Ok(xml) = pkg.xml("word/styles.xml")
        && let Ok(doc) = Document::parse(&xml)
    {
        for s in doc
            .root_element()
            .children()
            .filter(|&c| tag(c, "style") && attr(c, "type") == Some("paragraph"))
        {
            let mut st = Style::default();
            if let Some(props) = child(s, "rPr") {
                read_props(props, &mut st)
            }
            if let Some(id) = attr(s, "styleId") {
                styles.insert(id.into(), st);
            }
        }
    }
    styles
}
impl Word {
    pub fn read(pkg: Package) -> Result<Self> {
        let xml = pkg.xml(PART)?;
        let doc = Document::parse(&xml)?;
        let body = child(doc.root_element(), "body").context("找不到文档正文")?;
        let rels = pkg.rels(PART).unwrap_or_default();
        let styles = get_styles(&pkg);
        let numbering = paragraph::read_lists(&pkg);
        let section = child(body, "sectPr");
        let page_size = section.and_then(|s| child(s, "pgSz")).and_then(|p| {
            let (mut w, mut h) = (number(p, "w")? / 20., number(p, "h")? / 20.);
            if attr(p, "orient") == Some("landscape") && w < h {
                std::mem::swap(&mut w, &mut h);
            }
            ((144.0..=2880.0).contains(&w) && (144.0..=2880.0).contains(&h)).then_some([w, h])
        });
        let margins = section.and_then(|s| child(s, "pgMar")).and_then(|n| {
            let edges = [
                number(n, "top")?,
                number(n, "right")?,
                number(n, "bottom")?,
                number(n, "left")?,
            ];
            edges
                .iter()
                .all(|x| x.is_finite())
                .then(|| edges.map(|v| v.abs() / 20.))
        });
        let mut lines = Vec::new();
        let mut pictures: HashMap<String, Picture> = HashMap::new();
        let mut tables = HashMap::new();
        for (i, p) in body.descendants().filter(|&n| paragraph(n)).enumerate() {
            let mut line = Paragraph {
                origin: Some(i),
                text: pieces(p).map(piece).collect(),
                simple: p.parent() == Some(body)
                    && !p.descendants().any(|n| {
                        n.is_element()
                            && matches!(
                                n.tag_name().name(),
                                "drawing"
                                    | "pict"
                                    | "object"
                                    | "fldChar"
                                    | "sectPr"
                                    | "bookmarkStart"
                                    | "hyperlink"
                                    | "ins"
                                    | "del"
                                    | "sdt"
                                    | "oMath"
                            )
                    }),
                ..Default::default()
            };
            if let Some(pr) = child(p, "pPr") {
                if let Some(style) = child(pr, "pStyle")
                    .and_then(|n| attr(n, "val"))
                    .and_then(|id| styles.get(id))
                {
                    line.style = *style
                }
                line.style.align = match child(pr, "jc").and_then(|n| attr(n, "val")) {
                    Some("center") => Align::Center,
                    Some("right" | "end") => Align::Right,
                    _ => Align::Left,
                };
                if let Some(sp) = child(pr, "spacing") {
                    line.before = (number(sp, "before").unwrap_or(0.) / 20.).clamp(0., 100.);
                    line.after = (number(sp, "after").unwrap_or(140.) / 20.).clamp(0., 100.);
                }
                line.read_paragraph_props(pr, &numbering);
                line.page_break = child(pr, "pageBreakBefore")
                    .is_some_and(|n| !matches!(attr(n, "val"), Some("0" | "false" | "off")));
            }
            let base_style = line.style;
            if let Some(props) = pieces(p)
                .next()
                .and_then(|t| t.parent())
                .and_then(|r| child(r, "rPr"))
                .or_else(|| child(p, "pPr").and_then(|pr| child(pr, "rPr")))
            {
                read_props(props, &mut line.style)
            }
            line.load_runs(p, base_style);
            if let Some(tc) = p.ancestors().find(|&n| tag(n, "tc"))
                && let Some(row) = tc.parent()
            {
                let col = tc.prev_siblings().skip(1).filter(|&v| tag(v, "tc")).count();
                if let Some(table) = row.parent().filter(|&n| tag(n, "tbl")) {
                    line.table_format = Some(
                        tables
                            .entry(table.range().start)
                            .or_insert_with(|| Arc::new(TableFormat::read(table)))
                            .clone(),
                    );
                }
                line.cell = Some(TableCell {
                    row: row.range().start,
                    col,
                    cols: row.children().filter(|&v| tag(v, "tc")).count().max(1),
                });
            }
            for b in p.descendants().filter(|&n| tag(n, "blip")) {
                if let Some(path) = attr(b, "embed").and_then(|id| rels.get(id)) {
                    if !pictures.contains_key(path)
                        && let Ok(pic) = pkg.get(path).and_then(Picture::from_bytes)
                    {
                        pictures.insert(path.clone(), pic);
                    }
                    if let Some(mut pic) = pictures.get(path).cloned() {
                        if let Some(ext) = b
                            .ancestors()
                            .find(|&n| tag(n, "inline") || tag(n, "anchor"))
                            .and_then(|n| child(n, "extent"))
                        {
                            pic.width =
                                (number(ext, "cx").unwrap_or(1270000.) / 12700.).clamp(1., 4096.);
                            pic.height =
                                (number(ext, "cy").unwrap_or(1270000.) / 12700.).clamp(1., 4096.);
                        }
                        line.images.push(pic)
                    }
                }
            }
            lines.push(line);
        }
        let original = Rc::new(lines.clone());
        if lines.is_empty() {
            lines.push(Paragraph::default())
        }
        Ok(Self {
            pkg,
            original,
            lines,
            page_size,
            margins,
        })
    }
    pub fn can_split(&self, i: usize) -> bool {
        self.lines
            .get(i)
            .is_some_and(|p| p.simple && p.images.is_empty())
    }
    pub fn split(&mut self, i: usize, character: usize) -> bool {
        if !self.can_split(i) {
            return false;
        }
        let next = self.lines[i].split_text(character);
        self.lines.insert(i + 1, next);
        true
    }
    /// Replace the current selection with plain text, keeping paragraph
    /// boundaries and placing the caret before the old suffix.
    pub fn paste_paragraphs(
        &mut self,
        i: usize,
        range: Range<usize>,
        text: &str,
    ) -> Option<(usize, usize)> {
        if !self.can_split(i) || range.end < range.start {
            return None;
        }
        let p = &mut self.lines[i];
        let suffix = p.split_text(range.end);
        p.split_text(range.start);
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let mut lines = text.split('\n');
        let st = p.style_at(range.start.saturating_sub(1));
        let template = Paragraph {
            style: st,
            list: p.list,
            indent: p.indent,
            line_spacing: p.line_spacing,
            before: p.before,
            after: p.after,
            ..Default::default()
        };
        p.append_text(&Paragraph {
            text: lines.next().unwrap_or_default().into(),
            ..template.clone()
        });
        let extra: Vec<_> = lines
            .map(|s| Paragraph {
                text: s.into(),
                ..template.clone()
            })
            .collect();
        let last = i + extra.len();
        self.lines.splice(i + 1..i + 1, extra);
        let caret = self.lines[last].text.chars().count();
        self.lines[last].append_text(&suffix);
        Some((last, caret))
    }
    pub fn join(&mut self, i: usize) -> Option<usize> {
        if i == 0 || !self.can_split(i) || !self.can_split(i - 1) {
            return None;
        }
        let other = self.lines.remove(i);
        let pos = self.lines[i - 1].text.chars().count();
        self.lines[i - 1].append_text(&other);
        Some(pos)
    }
    pub fn insert_image(&mut self, i: usize, mut pic: Picture) -> Result<()> {
        ensure!(
            self.lines.get(i).is_some_and(|p| p.simple),
            "请选择正文段落插入图片"
        );
        let scale = (440. / pic.width).min(520. / pic.height).min(1.);
        pic.width *= scale;
        pic.height *= scale;
        self.lines.insert(
            i + 1,
            Paragraph {
                images: vec![pic],
                ..Default::default()
            },
        );
        self.lines.insert(i + 2, Paragraph::default());
        Ok(())
    }
    pub fn bytes(&self) -> Result<Vec<u8>> {
        let xml = self.pkg.xml(PART)?;
        let doc = Document::parse(&xml)?;
        let body = child(doc.root_element(), "body").context("缺少正文")?;
        let nodes: Vec<_> = body.descendants().filter(|&n| paragraph(n)).collect();
        let mut edits = vec![];
        let mut used = vec![false; nodes.len()];
        let mut insert = child(body, "sectPr")
            .map(|n| n.range().start)
            .unwrap_or_else(|| {
                body.range().end - raw(body).len() + raw(body).rfind("</").unwrap_or(0)
            });
        let mut changes = Changes::new();
        let mut rels = self.pkg.xml(&rel_path(PART)).unwrap_or_else(|_| new_rels());
        let mut types = self.pkg.xml(TYPES)?;
        let mut image_count = 0;
        let list_ids = paragraph::prepare_lists(self, &mut changes, &mut rels, &mut types)?;
        let list_changes = !changes.is_empty();
        for (k, line) in self.lines.iter().enumerate() {
            if let Some(idx) = line.origin {
                let p = nodes[idx];
                used[idx] = true;
                insert = p.range().end;
                let orig = &self.original[idx];
                if line.text != orig.text
                    || line.style != orig.style
                    || line.runs != orig.runs
                    || line.page_splits != orig.page_splits
                    || line.paragraph_changed(orig)
                {
                    edits.push((p.range(), edited_paragraph(p, orig, line, list_ids[k])?));
                }
            } else {
                let mut imgs = String::new();
                for pic in &line.images {
                    let mut id = 1000 + k + image_count;
                    while rels.contains(&format!("rIdQb{id}"))
                        || xml.contains(&format!("id=\"{id}\""))
                    {
                        id += 1;
                    }
                    let ext = pic.extension();
                    let file = format!("media/qb{id}.{ext}");
                    add_rel(&mut rels, &format!("rIdQb{id}"), "image", &file)?;
                    add_type(&mut types, &format!("word/{file}"), &format!("image/{ext}"))?;
                    changes.insert(format!("word/{file}"), pic.bytes.to_vec());
                    imgs.push_str(&drawing(pic, id));
                    image_count += 1;
                }
                let pr = paragraph_props(None, None, line, list_ids[k]);
                let r = line.render_new();
                let new = format!(r#"<w:p xmlns:w="{W}">{pr}{imgs}{r}</w:p>"#);
                edits.push((insert..insert, new))
            }
        }
        for (i, p) in nodes.iter().enumerate() {
            if !used[i] {
                edits.push((p.range(), String::new()))
            }
        }
        if !edits.is_empty() {
            changes.insert(PART.into(), patch(&xml, edits)?.into_bytes());
        }
        if image_count > 0 || list_changes {
            changes.insert(rel_path(PART), rels.into_bytes());
            changes.insert(TYPES.into(), types.into_bytes());
        }
        self.pkg.save(changes)
    }
}
fn run_props(old: Option<Node>, s: Style) -> String {
    let mut keep = String::new();
    if let Some(pr) = old {
        for c in pr.children().filter(Node::is_element) {
            if !matches!(
                c.tag_name().name(),
                "b" | "bCs" | "i" | "iCs" | "sz" | "szCs" | "u" | "color"
            ) {
                keep.push_str(raw(c))
            }
        }
    }
    format!(
        r#"<w:rPr>{keep}<w:b w:val="{}"/><w:i w:val="{}"/><w:color w:val="{:06X}"/><w:sz w:val="{}"/><w:u w:val="{}"/></w:rPr>"#,
        s.bold as u8,
        s.italic as u8,
        s.color,
        (s.size * 2.).round() as i32,
        if s.underline { "single" } else { "none" }
    )
}
fn text_nodes(text: &str) -> String {
    text.split('\n')
        .map(|line| {
            line.split('\t')
                .map(|part| format!(r#"<w:t xml:space="preserve">{}</w:t>"#, esc(part)))
                .collect::<Vec<_>>()
                .join("<w:tab/>")
        })
        .collect::<Vec<_>>()
        .join("<w:br/>")
}
impl Paragraph {
    fn render_text(&self, text: &str, mut start: usize) -> String {
        if self.page_splits.is_empty() {
            return text_nodes(text);
        }
        let mut xml = String::new();
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                xml.push_str(if self.page_splits.binary_search(&start).is_ok() {
                    r#"<w:br w:type="page"/>"#
                } else {
                    "<w:br/>"
                });
                start += 1;
            }
            xml.push_str(&text_nodes(line));
            start += line.chars().count();
        }
        xml
    }
}
fn run(s: Style, nodes: &str) -> String {
    format!("<w:r>{}{nodes}</w:r>", run_props(None, s))
}
fn edited_paragraph(
    p: Node,
    orig: &Paragraph,
    line: &Paragraph,
    list_id: Option<u32>,
) -> Result<String> {
    let mut edits = vec![];
    let mut extra = String::new();
    let base = p.range().start;
    let mut edit = |range: Range<usize>, value: String| {
        edits.push((range.start - base..range.end - base, value))
    };
    if line.paragraph_changed(orig) {
        let pr = child(p, "pPr");
        let new = paragraph_props(pr, Some(orig), line, list_id);
        if let Some(old) = pr {
            edit(old.range(), new)
        } else {
            extra.push_str(&new)
        }
    }
    let nodes: Vec<_> = pieces(p).collect();
    if nodes.is_empty() {
        // An empty paragraph can still hold bookmarks or section properties.
        for child_node in p.children().filter(Node::is_element) {
            if tag(child_node, "pPr") && line.paragraph_changed(orig) {
                extra.push_str(&paragraph_props(
                    Some(child_node),
                    Some(orig),
                    line,
                    list_id,
                ))
            } else {
                extra.push_str(raw(child_node))
            }
        }
        extra.push_str(&line.render_new());
        return Ok(wrap(p, &extra));
    }
    if line.runs != orig.runs
        || line.page_splits != orig.page_splits
        || (!line.page_splits.is_empty() && line.text != orig.text)
    {
        for (range, value) in rich::patch_runs(p, orig, line)? {
            edit(range, value);
        }
        if !extra.is_empty() {
            let at = raw(p).find('>').unwrap() + 1;
            edits.push((at..at, extra));
        }
        return patch(raw(p), edits);
    }
    let mut target = orig.style;
    target.align = line.style.align;
    if target != line.style {
        let mut last = None;
        for r in nodes.iter().filter_map(|n| n.parent()) {
            if last == Some(r) {
                continue;
            }
            last = Some(r);
            let pr = child(r, "rPr");
            // Changing one paragraph property should not flatten the other
            // run-level emphasis in mixed text.
            let mut style = orig.style;
            if let Some(old) = pr {
                read_props(old, &mut style)
            }
            if line.style.bold != orig.style.bold {
                style.bold = line.style.bold
            }
            if line.style.italic != orig.style.italic {
                style.italic = line.style.italic
            }
            if line.style.underline != orig.style.underline {
                style.underline = line.style.underline
            }
            if line.style.color != orig.style.color {
                style.color = line.style.color
            }
            if line.style.size != orig.style.size {
                style.size = line.style.size
            }
            let new = run_props(pr, style);
            if let Some(old) = pr {
                edit(old.range(), new)
            } else {
                let start = r.range().start + raw(r).find('>').unwrap() + 1;
                edit(start..start, new)
            }
        }
    }
    if orig.text != line.text {
        // Keep common prefix and suffix in their original runs (including links).
        let a: Vec<_> = orig.text.chars().collect();
        let b: Vec<_> = line.text.chars().collect();
        let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
        let tail = a[head..]
            .iter()
            .rev()
            .zip(b[head..].iter().rev())
            .take_while(|(x, y)| x == y)
            .count();
        let mut at = 0;
        let mut inserted = false;
        for n in nodes {
            let old = piece(n);
            let end = at + old.chars().count();
            let mut s = String::new();
            if at < head {
                s.extend(&a[at..end.min(head)]);
            }
            if !inserted && end >= head {
                s.extend(&b[head..b.len() - tail]);
                inserted = true
            }
            if end > a.len() - tail {
                s.extend(&a[at.max(a.len() - tail)..end])
            }
            if s != old {
                edit(
                    n.range(),
                    if s.is_empty() {
                        String::new()
                    } else {
                        text_nodes(&s)
                    },
                )
            }
            at = end;
        }
    }
    if !extra.is_empty() {
        let at = raw(p).find('>').unwrap() + 1;
        edits.push((at..at, extra));
    }
    patch(raw(p), edits)
}
pub(super) fn drawing(pic: &Picture, id: usize) -> String {
    let x = (pic.width * 12700.) as i64;
    let y = (pic.height * 12700.) as i64;
    format!(
        r#"<w:r><w:drawing xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture" xmlns:r="{REL}"><wp:inline><wp:extent cx="{x}" cy="{y}"/><wp:docPr id="{id}" name="Picture {id}"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="0" name="Picture"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rIdQb{id}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{x}" cy="{y}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
    )
}
