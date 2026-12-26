//! Align pages on unique content first. The longest ordered subsequence
//! separates genuine moves from the offset caused by inserted/deleted pages.
//! For the gaps, use bounded edit distance on thumbnail and text similarity.
use super::*;
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
};
use unicode_normalization::UnicodeNormalization;

struct Fingerprint {
    exact: u64,
    text: Option<u64>,
    words: [u64; 4],
    ink: [u8; 192],
}
fn hash<T: Hash + ?Sized>(value: &T) -> u64 {
    let mut h = DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}
impl Fingerprint {
    fn from_page(p: &Page) -> Result<Self> {
        let [w, h] = p.size();
        let ([nx, ny], raw) = p.render((w * 176. / w.max(h)).round().max(1.) as usize)?;
        let mut ink = [0u32; 192];
        let mut count = [0u32; 192];
        for (y, row) in raw.chunks_exact(4 * nx).enumerate() {
            for (x, px) in row.chunks_exact(4).enumerate() {
                let bin = y * 16 / ny * 12 + x * 12 / nx;
                ink[bin] += 255 - u32::from(*px[..3].iter().min().unwrap());
                count[bin] += 1;
            }
        }
        let ink = std::array::from_fn(|i| (ink[i] / count[i].max(1)) as u8);
        let chars: Vec<_> = p
            .comparison_text()
            .unwrap_or_default()
            .nfkc()
            .filter(|c| !c.is_whitespace())
            .take(16384)
            .collect();
        let mut words = [0u64; 4];
        for token in chars.windows(3).step_by((chars.len() / 112).max(1)) {
            let bit = (hash(token) & 255) as usize;
            words[bit / 64] |= 1 << (bit % 64);
        }
        Ok(Self {
            exact: hash(&((w * 10.) as u32, (h * 10.) as u32, raw, &chars)),
            text: (chars.len() >= 4).then(|| hash(&chars)),
            words,
            ink,
        })
    }
    fn cost(&self, b: &Self) -> u32 {
        if self.exact == b.exact {
            return 0;
        }
        if self.text.is_some() && self.text == b.text {
            return 3;
        }
        let mut total = 0;
        let mut delta = 0;
        for (&a, &b) in self.ink.iter().zip(&b.ink) {
            total += u32::from(a) + u32::from(b);
            delta += u32::from(a.abs_diff(b));
        }
        let photo = 100 * delta / total.max(1);
        let (mut same, mut all) = (0, 0);
        for (&a, &b) in self.words.iter().zip(&b.words) {
            same += (a & b).count_ones();
            all += (a | b).count_ones();
        }
        (72 * (all - same))
            .checked_div(all)
            .map_or(10 + photo, |words| 10 + photo / 3 + words)
    }
}

pub fn align(
    books: &[Book; 2],
    stop: &AtomicBool,
    mut progress: impl FnMut(usize, usize),
) -> Result<Vec<Pair>> {
    check(stop)?;
    let total = books[0].pages() + books[1].pages();
    ensure!(
        books.iter().all(|b| b.pages() > 0),
        "比对文档没有可显示的页面"
    );
    if total == 2 {
        return Ok(vec![Pair {
            pages: [Some(0), Some(0)],
            moved: false,
        }]);
    }
    let mut data = [Vec::new(), Vec::new()];
    let mut n = 0;
    for (side, b) in books.iter().enumerate() {
        for i in 0..b.pages() {
            check(stop)?;
            let page = b.page(i, stop)?;
            data[side].push(Fingerprint::from_page(&page)?);
            n += 1;
            if n % 8 == 0 || n == total {
                progress(n, total);
            }
        }
    }
    let [a, b] = data;
    pairs(&a, &b, stop)
}

fn unique(
    data: &[Fingerprint],
    available: impl Fn(usize) -> bool,
    key: fn(&Fingerprint) -> Option<u64>,
) -> HashMap<u64, Option<usize>> {
    let mut keys = HashMap::new();
    for (i, f) in data.iter().enumerate() {
        if available(i)
            && let Some(k) = key(f)
        {
            keys.entry(k).and_modify(|v| *v = None).or_insert(Some(i));
        }
    }
    keys
}

pub(in crate::compare) fn ordered(matches: &[(usize, usize)]) -> Vec<bool> {
    let mut tails: Vec<usize> = vec![];
    let mut previous = Vec::with_capacity(matches.len());
    for (i, &(_, y)) in matches.iter().enumerate() {
        let p = tails.partition_point(|&k| matches[k].1 < y);
        previous.push(p.checked_sub(1).map(|k| tails[k]));
        if p == tails.len() {
            tails.push(i)
        } else {
            tails[p] = i
        }
    }
    let mut in_order = vec![false; matches.len()];
    let mut cursor = tails.last().copied();
    while let Some(i) = cursor {
        in_order[i] = true;
        cursor = previous[i];
    }
    in_order
}

fn pairs(a: &[Fingerprint], b: &[Fingerprint], stop: &AtomicBool) -> Result<Vec<Pair>> {
    let mut mates = vec![None; a.len()];
    let mut used = vec![false; b.len()];
    for key in [
        (|f: &Fingerprint| Some(f.exact)) as fn(&Fingerprint) -> Option<u64>,
        |f| f.text,
    ] {
        let left = unique(a, |i| mates[i].is_none(), key);
        let right = unique(b, |j| !used[j], key);
        for (k, i) in left {
            if let (Some(i), Some(&Some(j))) = (i, right.get(&k)) {
                mates[i] = Some(j);
                used[j] = true;
            }
        }
    }
    let matched: Vec<_> = mates
        .iter()
        .enumerate()
        .filter_map(|(i, &mate)| mate.map(|j| (i, j)))
        .collect();
    let mut result = Vec::new();
    let mut anchors = Vec::new();
    for ((i, j), ok) in matched.iter().copied().zip(ordered(&matched)) {
        if ok {
            anchors.push((i, j));
        } else {
            result.push(Pair {
                pages: [Some(i), Some(j)],
                moved: true,
            });
        }
    }
    let (mut x, mut y) = (0, 0);
    anchors.push((a.len(), b.len()));
    let mut timeline = Vec::new();
    for (i, j) in anchors {
        check(stop)?;
        let left: Vec<_> = (x..i)
            .filter(|&k| mates[k].is_none())
            .map(|k| (k, &a[k]))
            .collect();
        let right: Vec<_> = (y..j).filter(|&k| !used[k]).map(|k| (k, &b[k])).collect();
        fill(&left, &right, &mut timeline, stop)?;
        if i < a.len() {
            timeline.push(Pair {
                pages: [Some(i), Some(j)],
                moved: false,
            });
        }
        x = i + 1;
        y = j + 1;
    }
    // Keep removed pages near their former neighbours, but follow revision
    // order for the rest (including moved pages).
    let mut target = b.len();
    let mut sorted = Vec::with_capacity(timeline.len() + result.len());
    for pair in timeline.into_iter().rev() {
        target = pair.pages[1].unwrap_or(target);
        sorted.push((target, pair.pages[1].is_some(), pair));
    }
    sorted.reverse();
    sorted.extend(result.into_iter().map(|p| (p.pages[1].unwrap(), true, p)));
    sorted.sort_by_key(|&(at, present, _)| (at, present));
    Ok(sorted.into_iter().map(|(_, _, p)| p).collect())
}

fn fill(
    a: &[(usize, &Fingerprint)],
    b: &[(usize, &Fingerprint)],
    out: &mut Vec<Pair>,
    stop: &AtomicBool,
) -> Result<()> {
    let (n, m) = (a.len(), b.len());
    let pair = |i: usize, j: usize| Pair {
        pages: [a.get(i).map(|v| v.0), b.get(j).map(|v| v.0)],
        moved: false,
    };
    if n == 0 || m == 0 || n == 1 && m == 1 {
        out.extend((0..n.max(m)).map(|k| pair(k, k)));
        return Ok(());
    }
    // Limit the matrix to 1M entries even on very long, dissimilar books.
    if n.saturating_mul(m) > 1_000_000 {
        let (mut i, mut j) = (0, 0);
        while i < n && j < m {
            check(stop)?;
            let cost = a[i].1.cost(b[j].1);
            if n - i > m - j && a[i + 1].1.cost(b[j].1) + 12 < cost {
                out.push(pair(i, m));
                i += 1;
            } else if m - j > n - i && a[i].1.cost(b[j + 1].1) + 12 < cost {
                out.push(pair(n, j));
                j += 1;
            } else {
                out.push(pair(i, j));
                i += 1;
                j += 1;
            }
        }
        out.extend((i..n).map(|k| pair(k, m)));
        out.extend((j..m).map(|k| pair(n, k)));
        return Ok(());
    }
    const SKIP: u32 = 72;
    let mut prev: Vec<u32> = (0..=m as u32).map(|v| v * SKIP).collect();
    let mut next = vec![0; m + 1];
    let mut path = vec![0u8; n * m];
    for i in 0..n {
        check(stop)?;
        next[0] = (i as u32 + 1) * SKIP;
        for j in 0..m {
            let (value, step) = (prev[j] + a[i].1.cost(b[j].1), 0)
                .min((prev[j + 1] + SKIP, 1))
                .min((next[j] + SKIP, 2));
            next[j + 1] = value;
            path[i * m + j] = step;
        }
        std::mem::swap(&mut prev, &mut next);
    }
    let start = out.len();
    let (mut i, mut j) = (n, m);
    while i > 0 || j > 0 {
        let step = if i == 0 {
            2
        } else if j == 0 {
            1
        } else {
            path[(i - 1) * m + j - 1]
        };
        match step {
            1 => {
                i -= 1;
                out.push(pair(i, m));
            }
            2 => {
                j -= 1;
                out.push(pair(n, j));
            }
            _ => {
                i -= 1;
                j -= 1;
                out.push(pair(i, j));
            }
        }
    }
    out[start..].reverse();
    Ok(())
}
