//! Conservative, format-independent observations, not semantic PDF tags.
//! A grid needs intersecting rules in both directions. Never turn a missing
//! Word tag into a deletion on the PDF side.
use super::{Layout, Raster};

fn broad_fills(img: &Raster) -> Vec<u32> {
    // Sample the raster at regular intervals. A dominant color must cover
    // a majority of each scanline and persist vertically. Do not assign
    // table row counts to arbitrary rectangles or anti-aliased text.
    let [w, h] = img.size;
    let step = (w / 128).max(1);
    let mut fills = Vec::new();
    let mut previous = None;
    let mut height = 0;
    for row in img.rgba.chunks_exact(w * 4).step_by(3) {
        let samples = row.chunks_exact(4).step_by(step);
        let mut candidate = [0; 3];
        let mut votes = 0;
        for p in samples.clone() {
            if votes == 0 {
                candidate.copy_from_slice(&p[..3]);
            }
            if p[..3] == candidate {
                votes += 1;
            } else {
                votes -= 1;
            }
        }
        let dominant = votes > 0
            && candidate.iter().any(|&c| c < 248)
            && samples.filter(|p| p[..3] == candidate).count() * 2 > w.div_ceil(step);
        if !dominant {
            height = 0;
            previous = None;
            continue;
        }
        let color = u32::from_be_bytes([0, candidate[0], candidate[1], candidate[2]]);
        if previous != Some(color) {
            previous = Some(color);
            height = 0;
        }
        height += 3;
        if height >= (h / 125).max(6) && fills.last() != Some(&color) {
            fills.push(color);
            if fills.len() == 24 {
                break;
            }
        }
    }
    fills
}

fn runs(counts: &[usize], threshold: usize, space: usize) -> Vec<(usize, usize)> {
    let mut ranges: Vec<(usize, usize)> = vec![];
    for (i, &n) in counts.iter().enumerate() {
        if n < threshold {
            continue;
        }
        if let Some(last) = ranges.last_mut()
            && i <= last.1 + space
        {
            last.1 = i + 1;
        } else {
            ranges.push((i, i + 1));
        }
    }
    ranges
}

pub(super) fn measure(img: &Raster) -> Layout {
    let [w, h] = img.size;
    if w < 32 || h < 32 {
        return Layout::default();
    }
    let fills = broad_fills(img);
    let mut xink = vec![0; w];
    let mut yink = vec![0; h];
    let mut rules: Vec<(usize, usize, usize)> = vec![];
    for (y, row) in img.rgba.chunks_exact(w * 4).enumerate() {
        let (mut start, mut end) = (0, 0);
        for (x, px) in row.chunks_exact(4).enumerate() {
            if px[0].min(px[1]).min(px[2]) >= 200 {
                continue;
            }
            xink[x] += 1;
            yink[y] += 1;
            if x > end + 1 {
                if end - start > w / 5 {
                    rules.push((y, start, end));
                }
                start = x;
            }
            end = x + 1;
        }
        if end - start > w / 5 {
            rules.push((y, start, end));
        }
    }
    let ys = runs(&yink, (w / 360).max(2), (h / 95).max(3));
    let xs = runs(&xink, (h / 360).max(2), w / 35);
    let (Some(&(t, _)), Some(&(_, b)), Some(&(l, _)), Some(&(_, r))) =
        (ys.first(), ys.last(), xs.first(), xs.last())
    else {
        return Layout {
            fills,
            ..Default::default()
        };
    };
    let mut info = Layout {
        fills,
        bounds: Some([
            l * 1000 / w,
            t * 1000 / h,
            (w - r) * 1000 / w,
            (h - b) * 1000 / h,
        ]),
        bands: ys.len(),
        columns: xs.iter().filter(|(a, b)| b - a > w / 8).count(),
        header: t < h / 10 && ys[0].1 < h / 6,
        footer: b > h * 9 / 10 && ys.last().unwrap().0 > h * 5 / 6,
        ..Default::default()
    };
    // Collapse the thickness of each rule. Group lines with the same extent.
    let mut groups: Vec<(usize, usize, Vec<usize>)> = vec![];
    for (y, x, z) in rules {
        if let Some((_, _, rows)) = groups.iter_mut().rev().find(|(a, b, rows)| {
            x.abs_diff(*a) <= 4 && z.abs_diff(*b) <= 4 && y - rows.last().unwrap() <= h / 3
        }) {
            if y - rows.last().unwrap() > 4 {
                rows.push(y);
            }
        } else if groups.len() < 96 {
            groups.push((x, z, vec![y]));
        }
    }
    let mut budget = 4 * w * h;
    for (x, z, rows) in groups {
        if rows.len() < 3 {
            continue;
        }
        let (y1, y2) = (rows[0], *rows.last().unwrap());
        let span = y2 - y1;
        if span < 16 || span * (z - x) > budget {
            continue;
        }
        budget -= span * (z - x);
        let mut vertical = vec![0; z - x];
        for row in img.rgba[y1 * w * 4..y2 * w * 4].chunks_exact(w * 4) {
            for (n, p) in vertical.iter_mut().zip(row[x * 4..z * 4].chunks_exact(4)) {
                *n += usize::from(p[0].min(p[1]).min(p[2]) < 200);
            }
        }
        let cols = runs(&vertical, span * 8 / 10, 3);
        if (3..=96).contains(&cols.len())
            && cols.iter().all(|(a, b)| b - a <= w / 50)
            && cols[0].0 <= 6
            && cols.last().unwrap().1 + 6 >= z - x
        {
            info.grid.push([rows.len() - 1, cols.len() - 1]);
        }
    }
    info
}
