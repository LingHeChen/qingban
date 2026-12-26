//! A PDF line ending is a layout artifact, so align the complete text, not page pairs.
//! Keep a byte offset per grapheme to project every result back to the original file.
use super::*;
use similar::algorithms::{DiffHook, myers};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use unicode_normalization::UnicodeNormalization;

const MAX_TOKENS: usize = 2_000_000;
const MAX_EDITS: usize = 20_000;
struct Keys {
    values: Vec<u32>,
    spans: Vec<Range<u32>>,
}

impl Keys {
    fn new(
        doc: &Document,
        opts: Options,
        groups: &mut HashMap<String, u32>,
        stop: &AtomicBool,
    ) -> Result<Self> {
        let mut values = Vec::new();
        let mut spans = Vec::new();
        for (n, (start, g)) in doc.text.grapheme_indices(true).enumerate() {
            if n % 4096 == 0 {
                ensure!(!stop.load(Relaxed), "已取消比对");
            }
            // PDFKit may supply an object replacement marker for an inline picture.
            if g == "\u{fffc}"
                || opts.ignore_space
                    && (g.chars().all(char::is_whitespace)
                        || matches!(g, "\u{ad}" | "\u{200b}" | "\u{feff}"))
            {
                continue;
            }
            ensure!(
                values.len() < MAX_TOKENS,
                "单份文档超过 200 万字，请分段比对"
            );
            let key = if g == "\r\n" || g == "\r" {
                '\n' as u32
            } else if let Some(c) = g.chars().next().filter(|c| c.len_utf8() == g.len()) {
                normalize(c, opts, doc.kind)
            } else {
                let s: String = g.nfc().collect();
                if let Some(c) = s.chars().next().filter(|c| c.len_utf8() == s.len()) {
                    normalize(c, opts, doc.kind)
                } else {
                    let next = 0x110000 + groups.len() as u32;
                    *groups.entry(s).or_insert(next)
                }
            };
            values.push(key);
            spans.push(start as u32..(start + g.len()) as u32);
        }
        Ok(Self { values, spans })
    }

    fn project(&self, r: Range<usize>) -> Range<usize> {
        if r.is_empty() {
            let at = self
                .spans
                .get(r.start)
                .map_or_else(|| self.spans.last().map_or(0, |s| s.end), |s| s.start)
                as usize;
            at..at
        } else {
            self.spans[r.start].start as usize..self.spans[r.end - 1].end as usize
        }
    }
}

pub(super) fn normalize(c: char, opts: Options, kind: Kind) -> u32 {
    // Quartz exports can map Chinese glyphs back to their radical code points.
    // Repair only PDF comparison keys. Keep the original spans for navigation,
    // and avoid NFKC on the entire page (e.g. ① and 1 must remain distinct).
    if kind == Kind::Pdf {
        match c {
            '\u{2e80}'..='\u{2ef3}' => {
                // Equivalent_Unified_Ideograph, Unicode 17.0, U+2E80..2EF3.
                // The two unassigned mappings retain their original value.
                // Source and license in engine/assets/Unicode-UCD.txt.
                const SUPPLEMENT: &str = concat!(
                    "\u{2e80}厂乛乚乙亻冂𠘨刀刂卜㔾小小兀尣",
                    "尢𡯂巳幺彑𫜹忄心扌攵\u{2e9a}旡日月歺母",
                    "民氵氺灬爫爫丬牛犭王𤴔目示礻𥫗糹",
                    "纟罓罒㓁冗𦉫羊𦍌𦍋耂肀聿肉𦥑艹艹",
                    "艹虎衤覀西见角𧢲讠贝𧾷车辶辶辶邑",
                    "钅長镸长门𨸏阝雨青韦页风飞食𩙿飠",
                    "饣𩠐马骨鬼鱼鸟卤麦黄黾斉齐歯齿竜",
                    "龙龜亀龟"
                );
                return SUPPLEMENT.chars().nth(c as usize - 0x2e80).unwrap_or(c) as u32;
            }
            '\u{2f00}'..='\u{2fd5}' | '\u{f900}'..='\u{faff}' => {
                let mut ideograph = c;
                unicode_normalization::char::decompose_compatible(c, |ch| ideograph = ch);
                return ideograph as u32;
            }
            _ => {}
        }
    }
    if opts.fold_width {
        match c {
            '！'..='～' => return c as u32 - 0xfee0,
            '　' => return ' ' as u32,
            _ => {}
        }
    }
    c as u32
}

// Track the gaps between equal runs. This avoids keeping an entire edit script,
// and lets us stop on cancellation or extremely fragmented input.
struct Gaps<'a> {
    cursor: [usize; 2],
    changes: Vec<Edit>,
    keys: &'a [Keys; 2],
    stop: &'a AtomicBool,
}

impl Gaps<'_> {
    fn push(&mut self, a: usize, b: usize) -> Result<()> {
        let [old, new] = self.cursor;
        if old == a && new == b {
            return Ok(());
        }
        // Keep nearby changes within a word, amount or time together, but
        // never join across sentence/paragraph boundaries.
        if let Some(last) = self.changes.last_mut()
            && old.saturating_sub(last.before.end) <= 2
            && !self.keys[0].values[last.before.end..old].iter().any(|&v| {
                matches!(
                    char::from_u32(v),
                    Some('。' | '!' | '?' | '；' | ';' | '！' | '？' | '\n')
                )
            })
            && self
                .keys
                .iter()
                .zip([(last.before.end, old), (last.after.end, new)])
                .all(|(k, (from, to))| {
                    from == 0
                        || to == k.spans.len()
                        || (from..=to).all(|i| k.spans[i - 1].end == k.spans[i].start)
                })
        {
            last.before.end = a;
            last.after.end = b;
            return Ok(());
        }
        ensure!(
            self.changes.len() < MAX_EDITS,
            "差异超过 2 万处，请分段比对"
        );
        self.changes.push(Edit {
            before: old..a,
            after: new..b,
        });
        Ok(())
    }
}
impl DiffHook for Gaps<'_> {
    type Error = anyhow::Error;
    fn equal(&mut self, a: usize, b: usize, len: usize) -> Result<()> {
        ensure!(!self.stop.load(Relaxed), "已取消比对");
        self.push(a, b)?;
        self.cursor = [a + len, b + len];
        Ok(())
    }
}

pub(super) fn run(
    documents: &[Document; 2],
    opts: Options,
    stop: &AtomicBool,
) -> Result<(Vec<Edit>, bool)> {
    ensure!(!stop.load(Relaxed), "已取消比对");
    let mut groups = HashMap::new();
    let keys = [
        Keys::new(&documents[0], opts, &mut groups, stop)?,
        Keys::new(&documents[1], opts, &mut groups, stop)?,
    ];
    drop(groups);
    let a = &keys[0].values;
    let b = &keys[1].values;
    if a == b {
        return Ok((Vec::new(), false));
    }
    let mut gaps = Gaps {
        cursor: [0; 2],
        changes: Vec::new(),
        keys: &keys,
        stop,
    };
    let deadline = Instant::now() + Duration::from_secs(3);
    myers::diff_deadline(&mut gaps, a, 0..a.len(), b, 0..b.len(), Some(deadline))?;
    ensure!(!stop.load(Relaxed), "已取消比对");
    gaps.push(a.len(), b.len())?;
    let coarse = Instant::now() >= deadline;
    for n in 0..gaps.changes.len() {
        let next = gaps
            .changes
            .get(n + 1)
            .map_or([a.len(), b.len()], |e| [e.before.start, e.after.start]);
        let edit = &mut gaps.changes[n];
        // A shared terminal mark belongs to the preceding sentence. Prefer
        // "原文。【新句。】" over "原文【。新句】。" when both alignments are valid.
        if (edit.before.is_empty() || edit.after.is_empty())
            && edit.before.end < next[0]
            && edit.after.end < next[1]
            && a[edit.before.start] == b[edit.after.start]
            && matches!(
                char::from_u32(a[edit.before.start]),
                Some('。' | '!' | '?' | ';' | '！' | '？' | '；' | '\n')
            )
        {
            edit.before.start += 1;
            edit.before.end += 1;
            edit.after.start += 1;
            edit.after.end += 1;
        }
        edit.before = keys[0].project(edit.before.clone());
        edit.after = keys[1].project(edit.after.clone());
    }
    Ok((gaps.changes, coarse))
}
