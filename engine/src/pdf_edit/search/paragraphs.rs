//! Search across a soft line break only in a block the editor can reflow.
//! One paragraph must never produce both a paragraph change and a line change
//! in the same transaction.
use super::*;

struct Mark {
    line: Id,
    offset: usize,
    hits: Range<usize>,
}

fn text(item: &Item) -> &str {
    match &item.content {
        Content::Text(value) => value,
        _ => "",
    }
}

// Both sides must contain actual source characters. A separator inferred
// between English words has no glyph of its own.
fn crosses(block: &paragraph::Block, lines: &[Item], range: &Range<usize>) -> bool {
    let mut i = block.offsets.partition_point(|&start| start <= range.start) - 1;
    if range.start >= block.offsets[i] + text(&lines[block.members.start + i]).len() {
        i += 1;
    }
    block
        .offsets
        .get(i + 1)
        .is_some_and(|&next| range.end > next)
}

impl SearchResults {
    fn plan(
        &mut self,
        lines: &[Item],
        matcher: &Matcher,
        page: usize,
        cancelled: &AtomicBool,
    ) -> Vec<Mark> {
        let mut blocks = paragraph::blocks(lines).into_iter().peekable();
        let mut marks = Vec::new();
        let mut row = 0;
        while row < lines.len() && !self.limited && !cancelled.load(Ordering::Relaxed) {
            if let Some(block) = blocks.next_if(|b| b.members.start == row) {
                let ranges = matcher.ranges(text(&block.item), LIMIT + 1);
                if ranges.iter().any(|r| crosses(&block, lines, r)) {
                    let hits = self.record(page, block.item, ranges, |_| Vec::new());
                    let group = &self.hits[hits.clone()];
                    for (i, offset) in block.members.clone().zip(block.offsets) {
                        let end = offset + text(&lines[i]).len();
                        let lo = group.partition_point(|h| h.range.end <= offset);
                        let hi = group.partition_point(|h| h.range.start < end);
                        if lo < hi {
                            marks.push(Mark {
                                line: lines[i].id,
                                offset,
                                hits: hits.start + lo..hits.start + hi,
                            });
                        }
                    }
                    row = block.members.end;
                    continue;
                }
            }
            let line = &lines[row];
            let ranges = matcher.ranges(text(line), LIMIT + 1 - self.hits.len());
            if !ranges.is_empty() {
                let hits = self.record(page, line.clone(), ranges, |_| Vec::new());
                marks.push(Mark {
                    line: line.id,
                    offset: 0,
                    hits,
                });
            }
            row += 1;
        }
        marks
    }

    fn highlight(&mut self, mark: Mark, item: &Item, glyphs: &[Glyph]) {
        let len = text(item).len();
        for hit in &mut self.hits[mark.hits] {
            let start = hit.range.start.saturating_sub(mark.offset);
            let end = (hit.range.end - mark.offset).min(len);
            hit.rects.extend(boxes(glyphs, start..end, item.rect));
        }
    }

    pub(super) fn originals(
        &mut self,
        doc: &Document,
        id: ObjectId,
        space: Space,
        matcher: &Matcher,
        page: usize,
        cancelled: &AtomicBool,
    ) -> Result<()> {
        // One folded scalar cannot span two real lines.
        if matcher.query.chars().nth(1).is_none() {
            return original::find(doc, id, space, |it, geometry| {
                !cancelled.load(Ordering::Relaxed) && self.add(matcher, page, it, |_| geometry)
            });
        }
        let marks = self.plan(&original::scan(doc, id, space)?, matcher, page, cancelled);
        if marks.is_empty() || cancelled.load(Ordering::Relaxed) {
            return Ok(());
        }
        // Discard the page text before measuring. At most one line of glyphs
        // is consumed here, even when the query spans an entire paragraph.
        let mut pending = marks.into_iter().peekable();
        original::find(doc, id, space, |item, geometry| {
            if let Some(mark) = pending.next_if(|m| m.line == item.id) {
                self.highlight(mark, &item, geometry.as_deref().unwrap_or_default());
            }
            pending.peek().is_some() && !cancelled.load(Ordering::Relaxed)
        })?;
        ensure!(
            pending.peek().is_none() || cancelled.load(Ordering::Relaxed),
            "原文位置已变化，请重新查找"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search(lines: [&str; 2], query: &str) -> SearchResults {
        let items = lines
            .into_iter()
            .enumerate()
            .map(|(i, s)| Item {
                id: Id::Original(i),
                content: Content::Text(s.to_owned()),
                color: 0,
                size: 10.,
                style: Default::default(),
                rect: [0., 14. * i as f32, s.chars().count() as f32 * 10., 10.],
            })
            .collect::<Vec<_>>();
        let mut result = SearchResults::default();
        for mark in result.plan(
            &items,
            &Matcher::new(query, true),
            0,
            &AtomicBool::new(false),
        ) {
            let Id::Original(i) = mark.line else {
                unreachable!()
            };
            let glyphs = lines[i]
                .char_indices()
                .enumerate()
                .map(|(n, (at, ch))| Glyph {
                    end: at + ch.len_utf8(),
                    rect: [10. * n as f32, items[i].rect[1], 10., 10.],
                })
                .collect::<Vec<_>>();
            result.highlight(mark, &items[i], &glyphs);
        }
        result
    }

    #[test]
    fn joined_hits_share_one_replacement_target_and_paint_only_the_matched_glyphs() {
        let lines = ["⽇出向东大路走到⽇", "出时光线更好"];
        let found = search(lines, "日出");
        assert_eq!(found.hits.len(), 2);
        let [first, second] = found.hits.as_slice() else {
            unreachable!()
        };
        assert_eq!(first.object(), Some(Id::Paragraph { first: 0, last: 1 }));
        assert!(Arc::ptr_eq(
            first.item.as_ref().unwrap(),
            second.item.as_ref().unwrap()
        ));
        assert_eq!(first.rects, [[0., 0., 20., 10.]]);
        assert_eq!(second.rects, [[80., 0., 10., 10.], [0., 14., 10., 10.]]);
        assert_eq!(
            search(lines, "向东").hits[0].object(),
            Some(Id::Original(0))
        );
        let latin = search(["Bring a paper", "map and water"], "paper map");
        assert_eq!(latin.hits.len(), 1);
        assert_eq!(
            latin.hits[0].rects,
            [[80., 0., 50., 10.], [0., 14., 30., 10.]]
        );
    }
}
