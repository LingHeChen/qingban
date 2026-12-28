//! Read only the parts we need. Edits are spliced into the original XML, then
//! untouched ZIP members are copied without re-encoding images, charts or fonts.
mod drawingml;
pub use drawingml::DrawingObject;
pub mod formula;
pub mod legacy;
pub mod sheet;
#[path = "../slides/mod.rs"]
pub mod slides;
pub mod smartart;
pub mod word;

use anyhow::{Context, Result, bail, ensure};
use roxmltree::{Document, Node};
use std::{
    collections::{BTreeMap, HashMap},
    io::{Cursor, Read, Write},
    ops::Range,
    sync::Arc,
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

/// Proleptic Gregorian (year, month, day), relative to 1970-01-01 UTC.
/// Worksheet serial-number conventions are handled by the caller.
pub(crate) fn calendar_date(days_since_epoch: i64) -> (i64, i64, i64) {
    let z = days_since_epoch + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let ordinal = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * ordinal + 2) / 153;
    let d = ordinal - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (era * 400 + yoe + i64::from(m <= 2), m, d)
}

type Changes = BTreeMap<String, Vec<u8>>;
type Relations = HashMap<String, String>;
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const TYPES: &str = "[Content_Types].xml";
mod source;
use source::{Source, SourceCursor};
type SourceZip = ZipArchive<SourceCursor>;
trait Output: Write + std::io::Seek {}
impl<T: Write + std::io::Seek> Output for T {}
type Streams<'a> = BTreeMap<String, Box<dyn FnOnce(&mut dyn Write) -> Result<()> + 'a>>;
#[derive(Clone)]
pub struct Package(Source, Arc<SourceZip>);
impl Package {
    pub fn new(bytes: Vec<u8>) -> Result<Self> {
        Self::with_limit(Source::memory(bytes), 768 * 1024 * 1024)
    }
    pub(super) fn workbook(bytes: Vec<u8>) -> Result<Self> {
        Self::with_limit(Source::memory(bytes), 4 * 1024 * 1024 * 1024)
    }
    fn workbook_file(path: &std::path::Path) -> Result<Self> {
        Self::with_limit(Source::open(path)?, 4 * 1024 * 1024 * 1024)
    }
    fn workbook_snapshot(file: std::fs::File) -> Result<Self> {
        Self::with_limit(Source::temporary(file)?, 4 * 1024 * 1024 * 1024)
    }
    fn with_limit(data: Source, limit: u64) -> Result<Self> {
        let mut zip =
            ZipArchive::new(data.cursor()).context("无法读取 Office 文件，可能已加密或损坏")?;
        ensure!(zip.len() <= 20000, "文件内的资源数量过多");
        let mut total = 0u64;
        for i in 0..zip.len() {
            let part = zip.by_index_raw(i)?;
            total = total.saturating_add(part.size());
            ensure!(total <= limit, "文档解压后过大");
        }
        Ok(Self(data, Arc::new(zip)))
    }
    fn archive(&self) -> SourceZip {
        self.1.as_ref().clone()
    }
    pub(crate) fn get(&self, name: &str) -> Result<Vec<u8>> {
        let mut zip = self.archive();
        let f = zip
            .by_name(name)
            .with_context(|| format!("缺少文档资源 {name}"))?;
        ensure!(f.size() <= 80 * 1024 * 1024, "文档资源过大 {name}");
        let mut out = Vec::with_capacity(f.size() as usize);
        f.take(80 * 1024 * 1024 + 1).read_to_end(&mut out)?;
        ensure!(out.len() <= 80 * 1024 * 1024, "资源大小异常");
        Ok(out)
    }
    pub(crate) fn xml(&self, name: &str) -> Result<String> {
        Ok(String::from_utf8(self.get(name)?)?)
    }
    pub(crate) fn part_names(&self) -> impl Iterator<Item = &str> {
        self.1.file_names()
    }
    fn rels(&self, part: &str) -> Result<Relations> {
        let text = self.xml(&rel_path(part))?;
        let mut map = HashMap::new();
        for r in Document::parse(&text)?
            .root_element()
            .children()
            .filter(Node::is_element)
        {
            if attr(r, "TargetMode") != Some("External")
                && let (Some(id), Some(target)) = (attr(r, "Id"), attr(r, "Target"))
            {
                map.insert(id.to_string(), relative(part, target));
            }
        }
        Ok(map)
    }
    fn save(&self, changes: Changes) -> Result<Vec<u8>> {
        let mut bytes = Cursor::new(Vec::new());
        self.write_to(&mut bytes, changes, Streams::new())?;
        Ok(bytes.into_inner())
    }
    fn write_to(
        &self,
        target: &mut dyn Output,
        changes: Changes,
        streams: Streams<'_>,
    ) -> Result<()> {
        self.0.check()?;
        if changes.is_empty() && streams.is_empty() {
            std::io::copy(&mut self.0.cursor(), target)?;
            self.0.check()?;
            return Ok(());
        }
        let mut zip = self.archive();
        let mut out = ZipWriter::new(target);
        for i in 0..zip.len() {
            let f = zip.by_index_raw(i)?;
            if !changes.contains_key(f.name()) && !streams.contains_key(f.name()) {
                out.raw_copy_file(f)?;
            }
        }
        for (name, bytes) in &changes {
            if bytes.is_empty() {
                continue;
            }
            if name.ends_with(".xml") || name.ends_with(".rels") {
                Document::parse(std::str::from_utf8(bytes)?)
                    .with_context(|| format!("无法生成有效的 {name}"))?;
            }
            out.start_file(name.as_str(), SimpleFileOptions::default())?;
            out.write_all(bytes)?;
        }
        for (name, write) in streams {
            out.start_file(
                name,
                SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated)
                    .compression_level(Some(3)),
            )?;
            write(&mut out)?;
        }
        out.finish()?.flush()?;
        self.0.check()?;
        Ok(())
    }
}

fn rel_path(part: &str) -> String {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    format!("{dir}/_rels/{file}.rels")
}
fn relative(part: &str, target: &str) -> String {
    let mut parts: Vec<_> = part.split('/').collect();
    parts.pop();
    if target.starts_with('/') {
        parts.clear()
    }
    for p in target.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(p),
        }
    }
    parts.join("/")
}
fn tag(n: Node, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name
}
fn child<'a>(n: Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    n.children().find(|&c| tag(c, name))
}
fn desc<'a>(n: Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    n.descendants().find(|&c| tag(c, name))
}
fn attr<'a>(n: Node<'a, 'a>, name: &str) -> Option<&'a str> {
    n.attributes().find(|a| a.name() == name).map(|a| a.value())
}
fn rid<'a>(n: Node<'a, 'a>) -> Option<&'a str> {
    n.attributes()
        .find(|a| a.name() == "id" && a.namespace().is_some())
        .map(|a| a.value())
}
fn number(n: Node, name: &str) -> Option<f32> {
    attr(n, name)?.parse::<f32>().ok().filter(|v| v.is_finite())
}
// Shared BIFF and SpreadsheetML default indexed colours. Entries 8–15
// repeat the first eight and are the start of the BIFF custom palette.
const INDEXED_COLORS: [&str; 64] = [
    "000000", "FFFFFF", "FF0000", "00FF00", "0000FF", "FFFF00", "FF00FF", "00FFFF", "000000",
    "FFFFFF", "FF0000", "00FF00", "0000FF", "FFFF00", "FF00FF", "00FFFF", "800000", "008000",
    "000080", "808000", "800080", "008080", "C0C0C0", "808080", "9999FF", "993366", "FFFFCC",
    "CCFFFF", "660066", "FF8080", "0066CC", "CCCCFF", "000080", "FF00FF", "FFFF00", "00FFFF",
    "800080", "800000", "008080", "0000FF", "00CCFF", "CCFFFF", "CCFFCC", "FFFF99", "99CCFF",
    "FF99CC", "CC99FF", "FFCC99", "3366FF", "33CCCC", "99CC00", "FFCC00", "FF9900", "FF6600",
    "666699", "969696", "003366", "339966", "003300", "333300", "993300", "993366", "333399",
    "333333",
];
fn rgb(s: &str) -> Option<u32> {
    if !matches!(s.len(), 6 | 8) || !s.is_ascii() {
        return None;
    }
    u32::from_str_radix(&s[s.len() - 6..], 16).ok()
}
fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\r' => out.push_str("&#13;"),
            '\t' | '\n' => out.push(c),
            '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {}
            _ => out.push(c),
        }
    }
    out
}
fn raw<'a>(n: Node<'a, 'a>) -> &'a str {
    &n.document().input_text()[n.range()]
}
fn opening<'a>(n: Node<'a, 'a>) -> &'a str {
    let s = raw(n);
    let start = n
        .attributes()
        .next_back()
        .map(|a| a.range().end - n.range().start)
        .unwrap_or(0);
    let end = start + s[start..].find('>').unwrap_or(s.len() - start - 1);
    s[..end].trim_end().trim_end_matches('/').trim_end()
}
fn qname<'a>(n: Node<'a, 'a>) -> &'a str {
    opening(n)[1..].split_whitespace().next().unwrap_or("")
}
fn wrap(n: Node, inner: &str) -> String {
    format!("{}>{inner}</{}>", opening(n), qname(n))
}
fn contents<'a>(n: Node<'a, 'a>) -> &'a str {
    let s = raw(n);
    if s.ends_with("/>") {
        return "";
    }
    &s[s.find('>').unwrap() + 1..s.rfind("</").unwrap()]
}
fn append_xml(xml: &str, extra: &str) -> Result<String> {
    let doc = Document::parse(xml)?;
    let root = doc.root_element();
    Ok(wrap(root, &format!("{}{extra}", contents(root))))
}
fn patch(text: &str, mut edits: Vec<(Range<usize>, String)>) -> Result<String> {
    edits.sort_by_key(|(r, _)| (r.start, r.end));
    let mut pos = 0;
    let mut out = String::with_capacity(text.len());
    for (r, s) in edits {
        if r.start < pos || r.end > text.len() {
            bail!("文档中的嵌套结构暂不支持修改")
        }
        out.push_str(&text[pos..r.start]);
        out.push_str(&s);
        pos = r.end;
    }
    out.push_str(&text[pos..]);
    Ok(out)
}
fn replace_attrs(n: Node, fields: &[(&str, String)]) -> String {
    let mut result = opening(n).to_string();
    let mut edits = vec![];
    for (name, value) in fields {
        if let Some(a) = n
            .attributes()
            .find(|a| a.name() == *name && a.namespace().is_none())
        {
            let r = a.range_value();
            let start = n.range().start;
            let mut value = esc(value);
            if result.as_bytes().get(r.start - start - 1) == Some(&b'\'') {
                value = value.replace('\'', "&apos;");
            }
            edits.push((r.start - start..r.end - start, value));
        } else {
            result.push_str(&format!(" {name}=\"{}\"", esc(value)))
        }
    }
    patch(&result, edits).unwrap_or(result)
}
fn add_type(types: &mut String, path: &str, ct: &str) -> Result<()> {
    let el = format!(
        r#"<Override PartName="/{}" ContentType="{}"/>"#,
        esc(path),
        ct
    );
    *types = append_xml(types, &el)?;
    Ok(())
}
fn new_rels() -> String {
    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"/>"#
        .into()
}
fn add_rel(rels: &mut String, id: &str, kind: &str, target: &str) -> Result<()> {
    let el = format!(
        r#"<Relationship Id="{id}" Type="{REL}/{kind}" Target="{}"/>"#,
        esc(target)
    );
    *rels = append_xml(rels, &el)?;
    Ok(())
}
