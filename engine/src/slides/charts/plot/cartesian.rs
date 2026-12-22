use super::*;
pub(super) struct Scale {
    lo: f64,
    hi: f64,
    step: f64,
    rev: bool,
    log: Option<f64>,
}
impl Scale {
    pub(super) fn new([mut low, mut high]: [f64; 2], a: &ChartAxis, pct: bool) -> Self {
        let log = a.log.filter(|v| v.is_finite() && *v >= 2.);
        if !low.is_finite() || !high.is_finite() || low > high {
            low = 0.;
            high = 1.;
        }
        if let Some(base) = log {
            let hi = a.max.unwrap_or(high).max(1e-24).log(base).ceil();
            let lo = a
                .min
                .unwrap_or(if low <= 0. { base.powf(hi - 3.) } else { low })
                .max(1e-25)
                .log(base)
                .floor();
            return Self {
                lo: lo.min(hi - 1.),
                hi,
                step: ((hi - lo) / 10.).ceil().max(1.),
                rev: a.reversed,
                log,
            };
        }
        if pct {
            low = if low < 0. { -1. } else { 0. };
            high = if high > 0. { 1. } else { 0. };
        }
        if low == high {
            if low == 0. {
                high = 1.;
            } else {
                let pad = low.abs() * 0.1;
                low -= pad;
                high += pad;
            }
        }
        let raw = (high - low).max(1e-24);
        let base = 10_f64.powf((raw / 6.).log10().floor());
        let nice = [1., 2., 2.5, 5., 10.]
            .into_iter()
            .map(|v| v * base)
            .find(|&v| v * 7. >= raw)
            .unwrap_or(base * 10.);
        let mut step = a.step.unwrap_or(if pct { 0.2 } else { nice });
        let mut lo = a.min.unwrap_or_else(|| (low / step).floor() * step);
        let mut hi = a.max.unwrap_or_else(|| {
            let pad = if high > 0. && !pct && a.step.is_none() {
                raw * 0.035
            } else {
                0.
            };
            ((high + pad) / step).ceil() * step
        });
        if !lo.is_finite() || !hi.is_finite() || lo >= hi {
            lo = low;
            hi = high;
        }
        if (hi - lo) / step > 60. || !step.is_finite() || step <= 0. {
            step = (hi - lo) * 0.1;
        }
        Self {
            lo,
            hi,
            step,
            rev: a.reversed,
            log,
        }
    }
    pub(super) fn at(&self, v: f64) -> f32 {
        let x = if let Some(base) = self.log {
            if v > 0. { v.log(base) } else { self.lo }
        } else {
            v
        };
        let p = ((x - self.lo) / (self.hi - self.lo).max(f64::MIN_POSITIVE)).clamp(0., 1.) as f32;
        if self.rev { 1. - p } else { p }
    }
    pub(super) fn ends(&self) -> [f64; 2] {
        match self.log {
            Some(b) => [b.powf(self.lo), b.powf(self.hi)],
            None => [self.lo, self.hi],
        }
    }
    pub(super) fn ticks(&self) -> impl Iterator<Item = f64> + '_ {
        let n = (((self.hi - self.lo) / self.step + 1e-6).floor() as usize).min(60);
        (0..=n).map(|i| {
            let x = self.lo + i as f64 * self.step;
            if let Some(log) = self.log {
                log.powf(x)
            } else if x.abs() < self.step * 1e-9 {
                0.
            } else {
                x
            }
        })
    }
}
struct Values {
    from: Vec<f64>,
    to: Vec<Option<f64>>,
    pct: Vec<Option<f64>>,
}
fn stacked(c: &Chart) -> Vec<Values> {
    let n = c.points();
    // Stacks are independent by axis and plot family, and split at zero.
    let mut stacks = Vec::<(ChartKind, bool, Vec<[f64; 2]>)>::new();
    let mut out = vec![];
    for s in &c.series {
        let mut values = Values {
            from: vec![0.; n],
            to: vec![None; n],
            pct: vec![None; n],
        };
        let stack = s.grouping != ChartGrouping::Clustered && s.kind.stackable();
        let k = stacks
            .iter()
            .position(|(kind, side, _)| *kind == s.kind && *side == s.secondary)
            .unwrap_or_else(|| {
                stacks.push((s.kind, s.secondary, vec![[0.; 2]; n]));
                stacks.len() - 1
            });
        for i in 0..n {
            let Some(v) = s
                .values
                .get(i)
                .copied()
                .flatten()
                .or_else(|| (c.blanks == "zero").then_some(0.))
            else {
                continue;
            };
            let sign = usize::from(v < 0.);
            if stack {
                let start = stacks[k].2[i][sign];
                let ratio = if s.grouping == ChartGrouping::Percent {
                    let total = c
                        .series
                        .iter()
                        .filter(|t| {
                            t.secondary == s.secondary
                                && t.kind == s.kind
                                && t.grouping == s.grouping
                        })
                        .filter_map(|t| t.values.get(i).copied().flatten())
                        .map(f64::abs)
                        .sum::<f64>();
                    if total == 0. { 0. } else { v / total }
                } else {
                    v
                };
                values.from[i] = start;
                values.to[i] = Some(start + ratio);
                values.pct[i] = (s.grouping == ChartGrouping::Percent).then_some(ratio);
                stacks[k].2[i][sign] += ratio;
            } else {
                values.to[i] = Some(v);
            }
        }
        out.push(values);
    }
    out
}
fn smooth(points: &[Point]) -> Vec<Point> {
    let mut curve = Vec::with_capacity(points.len() * 5);
    if let Some(p) = points.first() {
        curve.push(*p);
    }
    for i in 1..points.len() {
        let (a, b, p, d) = (
            points[i.saturating_sub(2)],
            points[i - 1],
            points[i],
            points[(i + 1).min(points.len() - 1)],
        );
        for q in 1..=5 {
            let t = q as f32 / 5.;
            curve.push(std::array::from_fn(|k| {
                let v = 0.5
                    * ((2. * b[k])
                        + (-a[k] + p[k]) * t
                        + (2. * a[k] - 5. * b[k] + 4. * p[k] - d[k]) * t * t
                        + (-a[k] + 3. * b[k] - 3. * p[k] + d[k]) * t * t * t);
                v.clamp(b[k].min(p[k]), b[k].max(p[k]))
            }));
        }
    }
    curve
}
impl Plot<'_> {
    pub(super) fn axis_title(&mut self, area: Box2, text: &str, vertical: bool) {
        if text.is_empty() {
            return;
        }
        let fs = self.size * 1.1;
        let mid = area.mid();
        if vertical {
            self.centered(
                [area.l + fs * 0.6, mid[1]],
                text,
                area.height(),
                fs,
                self.ink,
            );
            if let Some(last) = self.objects.last_mut() {
                Arc::make_mut(&mut last.design).rotation = -90.;
            }
        } else {
            self.centered(
                [mid[0], area.b - fs * 0.7],
                text,
                area.width(),
                fs,
                self.ink,
            );
        }
    }
    pub(super) fn cartesian(&mut self, area: Box2) {
        let c = self.data;
        let fs = self.size;
        let n = c.points();
        let hor = c.kind == ChartKind::Bar;
        let xy = c.kind.xy();
        let vals = stacked(c);
        let has_secondary = c.series.iter().any(|s| s.secondary);
        let pct = |secondary: bool| {
            c.series
                .iter()
                .any(|s| s.secondary == secondary && s.grouping == ChartGrouping::Percent)
        };
        let value_scale = |side: bool, axis: &ChartAxis| {
            let mut lo = f64::INFINITY;
            let mut hi = f64::NEG_INFINITY;
            for (s, points) in c
                .series
                .iter()
                .zip(&vals)
                .filter(|(s, _)| s.secondary == side)
            {
                for x in points.to.iter().flatten() {
                    lo = lo.min(*x);
                    hi = hi.max(*x);
                }
                if axis.log.is_none() && !s.kind.xy() && s.kind != ChartKind::Stock {
                    lo = lo.min(0.);
                    hi = hi.max(0.);
                }
            }
            Scale::new([lo, hi], axis, pct(side))
        };
        let y = value_scale(false, &c.y_axis);
        let y2 = value_scale(true, &c.secondary_axis);
        let mut xmin = f64::INFINITY;
        let mut xmax = f64::NEG_INFINITY;
        for v in c.series.iter().flat_map(|s| s.x.iter().flatten()) {
            xmin = xmin.min(*v);
            xmax = xmax.max(*v);
        }
        if xmin > 0. && xmin < xmax * 0.5 && c.x_axis.log.is_none() {
            xmin = 0.;
        }
        let x = Scale::new([xmin, xmax], &c.x_axis, false);
        let fmt_y = |v| fmt(v, &c.y_axis.format, pct(false));
        let mut plot = area;
        let cat = |j| c.label(j);
        let y_text = if hor {
            (0..n).map(|i| measure(&cat(i), fs)).fold(0., f32::max)
        } else {
            y.ticks().map(|v| measure(&fmt_y(v), fs)).fold(0., f32::max)
        };
        let (left_axis, bottom_axis) = if hor {
            (&c.x_axis, &c.y_axis)
        } else {
            (&c.y_axis, &c.x_axis)
        };
        self.axis_title(area, &left_axis.title, true);
        self.axis_title(area, &bottom_axis.title, false);
        if !left_axis.title.is_empty() {
            plot.l += fs * 1.9;
        }
        if !bottom_axis.title.is_empty() {
            plot.b -= fs * 2.;
        }
        let gutter = if left_axis.hidden {
            0.
        } else {
            (y_text + fs * 0.95).min(area.width() * 0.32)
        };
        plot.l += gutter;
        plot.t += fs * 0.65;
        if !bottom_axis.hidden {
            plot.b -= fs * 2.1;
        }
        plot.r -= if has_secondary && !hor {
            fs * 4.6
        } else if xy {
            fs * 1.3
        } else {
            fs * 0.35
        };
        if plot.width() < 1. || plot.height() < 1. {
            return;
        }
        self.plot_background(plot);
        let depth = Depth::new(c, &mut plot);
        if c.view_3d.is_some() {
            self.depth_grid(plot, depth);
        }
        let axis_color = blend(self.grid, self.ink, 0.38);
        for side in [false, true] {
            if side && (!has_secondary || hor) {
                continue;
            }
            let (scale, a) = if side {
                (&y2, &c.secondary_axis)
            } else {
                (&y, &c.y_axis)
            };
            for v in scale.ticks() {
                let frac = scale.at(v);
                let (left, right) = if hor {
                    let x = plot.l + frac * plot.width();
                    ([x, plot.b], [x, plot.t])
                } else {
                    let y = plot.b - frac * plot.height();
                    ([plot.l, y], [plot.r, y])
                };
                if !side && (a.grid || v == 0.) {
                    let col = if v == 0. { axis_color } else { self.grid };
                    self.stroke(depth.back(left), depth.back(right), col, 0.65);
                    if c.view_3d.is_some() {
                        self.stroke(left, depth.back(left), col, 0.65);
                        if v == 0. {
                            self.stroke(left, right, col, 0.65);
                        }
                    }
                }
                if a.hidden {
                    continue;
                }
                let label = fmt(v, &a.format, pct(side));
                if hor {
                    self.centered([left[0], plot.b + fs * 1.1], &label, fs * 5., fs, self.ink);
                } else if side {
                    self.label(
                        [plot.r + fs * 0.4, left[1] - fs * 0.8, fs * 4.1, fs * 1.6],
                        &label,
                        Align::Left,
                        fs,
                        self.ink,
                    );
                } else {
                    self.label(
                        [
                            plot.l - gutter,
                            left[1] - fs * 0.8,
                            gutter - fs * 0.46,
                            fs * 1.6,
                        ],
                        &label,
                        Align::Right,
                        fs,
                        self.ink,
                    );
                }
            }
        }
        let length = if hor { plot.height() } else { plot.width() };
        let slot = length / n as f32;
        let between = c.series.iter().any(|s| {
            matches!(
                s.kind,
                ChartKind::Column | ChartKind::Bar | ChartKind::Stock
            )
        }) || n == 1;
        let center = |i: usize| {
            let f = if between {
                (i as f32 + 0.5) / n as f32
            } else {
                i as f32 / (n - 1) as f32
            };
            let u = if c.x_axis.reversed { 1. - f } else { f };
            if hor {
                plot.b - u * length
            } else {
                plot.l + u * length
            }
        };
        if xy {
            for v in x.ticks() {
                let at = plot.l + x.at(v) * plot.width();
                if c.x_axis.grid || v == 0. {
                    self.stroke([at, plot.t], [at, plot.b], self.grid, 0.6);
                }
                if !c.x_axis.hidden {
                    self.centered(
                        [at, plot.b + fs * 1.15],
                        &fmt(v, &c.x_axis.format, false),
                        fs * 5.,
                        fs,
                        self.ink,
                    );
                }
            }
        } else if !c.x_axis.hidden {
            let step = if hor {
                (fs * 1.45 / slot).ceil()
            } else {
                let w = (0..n).map(|i| measure(&cat(i), fs)).fold(0., f32::max);
                ((w.min(fs * 11.) + fs * 0.6) / slot).ceil()
            }
            .max(1.) as usize;
            for i in (0..n).step_by(step) {
                let label = cat(i);
                if hor {
                    self.label(
                        [
                            plot.l - gutter,
                            center(i) - fs * 0.82,
                            gutter - fs * 0.42,
                            fs * 1.65,
                        ],
                        &label,
                        Align::Right,
                        fs,
                        self.ink,
                    );
                } else {
                    let w = (slot * step as f32).min(plot.width());
                    let mid = center(i).clamp(area.l + w * 0.5, area.r - w * 0.5);
                    self.centered([mid, plot.b + fs * 1.24], &label, w, fs, self.ink);
                }
            }
        }
        let mut labels = Vec::new();
        let mut order = (0..c.series.len()).collect::<Vec<_>>();
        // Plain area plots show the first series in front. Depth layers
        // likewise paint from the far wall to the front of the plot.
        if c.view_3d.is_some()
            || (c.kind == ChartKind::Area && c.series[0].grouping == ChartGrouping::Clustered)
        {
            order.reverse();
        }
        order.sort_by_key(|&i| match c.series[i].kind {
            ChartKind::Area | ChartKind::Surface => 0,
            ChartKind::Column | ChartKind::Bar => 1,
            _ => 2,
        });
        let max_bubble = c
            .series
            .iter()
            .flat_map(|s| s.sizes.iter().flatten())
            .map(|v| v.abs())
            .fold(0., f64::max)
            .max(1e-16);
        for j in order {
            if c.series[j].kind == ChartKind::Stock {
                continue;
            }
            let s = &c.series[j];
            let series = &vals[j];
            let scale = if s.secondary { &y2 } else { &y };
            let bar = matches!(s.kind, ChartKind::Column | ChartKind::Bar);
            let stack = s.grouping != ChartGrouping::Clustered;
            let matching = |t: &&ChartSeries| t.kind == s.kind && t.secondary == s.secondary;
            let count = if stack || depth.layers > 1 {
                1.
            } else {
                c.series.iter().filter(matching).count() as f32
            };
            let idx = if stack || depth.layers > 1 {
                0.
            } else {
                c.series[..j].iter().filter(matching).count() as f32
            };
            let pitch = 1. - c.overlap.clamp(-100., 100.) * 0.01;
            let thick = slot / (1. + c.gap.clamp(0., 500.) * 0.01 + (count - 1.) * pitch);
            let shift = if bar {
                (idx + 0.5 - count * 0.5) * thick * pitch
            } else {
                0.
            };
            let point = |i, number| {
                let value = scale.at(number);
                let cross = if s.kind.xy() {
                    let xval = s.x.get(i).copied().flatten().unwrap_or((i + 1) as f64);
                    plot.l + x.at(xval) * plot.width()
                } else {
                    center(i) + shift
                };
                if hor {
                    [plot.l + value * plot.width(), cross]
                } else {
                    [cross, plot.b - value * plot.height()]
                }
            };
            let mut curves: Vec<Vec<(Point, Point)>> = vec![vec![]];
            let mut dots = vec![];
            for i in 0..n {
                let Some(to) = series.to[i] else {
                    if c.blanks != "span" && !curves.last().unwrap().is_empty() {
                        curves.push(vec![]);
                    }
                    continue;
                };
                if s.kind.xy() && !s.x.is_empty() && s.x.get(i).copied().flatten().is_none() {
                    continue;
                }
                let start = if !stack && bar {
                    c.x_axis.cross.unwrap_or(0.)
                } else {
                    series.from[i]
                };
                let p = depth.at(point(i, to), j);
                let base = depth.at(point(i, start), j);
                let color = self.color(s, i);
                if bar {
                    let rect = if hor {
                        [
                            base[0].min(p[0]),
                            p[1] - thick / 2.,
                            (p[0] - base[0]).abs(),
                            thick,
                        ]
                    } else {
                        [
                            p[0] - thick / 2.,
                            base[1].min(p[1]),
                            thick,
                            (p[1] - base[1]).abs(),
                        ]
                    };
                    if rect[2].min(rect[3]) > 0.01 && c.view_3d.is_some() {
                        self.solid_bar(
                            base,
                            p,
                            thick,
                            depth,
                            color,
                            (scale.at(to) - scale.at(start)).abs(),
                        );
                    } else if rect[2].min(rect[3]) > 0.01 {
                        let mut b = block(rect, None);
                        ink(&mut b, color, s.alpha);
                        self.objects.push(b);
                    }
                } else if s.kind == ChartKind::Bubble {
                    let radius = s.sizes.get(i).copied().flatten().unwrap_or(1.);
                    if radius > 0. {
                        let sz = (radius / max_bubble).sqrt() as f32 * plot.radius() * 0.42;
                        self.dot(p, sz.max(1.), color, 0.7 * s.alpha);
                    }
                } else {
                    curves.last_mut().unwrap().push((p, base));
                    if s.marker || s.kind == ChartKind::Scatter && !s.line {
                        dots.push((p, color));
                    }
                }
                let raw = s.values.get(i).copied().flatten().unwrap_or(0.);
                let label = self.point_label(s, i, raw, series.pct[i]);
                if !label.is_empty() {
                    let inside = bar
                        && (stack || matches!(s.label_pos.as_str(), "ctr" | "inEnd" | "inBase"));
                    let (mid, col) = if inside {
                        (
                            [(p[0] + base[0]) * 0.5, (p[1] + base[1]) * 0.5],
                            tables::contrast(color),
                        )
                    } else if hor {
                        (
                            [
                                p[0] + (p[0] - base[0]).signum()
                                    * (measure(&label, fs) * 0.5 + fs * 0.38),
                                p[1],
                            ],
                            self.ink,
                        )
                    } else {
                        (
                            [
                                p[0],
                                p[1] + if raw < 0. || s.label_pos == "b" {
                                    fs
                                } else {
                                    -fs
                                },
                            ],
                            self.ink,
                        )
                    };
                    labels.push((mid, label, col));
                }
            }
            for seq in curves {
                if seq.len() < 2 {
                    continue;
                }
                let mut points = seq.iter().map(|a| a.0).collect::<Vec<_>>();
                let area = matches!(s.kind, ChartKind::Area | ChartKind::Surface);
                if c.view_3d.is_some() {
                    self.depth_band(&points, depth, s.color);
                    if area {
                        let &(a, b) = seq.last().unwrap();
                        if let Some(face) = path(
                            vec![a, b, depth.side(b), depth.side(a)],
                            Some(blend(s.color, 0, 0.22)),
                            None,
                            true,
                        ) {
                            self.objects.push(face);
                        }
                    }
                }
                if area {
                    points.extend(seq.iter().rev().map(|a| a.1));
                } else if s.smooth {
                    points = smooth(&points);
                }
                if !area && !s.line {
                    continue;
                }
                let border = Outline {
                    dashed: s.dashed,
                    ..rule(s.color, s.stroke)
                };
                if let Some(mut obj) = path(
                    points,
                    area.then_some(s.color),
                    (!area).then_some(border),
                    area,
                ) {
                    if area {
                        ink(&mut obj, s.color, s.alpha);
                    }
                    self.objects.push(obj);
                }
            }
            for (p, col) in dots {
                self.dot(p, s.marker_size, col, s.alpha);
            }
        }
        if let Some(price) = c.series.iter().find(|s| s.kind == ChartKind::Stock) {
            self.candles(plot, if price.secondary { &y2 } else { &y }, &center, slot);
        }
        for (point, label, color) in labels {
            let width = (measure(&label, fs) + fs * 0.5).min(area.width() * 0.4);
            let at = [
                point[0].clamp(area.l + width / 2., area.r - width / 2.),
                point[1].clamp(area.t + fs * 0.5, area.b - fs * 0.5),
            ];
            self.centered(at, &label, width, fs * 0.93, color);
        }
    }
    fn candles(&mut self, plot: Box2, y: &Scale, center: &impl Fn(usize) -> f32, slot: f32) {
        let prices = self
            .data
            .series
            .iter()
            .filter(|s| s.kind == ChartKind::Stock)
            .collect::<Vec<_>>();
        let len = prices.len();
        if len < 3 {
            return;
        }
        let width = slot / (1. + 0.01 * self.data.gap.clamp(0., 500.));
        let at = |v| plot.b - plot.height() * y.at(v);
        for i in 0..self.data.points() {
            let get = |j: usize| prices[j].values.get(i).copied().flatten();
            if let (Some(high), Some(low), Some(close)) = (get(len - 3), get(len - 2), get(len - 1))
            {
                let cx = center(i);
                self.stroke([cx, at(high)], [cx, at(low)], self.ink, 1.);
                if len >= 4
                    && let Some(open) = get(len - 4)
                {
                    let mut obj = block(
                        [
                            cx - width * 0.5,
                            at(open).min(at(close)),
                            width,
                            (at(open) - at(close)).abs().max(0.6),
                        ],
                        Some(if close < open {
                            self.data.stock_down
                        } else {
                            self.data.stock_up
                        }),
                    );
                    Arc::make_mut(&mut obj.design).outline = Some(rule(self.ink, 1.));
                    self.objects.push(obj);
                } else {
                    self.stroke(
                        [cx, at(close)],
                        [cx + slot * 0.28, at(close)],
                        self.ink,
                        1.8,
                    );
                }
                let label = self.point_label(prices[len - 1], i, close, None);
                if !label.is_empty() {
                    self.centered(
                        [cx, at(high).min(at(low)) - self.size],
                        &label,
                        slot,
                        self.size,
                        self.ink,
                    );
                }
            }
        }
    }
}
