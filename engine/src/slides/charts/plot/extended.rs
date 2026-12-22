use super::*;
fn median(v: &[f64]) -> f64 {
    (v[v.len() / 2] + v[(v.len() - 1) / 2]) / 2.
}
fn quartiles(v: &[f64], exclusive: bool) -> [f64; 3] {
    let n = if exclusive {
        v.len() / 2
    } else {
        v.len().div_ceil(2)
    }
    .max(1);
    [median(&v[..n]), median(v), median(&v[v.len() - n..])]
}
impl Plot<'_> {
    pub(super) fn extended(&mut self, area: Box2) {
        match self.data.kind {
            ChartKind::TreeMap | ChartKind::Sunburst => self.regions(area),
            ChartKind::BoxWhisker => self.whiskers(area),
            ChartKind::Funnel => self.funnel(area),
            ChartKind::Histogram | ChartKind::Pareto => self.histogram(area),
            ChartKind::Waterfall => self.waterfall(area),
            _ => {}
        }
    }
    fn regions(&mut self, area: Box2) {
        let c = self.data;
        self.plot_background(area);
        let series = &c.series[0];
        let values = &series.values;
        let mut sums = vec![0.];
        for v in values {
            sums.push(sums.last().copied().unwrap_or_default() + v.unwrap_or_default().max(0.));
        }
        let total = sums[values.len()];
        if total <= 0. {
            return;
        }
        let depth = c.levels.len();
        let radius = area.radius() * 0.98;
        let mid = area.mid();
        let ring = radius / (depth + 1) as f32;
        let mut parents = vec![(0usize, values.len(), area, 0usize)];
        for level in 0..=depth {
            let mut next = vec![];
            let names = if level == depth {
                &c.categories
            } else {
                &c.levels[depth - 1 - level]
            };
            for (first, last, region, parent_color) in parents {
                let total_here = sums[last] - sums[first];
                if total_here <= 0. {
                    continue;
                }
                let mut i = first;
                while i < last {
                    let mut j = i + 1;
                    let name = names.get(i).map(String::as_str).unwrap_or_default();
                    if level < depth {
                        while j < last && names.get(j).is_some_and(|s| s == name || s.is_empty()) {
                            j += 1;
                        }
                    }
                    let weight = sums[j] - sums[i];
                    if weight <= 0. {
                        i = j;
                        continue;
                    }
                    let palette = if depth == 0 {
                        i
                    } else if level == 0 {
                        next.len()
                    } else {
                        parent_color
                    };
                    let fill = blend(
                        c.palette_color(palette),
                        0xffffff,
                        (level as f32 * 0.12 + (i % 3) as f32 * 0.04).min(0.65),
                    );
                    let fill = if level == depth {
                        series.point_colors.get(&i).copied().unwrap_or(fill)
                    } else {
                        fill
                    };
                    let mut child_area = region;
                    let label = self.value_label(series, name, weight, None);
                    if c.kind == ChartKind::Sunburst {
                        let angle = (sums[i] / total) as f32 * TAU - FRAC_PI_2;
                        let arc = (weight / total) as f32 * TAU;
                        let inner = ring * level as f32;
                        let outer = inner + ring;
                        let steps = (arc * 24.).ceil().max(2.) as usize;
                        let pt = |i, r| polar(mid, r, angle + arc * i as f32 / steps as f32);
                        let mut pts = (0..=steps).map(|k| pt(k, outer)).collect::<Vec<_>>();
                        if level > 0 {
                            pts.extend((0..=steps).rev().map(|k| pt(k, inner)));
                        } else {
                            pts.push(mid);
                        }
                        if let Some(s) = path(pts, Some(fill), Some(rule(0xffffff, 0.7)), true) {
                            self.objects.push(s);
                        }
                        let r = inner + ring * 0.59;
                        let pos = polar(mid, r, angle + arc / 2.);
                        let width = (r * arc * 0.86).min(ring * 1.3);
                        if width > 2. * self.size && ring > self.size {
                            self.centered(pos, &label, width, self.size, tables::contrast(fill));
                        }
                    } else {
                        let a = ((sums[i] - sums[first]) / total_here) as f32;
                        let b = ((sums[j] - sums[first]) / total_here) as f32;
                        let mut rect = region;
                        if region.width() >= region.height() {
                            rect.l = region.l + a * region.width();
                            rect.r = region.l + b * region.width();
                        } else {
                            rect.t = region.t + a * region.height();
                            rect.b = region.t + b * region.height();
                        }
                        if rect.width() < 0.1 || rect.height() < 0.1 {
                            i = j;
                            continue;
                        }
                        self.objects.push(block(
                            [
                                rect.l,
                                rect.t,
                                (rect.width() - 1.).max(0.1),
                                (rect.height() - 1.).max(0.1),
                            ],
                            Some(fill),
                        ));
                        child_area = rect.shrink(1., 1.);
                        if !label.is_empty()
                            && rect.width() > self.size * 2.
                            && rect.height() > self.size * 1.5
                        {
                            let p = if level == depth {
                                rect.mid()
                            } else {
                                child_area.t += self.size * 1.64;
                                [rect.mid()[0], rect.t + self.size * 0.82]
                            };
                            self.centered(
                                p,
                                &label,
                                rect.width() - 2.,
                                self.size,
                                tables::contrast(fill),
                            );
                        }
                    }
                    if level < depth && child_area.width() > 0. && child_area.height() > 0. {
                        next.push((i, j, child_area, palette));
                    }
                    i = j;
                }
            }
            parents = next;
        }
    }
    fn axis_y(&mut self, mut area: Box2, bounds: [f64; 2]) -> (Box2, Scale) {
        let scale = Scale::new(bounds, &self.data.y_axis, false);
        let fs = self.size;
        let c = self.data;
        self.axis_title(area, &c.y_axis.title, true);
        self.axis_title(area, &c.x_axis.title, false);
        if !c.y_axis.title.is_empty() {
            area.l += fs * 1.9;
        }
        if !c.x_axis.title.is_empty() {
            area.b -= fs * 2.;
        }
        let gutter = if c.y_axis.hidden {
            0.
        } else {
            let width = scale
                .ticks()
                .map(|v| measure(&fmt(v, &c.y_axis.format, false), fs))
                .fold(0., f32::max);
            (width + fs * 0.95).min(area.width() * 0.32)
        };
        area.l += gutter;
        area.t += fs * 0.5;
        if !c.x_axis.hidden {
            area.b -= fs * 2.;
        }
        self.plot_background(area);
        for value in scale.ticks() {
            let y = area.b - scale.at(value) * area.height();
            if self.data.y_axis.grid {
                self.stroke([area.l, y], [area.r, y], self.grid, 0.6);
            }
            if c.y_axis.hidden {
                continue;
            }
            self.label(
                [
                    area.l - gutter,
                    y - fs * 0.86,
                    gutter - fs * 0.45,
                    fs * 1.72,
                ],
                &fmt(value, &c.y_axis.format, false),
                Align::Right,
                fs,
                self.ink,
            );
        }
        (area, scale)
    }
    fn whiskers(&mut self, area: Box2) {
        let c = self.data;
        let mut keys = vec![];
        let mut index = HashMap::new();
        for i in 0..c.points() {
            let label = c.categories.get(i).map(String::as_str).unwrap_or("");
            index.entry(label).or_insert_with(|| {
                keys.push(label);
                keys.len() - 1
            });
        }
        let mut samples: BTreeMap<(usize, usize), Vec<f64>> = BTreeMap::new();
        let mut bounds = [f64::INFINITY, f64::NEG_INFINITY];
        for (j, s) in c.series.iter().enumerate() {
            for (i, v) in s.values.iter().enumerate() {
                let Some(v) = *v else { continue };
                let key = c.categories.get(i).map(String::as_str).unwrap_or("");
                samples.entry((index[key], j)).or_default().push(v);
                bounds = [bounds[0].min(v), bounds[1].max(v)];
            }
        }
        let (rect, scale) = self.axis_y(area, bounds);
        let y = |v| rect.b - scale.at(v) * rect.height();
        if keys.is_empty() || rect.width() <= 0. || rect.height() <= 0. {
            return;
        }
        let step = rect.width() / keys.len() as f32;
        let mut previous = vec![None; c.series.len()];
        let bar = step * 0.76 / c.series.len() as f32;
        for ((k, j), sample) in &mut samples {
            sample.sort_by(f64::total_cmp);
            let [q1, m, q3] = quartiles(sample, c.exclusive);
            let limit = (q3 - q1) * 1.5;
            let min = sample
                .iter()
                .copied()
                .find(|&v| v >= q1 - limit)
                .unwrap_or(q1);
            let max = sample
                .iter()
                .rev()
                .copied()
                .find(|&v| v <= q3 + limit)
                .unwrap_or(q3);
            let x = rect.l + (*k as f32 + 0.12) * step + (*j as f32 + 0.5) * bar;
            let series = &c.series[*j];
            let col = self.color(series, *k);
            let half = bar * 0.41;
            self.stroke([x, y(min)], [x, y(max)], col, 1.);
            for value in [min, max] {
                self.stroke(
                    [x - half / 2., y(value)],
                    [x + half / 2., y(value)],
                    col,
                    1.,
                );
            }
            let mut s = block(
                [
                    x - half,
                    y(q3).min(y(q1)),
                    2. * half,
                    (y(q1) - y(q3)).abs().max(0.5),
                ],
                Some(blend(col, 0xffffff, 0.32)),
            );
            Arc::make_mut(&mut s.design).outline = Some(rule(col, 1.));
            self.objects.push(s);
            self.stroke([x - half, y(m)], [x + half, y(m)], col, 1.3);
            let mean = y(sample.iter().sum::<f64>() / sample.len() as f64);
            if series.mean_marker {
                let d = half.min(3.);
                for sign in [-1., 1.] {
                    self.stroke([x - d, mean - sign * d], [x + d, mean + sign * d], col, 1.1);
                }
            }
            if series.mean_line
                && let Some(p) = previous[*j].replace([x, mean])
            {
                self.stroke(p, [x, mean], col, 1.);
            }
            for &value in sample.iter() {
                let outlier = value < min || value > max;
                if outlier && series.outliers || !outlier && series.inner_points {
                    self.dot([x, y(value)], 3.6, col, if outlier { 1. } else { 0.7 });
                }
            }
            let label = self.value_label(series, keys[*k], m, None);
            if !label.is_empty() {
                self.centered(
                    [x, (y(max) - self.size).max(rect.t)],
                    &label,
                    bar,
                    self.size,
                    self.ink,
                );
            }
        }
        if c.x_axis.hidden {
            return;
        }
        for (i, label) in keys.iter().enumerate() {
            self.centered(
                [rect.l + (i as f32 + 0.5) * step, rect.b + self.size],
                label,
                step,
                self.size,
                self.ink,
            );
        }
    }
    fn waterfall(&mut self, area: Box2) {
        let c = self.data;
        let mut acc = 0.;
        let mut bounds = [0f64, 0f64];
        let totals = c
            .subtotals
            .iter()
            .copied()
            .collect::<std::collections::HashSet<_>>();
        let columns = c.series[0]
            .values
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let val = v.unwrap_or_default();
                let base = if totals.contains(&i) { 0. } else { acc };
                let top = base + val;
                if !totals.contains(&i) || i == 0 {
                    acc = top;
                }
                bounds = [bounds[0].min(top), bounds[1].max(top)];
                (
                    base,
                    top,
                    if totals.contains(&i) {
                        2
                    } else {
                        usize::from(val < 0.)
                    },
                )
            })
            .collect::<Vec<_>>();
        let (r, scale) = self.axis_y(area, bounds);
        if columns.is_empty() || r.width() <= 0. || r.height() <= 0. {
            return;
        }
        let step = r.width() / columns.len() as f32;
        let y = |v| r.b - scale.at(v) * r.height();
        for (i, (a, b, k)) in columns.into_iter().enumerate() {
            let x = r.l + (i as f32 + 0.5) * step;
            let series = &c.series[0];
            let fill = series
                .point_colors
                .get(&i)
                .copied()
                .unwrap_or_else(|| c.palette_color(k));
            self.objects.push(block(
                [
                    x - step * 0.35,
                    y(a).min(y(b)),
                    step * 0.70,
                    (y(a) - y(b)).abs().max(0.4),
                ],
                Some(fill),
            ));
            if series.connectors && i + 1 < c.points() {
                self.stroke(
                    [x + step * 0.35, y(b)],
                    [x + step * 0.65, y(b)],
                    self.grid,
                    0.75,
                );
            }
            if !c.x_axis.hidden {
                self.centered(
                    [x, r.b + self.size],
                    &c.label(i),
                    step * 0.98,
                    self.size,
                    self.ink,
                );
            }
            let label = self.point_label(series, i, b - a, None);
            if !label.is_empty() {
                self.centered(
                    [x, (y(a) + y(b)) / 2.],
                    &label,
                    step * 0.68,
                    self.size,
                    tables::contrast(fill),
                );
            }
        }
    }
    fn funnel(&mut self, area: Box2) {
        self.plot_background(area);
        let c = self.data;
        let s = &c.series[0];
        let max = s
            .values
            .iter()
            .flatten()
            .map(|v| v.abs())
            .fold(0f64, f64::max);
        let step = area.height() / s.values.len().max(1) as f32;
        let label = area.width() * 0.23;
        let x = area.mid()[0] + label / 2.;
        for (i, n) in s.values.iter().enumerate() {
            let Some(v) = *n else {
                continue;
            };
            let wide = (area.width() - label) * (v.abs() / max.max(f64::MIN_POSITIVE)) as f32;
            let y = area.t + (i as f32 + 0.5) * step;
            let fill = self.color(s, i);
            self.objects.push(block(
                [x - wide / 2., y - step * 0.46, wide, step * 0.92],
                Some(fill),
            ));
            self.centered(
                [area.l + label * 0.46, y],
                &c.label(i),
                label * 0.90,
                self.size,
                self.ink,
            );
            if wide > self.size * 2. {
                self.centered(
                    [x, y],
                    &self.point_label(s, i, v, None),
                    wide,
                    self.size,
                    tables::contrast(fill),
                );
            }
        }
    }
    fn histogram(&mut self, area: Box2) {
        let mut c = self.data.clone();
        let mut groups = buckets(&c.series[0].values, &c.categories, c.bins);
        if groups.is_empty() {
            return;
        }
        let pareto = c.kind == ChartKind::Pareto;
        if pareto {
            groups.sort_by(|a, b| b.1.total_cmp(&a.1));
        }
        c.kind = if pareto {
            ChartKind::Combo
        } else {
            ChartKind::Column
        };
        c.categories = groups.iter().map(|(s, _)| s.to_owned()).collect();
        c.series.truncate(1);
        c.series[0].kind = ChartKind::Column;
        c.series[0].values = groups.iter().map(|(_, v)| Some(*v)).collect();
        if pareto {
            let sum = groups.iter().map(|(_, n)| n).sum::<f64>();
            let mut running = 0.;
            let values = groups
                .iter()
                .map(|(_, n)| {
                    running += n;
                    (sum != 0.).then_some(running / sum)
                })
                .collect();
            let mut line =
                ChartSeries::new(ChartKind::Line, "累计占比", c.palette_color(1), values);
            line.secondary = true;
            line.labels = Some(ChartLabels::default());
            c.series.push(line);
            c.secondary_axis = c.pareto_axis();
        }
        let mut plot = Plot {
            data: &c,
            objects: vec![],
            size: self.size,
            ink: self.ink,
            grid: self.grid,
        };
        plot.cartesian(area);
        self.objects.extend(plot.objects);
    }
}
#[test]
fn quartile_modes() {
    assert_eq!(quartiles(&[1., 2., 3., 4., 5.], true), [1.5, 3., 4.5]);
    assert_eq!(quartiles(&[1., 2., 3., 4., 5.], false), [2., 3., 4.]);
    assert_eq!(quartiles(&[4.], true), [4., 4., 4.]);
}

/// Use Scott's normal reference rule for automatic widths. Keep both open
/// and closed endpoints explicit so exact threshold data is never counted
/// twice. Bound pathological bin counts before allocating plotting space.
fn buckets(values: &[Option<f64>], labels: &[String], bins: Binning) -> Vec<(String, f64)> {
    if bins.by_category {
        let mut groups: Vec<(String, f64)> = vec![];
        let mut positions = std::collections::HashMap::new();
        for (i, v) in values.iter().enumerate() {
            if let Some(v) = v {
                let key = labels.get(i).map_or("", String::as_str);
                let j = *positions.entry(key).or_insert_with(|| {
                    groups.push((key.to_string(), 0.));
                    groups.len() - 1
                });
                groups[j].1 += v;
            }
        }
        return groups;
    }
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    let mut count = 0.;
    let mut mean = 0.;
    let mut square = 0.;
    for &v in values.iter().flatten() {
        min = min.min(v);
        max = max.max(v);
        count += 1.;
        let d = v - mean;
        mean += d / count;
        square += d * (v - mean);
    }
    if count == 0. {
        return vec![];
    }
    let lo = bins
        .lower
        .unwrap_or_else(|| min.min(bins.upper.unwrap_or(min)));
    let hi = bins.upper.unwrap_or(max.max(lo));
    let span = hi - lo;
    let side = usize::from(bins.lower.is_some()) + usize::from(bins.upper.is_some());
    let auto = if count > 1. {
        3.5 * (square / (count - 1.)).sqrt() / count.cbrt()
    } else {
        0.
    };
    let step = bins.width.unwrap_or(auto);
    let target = bins.count.map_or_else(
        || {
            if step > 0. {
                (span / step).ceil() as usize
            } else {
                1
            }
        },
        |n| n.saturating_sub(side),
    );
    let n = if span <= 0. { 1 } else { target.clamp(1, 1024) };
    let step = if bins.count.is_some() || target > n || step <= 0. {
        span / n as f64
    } else {
        step
    };
    let mut result = Vec::with_capacity(n + side);
    let format_bound = |x| fmt(x, "", false);
    if bins.lower.is_some() {
        result.push((format!("≤ {}", format_bound(lo)), 0.));
    }
    for i in 0..n {
        let a = lo + i as f64 * step;
        let b = if i + 1 == n && bins.upper.is_some() {
            hi
        } else {
            lo + (i + 1) as f64 * step
        };
        let l = if bins.left_closed || i == 0 && bins.lower.is_none() {
            "["
        } else {
            "("
        };
        let r = if !bins.left_closed || i + 1 == n {
            "]"
        } else {
            ")"
        };
        let name = if a == b {
            format_bound(a)
        } else {
            format!("{l}{}, {}{r}", format_bound(a), format_bound(b))
        };
        result.push((name, 0.));
    }
    if bins.upper.is_some() {
        result.push((format!("> {}", format_bound(hi)), 0.));
    }
    for &v in values.iter().flatten() {
        let i = if bins.lower.is_some() && v <= lo {
            0
        } else if bins.upper.is_some() && v > hi {
            result.len() - 1
        } else {
            let index = if step == 0. { 0. } else { (v - lo) / step };
            let k = if bins.left_closed {
                index.floor()
            } else {
                index.ceil() - 1.
            };
            usize::from(bins.lower.is_some()) + (k as usize).min(n - 1)
        };
        result[i].1 += 1.;
    }
    result
}

#[test]
fn histogram_bounds_and_categories() {
    let data = [-2., 0., 2., 4., 5., 6.].map(Some);
    let cfg = Binning {
        width: Some(2.),
        lower: Some(0.),
        upper: Some(5.),
        ..Default::default()
    };
    let count = |b| {
        buckets(&data, &[], b)
            .into_iter()
            .map(|p| p.1)
            .collect::<Vec<_>>()
    };
    assert_eq!(count(cfg), [2., 1., 1., 1., 1.]);
    assert_eq!(
        count(Binning {
            left_closed: true,
            ..cfg
        }),
        [2., 0., 1., 2., 1.]
    );
    let nums = [Some(5.), None, Some(5.)];
    assert_eq!(
        buckets(&nums, &[], Default::default()),
        [("5".to_owned(), 2.)]
    );
    let labels = ["甲", "乙", "甲"].map(String::from);
    assert_eq!(
        buckets(
            &nums,
            &labels,
            Binning {
                by_category: true,
                ..Default::default()
            }
        ),
        [("甲".into(), 10.)]
    );
}
