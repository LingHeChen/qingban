//! Markdown stays source-first on disk. Preview and print consume the same
//! inert CommonMark events; neither HTML nor embedded script is executed.
pub mod diagram;
mod offsets;

use crate::{
    Align, Picture,
    text_file::{Encoding, newline},
};
use anyhow::Result;
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::{
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone)]
pub struct Markdown {
    pub text: String,
    encoding: Encoding,
    eol: &'static str,
    // Only necessary for files with irregular line endings.
    mixed: Option<Arc<str>>,
}
impl Markdown {
    pub fn read(bytes: Vec<u8>) -> Result<Self> {
        let (encoding, original) = Encoding::read(bytes)?;
        let eol = newline(&original);
        let (text, mixed) = if original.contains('\r') {
            let text = original.replace("\r\n", "\n").replace('\r', "\n");
            let mixed = (text.replace('\n', eol) != original).then(|| Arc::from(original));
            (text, mixed)
        } else {
            (original, None)
        };
        Ok(Self {
            text,
            encoding,
            eol,
            mixed,
        })
    }
    pub fn encoding(&self) -> &'static str {
        self.encoding.label()
    }
    pub fn utf8(&mut self) {
        self.encoding = Encoding::Utf8;
    }
    pub fn bytes(&self) -> Result<Vec<u8>> {
        let mut data = self.encoding.bom().to_vec();
        if let Some(s) = &self.mixed
            && s.replace("\r\n", "\n").replace('\r', "\n") == self.text
        {
            self.encoding.write(&mut data, s)?;
        } else if self.eol == "\n" {
            self.encoding.write(&mut data, &self.text)?;
        } else {
            self.encoding
                .write(&mut data, &self.text.replace('\n', self.eol))?;
        }
        Ok(data)
    }
}

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Inline {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<Arc<str>>,
}
#[derive(Default, Debug)]
pub struct Rich {
    pub text: String,
    pub spans: Vec<(Range<usize>, Inline)>,
    offsets: offsets::Offsets,
}
impl Rich {
    fn append(&mut self, text: &str, style: &Inline, source: Range<usize>) {
        if text.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(text);
        self.offsets.push(start..self.text.len(), source);
        if let Some((range, prev)) = self.spans.last_mut()
            && prev == style
        {
            range.end = self.text.len();
        } else {
            self.spans.push((start..self.text.len(), style.clone()));
        }
    }
}
#[derive(Default, Debug)]
pub enum BlockKind {
    #[default]
    Text,
    Heading(u8),
    Code(String),
    Image(String),
    Row {
        header: bool,
        columns: Arc<[Align]>,
    },
    Rule,
}
#[derive(Default, Debug)]
pub struct Block {
    pub kind: BlockKind,
    pub content: Rich,
    pub cells: Vec<Rich>,
    pub quote: usize,
    pub indent: usize,
    pub marker: String,
    pub task: Option<bool>,
    /// Absolute byte index of the opening '[' of a CommonMark task marker.
    pub task_start: Option<usize>,
    /// Source extent, including block syntax but not surrounding blank lines.
    /// Both are absolute UTF-8 byte offsets in the LF-normalized document.
    pub start: usize,
    pub end: usize,
}
impl Block {
    pub fn plain(&self) -> String {
        if self.cells.is_empty() {
            self.content.text.clone()
        } else {
            self.cells
                .iter()
                .map(|c| c.text.as_str())
                .collect::<Vec<_>>()
                .join("\t")
        }
    }
}

#[derive(Default)]
struct Builder<'a> {
    source: &'a str,
    blocks: Vec<Block>,
    block: Block,
    style: Inline,
    lists: Vec<Option<u64>>,
    quote: usize,
    columns: Arc<[Align]>,
    stack: Vec<Inline>,
}
impl Builder<'_> {
    fn flush(&mut self, start: usize) {
        let mut old = std::mem::replace(
            &mut self.block,
            Block {
                start,
                indent: self.lists.len(),
                quote: self.quote,
                ..Default::default()
            },
        );
        if !old.content.text.is_empty()
            || !matches!(old.kind, BlockKind::Text)
            || old.task.is_some()
        {
            let previous = self.blocks.last().map_or(0, |b| b.end);
            old.set_extent(self.source, previous, start);
            self.blocks.push(old);
        }
    }
    fn text(&mut self, s: &str, source: Range<usize>) {
        self.block
            .cells
            .last_mut()
            .unwrap_or(&mut self.block.content)
            .append(s, &self.style, source)
    }
    fn event(&mut self, event: Event<'_>, range: Range<usize>) {
        use Event::*;
        match event {
            Start(tag) => match tag {
                Tag::Heading { level, .. } => {
                    self.flush(range.start);
                    self.block.kind = BlockKind::Heading(level as u8);
                }
                Tag::BlockQuote(_) => {
                    self.quote += 1;
                    self.flush(range.start);
                }
                Tag::List(n) => {
                    self.lists.push(n);
                    self.flush(range.start);
                }
                Tag::Item => {
                    self.flush(range.start);
                    self.block.marker = match self.lists.last_mut() {
                        Some(Some(n)) => {
                            let s = format!("{n}.");
                            *n = n.saturating_add(1);
                            s
                        }
                        _ => "•".to_owned(),
                    };
                }
                Tag::CodeBlock(k) => {
                    let marker = std::mem::take(&mut self.block.marker);
                    self.flush(range.start);
                    self.block.marker = marker;
                    if let CodeBlockKind::Fenced(_) = k {
                        let opening = &self.source[range.clone()];
                        let at = opening
                            .find('\n')
                            .map_or(range.end, |i| range.start + i + 1);
                        self.block.content.offsets = offsets::Offsets::Direct(at);
                    }
                    self.block.kind = BlockKind::Code(match k {
                        CodeBlockKind::Fenced(s) => {
                            s.split_whitespace().next().unwrap_or("").to_owned()
                        }
                        _ => String::new(),
                    });
                }
                Tag::Table(cols) => {
                    self.flush(range.start);
                    self.columns = cols
                        .into_iter()
                        .map(|a| match a {
                            Alignment::Right => Align::Right,
                            Alignment::Center => Align::Center,
                            _ => Align::Left,
                        })
                        .collect();
                }
                Tag::TableHead | Tag::TableRow => {
                    self.flush(range.start);
                    self.block.end = range.end;
                    self.block.kind = BlockKind::Row {
                        header: matches!(tag, Tag::TableHead),
                        columns: self.columns.clone(),
                    };
                }
                Tag::TableCell => {
                    // A short row is padded with empty cells anchored at the
                    // start of the *next* line by the parser.
                    let end = self.block.end;
                    let eol = end - usize::from(self.source[..end].ends_with('\n'));
                    self.block.cells.push(Rich {
                        offsets: offsets::Offsets::Direct(range.start.min(eol)),
                        ..Rich::default()
                    });
                }
                Tag::Strong | Tag::Emphasis | Tag::Strikethrough | Tag::Link { .. } => {
                    self.stack.push(self.style.clone());
                    match tag {
                        Tag::Strong => self.style.bold = true,
                        Tag::Emphasis => self.style.italic = true,
                        Tag::Strikethrough => self.style.strike = true,
                        Tag::Link { dest_url, .. } => {
                            self.style.link = Some(Arc::from(dest_url.as_ref()))
                        }
                        _ => {}
                    }
                }
                Tag::Image { dest_url, .. } if self.block.cells.is_empty() => {
                    self.flush(range.start);
                    self.block.kind = BlockKind::Image(dest_url.to_string());
                }
                Tag::FootnoteDefinition(note) => {
                    self.flush(range.start);
                    self.footnote(&note, range, true);
                }
                Tag::Paragraph | Tag::HtmlBlock
                    if self.block.marker.is_empty()
                        && self.block.task.is_none()
                        && self.block.content.text.is_empty() =>
                {
                    self.block.start = range.start;
                }
                _ => {}
            },
            End(tag) => match tag {
                TagEnd::Strong | TagEnd::Emphasis | TagEnd::Strikethrough | TagEnd::Link => {
                    self.style = self.stack.pop().unwrap_or_default()
                }
                TagEnd::BlockQuote(_) => {
                    self.quote = self.quote.saturating_sub(1);
                    self.flush(range.end);
                }
                TagEnd::List(_) => {
                    self.lists.pop();
                    self.flush(range.end);
                }
                TagEnd::Image if self.block.cells.is_empty() => self.flush(range.end),
                TagEnd::Heading(_)
                | TagEnd::Paragraph
                | TagEnd::CodeBlock
                | TagEnd::Item
                | TagEnd::HtmlBlock
                | TagEnd::TableHead
                | TagEnd::TableRow
                | TagEnd::FootnoteDefinition => self.flush(range.end),
                _ => {}
            },
            Text(s) | Html(s) | InlineHtml(s) => self.text(&s, range),
            Code(s) => {
                self.style.code = true;
                self.inline_code(&s, range);
                self.style.code = false;
            }
            TaskListMarker(done) => {
                self.block.task = Some(done);
                self.block.task_start = Some(range.start);
                self.block.marker.clear();
            }
            Rule => {
                self.flush(range.start);
                self.block.kind = BlockKind::Rule;
                self.flush(range.end);
            }
            SoftBreak => self.text(" ", range),
            HardBreak => self.text("\n", range),
            FootnoteReference(note) => self.footnote(&note, range, false),
            _ => {}
        }
    }
}

pub fn parse(s: &str) -> Vec<Block> {
    let mut buf = Builder {
        source: s,
        ..Builder::default()
    };
    let opts = Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES;
    for (event, range) in Parser::new_ext(s, opts).into_offset_iter() {
        buf.event(event, range)
    }
    buf.flush(s.len());
    buf.blocks
}
pub fn unescape_path(s: &str) -> Option<String> {
    let mut out = Vec::with_capacity(s.len());
    let mut iter = s.bytes();
    while let Some(b) = iter.next() {
        if b == b'%' {
            let hi = (iter.next()? as char).to_digit(16)?;
            let lo = (iter.next()? as char).to_digit(16)?;
            out.push((hi * 16 + lo) as u8);
        } else {
            out.push(b)
        }
    }
    String::from_utf8(out).ok()
}
/// An untrusted document must not initiate network requests, open programs,
/// or embed a file outside its own directory via ".." or a symlink.
pub fn local_file(document: Option<&Path>, url: &str) -> Option<PathBuf> {
    let path = unescape_path(url.split(['?', '#']).next()?)?;
    if path.is_empty() || path.contains([':', '\\', '\0']) || Path::new(&path).is_absolute() {
        return None;
    }
    let base = document?.parent()?.canonicalize().ok()?;
    let target = base.join(path).canonicalize().ok()?;
    (target.starts_with(base) && target.is_file()).then_some(target)
}
pub fn picture(document: Option<&Path>, url: &str) -> Option<Picture> {
    let p = local_file(document, url)?;
    let ext = p.extension()?.to_str()?.to_ascii_lowercase();
    if !matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp"
    ) {
        return None;
    }
    Picture::from_path(&p).ok()
}
