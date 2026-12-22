//! Project cached numeric series to ordinary DrawingML primitives. This is a
//! static preview: no workbook loading, formulas, external links or data edits.
use super::{
    graphics::{block, caption, path, rule},
    theme::{Theme, flag},
    *,
};
type Xml<'a> = Node<'a, 'a>;
fn value<'a>(n: Xml<'a>, name: &str) -> Option<&'a str> {
    attr(child(n, name)?, "val")
}
fn scalar(n: Node, name: &str) -> Option<f32> {
    number(child(n, name)?, "val")
}
fn series<'a>(s: Xml<'a>, name: &str) -> Option<Vec<Option<&'a str>>> {
    let mut values = Vec::new();
    for pt in child(s, name)?.descendants().filter(|t| tag(*t, "pt")) {
        let index = attr(pt, "idx")?.parse::<usize>().ok()?;
        if index >= 512 {
            return None;
        }
        values.resize(values.len().max(index + 1), None);
        let text = child(pt, "v")?.text().unwrap_or("");
        if text.len() > 2048 {
            return None;
        }
        values[index] = Some(text)
    }
    Some(values)
}
struct Series<'a> {
    name: &'a str,
    values: Vec<Option<f32>>,
    color: u32,
    show: bool,
}
fn decimal(x: f32, pct: bool) -> String {
    let n = if pct { x * 100. } else { x };
    let mut s = if n != 0. && !(0.0001..1e8).contains(&n.abs()) {
        format!("{n:.2e}")
    } else {
        format!("{n:.4}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    };
    if pct {
        s.push('%')
    }
    s
}
struct Plot {
    font: String,
    size: f32,
    ink: u32,
    shapes: Vec<Shape>,
}
impl Plot {
    fn label(&mut self, rect: [f32; 4], text: &str, align: Align) {
        if text.is_empty() {
            return;
        }
        let mut s = block(rect, None);
        caption(&mut s, text, self.size, self.ink, align, &self.font);
        self.shapes.push(s)
    }
}
fn auto_step(span: f32) -> f32 {
    let base = 10_f32.powf((span / 7.).log10().floor());
    [1., 2., 2.5, 5., 10.]
        .into_iter()
        .find(|v| *v * base * 8. >= span)
        .unwrap_or(10.)
        * base
}
fn palette(theme: &Theme, style: usize, i: usize, count: usize) -> u32 {
    let accent = |n| theme.value(&format!("accent{n}")).unwrap_or(0x4f81bd);
    let k = style.saturating_sub(1) % 8;
    if k < 2 {
        return accent(i % 6 + 1);
    }
    let c = accent(k - 1);
    if count <= 1 {
        return c;
    }
    let t = i as f32 / (count - 1) as f32;
    if t < 0.35 {
        blend(c, 0, 0.3 - t * 0.8)
    } else {
        blend(c, 0xffffff, (t - 0.35) * 0.96)
    }
}
pub(super) fn render(
    xml: &str,
    theme: &Theme,
    [w, h]: [f32; 2],
    budget: &mut usize,
) -> Option<Group> {
    let doc = Document::parse(xml).ok()?;
    let root = doc.root_element();
    let chart = child(root, "chart")?;
    let plot = child(chart, "plotArea")?;
    let types = plot
        .children()
        .filter(|v| v.is_element() && v.tag_name().name().ends_with("Chart"))
        .collect::<Vec<_>>();
    let [kind] = types.as_slice() else {
        return None;
    };
    let line = tag(*kind, "lineChart");
    if !(line || tag(*kind, "barChart") && value(*kind, "barDir") != Some("bar"))
        || w < 64.
        || h < 42.
    {
        return None;
    }
    let stacked = matches!(value(*kind, "grouping"), Some("stacked" | "percentStacked"));
    let hundred = value(*kind, "grouping") == Some("percentStacked");
    let list = kind
        .children()
        .filter(|v| tag(*v, "ser"))
        .take(33)
        .collect::<Vec<_>>();
    if list.is_empty() || list.len() > 32 {
        return None;
    }
    let cats = series(list[0], "cat").unwrap_or_default();
    let style = scalar(root, "style").unwrap_or(2.) as usize;
    let show = |s| {
        child(s, "dLbls")
            .and_then(|n| child(n, "showVal"))
            .and_then(|n| flag(n, "val"))
    };
    let mut all = Vec::new();
    let mut n = 0;
    for (i, &s) in list.iter().enumerate() {
        let values = series(s, "val")?
            .into_iter()
            .map(|e| {
                e.and_then(|x| x.parse::<f32>().ok())
                    .filter(|x| x.is_finite() && x.abs() <= 1e18)
            })
            .collect::<Vec<_>>();
        let name = child(s, "tx")
            .and_then(|n| desc(n, "v"))
            .and_then(|v| v.text())
            .unwrap_or("");
        if name.len() > 1024 {
            return None;
        }
        let color = child(s, "spPr")
            .and_then(|p| theme.solid(child(p, "ln").filter(|_| line).unwrap_or(p)))
            .map_or_else(|| palette(theme, style, i, list.len()), |x| x.color);
        n = n.max(values.len());
        all.push(Series {
            name,
            values,
            color,
            show: show(s).or_else(|| show(*kind)).unwrap_or(false),
        });
    }
    if n == 0 || n * all.len() > 4096 {
        return None;
    }
    let axis = child(plot, "valAx");
    let range = axis.and_then(|a| child(a, "scaling"));
    let pct = axis
        .and_then(|a| child(a, "numFmt"))
        .and_then(|t| attr(t, "formatCode"))
        .is_some_and(|f| f.contains('%'))
        || hundred;
    let mut low = 0f32;
    let mut high = 0f32;
    let mut totals = vec![[0f32; 2]; n];
    for s in &all {
        for (j, x) in s.values.iter().enumerate() {
            let Some(x) = *x else { continue };
            let sign = usize::from(x < 0.);
            totals[j][sign] += x;
            let y = if stacked { totals[j][sign] } else { x };
            low = low.min(y);
            high = high.max(y);
        }
    }
    if hundred {
        low = if low < 0. { -1. } else { 0. };
        high = if high > 0. { 1. } else { 0. };
    }
    if low == high {
        high = 1.
    }
    let step = axis
        .and_then(|a| scalar(a, "majorUnit"))
        .unwrap_or_else(|| if hundred { 0.1 } else { auto_step(high - low) })
        .clamp(1e-12, 1e20);
    let min = range
        .and_then(|r| scalar(r, "min"))
        .unwrap_or_else(|| (low / step).floor() * step);
    let max = range.and_then(|r| scalar(r, "max")).unwrap_or_else(|| {
        // Leave headroom above a column that would touch the top gridline.
        let padding = if !hundred && high > 0. {
            (high - low) * 0.05
        } else {
            0.
        };
        ((high + padding) / step).ceil() * step
    });
    if !max.is_finite()
        || !min.is_finite()
        || max <= min
        || !step.is_finite()
        || (max - min) / step > 128.
    {
        return None;
    }
    let fs = (h / 32.).clamp(4., 10.);
    let mut out = Plot {
        font: theme.font("+mn-lt", false),
        size: fs,
        ink: theme.value("tx1").unwrap_or(0x222222),
        shapes: vec![],
    };
    if let Some(pr) = child(root, "spPr") {
        let bg = theme.solid(pr).map(|bg| bg.color);
        let edge = child(pr, "ln").and_then(|ln| {
            let color = theme.solid(ln)?.color;
            Some(rule(
                color,
                (number(ln, "w").unwrap_or(9525.) / 12700.).clamp(0., 12.),
            ))
        });
        if bg.is_some() || edge.is_some() {
            let mut frame = block([0., 0., w, h], bg);
            Arc::make_mut(&mut frame.design).outline = edge;
            out.shapes.push(frame);
        }
    }
    let mut top = fs * 1.2;
    if let Some(title) = child(chart, "title") {
        let auto = child(chart, "autoTitleDeleted").and_then(|n| flag(n, "val"));
        let text = if let Some(tx) = child(title, "tx") {
            // A linked title is rendered only from its embedded string cache.
            tx.descendants()
                .filter(|v| tag(*v, "t") || tag(*v, "v"))
                .filter_map(|v| v.text())
                .collect::<String>()
        } else if auto == Some(false) {
            if all.len() == 1 && !all[0].name.is_empty() {
                all[0].name.to_owned()
            } else if value(root, "lang").is_some_and(|s| s.starts_with("zh")) {
                "图表标题".into()
            } else {
                "Chart Title".into()
            }
        } else {
            String::new()
        };
        let font_size = child(title, "txPr")
            .and_then(|pr| desc(pr, "defRPr"))
            .and_then(|r| number(r, "sz"))
            .map_or(fs * 1.35, |v| (v / 100.).clamp(4., h * 0.25));
        if !text.is_empty() {
            out.size = font_size;
            out.label([0., fs * 0.55, w, font_size * 1.55], &text, Align::Center);
            out.size = fs;
            if child(title, "overlay").and_then(|n| flag(n, "val")) != Some(true) {
                top = font_size * 1.55 + fs * 2.;
            }
        }
    }
    let legend = child(chart, "legend").is_some() && all.iter().any(|s| !s.name.is_empty());
    let bottom = h - if legend { fs * 5.9 } else { fs * 2.7 };
    let left = if pct { fs * 3.8 } else { fs * 2.2 };
    let right = w - fs * 1.45;
    if right <= left || bottom <= top {
        return None;
    }
    let y = |v: f32| bottom - (bottom - top) * ((v - min) / (max - min)).clamp(0., 1.);
    let grid = axis.is_some_and(|a| child(a, "majorGridlines").is_some());
    for i in 0..=(((max - min) / step).round() as u32).min(128) {
        let v = min + i as f32 * step;
        let at = y(v);
        out.label(
            [0., at - fs * 0.8, left - 2., fs * 1.6],
            &decimal(v, pct),
            Align::Right,
        );
        if grid || v.abs() < step * 0.01 {
            out.shapes.push(block(
                [left, at, right - left, 0.65],
                Some(blend(out.ink, 0xffffff, 0.82)),
            ))
        }
    }
    let slot = (right - left) / n as f32;
    let gap = scalar(*kind, "gapWidth").unwrap_or(150.).clamp(0., 500.) / 100.;
    let cols = if stacked { 1. } else { all.len() as f32 };
    // Negative c:overlap leaves space between adjacent clustered columns.
    // c:gapWidth, by contrast, separates entire categories.
    let overlap = scalar(*kind, "overlap").unwrap_or(0.).clamp(-100., 100.) / 100.;
    let bw = slot / (gap + 1. + (cols - 1.) * (1. - overlap));
    let pitch = bw * (1. - overlap);
    let mut lines = vec![None; all.len()];
    let mut labels = vec![];
    for (i, total) in totals.iter().enumerate() {
        let cx = left + (i as f32 + 0.5) * slot;
        let category = cats
            .get(i)
            .copied()
            .flatten()
            .map(str::to_owned)
            .unwrap_or_else(|| (i + 1).to_string());
        out.label(
            [cx - slot * 0.5, bottom + 1., slot, fs * 1.85],
            &category,
            Align::Center,
        );
        let mut stack = [0f32; 2];
        for (j, s) in all.iter().enumerate() {
            let Some(x) = s.values.get(i).copied().flatten() else {
                lines[j] = None;
                continue;
            };
            let sign = usize::from(x < 0.);
            let from = if stacked { stack[sign] } else { 0. };
            let to = from
                + if hundred && total[sign] != 0. {
                    x / total[sign].abs()
                } else {
                    x
                };
            stack[sign] = to;
            let mid = if stacked || line {
                cx
            } else {
                cx + (j as f32 + 0.5 - cols * 0.5) * pitch
            };
            let height = (y(to) - y(from)).abs();
            if line {
                let here = [cx, y(to)];
                if let Some(prev) = lines[j]
                    && let Some(p) = path(vec![prev, here], None, Some(rule(s.color, 2.)), false)
                {
                    out.shapes.push(p)
                }
                let mut dot = block([cx - 2., y(to) - 2., 4., 4.], Some(s.color));
                dot.geom = Geometry::Ellipse;
                out.shapes.push(dot);
                lines[j] = Some(here);
            } else if height > 0.01 {
                let mut bar = block(
                    [mid - bw * 0.5, y(from).min(y(to)), bw, height],
                    Some(s.color),
                );
                Arc::make_mut(&mut bar.design).outline = Some(rule(0xffffff, 0.8));
                out.shapes.push(bar);
            }
            if s.show {
                let at = if stacked && !line {
                    (y(from) + y(to)) * 0.5
                } else if x < 0. {
                    y(to) + fs * 0.7
                } else {
                    y(to) - fs * 0.67
                };
                let width = if line { slot } else { bw };
                labels.push((
                    [mid - width * 0.5, at - fs * 0.65, width, fs * 1.3],
                    decimal(x, pct && !hundred),
                ));
            }
        }
    }
    out.size = fs * 0.9;
    for (rect, v) in labels {
        out.label(rect, &v, Align::Center)
    }
    if legend {
        let lengths: Vec<_> = all
            .iter()
            .map(|s| fs * (2.1 + s.name.chars().count() as f32 * 0.5))
            .collect();
        let total = lengths.iter().sum::<f32>();
        let mut x = (w - total).max(0.) * 0.5;
        let k = (w / total).min(1.);
        for (s, width) in all.iter().zip(lengths) {
            let side = 0.52 * fs * k;
            let width = width * k;
            out.shapes
                .push(block([x, h - fs * 2.03, side, side], Some(s.color)));
            out.label(
                [
                    x + 1.6 * side,
                    h - 2.65 * fs,
                    (width - 1.8 * side).max(0.01),
                    1.75 * fs,
                ],
                s.name,
                Align::Left,
            );
            x += width;
        }
    }
    *budget = budget.checked_sub(out.shapes.len())?;
    Some(Group {
        space: [0., 0., w, h],
        objects: out.shapes,
    })
}
