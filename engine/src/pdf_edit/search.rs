//! Occurrence-level search. The worker receives owned input, never a native
//! document handle or a reference into the UI. Read-only text stays findable.
mod paragraphs;

use super::*;
use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
    sync::atomic::{AtomicBool, Ordering},
};

const LIMIT: usize = 10_000;
pub(super) struct Glyph {
    pub end: usize,
    pub rect: [f32; 4],
}

struct PageKey {
    page: usize,
    ordinal: usize,
    turns: i32,
    copyable: bool,
    notes: Vec<crate::native::Note>,
}
struct Input {
    bytes: Vec<u8>,
    pages: Vec<PageKey>,
}

pub struct SearchSource {
    sources: Vec<Input>,
    editable: bool,
}

impl SearchSource {
    /// Reuse one bounded snapshot for the entire review pane. Parse each
    /// underlying PDF just once even when the user has reordered pages.
    pub fn reviews(self, stop: &AtomicBool) -> Result<ReviewList> {
        let mut list = ReviewList::default();
        for source in self.sources {
            ensure!(!stop.load(Ordering::Relaxed), "已取消");
            let doc = Document::load_mem_with_options(
                &source.bytes,
                lopdf::LoadOptions::with_max_decompressed_size(64 * 1024 * 1024),
            )
            .context("无法读取 PDF 批注")?;
            ensure!(
                !doc.is_encrypted() && doc.encryption_state.is_none(),
                "加密 PDF 暂不支持批注列表"
            );
            let ids = doc.page_iter().take(50_001).collect::<Vec<_>>();
            let scan = review::Reader::new(&doc, self.editable);
            for key in source.pages {
                ensure!(!stop.load(Ordering::Relaxed), "已取消");
                let Some(&id) = ids.get(key.ordinal).filter(|_| key.copyable) else {
                    list.partial = true;
                    continue;
                };
                scan.page(&mut list, key.page, id, key.turns, key.notes);
                if list.full() {
                    break;
                }
            }
            if list.full() {
                break;
            }
        }
        list.entries.sort_by_key(|it| it.page);
        Ok(list)
    }

    /// Share the bounded, thread-safe source snapshot used by PDF search.
    pub fn outline(self, stop: &AtomicBool) -> Result<Outline> {
        let mut result = Outline::default();
        for source in self.sources {
            ensure!(!stop.load(Ordering::Relaxed), "已取消");
            let doc = Document::load_mem_with_options(
                &source.bytes,
                lopdf::LoadOptions::with_max_decompressed_size(64 * 1024 * 1024),
            )
            .context("无法读取 PDF 书签")?;
            ensure!(
                !doc.is_encrypted() && doc.encryption_state.is_none(),
                "加密 PDF 暂不支持书签导航"
            );
            let ids = doc.page_iter().take(50_001).collect::<Vec<_>>();
            let mut order = HashMap::new();
            for key in &source.pages {
                if let Some(&id) = ids.get(key.ordinal) {
                    order.entry(id).or_insert(key.page);
                }
            }
            let remaining = navigation::LIMIT - result.bookmarks.len();
            let outline = navigation::collect(&doc, &order, stop, remaining)?;
            result.partial |= outline.partial;
            result.bookmarks.extend(outline.bookmarks);
            if result.bookmarks.len() == navigation::LIMIT {
                break;
            }
        }
        Ok(result)
    }
}

#[derive(Clone, Debug)]
pub struct SearchHit {
    pub page: usize,
    pub rects: Vec<[f32; 4]>,
    item: Option<Arc<Item>>,
    range: Range<usize>,
}

impl SearchHit {
    pub fn object(&self) -> Option<Id> {
        self.item.as_ref().map(|it| it.id)
    }
    pub fn editable(&self) -> bool {
        self.item.is_some()
    }
    pub fn start(&self) -> usize {
        self.range.start
    }

    /// The three slices share the original text object. In particular the
    /// highlighted text is the actual PDF spelling, not the folded query.
    pub fn context(&self) -> Option<(&str, &str, &str)> {
        let Content::Text(text) = &self.item.as_ref()?.content else {
            return None;
        };
        Some((
            text.get(..self.range.start)?,
            text.get(self.range.clone())?,
            text.get(self.range.end..)?,
        ))
    }
}

#[derive(Default, Debug)]
pub struct SearchResults {
    pub hits: Vec<SearchHit>,
    pub limited: bool,
}

#[derive(Copy, Clone, Debug)]
pub enum ReplaceScope<'a> {
    One(usize),
    Page(usize),
    All,
    Checked(&'a [bool]),
}

impl ReplaceScope<'_> {
    pub fn contains(self, index: usize, page: usize) -> bool {
        match self {
            Self::One(i) => i == index,
            Self::Page(p) => p == page,
            Self::All => true,
            Self::Checked(selected) => selected.get(index) == Some(&true),
        }
    }
}

#[derive(Default, Debug)]
pub struct ReplaceReport {
    pub replaced: usize,
    pub skipped: usize,
    pub unchanged: usize,
}

/// Retain valid UTF-8 boundaries when lowercase mapping expands a character
/// or changes its byte length. Do not replace just part of an expanded scalar.
struct Matcher {
    query: String,
    sensitive: bool,
}

impl Matcher {
    fn new(query: &str, sensitive: bool) -> Self {
        let mut folded = String::with_capacity(query.len());
        for ch in query.chars() {
            Self::fold(&mut folded, ch, sensitive);
        }
        Self {
            query: folded,
            sensitive,
        }
    }

    // Some Quartz PDFs map ordinary Chinese glyphs to Kangxi radicals or
    // halfwidth punctuation. Fold just these and common Latin ligatures,
    // retaining original byte boundaries for replacement. Never normalise
    // the PDF string itself, or match part of an expanded glyph.
    fn fold(output: &mut String, ch: char, sensitive: bool) {
        let mut push = |c: char| {
            if sensitive {
                output.push(c);
            } else {
                output.extend(c.to_lowercase());
            }
        };
        match ch {
            '\u{2e80}'..='\u{2fdf}'
            | '\u{f900}'..='\u{faff}'
            | '\u{ff61}'..='\u{ff65}'
            | '\u{fb00}'..='\u{fb06}' => {
                unicode_normalization::char::decompose_compatible(ch, push)
            }
            _ => push(ch),
        }
    }

    fn ranges(&self, text: &str, max: usize) -> Vec<Range<usize>> {
        if text.is_ascii() {
            let lower;
            let source = if self.sensitive {
                text
            } else {
                lower = text.to_ascii_lowercase();
                &lower
            };
            return source
                .match_indices(&self.query)
                .take(max)
                .map(|(i, s)| i..i + s.len())
                .collect();
        }
        let mut folded = String::with_capacity(text.len());
        let mut offsets = Vec::new();
        for (i, ch) in text.char_indices() {
            offsets.push((folded.len(), i));
            Self::fold(&mut folded, ch, self.sensitive);
        }
        offsets.push((folded.len(), text.len()));
        let original = |i: usize| {
            offsets
                .binary_search_by_key(&i, |p| p.0)
                .ok()
                .map(|k| offsets[k].1)
        };
        folded
            .match_indices(&self.query)
            .filter_map(|(i, s)| Some(original(i)?..original(i + s.len())?))
            .take(max)
            .collect()
    }
}

fn placed(item: &Item, legacy: bool) -> Option<Vec<Glyph>> {
    let Content::Text(text) = &item.content else {
        return None;
    };
    let [x, y, w, h] = item.rect;
    let step = item.size * f32::from(item.style.leading) / 100.;
    let lines = objects::text_advances(text, item.size, w, item.style, legacy).ok()?;
    if lines.len() as f32 * step > h + 0.2 {
        return None;
    }
    let mut output = Vec::new();
    for (n, (bytes, width, ends)) in lines.into_iter().enumerate() {
        let left = x + layout::offset(item.style, w, width);
        let top = y + n as f32 * step + (step - item.size) * 0.5;
        let mut prev = 0.;
        for ((i, ch), end) in text[bytes.clone()].char_indices().zip(ends) {
            output.push(Glyph {
                end: bytes.start + i + ch.len_utf8(),
                rect: [left + prev, top, end - prev, item.size],
            });
            prev = end;
        }
    }
    Some(output)
}

fn boxes(glyphs: &[Glyph], range: Range<usize>, fallback: [f32; 4]) -> Vec<[f32; 4]> {
    let first = glyphs.partition_point(|g| g.end <= range.start);
    let mut boxes: Vec<[f32; 4]> = vec![];
    for g in &glyphs[first..] {
        let [x, y, w, h] = g.rect;
        if let Some(prev) = boxes.last_mut()
            && (prev[1] - y).abs() < 0.25
            && (prev[3] - h).abs() < 0.25
        {
            let right = (x + w).max(prev[0] + prev[2]);
            prev[0] = prev[0].min(x);
            prev[2] = right - prev[0];
        } else {
            boxes.push(g.rect);
        }
        if g.end >= range.end {
            break;
        }
    }
    if boxes.is_empty() {
        boxes.push(fallback)
    }
    boxes
}

#[test]
fn search_keeps_original_byte_ranges_across_compatibility_glyphs() {
    let text = "样例⽇⽤､ﬁ｡A";
    let r = Matcher::new("日用、fi。A", true).ranges(text, 10);
    assert_eq!(r.len(), 1);
    assert_eq!(&text[r[0].clone()], "⽇⽤､ﬁ｡A");
    assert!(Matcher::new("i", false).ranges("ﬁ", 1).is_empty());
    assert!(Matcher::new("a", true).ranges(text, 1).is_empty());
    assert_eq!(Matcher::new("FI。a", false).ranges(text, 1).len(), 1);
}

impl SearchResults {
    fn add(
        &mut self,
        matcher: &Matcher,
        page: usize,
        item: Item,
        geometry: impl FnOnce(&Item) -> Option<Vec<Glyph>>,
    ) -> bool {
        let Content::Text(text) = &item.content else {
            return true;
        };
        let ranges = matcher.ranges(text, LIMIT + 1 - self.hits.len());
        if ranges.is_empty() {
            return true;
        }
        let glyphs = geometry(&item).unwrap_or_default();
        let fallback = item.rect;
        self.record(page, item, ranges, |r| boxes(&glyphs, r, fallback));
        !self.limited
    }

    fn record(
        &mut self,
        page: usize,
        item: Item,
        ranges: Vec<Range<usize>>,
        mut locate: impl FnMut(Range<usize>) -> Vec<[f32; 4]>,
    ) -> Range<usize> {
        let first = self.hits.len();
        let item = Arc::new(item);
        for range in ranges {
            if self.hits.len() >= LIMIT {
                self.limited = true;
                break;
            }
            let rects = locate(range.clone());
            self.hits.push(SearchHit {
                page,
                rects,
                item: Some(item.clone()),
                range,
            });
        }
        first..self.hits.len()
    }

    fn readonly(&mut self, page: usize, n: usize) {
        for _ in 0..n {
            if self.hits.len() >= LIMIT {
                self.limited = true;
                break;
            }
            self.hits.push(SearchHit {
                page,
                rects: vec![],
                item: None,
                range: 0..0,
            });
        }
    }

    pub fn editable_count(&self, page: Option<usize>) -> usize {
        self.hits
            .iter()
            .filter(|h| h.editable() && page.is_none_or(|p| h.page == p))
            .count()
    }
}

impl SearchSource {
    /// Reopen each source once on the worker. An assembled PDF may contain
    /// duplicated, reordered and interleaved pages from different files.
    pub(crate) fn comparison_pdf(self, stop: &AtomicBool) -> Result<Pdf> {
        let mut pages = Vec::new();
        for source in self.sources {
            ensure!(!stop.load(Ordering::Relaxed), "已取消比对");
            let native = transaction::reopen(source.bytes)?;
            for key in source.pages {
                ensure!(!stop.load(Ordering::Relaxed), "已取消比对");
                let mut page = native
                    .pages
                    .get(key.ordinal)
                    .context("无法定位 PDF 页面")?
                    .clone();
                ensure!(page.copyable(), "PDF 第 {} 页不允许提取文字", key.page + 1);
                page.turns = key.turns;
                page.notes = key.notes;
                pages.push((key.page, page));
            }
        }
        pages.sort_unstable_by_key(|(index, _)| *index);
        Ok(Pdf {
            pages: pages.into_iter().map(|(_, page)| page).collect(),
        })
    }

    /// May be called from a background thread. Match every occurrence in a
    /// supported text object; still report native page text and annotations
    /// when there is no safe underlying operand to edit.
    pub fn find(
        self,
        query: &str,
        sensitive: bool,
        cancelled: &AtomicBool,
    ) -> Result<SearchResults> {
        let mut result = SearchResults::default();
        if query.is_empty() {
            return Ok(result);
        }
        ensure!(query.len() <= 64 * 1024, "查找内容过长");
        let matcher = Matcher::new(query, sensitive);
        for source in self.sources {
            if cancelled.load(Ordering::Relaxed) || result.limited {
                break;
            }
            let doc = self
                .editable
                .then(|| page::open(&source.bytes).ok())
                .flatten();
            let native = transaction::reopen(source.bytes)?;
            let ids = doc
                .as_ref()
                .map(|d| {
                    d.page_iter()
                        .take(native.pages.len() + 1)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            for key in source.pages {
                if cancelled.load(Ordering::Relaxed) || result.limited {
                    break;
                }
                let p = native.pages.get(key.ordinal).context("无法定位 PDF 页面")?;
                let i = key.page;
                let start = result.hits.len();
                if p.copyable()
                    && ids.len() == native.pages.len()
                    && let (Some(d), Some(&id)) = (&doc, ids.get(key.ordinal))
                    && let Ok(space) = Space::read(d, id, key.turns)
                    && let Ok(texts) = objects::scan_text_with_layout(d, id, space)
                {
                    let scanned = result.originals(d, id, space, &matcher, i, cancelled);
                    if scanned.is_err() || cancelled.load(Ordering::Relaxed) {
                        result.hits.truncate(start);
                        result.limited = false;
                        if cancelled.load(Ordering::Relaxed) {
                            break;
                        }
                    }
                    if !result.limited {
                        for (it, legacy) in texts {
                            if !result.add(&matcher, i, it, |it| placed(it, legacy)) {
                                break;
                            }
                        }
                    }
                }
                if result.limited {
                    break;
                }
                let n = result.hits.len() - start;
                if p.copyable() {
                    let visible = matcher.ranges(p.text(), LIMIT + 1 - start).len();
                    result.readonly(i, visible.saturating_sub(n));
                    for text in p.existing_notes() {
                        result
                            .readonly(i, matcher.ranges(text, LIMIT + 1 - result.hits.len()).len());
                    }
                }
                for note in key.notes {
                    result.readonly(
                        i,
                        matcher
                            .ranges(&note.text, LIMIT + 1 - result.hits.len())
                            .len(),
                    );
                }
            }
        }
        // Visual reading order, independent of the order of commands in a PDF.
        result.hits.sort_by(|a, b| {
            let pos = |h: &SearchHit| h.rects.first().map_or([f32::MAX; 2], |r| [r[1], r[0]]);
            let [ay, ax] = pos(a);
            let [by, bx] = pos(b);
            a.page
                .cmp(&b.page)
                .then(ay.total_cmp(&by))
                .then(ax.total_cmp(&bx))
                .then(a.start().cmp(&b.start()))
        });
        Ok(result)
    }
}

impl Pdf {
    // Preflight all backing files before materializing the first one. A
    // repeated or reordered page only contributes its source's size once.
    pub(crate) fn checked_source_pages(&self) -> Result<Vec<Vec<usize>>> {
        let mut groups: Vec<Vec<usize>> = Vec::new();
        let mut seen = HashMap::new();
        let mut budget = crate::pdf_source::MAX_EDIT_BYTES;
        for (page, p) in self.pages.iter().enumerate() {
            let key = Rc::as_ptr(&p.src);
            let index = match seen.get(&key) {
                Some(&i) => i,
                None => {
                    budget = budget
                        .checked_sub(p.src.len)
                        .context("PDF 源文件合计超过 256 MiB，无法载入全文")?;
                    let i = groups.len();
                    groups.push(Vec::new());
                    seen.insert(key, i);
                    i
                }
            };
            groups[index].push(page);
        }
        Ok(groups)
    }

    pub fn search_source(&self) -> Result<SearchSource> {
        let mut sources = Vec::new();
        for group in self.checked_source_pages()? {
            let src = self.pages[group[0]].source_bytes()?;
            let mut bytes = Vec::new();
            bytes
                .try_reserve_exact(src.len())
                .context("读取 PDF 的内存不足")?;
            bytes.extend_from_slice(src);
            let pages = group
                .into_iter()
                .map(|page| {
                    let p = &self.pages[page];
                    PageKey {
                        page,
                        ordinal: p.ordinal(),
                        turns: p.turns,
                        copyable: p.copyable(),
                        notes: p.notes.clone(),
                    }
                })
                .collect();
            sources.push(Input { bytes, pages });
        }
        Ok(SearchSource {
            sources,
            editable: self.editable(),
        })
    }
}

struct Replacements {
    item: Arc<Item>,
    ranges: Vec<Range<usize>>,
}

impl Pdf {
    /// An empty replacement removes only the matching characters. Empty runs
    /// are removed from the content stream rather than covered by rectangles.
    pub fn replace_text(
        &mut self,
        results: &SearchResults,
        scope: ReplaceScope<'_>,
        replacement: &str,
    ) -> Result<ReplaceReport> {
        ensure!(self.editable(), "此 PDF 限制编辑");
        ensure!(
            !replacement.contains('\0') && replacement.len() <= 256 * 1024,
            "替换文字无效或过长"
        );
        ensure!(
            !results.limited || matches!(scope, ReplaceScope::One(_)),
            "匹配超过 10,000 处，请缩小查找范围再批量替换"
        );
        if let ReplaceScope::One(i) = scope {
            ensure!(
                results.hits.get(i).is_some_and(SearchHit::editable),
                "当前结果是只读内容，无法直接替换"
            );
        }
        if let ReplaceScope::Checked(mask) = scope {
            ensure!(mask.len() == results.hits.len(), "结果已变化，请重新选择");
            ensure!(mask.contains(&true), "请选择要替换的内容");
            ensure!(
                mask.iter()
                    .zip(&results.hits)
                    .all(|(&yes, hit)| !yes || hit.editable()),
                "所选结果含只读内容，无法替换"
            );
        }
        let mut report = ReplaceReport::default();
        let mut pages = BTreeMap::<usize, Vec<Replacements>>::new();
        let mut slots = HashMap::new();
        let mut budget = 32 * 1024 * 1024usize;
        for (index, hit) in results.hits.iter().enumerate() {
            if !scope.contains(index, hit.page) {
                continue;
            }
            let Some(item) = &hit.item else {
                report.skipped += 1;
                continue;
            };
            let Content::Text(text) = &item.content else {
                bail!("目标文字已变化，请重新查找")
            };
            let old = text
                .get(hit.range.clone())
                .context("查找范围已变化")
                .context(EditPage(hit.page))?;
            if old == replacement {
                report.unchanged += 1;
                continue;
            }
            budget = budget
                .checked_sub(replacement.len())
                .context("替换后的数据量过大，请缩小查找范围")
                .context(EditPage(hit.page))?;
            let page = pages.entry(hit.page).or_default();
            let slot = *slots.entry((hit.page, item.id)).or_insert_with(|| {
                page.push(Replacements {
                    item: item.clone(),
                    ranges: Vec::new(),
                });
                page.len() - 1
            });
            page[slot].ranges.push(hit.range.clone());
            report.replaced += 1;
        }
        if report.replaced == 0 {
            return Ok(report);
        }
        let mut changes = Vec::with_capacity(pages.len());
        for (page, items) in pages {
            let mut edits = Vec::with_capacity(items.len());
            for Replacements { item, mut ranges } in items {
                let Content::Text(text) = &item.content else {
                    bail!("无法替换非文字对象")
                };
                ranges.sort_unstable_by_key(|r| r.start);
                let mut output = String::with_capacity(text.len());
                let mut pos = 0;
                for range in ranges {
                    ensure!(pos <= range.start, "替换位置重叠，请重新查找");
                    output.push_str(&text[pos..range.start]);
                    output.push_str(replacement);
                    pos = range.end;
                    if output.len() > 256 * 1024 {
                        return Err(anyhow::anyhow!("替换后的文字过长")).context(EditPage(page));
                    }
                }
                output.push_str(&text[pos..]);
                let after = (!output.trim().is_empty()).then(|| Item {
                    content: Content::Text(output),
                    ..(*item).clone()
                });
                edits.push(Change {
                    id: Some(item.id),
                    after,
                    matched: Some(item),
                });
            }
            changes.push((page, edits));
        }
        self.transaction(&mut changes, true)?;
        Ok(report)
    }
}
