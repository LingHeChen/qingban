//! Read-only comparisons of live Word and PDF files, their structure and pages.
//! Offsets in a report always refer to the original UTF-8, never the normalized keys.
mod diff;
#[cfg(any(windows, test))]
pub(crate) mod reading_order;
pub mod structure;
pub mod visual;

use crate::{Body, Kind, pdf_edit::SearchSource};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fmt::Write,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};
use unicode_segmentation::UnicodeSegmentation;

const MAX_BYTES: usize = 16 * 1024 * 1024;

pub enum Source {
    Word(Vec<String>),
    Pdf(SearchSource),
}

impl Source {
    /// Snapshot unsaved content. In particular, no PDFKit/PDFium handle crosses a thread.
    pub fn capture(body: &Body) -> Result<Self> {
        match body {
            Body::Word(doc) => Self::word(&doc.lines),
            Body::Pdf(pdf) => Ok(Self::Pdf(Self::pdf(pdf)?)),
            _ => bail!("请选择 Word 或 PDF 文件"),
        }
    }

    fn pdf(pdf: &crate::native::Pdf) -> Result<SearchSource> {
        ensure!(
            pdf.pages.iter().all(|page| page.copyable()),
            "此 PDF 不允许提取文字，无法比对"
        );
        pdf.search_source()
    }

    fn word(lines: &[crate::office::word::Paragraph]) -> Result<Self> {
        let mut left = MAX_BYTES;
        let mut parts = Vec::with_capacity(lines.len());
        for p in lines {
            left = left
                .checked_sub(p.text.len() + 1)
                .context("Word 正文超过 16 MiB，请分段比对")?;
            parts.push(p.text.clone());
        }
        Ok(Self::Word(parts))
    }

    pub fn read(self, stop: &AtomicBool) -> Result<Document> {
        match self {
            Self::Word(parts) => Document::from_parts(Kind::Word, parts, stop),
            Self::Pdf(input) => Document::pdf(&input.comparison_pdf(stop)?, stop),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Document {
    pub kind: Kind,
    pub blank_pages: usize,
    text: Arc<str>,
    starts: Arc<[usize]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    pub ignore_space: bool,
    pub fold_width: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            ignore_space: true,
            fold_width: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Modified,
    Added,
    Removed,
}
impl Change {
    pub fn label(self) -> &'static str {
        match self {
            Self::Modified => "修改",
            Self::Added => "新增",
            Self::Removed => "删除",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub before: Range<usize>,
    pub after: Range<usize>,
}
impl Edit {
    pub fn change(&self) -> Change {
        if self.before.is_empty() {
            Change::Added
        } else if self.after.is_empty() {
            Change::Removed
        } else {
            Change::Modified
        }
    }
    pub fn range(&self, side: usize) -> &Range<usize> {
        if side == 0 { &self.before } else { &self.after }
    }
}

#[derive(Debug)]
pub struct Report {
    pub documents: [Document; 2],
    pub options: Options,
    pub edits: Vec<Edit>,
    pub coarse: bool,
}

/// The two edges are in the same paragraph unless the change spans paragraphs.
#[derive(Clone, Debug)]
pub struct Location {
    pub part: usize,
    pub last: usize,
    pub label: String,
}

pub struct Excerpt<'a> {
    pub prefix: &'a str,
    pub change: &'a str,
    pub suffix: &'a str,
}

impl Document {
    fn pdf(pdf: &crate::native::Pdf, stop: &AtomicBool) -> Result<Self> {
        let mut left = MAX_BYTES;
        let mut parts = Vec::with_capacity(pdf.pages.len());
        for page in &pdf.pages {
            ensure!(!stop.load(Relaxed), "已取消比对");
            let text = page.comparison_text()?;
            left = left
                .checked_sub(text.len() + 1)
                .context("PDF 文字超过 16 MiB，请分段比对")?;
            parts.push(text);
        }
        Self::from_parts(Kind::Pdf, parts, stop)
    }
    fn from_parts(kind: Kind, parts: Vec<String>, stop: &AtomicBool) -> Result<Self> {
        let mut starts = Vec::with_capacity(parts.len());
        let mut text = String::new();
        let mut blank_pages = 0;
        for part in parts {
            ensure!(!stop.load(Relaxed), "已取消比对");
            if !starts.is_empty() {
                text.push('\n');
            }
            starts.push(text.len());
            if kind == Kind::Pdf
                && part.chars().all(|c| {
                    c.is_whitespace()
                        || matches!(c, '\u{fffc}' | '\u{200b}' | '\u{feff}' | '\u{ad}')
                })
            {
                blank_pages += 1;
            }
            text.push_str(&part);
        }
        if kind == Kind::Pdf && blank_pages == starts.len() {
            bail!("PDF 没有可提取的文字。扫描件需先进行 OCR 识别");
        }
        if starts.is_empty() {
            starts.push(0);
        }
        Ok(Self {
            kind,
            blank_pages,
            text: text.into(),
            starts: starts.into(),
        })
    }

    pub fn location(&self, range: &Range<usize>) -> Location {
        let part = |pos| {
            self.starts
                .partition_point(|&at| at <= pos)
                .saturating_sub(1)
        };
        let first = part(range.start);
        let last = part(range.end.saturating_sub(1).max(range.start));
        let unit = if self.kind == Kind::Pdf { "页" } else { "段" };
        let label = if first == last {
            format!("第 {} {unit}", first + 1)
        } else {
            format!("第 {}–{} {unit}", first + 1, last + 1)
        };
        Location {
            part: first,
            last,
            label,
        }
    }

    pub fn selection(&self, range: &Range<usize>) -> (usize, Range<usize>) {
        let pos = self.location(range);
        let start = self.text[self.starts[pos.part]..range.start]
            .chars()
            .count();
        let end = self
            .starts
            .get(pos.part + 1)
            .map_or(self.text.len(), |n| n - 1);
        (
            pos.part,
            start..start + self.text[range.start..range.end.min(end)].chars().count(),
        )
    }

    /// Coordinates for the first page of a change. No annotation or other
    /// persistent PDF object is created. Native APIs use UTF-16 offsets.
    pub fn pdf_marks(&self, pdf: &crate::native::Pdf, range: &Range<usize>) -> Vec<[f32; 4]> {
        if self.kind != Kind::Pdf || range.is_empty() || self.text.get(range.clone()).is_none() {
            return vec![];
        }
        let part = self.location(range).part;
        let Some(page) = pdf.pages.get(part).filter(|p| p.copyable()) else {
            return vec![];
        };
        let end = self.starts.get(part + 1).map_or(self.text.len(), |n| n - 1);
        let start = self.text[self.starts[part]..range.start]
            .encode_utf16()
            .count();
        let len = self.text[range.start..range.end.min(end)]
            .encode_utf16()
            .take(8192)
            .count();
        if len == 0 {
            return vec![];
        }
        let mut rects = page.comparison_rects(start..start + len);
        rects.retain(|r| r.iter().all(|v| v.is_finite()) && r[2] > 0. && r[3] > 0.);
        rects
    }

    /// Keep neighboring context short, but never shorten the changed text itself.
    pub fn excerpt(&self, range: &Range<usize>, context: usize) -> Excerpt<'_> {
        let prefix = &self.text[..range.start];
        let suffix = &self.text[range.end..];
        let start = prefix
            .grapheme_indices(true)
            .rev()
            .take(context)
            .last()
            .map_or(prefix.len(), |(n, _)| n);
        let end = suffix
            .grapheme_indices(true)
            .nth(context)
            .map_or(suffix.len(), |(n, _)| n);
        Excerpt {
            prefix: &prefix[start..],
            change: &self.text[range.clone()],
            suffix: &suffix[..end],
        }
    }
}

impl Report {
    pub fn compare(documents: [Document; 2], options: Options, stop: &AtomicBool) -> Result<Self> {
        let (edits, coarse) = diff::run(&documents, options, stop)?;
        Ok(Self {
            documents,
            options,
            edits,
            coarse,
        })
    }

    pub fn swap(&mut self) {
        self.documents.swap(0, 1);
        for edit in &mut self.edits {
            std::mem::swap(&mut edit.before, &mut edit.after);
        }
    }

    pub fn warning(&self) -> String {
        let mut notes = Vec::new();
        for (label, doc) in ["原稿", "修订稿"].into_iter().zip(&self.documents) {
            if doc.blank_pages > 0 {
                notes.push(format!("{label}有 {} 页未提取到文字", doc.blank_pages));
            }
        }
        if self.coarse {
            notes.push("差异较大，部分修改已按整块显示".into());
        }
        notes.join("，")
    }

    pub fn summary(&self, names: [&str; 2]) -> String {
        format!(
            "文档比对\n原稿    {}\n修订稿  {}\n{}",
            names[0],
            names[1],
            self.text_summary()
        )
    }

    pub fn text_summary(&self) -> String {
        let mut output = String::new();
        output.push_str("文字比对取自可提取的正文。");
        if self.options.ignore_space {
            output.push_str("忽略空白及换行。");
        }
        if self.options.fold_width {
            output.push_str("忽略英数和常用标点的全半角差异。");
        }
        let warning = self.warning();
        if !warning.is_empty() {
            let _ = write!(output, "\n{warning}");
        }
        let count = |change| {
            self.edits
                .iter()
                .filter(|edit| edit.change() == change)
                .count()
        };
        let _ = writeln!(
            output,
            "\n共 {} 处文字差异（修改 {}，新增 {}，删除 {}）",
            self.edits.len(),
            count(Change::Modified),
            count(Change::Added),
            count(Change::Removed)
        );
        for (i, edit) in self.edits.iter().enumerate() {
            let _ = writeln!(output, "\n{}. {}", i + 1, edit.change().label());
            for (side, label) in ["原稿", "修订稿"].into_iter().enumerate() {
                let doc = &self.documents[side];
                let range = edit.range(side);
                if range.is_empty() {
                    let _ = writeln!(output, "{label}    —");
                    continue;
                }
                let excerpt = doc.excerpt(range, 18);
                let _ = writeln!(
                    output,
                    "{label} · {}    {}【{}】{}",
                    doc.location(range).label,
                    excerpt
                        .prefix
                        .rsplit(['\r', '\n'])
                        .next()
                        .unwrap_or_default(),
                    display_change(excerpt.change),
                    excerpt
                        .suffix
                        .split(['\r', '\n'])
                        .next()
                        .unwrap_or_default()
                );
            }
        }
        output
    }
}

pub fn display_change(text: &str) -> String {
    if !text.is_empty() && text.trim().is_empty() {
        text.replace("\r\n", "\n")
            .replace(['\r', '\n'], "↵")
            .replace('\t', "⇥")
            .replace(char::is_whitespace, "␣")
    } else {
        text.to_string()
    }
}
