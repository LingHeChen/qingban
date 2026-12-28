use super::*;
mod effects;
mod float;
pub use float::{Exclusions, Floating, PlacedImage};
mod fonts;
pub use fonts::editor_fonts;
pub(crate) use fonts::{known as known_font, portable as portable_font};
mod graphics;
mod picture;
pub use graphics::{Drawing, Graphic};
pub use picture::PictureEdit;
mod layout;
pub mod mail_merge;
mod math;
mod notes;
mod numbering;
pub use notes::{Note, NoteArea};
mod pages;
pub use numbering::ListState;
mod paragraph;
mod styles;
use layout::TableFormat;
pub use layout::{Column, Pagination, ParagraphMeasure, Rule, TableRow};
pub use pages::{PageBand, PageContent, PageItem, PageLayout, PageSetup, Section};
pub use styles::TabStop;
use styles::{ParagraphStyle, Styles, TextMetrics, enabled};
mod review;
pub use review::{
    Bookmark, Comment, Hyperlink, Mark, MarkKind, Review, ReviewChange, Revision, RevisionKind,
};
mod rich;
mod selection;
pub use selection::{TextSpan, WordFragment};
mod cells;
mod table;
mod toc;
use crate::{Align, FontEffects, Picture, Style};
pub use cells::{CellFormat, CellRange, CellSize, ChooseCells};
use paragraph::paragraph_props;
pub use paragraph::{LineSpacing, List};
pub use rich::Run;
pub use table::TableAction;
pub use toc::TocStatus;
/// Approximate inter-word compression for justified lines. The same limit
/// is used in both layout paths. See the desktop Word reference probes at
/// https://christophervr.github.io/ooxml/docx/verification
pub const MAX_SPACE_SHRINK: f32 = 0.145;

const PART: &str = "word/document.xml";
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TableCell {
    pub row: usize,
    pub col: usize,
    pub cols: usize,
}
#[derive(Clone)]
pub struct Paragraph {
    pub text: String,
    pub style: Style,
    pub runs: Vec<Run>,
    pub indent: f32,
    pub line_spacing: f32,
    pub list: Option<List>,
    pub tabs: Vec<TabStop>,
    numbering: Option<numbering::Reference>,
    pub cell: Option<TableCell>,
    metrics: TextMetrics,
    section_end: Option<Arc<Section>>,
    pub(crate) table_format: Option<Arc<TableFormat>>,
    pub images: Vec<Picture>,
    pub drawings: Vec<Drawing>,
    marks: Option<Arc<[Mark]>>,
    pending: Option<Arc<review::tracking::Pending>>,
    trackable: bool,
    pub floating: Vec<Floating>,
    pub before: f32,
    pub after: f32,
    pub page_break: bool,
    // OOXML uses levels 0–8 and 9 explicitly overrides an inherited heading.
    outline: Option<u8>,
    // Character offsets of explicit page breaks, which the editor displays as newlines.
    pub(crate) page_splits: Vec<usize>,
    origin: Option<usize>,
    simple: bool,
    toc: bool,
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
            tabs: vec![],
            numbering: None,
            cell: None,
            metrics: TextMetrics::default(),
            section_end: None,
            table_format: None,
            images: vec![],
            drawings: vec![],
            marks: None,
            pending: None,
            trackable: true,
            floating: vec![],
            before: 0.,
            after: 7.,
            page_break: false,
            outline: None,
            page_splits: Vec::new(),
            origin: None,
            simple: true,
            toc: false,
        }
    }
}
#[derive(Clone)]
pub struct Word {
    toc: TocStatus,
    pkg: Package,
    original: Arc<Vec<Paragraph>>,
    pub lines: Vec<Paragraph>,
    /// Initial page setup, in points. Settings in print preview never rewrite the document.
    pub page_size: Option<[f32; 2]>,
    pub margins: Option<[f32; 4]>,
    pub final_section: Arc<Section>,
}
fn word_paragraph(n: Node) -> bool {
    tag(n, "p")
        && n.tag_name()
            .namespace()
            .is_some_and(|ns| ns.contains("wordprocessingml"))
}
fn blocks_paragraphs(n: Node) -> bool {
    tag(n, "p") || tag(n, "del") || tag(n, "txbxContent")
}
fn paragraph(n: Node) -> bool {
    word_paragraph(n) && !n.ancestors().skip(1).any(blocks_paragraphs)
}
/// Body descendants arrive in document order. Skip the rest of a
/// paragraph, deletion or text box by its byte range, rather than walking
/// back to the root for every cell in deeply nested Word tables.
pub(crate) fn body_paragraphs<'a>(body: Node<'a, 'a>) -> impl Iterator<Item = Node<'a, 'a>> {
    let mut skip_until = 0;
    body.descendants().filter(move |&node| {
        if !node.is_element() || node.range().start < skip_until || !blocks_paragraphs(node) {
            return false;
        }
        skip_until = node.range().end;
        word_paragraph(node)
    })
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
// Word stores formatting for an empty cell on the paragraph mark, or
// on a placeholder run. In a nonempty paragraph the mark isn't a text run.
fn typing_props<'a>(p: Node<'a, 'a>) -> Option<Node<'a, 'a>> {
    let mut fallback = child(p, "pPr").and_then(|pr| child(pr, "rPr"));
    for r in p.children().filter(|&n| tag(n, "r")) {
        let Some(pr) = child(r, "rPr") else { continue };
        if r.children()
            .filter(Node::is_element)
            .all(|c| tag(c, "rPr") || tag(c, "t") && piece(c).is_empty())
        {
            // The writer emits an explicit empty text run for a formatted
            // blank paragraph. Its direct style overrides the paragraph mark.
            if child(r, "t").is_some() {
                return Some(pr);
            }
            fallback.get_or_insert(pr);
        }
    }
    fallback
}
fn read_props(r: Node, st: &mut Style) {
    let flag = |name: &str, old: bool| {
        child(r, name)
            .map(|v| !matches!(attr(v, "val"), Some("false" | "0" | "none" | "off")))
            .unwrap_or(old)
    };
    if let Some(fonts) = child(r, "rFonts") {
        st.font = fonts::family(fonts).or(st.font);
    }
    st.bold = flag("b", st.bold);
    st.italic = flag("i", st.italic);
    st.underline = flag("u", st.underline);
    let mut overlay = effects::Overrides::default();
    overlay.read(r);
    overlay.apply(&mut st.effects);
    if let Some(v) = child(r, "sz").and_then(|n| number(n, "val")) {
        st.size = (v / 2.).clamp(5., 180.)
    }
    if let Some(c) = child(r, "color").and_then(|n| attr(n, "val")).and_then(rgb) {
        st.color = c
    }
}
impl Word {
    /// The editor owns the current paragraph order. For document parts not
    /// directly editable (e.g. outlines and links) keep their source association.
    pub(crate) fn comparison_source(&self) -> (Package, Vec<Option<usize>>) {
        (
            self.pkg.clone(),
            self.lines.iter().map(|p| p.origin).collect(),
        )
    }

    pub fn read(pkg: Package) -> Result<Self> {
        let xml = pkg.xml(PART)?;
        let doc = Document::parse(&xml)?;
        let body = child(doc.root_element(), "body").context("找不到文档正文")?;
        let rels = pkg.rels(PART).unwrap_or_default();
        let styles = Styles::read(&pkg);
        let numbering = numbering::read(&pkg);
        let mut lines = Vec::new();
        let mut pictures: HashMap<String, Picture> = HashMap::new();
        let mut previous: Option<Arc<Section>> = None;
        let mut section_start = 0;
        let apply_grid = |lines: &mut [Paragraph], section: &Section| {
            for p in lines {
                if p.cell.is_none() || styles.table_grid {
                    p.metrics.grid = section.grid;
                }
            }
        };
        let mut tables = HashMap::new();
        let mut graphics = graphics::Graphics::new(styles.small_fractions);
        if xml.contains("noteReference") {
            graphics.notes = notes::Notes::read(&pkg, &styles);
        }
        let has_review = xml.contains("hyperlink")
            || xml.contains("commentRangeStart")
            || xml.contains("commentReference")
            || [
                ":ins", ":del", "<ins", "<del", "moveFrom", "moveTo", "PrChange",
            ]
            .iter()
            .any(|s| xml.contains(s));
        let (toc, blocks) = if xml.contains("instrText")
            || xml.contains("docPartGallery")
            || xml.contains("fldSimple")
            || xml.contains("QingbanTOC1:")
        {
            toc::locate(body)
        } else {
            (TocStatus::Absent, vec![])
        };
        let mut blocks = blocks.into_iter().peekable();
        for (i, p) in body_paragraphs(body).enumerate() {
            let start = p.range().start;
            while blocks.peek().is_some_and(|b| b.end <= start) {
                blocks.next();
            }
            let in_toc = blocks.peek().is_some_and(|b| b.contains(&start));
            let mut line = Paragraph {
                toc: in_toc,
                origin: Some(i),
                text: pieces(p).map(piece).collect(),
                simple: !in_toc
                    && (p.parent() == Some(body) || p.parent().is_some_and(|n| tag(n, "tc")))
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
                                    | "bookmarkEnd"
                                    | "commentRangeStart"
                                    | "commentRangeEnd"
                                    | "commentReference"
                                    | "footnoteReference"
                                    | "endnoteReference"
                                    | "fldSimple"
                                    | "instrText"
                                    | "moveFrom"
                                    | "moveTo"
                                    | "hyperlink"
                                    | "pPrChange"
                                    | "rPrChange"
                                    | "ins"
                                    | "del"
                                    | "sdt"
                                    | "oMath"
                            )
                    }),
                ..Default::default()
            };
            if let Some(tc) = p.ancestors().find(|&n| tag(n, "tc"))
                && let Some(tbl) = tc
                    .parent()
                    .and_then(|r| r.parent())
                    .filter(|&n| tag(n, "tbl"))
            {
                let format = tables
                    .entry(tbl.range().start)
                    .or_insert_with(|| Arc::new(TableFormat::read(tbl, &styles, i)));
                line.cell = format.cell(tc);
                line.table_format = Some(format.clone());
            }
            let props = styles.paragraph(p);
            line.style = props.run;
            line.metrics = props.metrics;
            line.before = props.before.unwrap_or(0.);
            line.after = props.after.unwrap_or(0.);
            line.indent = props.left.unwrap_or(0.);
            line.line_spacing = props.spacing.unwrap_or(1.);
            line.page_break = props.page_break;
            line.outline = props.outline;
            line.resolve_list(p, &props, &numbering);
            // An unresolved numbering definition can still supply its own
            // indents when the document is reopened in Word.
            line.metrics.complex_indents |=
                line.list.is_none() && props.list_id.is_some_and(|id| id != 0);
            line.tabs = props.tabs;
            line.metrics.split_break = styles.split_break;
            line.metrics.tab_interval = styles.tab_interval;
            let base_style = line.style;
            line.load_runs(p, base_style, props.fonts, &styles);
            line.trackable = line.simple && line.cell.is_none() && review::tracking::allows(p);
            if line.text.is_empty() {
                let mut fonts = props.fonts;
                if let Some(pr) = typing_props(p) {
                    styles.run(pr, &mut line.style, &mut fonts);
                }
                line.style.font = fonts.at('中', line.style.font);
            }
            if has_review {
                line.read_marks(p);
            }
            graphics.read(p, &pkg, &rels, &mut line, &mut pictures);
            lines.push(line);
            if p.parent() == Some(body)
                && let Some(s) = child(p, "pPr").and_then(|pr| child(pr, "sectPr"))
            {
                let section = Arc::new(Section::read(
                    &pkg,
                    Some(s),
                    &styles,
                    &rels,
                    &mut pictures,
                    previous.as_deref(),
                ));
                apply_grid(&mut lines[section_start..], &section);
                lines[i].section_end = Some(section.clone());
                section_start = i + 1;
                previous = Some(section);
            }
        }
        let final_section = Arc::new(Section::read(
            &pkg,
            child(body, "sectPr"),
            &styles,
            &rels,
            &mut pictures,
            previous.as_deref(),
        ));
        apply_grid(&mut lines[section_start..], &final_section);
        let first = lines
            .iter()
            .find_map(|p| p.section_end.as_ref())
            .unwrap_or(&final_section);
        let (page_size, margins) = (first.page_size, first.margins);
        let original = Arc::new(lines.clone());
        if lines.is_empty() {
            lines.push(Paragraph::default())
        }
        Ok(Self {
            toc,
            pkg,
            original,
            lines,
            page_size,
            margins,
            final_section,
        })
    }
    pub fn can_split(&self, i: usize) -> bool {
        self.lines
            .get(i)
            .is_some_and(|p| p.can_paste_format() && p.cell.is_none() && p.table_format.is_none())
    }
    fn ordinary_paragraph(&self, i: usize) -> bool {
        self.can_split(i) && {
            let p = &self.lines[i];
            p.list.is_none() && p.pending.is_none() && p.marks.is_none() && !p.toc
        }
    }
    pub fn can_adjust_indents(&self, i: usize) -> bool {
        self.ordinary_paragraph(i) && !self.lines[i].metrics.complex_indents
    }
    pub fn can_adjust_heading(&self, i: usize) -> bool {
        self.ordinary_paragraph(i) && self.lines[i].heading_level().is_some()
    }
    pub fn split(&mut self, i: usize, character: usize) -> bool {
        if !self.can_split(i) {
            return false;
        }
        if character == 0 && !self.lines[i].text.is_empty() {
            // Keep the original XML (including named styles and run metadata)
            // on the surviving text, not on the new blank paragraph.
            self.lines.insert(i, self.lines[i].continuation());
        } else {
            let next = self.lines[i].split_text(character);
            self.lines.insert(i + 1, next);
        }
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
        if range.end < range.start {
            return None;
        }
        TextSpan::new((i, range.start), (i, range.end)).replace_text(self, text)
    }
    pub fn join(&mut self, i: usize) -> Option<usize> {
        if i == 0 || !self.can_split(i) || !self.can_split(i - 1) {
            return None;
        }
        if self.lines[i - 1].text.is_empty() && !self.lines[i].text.is_empty() {
            self.lines.remove(i - 1);
            return Some(0);
        }
        let other = self.lines.remove(i);
        let pos = self.lines[i - 1].text.chars().count();
        self.lines[i - 1].append_text(&other);
        Some(pos)
    }
    pub fn insert_image(&mut self, i: usize, mut pic: Picture) -> Result<()> {
        ensure!(self.can_split(i), "请选择正文段落插入图片");
        let scale = (440. / pic.width).min(520. / pic.height).min(1.);
        pic.width *= scale;
        pic.height *= scale;
        self.lines.insert(
            i + 1,
            Paragraph {
                images: vec![pic.clone()],
                drawings: vec![Drawing {
                    at: 0,
                    size: [pic.width, pic.height],
                    content: Graphic::Image(pic),
                    align: Align::Left,
                }],
                ..Default::default()
            },
        );
        self.lines.insert(i + 2, Paragraph::default());
        Ok(())
    }
    /// Transactions on structural XML must survive a complete reparse before
    /// they can replace the user's current (possibly unsaved) document.
    fn checked_body(&self, pkg: &Package, changes: Changes) -> Result<Self> {
        let rebuilt = Self::read(Package::new(pkg.save(changes)?)?)?;
        ensure!(
            self.same_body(&rebuilt, false),
            "修改会改变正文内容，已保留原文档"
        );
        Ok(rebuilt)
    }
    fn same_body(&self, other: &Word, skip_toc: bool) -> bool {
        let visible = |p: &&Paragraph| !skip_toc || !p.toc;
        let mut expected = self.lines.iter().filter(visible);
        other.lines.iter().filter(visible).all(|a| {
            expected.next().is_some_and(|b| {
                a.text==b.text
                // Row IDs are source byte offsets and can shift after any
                // change before the table.
                && a.cell.map(|c|(c.col,c.cols)) == b.cell.map(|c|(c.col,c.cols))
                && a.images.len()==b.images.len()
            })
        }) && expected.next().is_none()
    }
    pub fn bytes(&self) -> Result<Vec<u8>> {
        self.pkg.save(self.native_changes()?)
    }
    fn current_package(&self) -> Result<Package> {
        let changes = self.native_changes()?;
        if changes.is_empty() {
            return Ok(self.pkg.clone());
        }
        Package::new(self.pkg.save(changes)?)
    }
    fn native_changes(&self) -> Result<Changes> {
        let xml = self.pkg.xml(PART)?;
        let doc = Document::parse(&xml)?;
        let body = child(doc.root_element(), "body").context("缺少正文")?;
        let nodes: Vec<_> = body_paragraphs(body).collect();
        let mut edits = vec![];
        let mut used = vec![false; nodes.len()];
        let mut insert = None;
        let tail = child(body, "sectPr")
            .map(|n| n.range().start)
            .unwrap_or_else(|| {
                body.range().end - raw(body).len() + raw(body).rfind("</").unwrap_or(0)
            });
        let mut changes = Changes::new();
        let mut rels = self.pkg.xml(&rel_path(PART)).unwrap_or_else(|_| new_rels());
        let mut types = self.pkg.xml(TYPES)?;
        let mut image_count = 0;
        let mut next_id = doc
            .descendants()
            .filter(|n| tag(*n, "docPr"))
            .filter_map(|n| attr(n, "id")?.parse::<u64>().ok())
            .filter(|&v| v <= u32::MAX as u64)
            .max()
            .unwrap_or(1000);
        let frames = drawingml::owners(
            &self.pkg,
            self.lines
                .iter()
                .flat_map(|p| p.drawings.iter().filter_map(Drawing::object)),
        );
        let mut graphic_change = false;
        let list_ids = paragraph::prepare_lists(self, &mut changes, &mut rels, &mut types)?;
        let list_changes = !changes.is_empty();
        let mut revisions = false;
        for (k, line) in self.lines.iter().enumerate() {
            revisions |= line.pending.is_some();
            // Serialize any ordinary edits that predate recording first.
            let line = line.before_tracking();
            if let Some(idx) = line.origin {
                let p = nodes[idx];
                used[idx] = true;
                insert = (p.parent() == Some(body)).then_some(p.range().end);
                let orig = &self.original[idx];
                let mut current = if line.text != orig.text
                    || line.style != orig.style
                    || line.runs != orig.runs
                    || line.page_splits != orig.page_splits
                    || line.paragraph_changed(orig)
                {
                    Some(edited_paragraph(p, orig, line, list_ids[k])?)
                } else {
                    None
                };
                if line
                    .drawings
                    .iter()
                    .filter_map(Drawing::object)
                    .any(DrawingObject::changed)
                    || line.drawings.iter().filter_map(Drawing::object).count()
                        != orig.drawings.iter().filter_map(Drawing::object).count()
                {
                    let mut store = drawingml::Store {
                        owner: PART,
                        pkg: &self.pkg,
                        refs: &mut rels,
                        types: &mut types,
                        changes: &mut changes,
                        owners: &frames,
                    };
                    graphics::update_content(
                        p,
                        orig,
                        line,
                        current.get_or_insert_with(|| raw(p).into()),
                        &mut store,
                    )?;
                    graphic_change = true;
                }
                if let Some(value) = current
                    && value != raw(p)
                {
                    edits.push((p.range(), value));
                }
            } else {
                let mut imgs = graphics::new_content(
                    line,
                    &mut next_id,
                    &mut drawingml::Store {
                        owner: PART,
                        pkg: &self.pkg,
                        refs: &mut rels,
                        types: &mut types,
                        changes: &mut changes,
                        owners: &frames,
                    },
                )?;
                graphic_change |= !imgs.is_empty();
                for pic in &line.images {
                    let ext = pic.extension();
                    let (id, file) = loop {
                        next_id += 1;
                        ensure!(next_id <= u32::MAX as u64, "文档图形编号已用尽");
                        let file = format!("media/qb{next_id}.{ext}");
                        let path = format!("word/{file}");
                        if !rels.contains(&format!("rIdQb{next_id}"))
                            && !types.contains(&path)
                            && !self.pkg.part_names().any(|p| p == path)
                            && !changes.contains_key(&path)
                        {
                            break (next_id as usize, file);
                        }
                    };
                    add_rel(&mut rels, &format!("rIdQb{id}"), "image", &file)?;
                    add_type(&mut types, &format!("word/{file}"), &format!("image/{ext}"))?;
                    changes.insert(format!("word/{file}"), pic.bytes.to_vec());
                    imgs.push_str(&drawing(pic, id));
                    image_count += 1;
                }
                let pr = paragraph_props(None, None, line, list_ids[k]);
                let r = line.render_new(None);
                let new = format!(r#"<w:p xmlns:w="{W}">{pr}{imgs}{r}</w:p>"#);
                // Before the first paragraph or immediately after a table,
                // there is no preceding body paragraph to append to. Anchor
                // this run of insertions before the next top-level block.
                let at = *insert.get_or_insert_with(|| {
                    self.lines[k + 1..]
                        .iter()
                        .find_map(|p| p.origin)
                        .and_then(|i| nodes[i].ancestors().find(|n| n.parent() == Some(body)))
                        .map_or(tail, |n| n.range().start)
                });
                edits.push((at..at, new))
            }
        }
        for (i, p) in nodes.iter().enumerate() {
            if !used[i] {
                edits.push((p.range(), String::new()))
            }
        }
        if revisions || !edits.is_empty() {
            let mut body = patch(&xml, edits)?;
            if revisions {
                body = review::tracking::write(&body, &self.lines)?;
            }
            changes.insert(PART.into(), body.into_bytes());
        }
        if image_count > 0 || list_changes || graphic_change {
            changes.insert(rel_path(PART), rels.into_bytes());
            changes.insert(TYPES.into(), types.into_bytes());
        }
        Ok(changes)
    }
}
fn run_props(old: Option<Node>, s: Style, change_font: bool, base_effects: FontEffects) -> String {
    let mut keep = String::new();
    let mut after_style = 0;
    if let Some(pr) = old {
        for c in pr.children().filter(Node::is_element) {
            if (change_font && tag(c, "rFonts")) || effects::replaced(c, base_effects, s.effects) {
                continue;
            }
            if !matches!(
                c.tag_name().name(),
                "b" | "bCs" | "i" | "iCs" | "sz" | "szCs" | "u" | "color"
            ) {
                keep.push_str(raw(c));
                if tag(c, "rStyle") {
                    after_style = keep.len();
                }
            }
        }
    }
    if change_font && let Some(face) = s.font {
        keep.insert_str(after_style, &fonts::xml(face));
    }
    let (strike, highlight, script) = effects::xml(base_effects, s.effects);
    format!(
        r#"<w:rPr>{keep}<w:b w:val="{}"/><w:i w:val="{}"/>{strike}<w:color w:val="{:06X}"/><w:sz w:val="{}"/>{highlight}<w:u w:val="{}"/>{script}</w:rPr>"#,
        s.bold as u8,
        s.italic as u8,
        s.color,
        (s.size * 2.).round() as i32,
        if s.underline { "single" } else { "none" }
    )
}
fn text_nodes(text: &str) -> String {
    named_text_nodes(text, "t")
}
fn named_text_nodes(text: &str, tag: &str) -> String {
    text.split('\n')
        .map(|line| {
            line.split('\t')
                .map(|part| format!(r#"<w:{tag} xml:space="preserve">{}</w:{tag}>"#, esc(part)))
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
fn run(s: Style, nodes: &str, mark: Option<(Node, Option<&'static str>)>) -> String {
    let mut props = run_props(None, s, false, FontEffects::default());
    let mut keep = String::new();
    let mut has_font = false;
    if let Some((pr, original_font)) = mark {
        for prop in pr.children().filter(Node::is_element) {
            if tag(prop, "rFonts") && original_font == s.font {
                keep.push_str(raw(prop));
                has_font = true;
            } else if matches!(prop.tag_name().name(), "lang" | "rStyle") {
                keep.push_str(raw(prop));
            }
        }
        // An inherited face resolved on this device must not override its source.
        has_font |= s.font == original_font;
    }
    if !has_font && let Some(face) = s.font {
        keep.push_str(&fonts::xml(face));
    }
    props.insert_str("<w:rPr>".len(), &keep);
    format!("<w:r>{props}{nodes}</w:r>")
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
        extra.push_str(&line.render_new(typing_props(p).map(|node| (node, orig.style.font))));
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
            let previous = style;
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
            let change_font = line.style.font != orig.style.font;
            if change_font {
                style.font = line.style.font;
            }
            style.effects.update(orig.style.effects, line.style.effects);
            let new = effects::edited_props(pr, previous, style);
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
            if a.len() == b.len() {
                // The style boundaries are unchanged. Keep equal-length
                // replacements in their own runs, including hyperlinks.
                s.extend(&b[at..end]);
            } else {
                if at < head {
                    s.extend(&a[at..end.min(head)]);
                }
                if !inserted && (end > head || (head + tail == a.len() && end == head)) {
                    s.extend(&b[head..b.len() - tail]);
                    inserted = true
                }
                if end > a.len() - tail {
                    s.extend(&a[at.max(a.len() - tail)..end])
                }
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
        r#"<w:r><w:drawing xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture" xmlns:r="{REL}"><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="{x}" cy="{y}"/><wp:docPr id="{id}" name="Picture {id}"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="0" name="Picture"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rIdQb{id}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{x}" cy="{y}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
    )
}
