//! Conservative, opt-in paragraph reflow. Keep the actual PDF lines
//! independently selectable. A virtual block is never stored in the file.
use super::*;
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

pub(super) struct Block {
    pub item: Item,
    pub members: Range<usize>,
    pub offsets: Vec<usize>,
}

fn original(item: &Item) -> Option<(usize, &str)> {
    match (&item.id, &item.content) {
        (Id::Original(i), Content::Text(s)) => Some((*i, s)),
        _ => None,
    }
}

// Mark rows whose baseline also contains another field. This keeps tables,
// captions alongside labels and columns out of paragraph recognition,
// including column-first drawing orders. Bound work to O(n log n).
fn separate_rows(items: &[Item]) -> Vec<bool> {
    let mut positions: Vec<_> = items
        .iter()
        .enumerate()
        .filter_map(|(i, it)| {
            original(it)?;
            Some((it.rect[1] + it.rect[3] * 0.5, i))
        })
        .collect();
    positions.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut separate = vec![true; items.len()];
    for pair in positions.windows(2) {
        let (y, a) = pair[0];
        let (ny, b) = pair[1];
        if ny - y < 0.45 * items[a].size.max(items[b].size) {
            separate[a] = false;
            separate[b] = false;
        }
    }
    separate
}

fn prose(item: &Item) -> bool {
    let Some((_, text)) = original(item) else {
        return false;
    };
    let text = text.trim();
    let [_, _, w, h] = item.rect;
    let after_number = text.trim_start_matches(|c: char| c.is_ascii_digit());
    w >= 1.5 * item.size
        && (0.65..=1.55).contains(&(h / item.size))
        && !text.contains(['\t', '\r', '\n'])
        && !text.starts_with([
            '•', '●', '▪', '◦', '◆', '□', '-', '—', '①', '②', '③', '④', '⑤',
        ])
        && (after_number.len() == text.len() || !after_number.starts_with(['.', '、', ')', '）']))
        && text.chars().any(char::is_alphabetic)
}

fn compatible(a: &Item, b: &Item, first: &Item, pitch: f32) -> bool {
    let (Some((i, text)), Some((j, _))) = (original(a), original(b)) else {
        return false;
    };
    let em = first.size;
    let [x, _, w, h] = first.rect;
    let [nx, ny, nw, nh] = b.rect;
    let gap = ny - a.rect[1];
    j == i + 1
        && prose(b)
        && b.color == first.color
        && b.style == first.style
        && (b.size - em).abs() < 0.05
        && (nx - x).abs() <= em * 0.06
        && (nh - h).abs() <= em * 0.08
        && (1.04..=1.86).contains(&(gap / em))
        && (gap - pitch).abs() <= em * 0.075
        && a.rect[2] >= em * 8.
        && a.rect[2] >= w * 0.75
        && nw <= w * 1.25
        && !text.trim_end().ends_with(['：', ':'])
}

fn separator(left: &str, right: &str) -> bool {
    left.ends_with(|c: char| c.is_ascii_alphanumeric() || ",;.!?)".contains(c))
        && right.starts_with(|c: char| c.is_ascii_alphanumeric() || "(".contains(c))
}

pub(super) fn blocks(items: &[Item]) -> Vec<Block> {
    let mut out = Vec::new();
    if items.len() < 2 {
        return out;
    }
    let separate = separate_rows(items);
    let mut start = 0;
    while start + 1 < items.len() {
        let a = &items[start];
        let b = &items[start + 1];
        let pitch = b.rect[1] - a.rect[1];
        if !separate[start] || !separate[start + 1] || !prose(a) || !compatible(a, b, a, pitch) {
            start += 1;
            continue;
        }
        let Some((first, initial)) = original(a) else {
            break;
        };
        let mut text = initial.to_owned();
        let mut offsets = vec![0];
        let mut last = first;
        let mut end = start + 1;
        let mut rect = a.rect;
        while end < items.len()
            && end - start < 32
            && separate[end]
            && compatible(&items[end - 1], &items[end], a, pitch)
        {
            let next = &items[end];
            let Some((n, line)) = original(next) else {
                break;
            };
            if text.len() + line.len() + 1 > 64 * 1024 {
                break;
            }
            if separator(&text, line) {
                text.push(' ')
            }
            offsets.push(text.len());
            text.push_str(line);
            rect[2] = rect[2].max(next.rect[0] + next.rect[2] - rect[0]);
            rect[3] = next.rect[1] + next.rect[3] - rect[1];
            last = n;
            end += 1;
        }
        if last > first {
            out.push(Block {
                item: Item {
                    id: Id::Paragraph { first, last },
                    rect,
                    content: Content::Text(text),
                    style: TextStyle {
                        leading: (pitch * 100. / a.size).round() as u16,
                        ..a.style
                    },
                    ..a.clone()
                },
                members: start..end,
                offsets,
            });
        }
        start = end;
    }
    out
}

impl Pdf {
    /// Offer a paragraph without replacing an original line or changing
    /// the history. Asking for an existing paragraph also verifies its end.
    pub fn paragraph(&self, index: usize, id: Id) -> Option<&Item> {
        let target = match id {
            Id::Original(first) | Id::Paragraph { first, .. } => first,
            _ => return None,
        };
        let items = self.items(index).ok()?;
        let blocks = self
            .pages
            .get(index)?
            .items
            .paragraphs
            .get_or_init(|| blocks(items).into_iter().map(|b| b.item).collect());
        let at =
            blocks.partition_point(|it| matches!(it.id, Id::Paragraph{last,..} if last<target));
        let block = blocks.get(at)?;
        match (id, block.id) {
            (Id::Original(_), Id::Paragraph { first, .. }) if first <= target => Some(block),
            (a, b) if a == b => Some(block),
            _ => None,
        }
    }
}

/// Revalidate the selection against the current stream, not the cached UI.
/// The first line supplies the actual baseline. Remove all following source
/// lines in the same transaction that creates the replacement text object.
pub(super) fn expand(items: &[Item], changes: &mut Vec<Change>) -> Result<()> {
    if !changes
        .iter()
        .any(|c| matches!(c.id, Some(Id::Paragraph { .. })))
    {
        return Ok(());
    }
    let candidates: HashMap<_, _> = blocks(items).into_iter().map(|b| (b.item.id, b)).collect();
    let mut removed = Vec::new();
    for change in changes.iter_mut() {
        let Some(id @ Id::Paragraph { first, .. }) = change.id else {
            continue;
        };
        let block = candidates.get(&id).context("段落已变化，请重新选择文字")?;
        if let Some(expected) = &change.matched {
            ensure!(expected.as_ref() == &block.item, "段落已变化，请重新查找");
        }
        change.matched = None;
        change.id = Some(Id::Original(first));
        if let Some(after) = &mut change.after {
            ensure!(
                after.id == id && matches!(after.content, Content::Text(_)),
                "段落只能替换为文字"
            );
            after.id = Id::Original(first);
        }
        for it in items[block.members.clone()].iter().skip(1) {
            removed.push(Change {
                id: Some(it.id),
                after: None,
                matched: None,
            });
        }
    }
    changes.extend(removed);
    let mut seen = HashSet::new();
    ensure!(
        changes
            .iter()
            .filter_map(|c| c.id)
            .all(|id| seen.insert(id)),
        "段落和单行的修改范围重叠，请重新查找"
    );
    Ok(())
}
