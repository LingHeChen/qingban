//! Drag-fill uses visible rows/columns in display order, but adjusts references
//! in physical coordinates. Preflight the entire write before changing a cell.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FillMode {
    Auto,
    Copy,
    Series,
    Formats,
}

struct Seed {
    at: Coord,
    input: String,
    literal: bool,
    formula: bool,
    style: (usize, Format),
}
impl Seed {
    fn read(sheet: &Sheet, at: Coord) -> Self {
        let literal = sheet.is_literal(at);
        let input = if literal {
            sheet.literal_text(at)
        } else {
            sheet.input(at)
        };
        Self {
            at,
            input: input.into_owned(),
            literal,
            formula: sheet.is_formula(at),
            style: sheet.clipboard_style(at),
        }
    }
    fn copy(&self, to: Coord, csv: bool) -> Result<String> {
        Ok(if self.formula {
            super::super::super::formula::translate(&self.input, self.at, to).with_context(
                || {
                    format!(
                        "{} 的公式无法平移到 {}，未执行填充",
                        address(self.at),
                        address(to)
                    )
                },
            )?
        } else if self.literal && !csv {
            text_input(&self.input)
        } else {
            self.input.clone()
        })
    }
}

enum Series {
    Number {
        start: f64,
        step: f64,
    },
    Label {
        prefix: String,
        start: i128,
        step: i128,
        pad: usize,
    },
}
fn parts(s: &str) -> Option<(&str, i128, usize)> {
    let prefix = s.trim_end_matches(|c: char| c.is_ascii_digit());
    let digits = &s[prefix.len()..];
    if digits.len() > 25 || digits.is_empty() {
        return None;
    }
    let pad = if padded(digits) { digits.len() } else { 0 };
    Some((prefix, digits.parse().ok()?, pad))
}
impl Series {
    fn detect(seeds: &[Seed], mode: FillMode) -> Option<Self> {
        let first = seeds.first()?;
        if mode == FillMode::Copy || mode == FillMode::Formats || seeds.iter().any(|s| s.formula) {
            return None;
        }
        if !first.literal && numeric(&first.input) {
            if seeds.len() == 1
                && mode != FillMode::Series
                && !matches!(
                    first.style.1.num,
                    NumberFormat::Date | NumberFormat::DateTime { .. }
                )
            {
                return None;
            }
            let number = |seed: &Seed| {
                if !seed.literal && numeric(&seed.input) {
                    seed.input.parse::<f64>().ok()
                } else {
                    None
                }
            };
            let start = number(first)?;
            let step = if let Some(second) = seeds.get(1) {
                number(second)? - start
            } else {
                1.
            };
            for (i, s) in seeds.iter().enumerate().skip(2) {
                let expected = step.mul_add(i as f64, start);
                let n = number(s)?;
                if (n - expected).abs()
                    > 16. * f64::EPSILON * (n.abs() + start.abs() + expected.abs())
                {
                    return None;
                }
            }
            return Some(Self::Number { start, step });
        }
        if !first.literal {
            return None;
        }
        let (prefix, start, pad) = parts(&first.input)?;
        if prefix.is_empty() && seeds.len() == 1 && mode != FillMode::Series {
            return None;
        }
        let mut step = 1;
        for (i, s) in seeds.iter().enumerate().skip(1) {
            let (p, n, _) = parts(&s.input)?;
            if !s.literal || p != prefix {
                return None;
            }
            if i == 1 {
                step = n - start;
            }
            if start + i as i128 * step != n {
                return None;
            }
        }
        Some(Self::Label {
            prefix: prefix.to_owned(),
            start,
            step,
            pad,
        })
    }
    fn value(&self, i: isize, csv: bool) -> Result<String> {
        match self {
            Self::Number { start, step } => {
                let n = step.mul_add(i as f64, *start);
                ensure!(n.is_finite(), "填充结果超出数值范围，未更改数据");
                // Excel stores up to 15 significant decimal digits.
                let n = format!("{n:.14e}").parse::<f64>()?;
                ensure!(n.is_finite(), "填充结果超出数值范围，未更改数据");
                let plain = n.to_string();
                Ok(if numeric(&plain) {
                    plain
                } else {
                    format!("{n:.14e}")
                })
            }
            Self::Label {
                prefix,
                start,
                step,
                pad,
            } => {
                let n = start + i as i128 * step;
                let s = format!("{prefix}{n:0pad$}");
                Ok(if csv { s } else { text_input(&s) })
            }
        }
    }
}

impl Sheet {
    /// Extend the rectangular source to one side. `to` uses view indices like
    /// the source. The other coordinate must lie inside the source interval.
    pub fn autofill(
        &mut self,
        lo: Coord,
        hi: Coord,
        to: Coord,
        mode: FillMode,
        projection: Option<&[usize]>,
    ) -> Result<usize> {
        ensure!(
            lo.0 <= hi.0 && lo.1 <= hi.1 && hi.0.max(to.0) < ROWS && hi.1.max(to.1) < COLS,
            "填充范围无效"
        );
        let vertical = !(lo.0..=hi.0).contains(&to.0);
        ensure!(
            vertical == (lo.1..=hi.1).contains(&to.1),
            "请沿单一方向拖动填充柄"
        );
        let a = (lo.0.min(to.0), lo.1.min(to.1));
        let b = (hi.0.max(to.0), hi.1.max(to.1));
        ensure!(
            (b.0 - a.0 + 1) * (b.1 - a.1 + 1) <= 100_000,
            "一次最多填充 10 万格，请分批操作"
        );
        ensure!(
            self.complete() && !self.readonly(),
            "请等工作表加载完毕，并确认可编辑"
        );
        let csv = self.is_csv();
        ensure!(!csv || mode != FillMode::Formats, "CSV 不支持格式");
        let mut seen = std::collections::HashSet::new();
        let mut rows = Vec::new();
        for r in a.0..=b.0 {
            let actual = if let Some(p) = projection {
                *p.get(r).context("请在筛选结果内拖动")?
            } else {
                r
            };
            ensure!(
                actual < ROWS && seen.insert(actual),
                "筛选行已变化，请重新选择"
            );
            if !self.row_hidden(actual) {
                rows.push((r, actual));
            }
        }
        let cols = (a.1..=b.1)
            .filter(|&c| !self.column_hidden(c))
            .map(|c| (c, c))
            .collect::<Vec<_>>();
        let (lanes, along, from, through) = if vertical {
            (&cols, &rows, lo.0, hi.0)
        } else {
            (&rows, &cols, lo.1, hi.1)
        };
        let start = along.partition_point(|&(view, _)| view < from);
        let stop = along.partition_point(|&(view, _)| view <= through);
        ensure!(start < stop && !lanes.is_empty(), "没有可见的源单元格");
        let mut changes = Vec::new();
        let mut validation = validation::Batch::default();
        let mut bytes = 0usize;
        for &(_, lane) in lanes {
            let coord = |n| if vertical { (n, lane) } else { (lane, n) };
            let mut seeds = Vec::new();
            for &(view, n) in along {
                let at = coord(n);
                ensure!(
                    !self.locked(at) && self.merged_bounds(at) == (at, at),
                    "{} 被保护或属于合并区域，已取消填充",
                    address(at)
                );
                if (from..=through).contains(&view) {
                    let seed = Seed::read(self, at);
                    bytes += seed.input.len();
                    ensure!(bytes <= 32 * 1024 * 1024, "所选内容过多，请分批填充");
                    seeds.push(seed);
                }
            }
            let series = Series::detect(&seeds, mode);
            for idx in (0..start).chain(stop..along.len()) {
                let dest = coord(along[idx].1);
                let delta = idx as isize - start as isize;
                let seed = &seeds[delta.rem_euclid(seeds.len() as isize) as usize];
                let val = if mode == FillMode::Formats {
                    None
                } else {
                    let val = if let Some(s) = &series {
                        s.value(delta, csv)?
                    } else {
                        seed.copy(dest, csv)?
                    };
                    bytes += val.len();
                    ensure!(bytes <= 32 * 1024 * 1024, "所选内容过多，请分批填充");
                    ensure!(
                        csv || val
                            .strip_prefix('\'')
                            .unwrap_or(&val)
                            .encode_utf16()
                            .count()
                            <= 32767,
                        "{} 内容过长，已取消填充",
                        address(dest)
                    );
                    self.validate_batch(dest, &val, &mut validation)?;
                    Some(val)
                };
                changes.push((dest, val, seed.style));
            }
        }
        let mut count = 0;
        for (at, val, (base, style)) in changes {
            let mut changed = val.is_some_and(|value| self.set_input(at, value));
            if !csv && self.clipboard_style(at) != (base, style) {
                self.store_style_from(at, base, style);
                changed = true;
            }
            count += usize::from(changed);
        }
        Ok(count)
    }
}
