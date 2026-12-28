//! A search result identifies one occurrence. Plain text offsets are bytes,
//! presentation edits use Unicode scalar positions within a single text frame.
use super::*;
use qingban::office::slides::Deck;
use std::ops::Range;

#[derive(Default)]
pub(super) struct Frames {
    locations: Vec<(Vec<usize>, Range<usize>)>,
    next: Option<(usize, usize, Vec<usize>, usize)>,
}
impl Frames {
    pub fn collect(&mut self, d: &Deck, query: &str, sensitive: bool, hits: &mut Vec<Hit>) -> bool {
        self.locations.clear();
        let matcher = literal::Literal::new(query, sensitive);
        for (i, page) in d.slides.iter().enumerate() {
            for (j, shape) in page.shapes.iter().enumerate() {
                if !shape.visit_text(|path, sh| {
                    for span in matcher.ranges(&sh.text, SEARCH_LIMIT + 1 - hits.len()) {
                        if hits.len() == SEARCH_LIMIT {
                            return false;
                        }
                        hits.push((i, j, self.locations.len()));
                        self.locations.push((path.to_vec(), span));
                    }
                    true
                }) {
                    return true;
                }
            }
        }
        false
    }
    pub fn path(&self, k: usize) -> &[usize] {
        &self.locations[k].0
    }
    pub fn resume(&mut self, hits: &[Hit], dirty: bool) -> Option<usize> {
        let (page, obj, path, start) = self.next.take()?;
        if dirty || hits.is_empty() {
            return None;
        }
        Some(
            hits.partition_point(|&(i, j, k)| {
                let (p, range) = &self.locations[k];
                (i, j, p, range.start) < (page, obj, &path, start)
            }) % hits.len(),
        )
    }
    fn apply(&mut self, d: &mut Deck, selected: &[Hit], to: &str, all: bool) -> Result<usize> {
        let mut staged = std::collections::BTreeMap::new();
        for &(i, j, k) in selected.iter().rev() {
            let (path, span) = &self.locations[k];
            let target = staged
                .entry((i, j))
                .or_insert_with(|| d.slides[i].shapes[j].clone());
            target
                .replace_member_text_span(path, span.start, span.end, to)
                .map_err(|e| anyhow::anyhow!("第 {} 页，{}。本次替换未写入", i + 1, e))?;
        }
        for ((i, j), updated) in staged {
            d.slides[i].shapes[j] = updated;
        }
        if !all {
            let (i, j, k) = selected[0];
            let (path, span) = &self.locations[k];
            self.next = Some((i, j, path.clone(), span.start + to.chars().count()));
        }
        Ok(selected.len())
    }
}

fn apply(body: &mut Body, v: &mut View, all: bool) -> Result<usize> {
    let f = &mut v.find;
    ensure!(!f.limited || !all, "匹配过多，请缩小范围后再替换");
    let hits = if all {
        &f.hits[..]
    } else {
        f.hits.get(f.cursor..=f.cursor).unwrap_or_default()
    };
    ensure!(!hits.is_empty(), "未找到匹配文字");
    let to = &f.replacement;
    ensure!(
        hits.len().saturating_mul(to.len()) <= 32 * 1024 * 1024,
        "替换内容过长，请分批处理"
    );
    match body {
        Body::Slides(d) => f.frames.apply(d, hits, to, all),
        Body::Markdown(d) if v.md.mode != markdown::Mode::Preview => {
            let mut start = 0;
            let mut updated = String::with_capacity(d.text.len());
            for &(_, a, b) in hits {
                updated.push_str(d.text.get(start..a).context("源文已变化，请重新查找")?);
                updated.push_str(to);
                start = b;
            }
            updated.push_str(d.text.get(start..).context("源文已变化，请重新查找")?);
            if !all {
                f.md_resume = Some(hits[0].1 + to.len());
            }
            if updated == d.text {
                return Ok(0);
            }
            d.text = updated;
            v.md.invalidate();
            Ok(hits.len())
        }
        _ => anyhow::bail!("请进入编辑模式再替换"),
    }
}
pub(super) fn replace(body: &mut Body, v: &mut View, all: bool) {
    match apply(body, v, all) {
        Ok(n) => {
            if n > 0 {
                v.edit();
            }
            v.message(format!("已替换 {n} 处文字"));
        }
        Err(e) => v.message(e.to_string()),
    }
}
