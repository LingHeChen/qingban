//! Compile the Word XML once. Literal markers can span differently formatted
//! runs. Native fields are replaced in full, never just their cached results.
use super::*;

#[derive(Clone)]
enum Chunk {
    Text(String),
    Value(usize),
}

#[derive(Default)]
pub(super) struct Paragraph(Vec<Chunk>);

impl Paragraph {
    fn text(&mut self, text: &str) {
        if !text.is_empty() {
            self.0.push(Chunk::Text(text.to_owned()));
        }
    }

    pub(super) fn preview(&self, values: &[String]) -> String {
        let mut output = String::new();
        for part in &self.0 {
            let value = match part {
                Chunk::Text(text) => text,
                Chunk::Value(i) => &values[*i],
            };
            if output.len() + value.len() > 4096 {
                output.push_str(&value[..value.floor_char_boundary(4096 - output.len())]);
                output.push('…');
                break;
            }
            output.push_str(value);
        }
        output
    }
}

struct Slot {
    xml: Range<usize>,
    // A native field occupies entire runs. A typed marker only changes the
    // affected w:t nodes, retaining the existing run around each one.
    run_props: Option<String>,
    chunks: Vec<Chunk>,
}

pub(super) struct Part {
    name: String,
    xml: String,
    slots: Vec<Slot>,
}

impl Part {
    pub(super) fn render(&self, values: &[String], changes: &mut Changes) -> Result<()> {
        let mut text = String::new();
        let mut pos = 0;
        for slot in &self.slots {
            text.push_str(&self.xml[pos..slot.xml.start]);
            if let Some(pr) = &slot.run_props {
                text.push_str("<w:r>");
                text.push_str(pr);
            }
            for item in &slot.chunks {
                let value = match item {
                    Chunk::Text(text) => text,
                    Chunk::Value(i) => &values[*i],
                };
                ensure!(value.len() <= 1024 * 1024, "单个字段过长");
                text.push_str(&text_nodes(value));
                ensure!(text.len() <= 80 * 1024 * 1024, "合并后文档内容过大");
            }
            if slot.run_props.is_some() {
                text.push_str("</w:r>");
            }
            pos = slot.xml.end;
        }
        text.push_str(&self.xml[pos..]);
        ensure!(text.len() <= 80 * 1024 * 1024, "合并后文档内容过大");
        // Word::read can legitimately ignore an unreferenced header part.
        // Verify every edited XML part even when no current section uses it.
        if self.name != PART {
            Document::parse(&text).context("合并后的页眉或页脚格式不正确")?;
        }
        changes.insert(self.name.clone(), text.into_bytes());
        Ok(())
    }
}

impl Template {
    pub fn read(doc: &Word, cancel: &AtomicBool) -> Result<Self> {
        active(cancel)?;
        let mut package = doc.current_package()?;
        detach_source(&mut package)?;
        let mut fields = Vec::new();
        let mut examples = Vec::new();
        let mut parts = Vec::new();
        let mut bytes = 0;
        for name in package.part_names().filter(|s| {
            *s == PART
                || (s.ends_with(".xml")
                    && (s.starts_with("word/header") || s.starts_with("word/footer")))
        }) {
            active(cancel)?;
            let xml = package.xml(name)?;
            if !xml.contains('{')
                && !xml.contains("&#")
                && !xml.contains("instrText")
                && !xml.contains("fldSimple")
            {
                continue;
            }
            let tree = Document::parse(&xml)?;
            if xml.contains("txbxContent") {
                check_text_boxes(tree.root_element(), cancel)?;
            }
            let mut slots = Vec::new();
            for (i, p) in body_paragraphs(tree.root_element()).enumerate() {
                active(cancel)?;
                let count = slots.len();
                let example = compile(p, &mut slots, &mut fields).with_context(|| {
                    format!(
                        "{} 第 {} 段",
                        if name == PART {
                            "正文"
                        } else {
                            "页眉或页脚"
                        },
                        i + 1
                    )
                })?;
                if slots.len() > count {
                    ensure!(
                        p.lookup_namespace_uri(Some("w")) == Some(W),
                        "暂不支持此文档命名空间，请先转为常用 DOCX"
                    );
                    ensure!(slots.len() <= 10_000, "模板中的合并域过多");
                    examples.push(example);
                }
            }
            if !slots.is_empty() {
                bytes += xml.len();
                ensure!(bytes <= 80 * 1024 * 1024, "模板内容过大");
                parts.push(Part {
                    name: name.to_string(),
                    xml,
                    slots,
                });
            }
        }
        Ok(Self {
            package,
            parts,
            fields,
            examples,
        })
    }
}

// The normal paragraph iterator deliberately skips DrawingML/VML text boxes.
// Their cached field results would otherwise survive in every recipient's copy.
fn check_text_boxes(root: Node, cancel: &AtomicBool) -> Result<()> {
    const MESSAGE: &str = "文本框中含合并域，请先将它移到正文或表格，避免保留旧的收件人信息";
    let check_code = |code: &str| -> Result<()> {
        ensure!(matches!(native_name(code), Ok(None)), "{MESSAGE}");
        Ok(())
    };
    let mut scanned_to = 0;
    for area in root.descendants().filter(|&n| tag(n, "txbxContent")) {
        if area.range().start < scanned_to {
            continue;
        }
        scanned_to = area.range().end;
        let mut code = String::new();
        let mut brace = false;
        for n in area.descendants().filter(Node::is_element) {
            match n.tag_name().name() {
                // Word may split both the field instruction and the opening
                // braces across runs. Keep each nested field code separate.
                "p" | "fldChar" | "fldSimple" => {
                    active(cancel)?;
                    check_code(&code)?;
                    code.clear();
                    if tag(n, "fldSimple") {
                        check_code(attr(n, "instr").unwrap_or(""))?;
                    }
                    brace = false;
                }
                "instrText" => code.push_str(piece(n)),
                "t" => {
                    let text = piece(n);
                    if !text.is_empty() {
                        let marker = text.contains("{{") || (brace && text.starts_with('{'));
                        ensure!(!marker, "{MESSAGE}");
                        brace = text.ends_with('{');
                    }
                }
                "tab" | "br" | "cr" => brace = false,
                _ => {}
            }
        }
        check_code(&code)?;
    }
    Ok(())
}

// A generated letter must not reconnect to the original recipient list in
// Word. Remove the connection definition and its external source links.
// Embedded recipient lists need a separate package rewrite, so refuse them.
fn detach_source(pkg: &mut Package) -> Result<()> {
    let mut changes = Changes::new();
    for name in pkg
        .part_names()
        .filter(|n| *n == "word/settings.xml" || *n == "word/_rels/settings.xml.rels")
    {
        let xml = pkg.xml(name)?;
        let doc = Document::parse(&xml)?;
        let mut edits = Vec::new();
        for element in doc.root_element().children().filter(Node::is_element) {
            if tag(element, "mailMerge") {
                edits.push((element.range(), String::new()));
            } else if tag(element, "Relationship")
                && attr(element, "Type")
                    .is_some_and(|s| s.to_ascii_lowercase().contains("/mailmerge"))
            {
                ensure!(
                    attr(element, "TargetMode") == Some("External"),
                    "模板中含嵌入的收件人列表，请先将文档另存为普通 DOCX"
                );
                edits.push((element.range(), String::new()));
            }
        }
        if !edits.is_empty() {
            changes.insert(name.to_owned(), patch(&xml, edits)?.into_bytes());
        }
    }
    if !changes.is_empty() {
        *pkg = Package::new(pkg.save(changes)?)?;
    }
    Ok(())
}

fn index(fields: &mut Vec<String>, name: &str) -> Result<usize> {
    let name = name.trim();
    ensure!(
        !name.is_empty()
            && name.len() <= 512
            && !name.contains(['{', '}'])
            && !name.contains(char::is_control),
        "合并域名称无效，请检查双花括号中的列名"
    );
    if let Some(i) = fields.iter().position(|f| f == name) {
        return Ok(i);
    }
    ensure!(fields.len() < 256, "每份模板最多支持 256 个不同的合并域");
    fields.push(name.to_owned());
    Ok(fields.len() - 1)
}

fn native_name(code: &str) -> Result<Option<&str>> {
    let text = code.trim();
    let (kind, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    if ["NEXT", "NEXTIF", "SKIPIF", "MERGEREC", "MERGESEQ"]
        .iter()
        .any(|k| kind.eq_ignore_ascii_case(k))
    {
        bail!("模板中含记录跳转域，请改为一份文档对应一条记录");
    }
    if ["ADDRESSBLOCK", "GREETINGLINE"]
        .iter()
        .any(|k| kind.eq_ignore_ascii_case(k))
    {
        bail!("模板中含地址块或问候语，请改用普通合并域");
    }
    if !kind.eq_ignore_ascii_case("MERGEFIELD") {
        return Ok(None);
    }
    let rest = rest.trim();
    let (name, switches) = if let Some(quoted) = rest.strip_prefix('"') {
        quoted.split_once('"').context("合并域名称缺少结束引号")?
    } else {
        rest.split_once(char::is_whitespace).unwrap_or((rest, ""))
    };
    let switches = switches.split_whitespace().collect::<String>();
    ensure!(
        switches.is_empty()
            || switches.eq_ignore_ascii_case(r"\*MERGEFORMAT")
            || switches.eq_ignore_ascii_case(r"\*CHARFORMAT"),
        "合并域「{name}」含特殊格式或条件，请改用普通合并域"
    );
    Ok(Some(name))
}

fn native(
    name: &str,
    span: &[Node<'_, '_>],
    result: Option<Node>,
    slots: &mut Vec<Slot>,
    fields: &mut Vec<String>,
    example: &mut Paragraph,
) -> Result<()> {
    ensure!(
        span.iter().all(
            |n| n.descendants().filter(Node::is_element).all(|c| matches!(
                c.tag_name().name(),
                "r" | "fldSimple" | "fldChar" | "instrText" | "t" | "rPr"
            ) || c
                .ancestors()
                .any(|a| tag(a, "rPr")))
        ),
        "合并域「{name}」中含其他对象、书签或修订，请先简化此处内容"
    );
    let i = index(fields, name)?;
    let pr = result
        .and_then(|r| child(r, "rPr"))
        .map(raw)
        .unwrap_or_default();
    slots.push(Slot {
        xml: span[0].range().start..span.last().unwrap().range().end,
        run_props: Some(pr.to_owned()),
        chunks: vec![Chunk::Value(i)],
    });
    example.0.push(Chunk::Value(i));
    Ok(())
}

fn compile(p: Node, slots: &mut Vec<Slot>, fields: &mut Vec<String>) -> Result<Paragraph> {
    let children: Vec<_> = p.children().filter(Node::is_element).collect();
    let mut example = Paragraph::default();
    let mut plain = Vec::new();
    let mut i = 0;
    let mut scanned = 0usize;
    while i < children.len() {
        let n = children[i];
        if tag(n, "r") {
            let marker = child(n, "fldChar").and_then(|c| attr(c, "fldCharType"));
            if marker == Some("begin") {
                flush(&mut plain, slots, fields, &mut example)?;
                let mut instruction = n
                    .children()
                    .filter(|&c| tag(c, "instrText"))
                    .filter_map(|c| c.text())
                    .collect::<String>();
                let mut result = None;
                let mut depth = 1;
                let mut separated = false;
                let mut end = None;
                let mut nested = false;
                let mut text_in_code = false;
                for (j, &run) in children.iter().enumerate().skip(i + 1) {
                    // Broken inputs can contain many unmatched opening runs.
                    // Bound unsuccessful look-ahead to a few linear passes.
                    scanned += 1;
                    ensure!(
                        scanned <= children.len().saturating_mul(4),
                        "文档域嵌套或边界异常"
                    );
                    match child(run, "fldChar").and_then(|c| attr(c, "fldCharType")) {
                        Some("begin") => {
                            depth += 1;
                            nested = true;
                        }
                        Some("separate") => separated = true,
                        Some("end") => {
                            depth -= 1;
                            if depth == 0 {
                                end = Some(j);
                                break;
                            }
                        }
                        _ => {}
                    }
                    for piece in run.children().filter(|&c| tag(c, "instrText")) {
                        instruction.push_str(piece.text().unwrap_or(""));
                    }
                    if separated && result.is_none() && child(run, "t").is_some() {
                        result = Some(run);
                    } else if !separated && child(run, "t").is_some() {
                        text_in_code = true;
                    }
                }
                if let Some(name) = native_name(&instruction)? {
                    let end = end.context("合并域未在同一段内结束")?;
                    ensure!(
                        !nested
                            && !text_in_code
                            && child(n, "t").is_none()
                            && child(children[end], "t").is_none(),
                        "暂不支持嵌套合并域或域边界带文字的格式"
                    );
                    native(
                        name,
                        &children[i..=end],
                        result.or(Some(n)),
                        slots,
                        fields,
                        &mut example,
                    )?;
                    i = end + 1;
                    continue;
                }
                ensure!(
                    !instruction.to_ascii_uppercase().contains("MERGEFIELD"),
                    "请先将嵌套的合并域改为普通域"
                );
                if let Some(end) = end {
                    for r in &children[i..=end] {
                        if let Some(t) = child(*r, "t") {
                            ensure!(
                                !piece(t).contains("{{"),
                                "请将双花括号字段移至普通文字或表格段落中"
                            );
                            example.text(piece(t));
                        }
                    }
                    i = end + 1;
                    continue;
                }
            }
            for c in n.children().filter(Node::is_element) {
                match c.tag_name().name() {
                    "rPr" => {}
                    "t" => plain.push(c),
                    _ => {
                        flush(&mut plain, slots, fields, &mut example)?;
                        if tag(c, "instrText") {
                            ensure!(
                                native_name(piece(c))?.is_none(),
                                "请将合并域完整放入同一段落"
                            );
                        } else if matches!(c.tag_name().name(), "br" | "cr" | "tab") {
                            example.text(piece(c));
                        }
                    }
                }
            }
        } else if !matches!(
            n.tag_name().name(),
            "proofErr" | "bookmarkStart" | "bookmarkEnd"
        ) {
            flush(&mut plain, slots, fields, &mut example)?;
            if tag(n, "fldSimple")
                && let Some(name) = native_name(attr(n, "instr").unwrap_or(""))?
            {
                native(name, &[n], child(n, "r"), slots, fields, &mut example)?;
            } else {
                for c in n.descendants().filter(Node::is_element) {
                    if tag(c, "instrText") || tag(c, "fldSimple") {
                        let code = attr(c, "instr").or_else(|| c.text()).unwrap_or("");
                        ensure!(
                            native_name(code)?.is_none(),
                            "请将合并域移至普通文字或表格段落中"
                        );
                    } else if tag(c, "t") {
                        let text = piece(c);
                        ensure!(
                            !text.contains("{{"),
                            "请将双花括号字段移至普通文字或表格段落中"
                        );
                        example.text(text);
                    }
                }
            }
        }
        i += 1;
    }
    flush(&mut plain, slots, fields, &mut example)?;
    Ok(example)
}

/// Compile a sequence of w:t nodes without flattening their run properties.
/// The substituted value takes the formatting of the first opening brace.
fn flush(
    plain: &mut Vec<Node<'_, '_>>,
    slots: &mut Vec<Slot>,
    fields: &mut Vec<String>,
    example: &mut Paragraph,
) -> Result<()> {
    if plain.is_empty() {
        return Ok(());
    }
    let text: String = plain.iter().copied().map(piece).collect();
    let mut markers = Vec::new();
    let mut pos = 0;
    while let Some(n) = text[pos..].find("{{") {
        let start = pos + n;
        let rest = &text[start + 2..];
        let end = start + 2 + rest.find("}}").context("双花括号中的字段不完整")?;
        let id = index(fields, &text[start + 2..end])?;
        markers.push((start..end + 2, id));
        example.text(&text[pos..start]);
        example.0.push(Chunk::Value(id));
        pos = end + 2;
    }
    example.text(&text[pos..]);
    let mut from = 0;
    for n in plain.drain(..) {
        let to = from + piece(n).len();
        let mut chunks = Vec::new();
        let mut cursor = from;
        let first = markers.partition_point(|(r, _)| r.end <= from);
        for (r, id) in &markers[first..] {
            if r.start >= to {
                break;
            }
            if r.start >= from {
                if cursor < r.start {
                    chunks.push(Chunk::Text(text[cursor..r.start].to_owned()));
                }
                chunks.push(Chunk::Value(*id));
            }
            cursor = to.min(r.end);
        }
        if cursor > from {
            if cursor < to {
                chunks.push(Chunk::Text(text[cursor..to].to_owned()));
            }
            slots.push(Slot {
                xml: n.range(),
                run_props: None,
                chunks,
            });
        }
        from = to;
    }
    Ok(())
}
