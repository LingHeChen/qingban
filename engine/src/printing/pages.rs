use super::MAX_OUTPUT_PAGES;
use anyhow::{Context, Result, ensure};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PageChoice {
    #[default]
    All,
    Current,
    Custom,
}

/// Parse one-based inclusive page numbers. Validate the count before allocation:
/// a virtual workbook can have millions of pages.
pub fn page_numbers(
    which: PageChoice,
    current: usize,
    total: usize,
    spec: &str,
) -> Result<Vec<usize>> {
    ensure!(total > 0, "没有可打印的页面");
    match which {
        PageChoice::Current => {
            ensure!(current < total, "当前页已改变");
            Ok(vec![current])
        }
        PageChoice::All => {
            ensure!(
                total <= MAX_OUTPUT_PAGES,
                "共 {total} 页，请选择当前页或指定页码，每次最多 {MAX_OUTPUT_PAGES} 页"
            );
            Ok((0..total).collect())
        }
        PageChoice::Custom => numbers(spec, total, MAX_OUTPUT_PAGES, "页码"),
    }
}

pub(super) fn numbers(spec: &str, total: usize, limit: usize, unit: &str) -> Result<Vec<usize>> {
    ensure!(!spec.trim().is_empty(), "请输入{unit}，例如 1, 3-5");
    ensure!(spec.len() <= 4096, "{unit}列表过长");
    let parse = |s: &str| -> Result<usize> {
        let n = s
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|_| s.trim().bytes().all(|b| b.is_ascii_digit()))
            .with_context(|| format!("{unit}格式应为 1, 3-5"))?;
        ensure!((1..=total).contains(&n), "{unit}应在 1 到 {total} 之间");
        Ok(n - 1)
    };
    let mut unique = BTreeSet::new();
    for piece in spec.split([',', '，', '、', ';', '；']) {
        let (start, end) = piece
            .split_once(['-', '–', '—', '~', '至', '－'])
            .unwrap_or((piece, piece));
        let (a, b) = (parse(start)?, parse(end)?);
        ensure!(a <= b, "{unit}范围请从小到大填写");
        ensure!(b - a < limit, "最多选择 {limit} 个{unit}");
        unique.extend(a..=b);
        ensure!(unique.len() <= limit, "最多选择 {limit} 个{unit}");
    }
    Ok(unique.into_iter().collect())
}
