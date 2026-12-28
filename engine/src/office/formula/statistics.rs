//! One-pass moments; rank and interpolated quantiles share a bounded index.
//! Data in a reference is numeric-only. Direct arguments use normal formula
//! coercions (including TRUE/FALSE and numbers written as text).
use super::super::sheet::ROWS;
use super::*;

#[derive(Default)]
pub(super) struct Cache {
    ranges: Vec<OrderIndex>,
}
struct OrderIndex {
    area: Area,
    values: Vec<f64>,
    fixed: Vec<bool>,
}

impl Cache {
    fn take(&mut self, a: Area) -> Option<OrderIndex> {
        let at = self.ranges.iter().position(|entry| {
            let b = entry.area;
            (a.sheet, a.top, a.left, a.rows, a.cols) == (b.sheet, b.top, b.left, b.rows, b.cols)
        })?;
        Some(self.ranges.remove(at))
    }
    fn put(&mut self, index: OrderIndex) {
        // LRU of up to four ranges, retaining at most one column of numeric
        // values and a byte per selection pivot, even for full column refs.
        if index.values.capacity() > ROWS {
            return;
        }
        while self.ranges.len() >= 4
            || self
                .ranges
                .iter()
                .map(|e| e.values.capacity())
                .sum::<usize>()
                + index.values.capacity()
                > ROWS
        {
            self.ranges.remove(0);
        }
        self.ranges.push(index);
    }
}
impl OrderIndex {
    // Every search uses the same binary tree. Partition a node's segment
    // only the first time we need that pivot. The first query is linear,
    // filling rank down a column never sorts the whole range per result.
    fn boundary(
        &mut self,
        c: &mut Calc<'_>,
        before: impl Fn(usize, f64) -> bool,
    ) -> Result<usize, CalcError> {
        let (mut lo, mut hi) = (0, self.values.len());
        while lo < hi {
            c.spend()?;
            let mid = lo + (hi - lo) / 2;
            if !self.fixed[mid] {
                if c.cancel
                    .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
                {
                    return Err(Pending);
                }
                if hi - lo <= 32 {
                    self.values[lo..hi].sort_unstable_by(f64::total_cmp);
                    self.fixed[lo..hi].fill(true);
                } else {
                    self.values[lo..hi].select_nth_unstable_by(mid - lo, f64::total_cmp);
                    self.fixed[mid] = true;
                }
            }
            if before(mid, self.values[mid]) {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        Ok(lo)
    }
    fn at(&mut self, c: &mut Calc<'_>, n: usize) -> Result<f64, CalcError> {
        self.boundary(c, |i, _| i < n)?;
        self.values.get(n).copied().ok_or(Num)
    }
    fn rank(&mut self, c: &mut Calc<'_>, x: f64, ascending: bool, average: bool) -> Eval {
        let lo = self.boundary(c, |_, v| v < x)?;
        if self.values.get(lo) != Some(&x) {
            return Err(Empty);
        }
        let hi = if !ascending || average {
            self.boundary(c, |_, v| v <= x)?
        } else {
            lo + 1
        };
        let better = if ascending {
            lo
        } else {
            self.values.len() - hi
        };
        let tied = if average {
            (hi - lo - 1) as f64 / 2.
        } else {
            0.
        };
        Scalar::num((better + 1) as f64 + tied)
    }
    fn percentile(&mut self, c: &mut Calc<'_>, p: f64, exclusive: bool) -> Eval {
        let len = self.values.len();
        if len == 0 {
            return Err(Num);
        }
        let last = (len - 1) as f64;
        let mut pos = if exclusive {
            let scale = (len + 1) as f64;
            if p < 1. / scale || p > len as f64 / scale {
                return Err(Num);
            }
            p * scale - 1.
        } else {
            p * last
        };
        // Integer positions such as 0.29*100 can round just below a pivot.
        let rounded = pos.round();
        if (pos - rounded).abs() <= 2. * f64::EPSILON * pos.abs().max(1.) {
            pos = rounded;
        }
        pos = pos.clamp(0., last);
        let low = pos.floor() as usize;
        let x = self.at(c, low)?;
        let weight = pos.fract();
        if weight == 0. {
            return Scalar::num(x);
        }
        let y = self.at(c, low + 1)?;
        let result = if x.is_sign_positive() == y.is_sign_positive() {
            (y - x).mul_add(weight, x)
        } else {
            x * (1. - weight) + y * weight
        };
        Scalar::num(result)
    }
}

// Welford's recurrence relative to the first value, dynamically rescaled.
// This keeps the spread of large near-equal amounts and avoids squaring a
// raw 1e200 difference when the requested standard deviation is representable.
#[derive(Default)]
struct Axis {
    origin: f64,
    scale: f64,
    mean: f64,
    ss: f64,
}
impl Axis {
    /// Returns (old-to-new scale ratio, normalized difference from old mean).
    fn add(&mut self, x: f64, n: f64) -> (f64, f64) {
        if n == 1. {
            self.origin = x;
            return (1., 0.);
        }
        let diff = x - self.origin;
        let width = if diff.is_finite() {
            diff.abs()
        } else {
            x.abs().max(self.origin.abs())
        };
        let mut factor = 1.;
        if width > self.scale * 2. {
            factor = self.scale / width;
            self.mean *= factor;
            self.ss *= factor * factor;
            self.scale = width;
        }
        if self.scale == 0. {
            return (factor, 0.);
        }
        let centered = if diff.is_finite() {
            diff / self.scale
        } else {
            x / self.scale - self.origin / self.scale
        };
        let delta = centered - self.mean;
        self.mean += delta / n;
        self.ss += delta * delta * ((n - 1.) / n);
        (factor, delta)
    }
}

#[derive(Default)]
pub(super) struct Spread {
    axis: Axis,
    count: usize,
}
impl Spread {
    pub(super) fn add(&mut self, x: f64) {
        self.count += 1;
        self.axis.add(x, self.count as f64);
    }
    pub(super) fn finish(self, name: &str) -> Eval {
        let sample = usize::from(matches!(name, "STDEV" | "STDEV.S" | "VAR" | "VAR.S"));
        if self.count <= sample {
            return Err(Divide);
        }
        let normalized = self.axis.ss / (self.count - sample) as f64;
        let result = if name.starts_with("STDEV") {
            normalized.sqrt() * self.axis.scale
        } else {
            normalized * self.axis.scale * self.axis.scale
        };
        if !result.is_finite() {
            return Err(Num);
        }
        Scalar::num(result)
    }
}

impl Calc<'_> {
    pub(super) fn statistics_function(&mut self, i: usize, name: &str, args: &[Expr]) -> Eval {
        match (name, args) {
            ("RANK" | "RANK.EQ" | "RANK.AVG", [target, reference] | [target, reference, _]) => {
                let x = self.eval(i, target)?.numeric()?;
                let a = self.reference(i, reference)?;
                let ascending = if let Some(order) = args.get(2) {
                    self.eval(i, order)?.numeric()? != 0.
                } else {
                    false
                };
                self.ordered(a, |index, c| {
                    index.rank(c, x, ascending, name == "RANK.AVG")
                })
            }
            (
                "PERCENTILE" | "PERCENTILE.INC" | "PERCENTILE.EXC" | "QUARTILE" | "QUARTILE.INC"
                | "QUARTILE.EXC",
                [reference, k],
            ) => {
                let a = self.reference(i, reference)?;
                let k = self.eval(i, k)?.numeric()?;
                let p = if name.starts_with("QUARTILE") {
                    k.trunc() / 4.
                } else {
                    k
                };
                let exclusive = name.ends_with(".EXC");
                if !(0.0..=1.0).contains(&p) || exclusive && (p == 0. || p == 1.) {
                    return Err(Num);
                }
                self.ordered(a, |index, c| index.percentile(c, p, exclusive))
            }
            (
                "STDEV" | "STDEVP" | "STDEV.P" | "STDEV.S" | "VAR" | "VARP" | "VAR.P" | "VAR.S",
                [_, ..],
            ) => self.dispersion(i, name, args),
            ("CORREL", [left, right]) => {
                let a = self.reference(i, left)?;
                let b = self.reference(i, right)?;
                self.correlation(a, b)
            }
            _ => Err(Unsupported),
        }
    }

    /// A single range used by LARGE/SMALL/MEDIAN can share the same pivots
    /// with RANK or a sequence of percentile queries in adjacent cells.
    pub(super) fn order_range(&mut self, area: Area, rank: Option<(usize, bool)>) -> Eval {
        self.ordered(area, |index, c| {
            let len = index.values.len();
            if let Some((k, large)) = rank {
                if !(1..=len).contains(&k) {
                    return Err(Num);
                }
                Scalar::num(index.at(c, if large { len - k } else { k - 1 })?)
            } else if len == 0 {
                Scalar::num(0.)
            } else {
                index.percentile(c, 0.5, false)
            }
        })
    }
    fn ordered(
        &mut self,
        a: Area,
        evaluate: impl FnOnce(&mut OrderIndex, &mut Self) -> Eval,
    ) -> Eval {
        // A Calc borrows an immutable workbook. Never use the index inside a
        // draft, a viewport with pending/computed values or an MCP scope.
        let cacheable = !self.viewport
            && self.preview_at.is_none()
            && self.computed.is_none()
            && !self.stack.iter().any(|&(sheet, (r, c))| {
                sheet == a.sheet
                    && (a.top..a.top + a.rows).contains(&r)
                    && (a.left..a.left + a.cols).contains(&c)
            });
        #[cfg(feature = "mcp")]
        let cacheable = cacheable && self.allowed.is_none();
        let mut index = if cacheable && let Some(index) = self.statistics.take(a) {
            index
        } else {
            let mut values = Vec::new();
            for n in 0..a.len() {
                if let Scalar::Number(x) = self.read(a.sheet, a.pos(n))? {
                    if values.len() >= ROWS {
                        return Err(Limit);
                    }
                    values.push(x);
                }
            }
            OrderIndex {
                area: a,
                fixed: vec![false; values.len()],
                values,
            }
        };
        let result = evaluate(&mut index, self);
        if cacheable && !matches!(result, Err(Pending | Limit)) {
            self.statistics.put(index)
        }
        result
    }

    fn dispersion(&mut self, i: usize, name: &str, args: &[Expr]) -> Eval {
        let mut spread = Spread::default();
        for arg in args {
            if let Expr::Reference(reference) = arg {
                let a = self.area(i, reference)?;
                for n in 0..a.len() {
                    if let Scalar::Number(x) = self.read(a.sheet, a.pos(n))? {
                        spread.add(x)
                    }
                }
            } else {
                spread.add(self.eval(i, arg)?.numeric()?);
            }
        }
        spread.finish(name)
    }

    fn correlation(&mut self, a: Area, b: Area) -> Eval {
        let size = |a: Area| a.shape().0 as u64 * a.cols as u64;
        if size(a) != size(b) {
            return Err(Empty);
        }
        let (mut left, mut right) = (Axis::default(), Axis::default());
        let mut count = 0.;
        let mut cross = 0.;
        for n in 0..a.len().max(b.len()) {
            // Read both operands even next to a blank: reference errors and
            // permission checks must not be hidden by pairwise omission.
            let mut read = |area: Area| {
                if n < area.len() {
                    self.read(area.sheet, area.pos(n))
                } else {
                    Ok(Scalar::Blank)
                }
            };
            if let (Scalar::Number(x), Scalar::Number(y)) = (read(a)?, read(b)?) {
                count += 1.;
                let (fx, dx) = left.add(x, count);
                let (fy, dy) = right.add(y, count);
                cross = cross * fx * fy + dx * dy * ((count - 1.) / count);
            }
        }
        if left.ss == 0. || right.ss == 0. {
            return Err(Divide);
        }
        Scalar::num((cross / (left.ss * right.ss).sqrt()).clamp(-1., 1.))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Scalar::Number;
    use std::sync::atomic::AtomicBool;

    fn check(c: &mut Calc<'_>, cases: &[(&str, Eval)]) {
        for (formula, want) in cases {
            let actual = c.preview((20, 4), formula);
            match (&actual, want) {
                (Ok(Number(got)), Ok(Number(v))) if (got - v).abs() < 1e-12 * v.abs().max(1.) => (),
                _ => assert_eq!(&actual, want, "{formula}"),
            }
        }
    }
    #[test]
    fn rank_and_quantiles_handle_ties_exclusive_limits_and_non_numeric_cells() {
        let mut s = Sheet::default();
        s.paste((0, 0), "10\n30\n30\n50\n0\nTRUE\n=\"42\"\n\n=5*2")
            .unwrap();
        check(
            &mut Calc::new(&s),
            &[
                ("=RANK(30,A:A)", Ok(Number(2.))),
                ("=_xlfn.RANK.EQ(30,A1:A9,1)", Ok(Number(4.))),
                ("=RANK.AVG(30,A1:A9)", Ok(Number(2.5))),
                ("=RANK.AVG(10,A1:A9,-1)", Ok(Number(2.5))),
                ("=RANK(25,A:A)", Err(Empty)),
                ("=PERCENTILE(A:A,0.9)", Ok(Number(40.))),
                ("=PERCENTILE.INC(A:A,0)", Ok(Number(0.))),
                ("=PERCENTILE.INC(A:A,1)", Ok(Number(50.))),
                ("=PERCENTILE.EXC(A:A,1/7)", Ok(Number(0.))),
                ("=PERCENTILE.EXC(A:A,6/7)", Ok(Number(50.))),
                ("=PERCENTILE.EXC(A:A,0.1)", Err(Num)),
                ("=PERCENTILE.INC(A6:A8,0.5)", Err(Num)),
                ("=QUARTILE(A:A,2.9)", Ok(Number(20.))),
                ("=QUARTILE.INC(A:A,3)", Ok(Number(30.))),
                ("=QUARTILE.EXC(A:A,1)", Ok(Number(7.5))),
                ("=QUARTILE.EXC(A:A,4)", Err(Num)),
            ],
        );
    }
    #[test]
    fn dispersion_correlation_pairwise_removal_and_stable_scaling() {
        let mut s = Sheet::default();
        s.paste(
            (0, 0),
            "0\t8\n1\t6\n说明\t5000\n3\t\n4\t0\nTRUE\t-1\n\t=1/0",
        )
        .unwrap();
        check(
            &mut Calc::new(&s),
            &[
                ("=VAR(A1:A6)", Ok(Number(10. / 3.))),
                ("=VARP(A1:A6)", Ok(Number(2.5))),
                ("=STDEV(A1:A6)", Ok(Number((10f64 / 3.).sqrt()))),
                ("=STDEVP(A1:A6)", Ok(Number(2.5_f64.sqrt()))),
                (
                    "=VAR.S(1000000000000000,1000000000000001,1000000000000002)",
                    Ok(Number(1.)),
                ),
                ("=VAR.P(1,3,\"5\",TRUE)", Ok(Number(2.75))),
                ("=STDEV.P(1E200,-1E200)", Ok(Number(1e200))),
                ("=VAR.P(1E200,-1E200)", Err(Num)),
                ("=STDEV.S(1)", Err(Divide)),
                ("=STDEV.P(1)", Ok(Number(0.))),
                ("=STDEV.P(A6:A7)", Err(Divide)),
                ("=VAR.S(1,\"摘要\")", Err(Value)),
                ("=CORREL(A1:A6,B1:B6)", Ok(Number(-1.))),
                ("=CORREL(A1:A6,B1:B5)", Err(Empty)),
                ("=CORREL(A3:A4,B3:B4)", Err(Divide)),
                ("=CORREL(A:A,B:B)", Err(Divide)),
                ("=RANK.EQ(0,B:B)", Err(Divide)),
                ("=PERCENTILE(B:B,0.5)", Err(Divide)),
                ("=VARP(B:B)", Err(Divide)),
            ],
        );
        let mut other = Sheet::default();
        other.name = "历史".into();
        other.paste((0, 0), "1E200\n-1E200").unwrap();
        check(
            &mut Calc::with_siblings(&s, &[], &[other]),
            &[
                ("=CORREL(A:A,历史!A:A)", Ok(Number(-1.))),
                ("=PERCENTILE(历史!A:A,0.5)", Ok(Number(0.))),
            ],
        );
    }
    #[test]
    fn filled_down_rank_reuses_work_but_respects_drafts_permissions_and_cancellation() {
        let mut sheet = Sheet::default();
        let values = (0..513).map(|i| (i * 71) % 179).collect::<Vec<_>>();
        for (i, v) in values.iter().enumerate() {
            sheet.set((i, 0), v.to_string());
            sheet.set((i, 1), format!("=RANK.AVG(A{},$A$1:$A$513)", i + 1));
        }
        sheet.set((0, 2), "=SMALL(A1:A513,1)".into());
        sheet.set((1, 2), "=MEDIAN(A1:A513)".into());
        sheet.set((2, 2), "=LARGE(A1:A513,1)".into());
        sheet.set((3, 2), "=QUARTILE(A1:A513,1)".into());
        let mut c = Calc::new(&sheet);
        for (i, v) in values.iter().enumerate() {
            let higher = values.iter().filter(|w| *w > v).count();
            let ties = values.iter().filter(|w| *w == v).count();
            assert_eq!(
                c.value((i, 1)),
                Ok(Number((higher + 1) as f64 + (ties - 1) as f64 / 2.))
            );
            if i > 0 {
                assert!(10_000_000 - c.budget < 50)
            }
        }
        let mut known = values;
        known.sort_unstable();
        for (i, k) in [0, 256, 512, 128].into_iter().enumerate() {
            assert_eq!(c.value((i, 2)), Ok(Number(known[k] as f64)));
            assert!(10_000_000 - c.budget < 50);
        }
        assert_eq!(c.statistics.ranges.len(), 1);
        assert_eq!(c.preview((0, 0), "=RANK(1,A1:A513)"), Err(Cycle));
        assert_eq!(
            Calc::for_view(&sheet).preview((0, 2), "=IFERROR(QUARTILE(A1:A5000,1),0)"),
            Err(Pending)
        );
        let stop = AtomicBool::new(true);
        let mut c = c.cancellable(&stop);
        assert_eq!(c.value((0, 1)), Err(Pending));
        stop.store(false, std::sync::atomic::Ordering::Relaxed);
        #[cfg(feature = "mcp")]
        {
            let mut c = c.restricted(CalcScope {
                lo: (0, 0),
                hi: (3, 2),
                rows: None,
                columns: Some(&[0, 2]),
            });
            assert_eq!(c.value((0, 2)), Err(Unsupported));
            for f in [
                "=RANK(0,A1:A5)",
                "=IFERROR(CORREL(A1:A2,B1:B2),0)",
                "=PERCENTILE(A:A,0)",
                "=VAR.P(B1:B2)",
            ] {
                assert_eq!(c.preview((0, 2), f), Err(Unsupported), "{f}");
            }
        }
    }
}
