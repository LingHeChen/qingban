//! Native text positions are indexed by UTF-16 units. A selection must never
//! split a surrogate pair, combining mark, or multi-codepoint grapheme.
use super::*;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

type BoxPt = [f32; 4];

struct Glyph {
    byte: usize,
    bounds: Option<BoxPt>,
    line_start: bool,
}

/// A lazily built, zoom-independent map for one displayed revision of one page.
pub struct PageText {
    source: Page,
    raw: String,
    glyphs: Vec<Glyph>,
    turns: i32,
}

fn union([x, y, w, h]: BoxPt, [l, t, a, b]: BoxPt) -> BoxPt {
    let (left, top) = (x.min(l), y.min(t));
    [
        left,
        top,
        (x + w).max(l + a) - left,
        (y + h).max(t + b) - top,
    ]
}

fn visible([x, y, w, h]: BoxPt, [width, height]: [f32; 2]) -> Option<BoxPt> {
    if ![x, y, w, h].iter().all(|v| v.is_finite()) {
        return None;
    }
    let (l, t) = (x.max(0.), y.max(0.));
    let (w, h) = ((x + w).min(width) - l, (y + h).min(height) - t);
    (w > 0.01 && h > 0.01).then_some([l, t, w, h])
}

// PDF text streams do not always include a newline between columns, or
// even between two lines. Use the same visual runs for marking and picking.
fn same_run(a: BoxPt, b: BoxPt, turns: i32) -> bool {
    let (along, across) = if turns % 2 == 0 { (0, 1) } else { (1, 0) };
    let gap = |i: usize| a[i].max(b[i]) - (a[i] + a[i + 2]).min(b[i] + b[i + 2]);
    let size = a[across + 2].max(b[across + 2]);
    let small = a[across + 2].min(b[across + 2]);
    gap(across) < -0.25 * small && gap(along) < 1.3 * size
}

impl Page {
    pub fn selectable_text(&self) -> Result<PageText> {
        ensure!(self.copyable(), "此 PDF 不允许提取文字");
        let (raw, rects, turns) = self.character_rects()?;
        let size = self.size();
        let mut glyphs = Vec::new();
        let mut start = 0;
        let mut run = None;
        // PDFKit can inject a newline into page.string without consuming a
        // characterBoundsAtIndex slot. Only realign when both the missing
        // slots at the end and a visible new run at the break confirm it.
        let missing = if cfg!(target_os = "macos") {
            rects
                .iter()
                .rev()
                .take_while(|&&r| r == [0.; 4])
                .count()
                .saturating_sub(raw[raw.trim_end().len()..].encode_utf16().count())
        } else {
            0
        };
        let mut synthetic = 0;
        for (byte, g) in raw.grapheme_indices(true) {
            let mut end = start + g.encode_utf16().count();
            let boxes = rects.get(start..end).context("文字位置与内容不一致")?;
            let bounds = if g.trim().is_empty() {
                None
            } else {
                boxes.iter().filter_map(|&r| visible(r, size)).reduce(union)
            };
            if g.contains(['\r', '\n', '\u{2028}', '\u{2029}']) {
                if synthetic < missing
                    && boxes.len() == 1
                    && let Some(next) = visible(boxes[0], size)
                    && run.is_some_and(|a| !same_run(a, next, turns))
                {
                    synthetic += 1;
                    end = start;
                }
                run = None;
            }
            let line_start = bounds.is_some_and(|b| {
                if let Some(a) = run
                    && same_run(a, b, turns)
                {
                    run = Some(union(a, b));
                    false
                } else {
                    run = Some(b);
                    true
                }
            });
            glyphs.push(Glyph {
                byte,
                bounds,
                line_start,
            });
            start = end;
        }
        ensure!(start + synthetic == rects.len(), "文字位置与内容不一致");
        Ok(PageText {
            source: self.clone(),
            raw,
            glyphs,
            turns,
        })
    }
}

impl PageText {
    /// Taking the page clone keeps the source alive without retaining decoded
    /// image data. An old range cannot silently attach to a replaced page.
    pub fn matches(&self, page: &Page) -> bool {
        page.copyable()
            && Rc::ptr_eq(&self.source.src, &page.src)
            && self.source.index == page.index
            && self.source.turns == page.turns
    }

    pub fn all(&self) -> Range<usize> {
        0..self.glyphs.len()
    }

    pub fn text(&self, span: Range<usize>) -> &str {
        if span.is_empty() || span.end > self.glyphs.len() {
            return "";
        }
        let end = self.glyphs.get(span.end).map_or(self.raw.len(), |g| g.byte);
        &self.raw[self.glyphs[span.start].byte..end]
    }

    /// The press must land near actual text. The release may be in an empty
    /// margin, so dragging to the end of a line or backwards remains possible.
    pub fn nearest(&self, [x, y]: [f32; 2], margin: bool) -> Option<usize> {
        let mut best = None;
        let mut line_distance = f32::INFINITY;
        let mut distance = f32::INFINITY;
        for (i, g) in self.glyphs.iter().enumerate() {
            let Some([l, t, w, h]) = g.bounds else {
                continue;
            };
            let dx = (x - (l + w * 0.5)).abs();
            let dy = (y - (t + h * 0.5)).abs();
            let d = (dx - w * 0.5).max(0.).powi(2) + (dy - h * 0.5).max(0.).powi(2);
            if !margin && d > (w.max(h) * 0.3).clamp(1.5, 5.).powi(2) {
                continue;
            }
            // Past the end of a short line, stay on that line instead of
            // extending into a longer line below it. Allow tiny diacritics.
            let cross = if !margin {
                0.
            } else if self.turns % 2 == 0 {
                (dy - 0.6 * h).max(0.)
            } else {
                (dx - 0.6 * w).max(0.)
            };
            // Prefer the closest centre within overlapping glyph boxes.
            let score = d + (dx * dx + dy * dy) * 0.0001;
            if cross < line_distance || cross == line_distance && score < distance {
                best = Some(i);
                line_distance = cross;
                distance = score;
            }
        }
        best
    }

    pub fn word_at(&self, point: [f32; 2]) -> Option<Range<usize>> {
        Some(self.word(self.nearest(point, false)?))
    }

    /// A contiguous visual line around a hit-tested grapheme, excluding
    /// separator whitespace, hard breaks and adjacent text columns.
    pub fn line(&self, index: usize) -> Range<usize> {
        if self.glyphs.get(index).is_none_or(|g| g.bounds.is_none()) {
            return 0..0;
        }
        let start = self.glyphs[..=index]
            .iter()
            .rposition(|g| g.line_start)
            .unwrap_or(index);
        let mut end = index + 1;
        for (i, g) in self.glyphs.iter().enumerate().skip(end) {
            if g.line_start {
                break;
            }
            if g.bounds.is_some() {
                end = i + 1;
            }
        }
        start..end
    }

    /// The shared word segmenter works in UTF-8 bytes. Snap both ends back
    /// outwards to full graphemes and never join words across columns.
    pub fn word(&self, index: usize) -> Range<usize> {
        let line = self.line(index);
        if line.is_empty() {
            return line;
        }
        let first = self.glyphs[line.start].byte;
        let word = crate::word_range(self.text(line), self.glyphs[index].byte - first);
        let left = self
            .glyphs
            .partition_point(|g| g.byte <= first + word.start)
            .saturating_sub(1);
        let right = self.glyphs.partition_point(|g| g.byte < first + word.end);
        left.min(index)..right.max(index + 1)
    }

    /// One rectangle per contiguous text run. A soft line break or a gap
    /// across columns also splits the highlight even without an explicit LF.
    pub fn rects(&self, span: Range<usize>) -> Vec<BoxPt> {
        let mut runs: Vec<BoxPt> = Vec::new();
        for g in self.glyphs.get(span).unwrap_or_default() {
            let Some(b) = g.bounds else { continue };
            if !g.line_start
                && let Some(a) = runs.last_mut()
            {
                *a = union(*a, b);
            } else {
                runs.push(b);
            }
        }
        runs
    }
}
