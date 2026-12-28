//! Layout checks for replacements. Frame sizes include padding and may
//! intentionally overlap; only compare the occupied lines of text.
use super::*;

/// Locations in visible page points, suitable for drawing transient UI
/// warnings without touching the PDF or storing a replacement string.
#[derive(Debug, Clone, Copy)]
pub struct LayoutIssue {
    pub source: Id,
    pub rect: [f32; 4],
    pub conflict: Option<[f32; 4]>,
    overflow: f32,
    horizontal: bool,
}

impl std::fmt::Display for LayoutIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.conflict.is_some() {
            write!(f, "文字会与相邻内容重叠，请缩短文字、调整位置或减小字号")
        } else if self.horizontal {
            write!(
                f,
                "文字超出文本框 {:.1} pt，请加宽文本框或缩小字号",
                self.overflow
            )
        } else {
            write!(
                f,
                "文字超出页面底部 {:.1} pt，请加宽文本框或缩小字号",
                self.overflow
            )
        }
    }
}
impl std::error::Error for LayoutIssue {}

fn overlap(a: [f32; 4], b: [f32; 4]) -> [f32; 2] {
    [0, 1].map(|k| ((a[k] + a[k + 2]).min(b[k] + b[k + 2]) - a[k].max(b[k])).max(0.))
}

pub(super) fn offset(style: TextStyle, width: f32, line: f32) -> f32 {
    (width - line).max(0.)
        * match style.align {
            TextAlign::Left => 0.,
            TextAlign::Center => 0.5,
            TextAlign::Right => 1.,
        }
}

fn ink(item: &Item) -> Vec<[f32; 4]> {
    let Content::Text(text) = &item.content else {
        return vec![];
    };
    let [x, y, width, _] = item.rect;
    if matches!(item.id, Id::Added(_))
        && let Ok(lines) = objects::text_lines(text, item.size, width, item.style)
    {
        let step = item.size * f32::from(item.style.leading) / 100.;
        return lines
            .into_iter()
            .enumerate()
            .filter_map(|(i, (_, w))| {
                (w > 0.).then_some([
                    x + offset(item.style, width, w),
                    y + i as f32 * step + (step - item.size) * 0.5,
                    w,
                    item.size,
                ])
            })
            .collect();
    }
    vec![item.rect]
}

#[derive(Clone, Copy)]
pub(super) struct Original {
    pub baseline: f32,
    pub max_width: f32,
}

/// If a following glyph uses the current cursor it may have no Unicode
/// mapping. Respect its position even when it is not an editable neighbour.
pub(super) fn available(old: &Item, items: &[Item], space: Space, following: bool) -> f32 {
    let [x, _, w, h] = old.rect;
    if following {
        return w;
    }
    let mut max_width = space.size()[0] - x;
    for other in items {
        if other.id == old.id
            || !matches!(
                other.content,
                Content::Text(_) | Content::EmbeddedImage { .. } | Content::Image(_)
            )
        {
            continue;
        }
        let [ox, _, _, oh] = other.rect;
        if ox >= x + w - 0.25 && overlap(old.rect, other.rect)[1] > 0.3 * oh.min(h) {
            max_width = max_width.min((ox - x - (old.size * 0.05).min(1.)).max(w));
        }
    }
    max_width
}

/// Preserve an untouched textbox's alignment and wrapping. On an original
/// text run, grow only as far as the next column when a new font is required.
pub(super) fn fit(
    old: &Item,
    new: &mut Item,
    source: Option<Original>,
    space: Space,
) -> Result<()> {
    let Content::Text(text) = &new.content else {
        return Ok(());
    };
    if source.is_none()
        && old.content == new.content
        && old.style == new.style
        && old.size == new.size
        && old.rect[2..] == new.rect[2..]
    {
        return Ok(());
    }
    let [_, ph] = space.size();
    let [x, mut y, mut w, h] = new.rect;
    if let Some(Original {
        baseline,
        max_width,
    }) = source
    {
        if y == old.rect[1] {
            let leading = f32::from(new.style.leading) / 100.;
            y = (baseline - new.size * (0.375 + 0.5 * leading)).max(0.);
        }
        if w == old.rect[2]
            && h == old.rect[3]
            && x == old.rect[0]
            && new.style.align == TextAlign::Left
        {
            // Small differences in full-width CJK advances would otherwise
            // push the final character onto the next line in tight tables.
            // Keep the original point size and baseline. Only adjust advances
            // for a close fit, never squeeze arbitrary long replacements.
            if old.size == new.size && old.style == new.style && !text.contains('\n') {
                let [natural, height] =
                    text_size_with_style(text, new.size, (w / 0.98).min(50000.), new.style)?;
                let step = new.size * f32::from(new.style.leading) / 100.;
                if height <= step + 0.01 && natural > w && natural * 0.98 <= w {
                    new.style.width_per_mille =
                        (1000. * w / natural).floor().clamp(980., 1000.) as u16;
                }
            }
            let [width, _] = text_size_with_style(text, new.size, max_width, new.style)?;
            w = w.max(width).min(max_width);
        }
    }
    let [width, height] = text_size_with_style(text, new.size, w, new.style)?;
    if width > w + 0.05 || y + height > ph + 0.02 {
        let horizontal = width > w + 0.05;
        bail!(LayoutIssue {
            source: old.id,
            rect: [x, y, w, h.max(height).min(ph - y)],
            conflict: None,
            overflow: if horizontal {
                width - w
            } else {
                y + height - ph
            },
            horizontal,
        })
    }
    new.rect = [x, y, w, h.max(height).min(ph - y)];
    new.check(space)
}

/// Ignore intentional pre-existing overlap, but reject a newly covered
/// neighbouring line or cell. Text may legitimately sit on top of pictures.
pub(super) fn guard(before: &[Item], after: &[Item], changes: &[Change]) -> Result<()> {
    use std::collections::HashMap;
    let old: HashMap<_, _> = before.iter().map(|item| (item.id, item)).collect();
    let targets: HashMap<_, _> = changes
        .iter()
        .filter_map(|c| {
            let item = c.after.as_ref()?;
            if !matches!(item.content, Content::Text(_)) {
                return None;
            }
            Some((item.id, c.id?))
        })
        .collect();
    if targets.is_empty() {
        return Ok(());
    }
    let mut new_ink = HashMap::new();
    for item in after {
        let Some(previous) = targets.get(&item.id).and_then(|key| old.get(key)) else {
            continue;
        };
        let [x, y, w, h] = item.rect;
        let [px, py, pw, ph] = previous.rect;
        let is_inside =
            x >= px - 0.05 && y >= py - 0.05 && x + w <= px + pw + 0.05 && y + h <= py + ph + 0.05;
        if is_inside && matches!(item.id, Id::Original(_)) {
            continue;
        }
        for other in after {
            if item.id == other.id || !matches!(other.content, Content::Text(_)) {
                continue;
            }
            let [ow, oh] = overlap(item.rect, other.rect);
            let tolerance = 0.18 * item.size.min(other.size);
            if ow <= 1. || oh <= tolerance {
                continue;
            }
            let lines = new_ink.entry(item.id).or_insert_with(|| ink(item)).clone();
            let neighbors = new_ink.entry(other.id).or_insert_with(|| ink(other));
            let Some(prior) = old.get(targets.get(&other.id).unwrap_or(&other.id)) else {
                continue;
            };
            let prior_ink = ink(previous);
            let prior_neighbors = ink(prior);
            for line in &lines {
                for &near in neighbors.iter() {
                    let [dx, dy] = overlap(*line, near);
                    if dx <= 1. || dy <= tolerance {
                        continue;
                    }
                    let already = prior_ink.iter().any(|&a| {
                        prior_neighbors.iter().any(|&b| {
                            let [ox, oy] = overlap(a, b);
                            ox >= dx - 0.5 && oy >= dy - 0.5
                        })
                    });
                    if !already {
                        bail!(LayoutIssue {
                            source: previous.id,
                            rect: previous.rect,
                            conflict: Some(near),
                            overflow: 0.,
                            horizontal: false
                        })
                    }
                }
            }
        }
    }
    Ok(())
}
