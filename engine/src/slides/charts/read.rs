use super::*;
type Xml<'a> = Node<'a, 'a>;
pub(super) fn value<'a>(p: Xml<'a>, key: &str) -> Option<&'a str> {
    attr(child(p, key)?, "val")
}
pub(super) fn num(n: Node, k: &str) -> Option<f64> {
    value(n, k)?.parse().ok().filter(|v| valid(*v))
}
fn yes(n: Node, k: &str) -> bool {
    child(n, k).is_some_and(|v| flag(v, "val") != Some(false))
}
pub(super) fn title(n: Node) -> String {
    let Some(tx) = child(n, "title").and_then(|t| child(t, "tx")) else {
        return String::new();
    };
    tx.descendants()
        .filter(|t| tag(*t, "t") || tag(*t, "v"))
        .filter_map(|n| n.text())
        .collect()
}
fn axis(n: Node) -> ChartAxis {
    let bounds = child(n, "scaling");
    let get = |key| bounds.and_then(|r| num(r, key));
    ChartAxis {
        title: title(n),
        min: get("min"),
        max: get("max"),
        step: num(n, "majorUnit").filter(|v| *v > 0.),
        reversed: bounds.and_then(|b| value(b, "orientation")) == Some("maxMin"),
        hidden: yes(n, "delete") || value(n, "tickLblPos") == Some("none"),
        grid: child(n, "majorGridlines").is_some(),
        format: child(n, "numFmt")
            .and_then(|p| attr(p, "formatCode"))
            .unwrap_or("")
            .to_string(),
        log: get("logBase").filter(|v| (2.0..=1000.).contains(v)),
        cross: num(n, "crossesAt"),
    }
}

fn labels(n: Node) -> Option<ChartLabels> {
    let d = child(n, "dLbls")?;
    if yes(d, "delete") {
        return Some(ChartLabels::default());
    }
    Some(ChartLabels {
        value: yes(d, "showVal"),
        category: yes(d, "showCatName"),
        percent: yes(d, "showPercent"),
        name: yes(d, "showSerName"),
    })
}
fn family(g: Node) -> Option<ChartKind> {
    use ChartKind::*;
    Some(match g.tag_name().name() {
        "barChart" | "bar3DChart" => {
            if value(g, "barDir") == Some("bar") {
                Bar
            } else {
                Column
            }
        }
        "lineChart" | "line3DChart" => Line,
        "areaChart" | "area3DChart" => Area,
        "pieChart" | "pie3DChart" | "ofPieChart" => Pie,
        "doughnutChart" => Doughnut,
        "scatterChart" => Scatter,
        "bubbleChart" => Bubble,
        "radarChart" => Radar,
        "stockChart" => Stock,
        "surfaceChart" | "surface3DChart" => Surface,
        _ => return None,
    })
}

/// Only local rectangular references are eligible. No formulas, defined
/// names, dynamic ranges, links to a second file, or network lookups.
pub(in crate::office) fn range(formula: &str) -> Option<(String, sheet::Coord, sheet::Coord)> {
    let result = area(formula)?;
    let (_, a, b) = &result;
    (a.0 == b.0 || a.1 == b.1).then_some(result)
}
// Hierarchy charts use one contiguous rectangle, ordered root to leaf.
pub(in crate::office) fn area(formula: &str) -> Option<(String, sheet::Coord, sheet::Coord)> {
    let (tab, area) = formula.trim().rsplit_once('!')?;
    let tab = tab
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
        .unwrap_or(tab)
        .replace("''", "'");
    if tab.contains(['[', ']', '/', '\\', ':']) {
        return None;
    }
    let (a, b) = area.split_once(':').unwrap_or((area, area));
    let a = sheet::parse_address(a)?;
    let b = sheet::parse_address(b)?;
    if b.0 < a.0 || b.1 < a.1 {
        return None;
    }
    let rows = b.0 - a.0 + 1;
    let cols = b.1 - a.1 + 1;
    if rows > MAX_POINTS || cols > MAX_POINTS || rows * cols > MAX_VALUES || rows > 1 && cols > 16 {
        return None;
    }
    Some((tab, a, b))
}

pub(super) struct Data<'a> {
    owner: Option<(&'a Package, &'a str)>,
    id: Option<&'a str>,
    workbook: std::cell::OnceCell<Option<sheet::Book>>,
    names: std::cell::OnceCell<HashMap<String, String>>,
}
impl<'a> Data<'a> {
    pub(super) fn new(owner: Option<(&'a Package, &'a str)>, id: Option<&'a str>) -> Self {
        Self {
            owner,
            id,
            workbook: Default::default(),
            names: Default::default(),
        }
    }
    /// Excel stores ChartEx data as hidden names such as _xlchart.v1.0,
    /// often without a point cache. Resolve only bounded, local address ranges.
    /// Expressions, external sources and dynamic functions remain inert.
    pub(super) fn reference(&self, formula: &str) -> Option<String> {
        let formula = formula.trim();
        if formula.len() > 2048 {
            return None;
        }
        if formula.contains('!') || formula.contains(['(', ')', '[', ']']) {
            return Some(formula.to_owned());
        }
        let names = self.names.get_or_init(|| {
            let mut map = HashMap::new();
            if let Some((pkg, path)) = self.owner
                && path.starts_with("xl/")
                && let Ok(xml) = pkg.xml("xl/workbook.xml")
                && let Ok(doc) = Document::parse(&xml)
            {
                for item in doc
                    .descendants()
                    .filter(|n| tag(*n, "definedName"))
                    .take(16384)
                {
                    if let (Some(k), Some(v)) = (attr(item, "name"), item.text())
                        && k.len() <= 256
                        && v.len() <= 2048
                        && attr(item, "localSheetId").is_none()
                        && area(v).is_some()
                    {
                        map.insert(k.to_ascii_lowercase(), v.to_owned());
                    }
                }
            }
            map
        });
        Some(
            names
                .get(&formula.to_ascii_lowercase())
                .cloned()
                .unwrap_or_else(|| formula.to_owned()),
        )
    }
    pub(super) fn local(&self, ref_node: Node) -> Option<Vec<Option<String>>> {
        let (tab, a, b) = range(&self.reference(desc(ref_node, "f")?.text()?)?)?;
        self.read_cells(tab, a, b)
    }
    pub(super) fn hierarchy(&self, ref_node: Node) -> Option<Vec<Vec<String>>> {
        let (tab, a, b) = area(&self.reference(desc(ref_node, "f")?.text()?)?)?;
        let cols = b.1 - a.1 + 1;
        if !(2..=16).contains(&cols) {
            return None;
        }
        let values = self.read_cells(tab, a, b)?;
        let mut levels = vec![Vec::with_capacity(b.0 + 1 - a.0); cols];
        for (index, value) in values.into_iter().enumerate() {
            levels[cols - 1 - index % cols].push(value.unwrap_or_default());
        }
        Some(levels)
    }
    fn read_cells(
        &self,
        tab: String,
        a: sheet::Coord,
        b: sheet::Coord,
    ) -> Option<Vec<Option<String>>> {
        let book = self
            .workbook
            .get_or_init(|| {
                let (pkg, path) = self.owner?;
                if path.starts_with("xl/charts/") {
                    return sheet::Book::read(pkg.clone()).ok();
                }
                let file = pkg.rels(path).ok()?.get(self.id?)?.clone();
                if !file.to_ascii_lowercase().ends_with(".xlsx") {
                    return None;
                }
                let data = pkg.get(&file).ok()?;
                if data.len() > 8 * 1024 * 1024 {
                    return None;
                }
                let wb = Package::with_limit(
                    crate::office::source::Source::memory(data),
                    48 * 1024 * 1024,
                )
                .ok()?;
                sheet::Book::read(wb).ok()
            })
            .as_ref()?;
        let sh = book
            .sheets
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(&tab))?;
        if sh.paged() && !sh.ready(b.0) {
            return None;
        }
        sh.prepare(a.0..b.0 + 1, &std::sync::atomic::AtomicBool::new(false))
            .ok()?;
        Some(
            (a.0..=b.0)
                .flat_map(|r| (a.1..=b.1).map(move |c| (r, c)))
                .map(|at| {
                    let v = sh.cached(at).unwrap_or_else(|| sh.input(at));
                    if v.is_empty() || v.starts_with('=') || v.len() > 8192 {
                        None
                    } else {
                        Some(v.into_owned())
                    }
                })
                .collect(),
        )
    }
    fn points(&self, s: Node, k: &str) -> Option<Vec<Option<String>>> {
        let Some(src) = child(s, k) else {
            return Some(vec![]);
        };
        let count = desc(src, "ptCount")
            .and_then(|c| attr(c, "val"))
            .and_then(|n| n.parse::<usize>().ok())
            .unwrap_or(0);
        if count > MAX_POINTS {
            return None;
        }
        let mut vals = vec![None; count];
        let mut any = false;
        for item in src.descendants().filter(|n| tag(*n, "pt")) {
            let j = attr(item, "idx")?.parse::<usize>().ok()?;
            if j >= MAX_POINTS {
                return None;
            }
            let value = child(item, "v").and_then(|t| t.text()).unwrap_or("");
            if value.len() > 8192 {
                return None;
            }
            vals.resize(vals.len().max(j + 1), None);
            // For multi-level category caches use the innermost text.
            if vals[j].is_none() {
                vals[j] = Some(value.to_string());
            }
            any = true;
        }
        if !any {
            if let Some(v) = child(src, "v").and_then(|n| n.text()) {
                return Some(vec![Some(v.to_owned())]);
            }
            if let Some(v) = self.local(src) {
                return Some(v);
            }
        }
        Some(vals)
    }
    fn numbers(&self, s: Node, k: &str) -> Option<Vec<Option<f64>>> {
        Some(
            self.points(s, k)?
                .iter()
                .map(|v| v.as_deref()?.parse().ok().filter(|v| valid(*v)))
                .collect(),
        )
    }
}

pub(super) fn color(pr: Node, theme: &Theme, line: bool) -> Option<Stop> {
    let props = child(pr, "spPr")?;
    let parent = if line {
        child(props, "ln").unwrap_or(props)
    } else {
        props
    };
    let fill = drawing::fill_node(parent)?;
    theme.paint(fill, None).map(|p| p.sample(0.5))
}

pub(in crate::office::slides) fn read(
    xml: &str,
    theme: &Theme,
    owner: Option<(&Package, &str)>,
) -> Option<Chart> {
    let doc = Document::parse(xml).ok()?;
    let root = doc.root_element();
    let theme = &theme.chart_map(root);
    if root.tag_name().namespace() == Some(extended::NS) {
        return extended::read(root, theme, owner);
    }
    let ch = child(root, "chart")?;
    let plot = child(ch, "plotArea")?;
    let groups = plot
        .children()
        .filter(Node::is_element)
        .filter_map(|n| Some((n, family(n)?)))
        .collect::<Vec<_>>();
    let &(first, kind) = groups.first()?;
    let volume = groups.len() == 2
        && groups.iter().any(|(_, k)| *k == ChartKind::Stock)
        && groups.iter().any(|(g, k)| {
            *k == ChartKind::Column && g.children().filter(|s| tag(*s, "ser")).count() == 1
        });
    let kind = if volume {
        ChartKind::Stock
    } else if groups.iter().any(|(_, k)| *k != kind) {
        ChartKind::Combo
    } else {
        kind
    };
    let mut c = Chart::new(kind);
    c.series.clear();
    c.categories.clear();
    c.source = owner.map(|(_, p)| p.to_string());
    let source = Data::new(owner, child(root, "externalData").and_then(rid));
    c.ink = theme.value("tx1").unwrap_or(0x29394a);
    c.font = theme.font("+mn-lt", false);
    let font = |pr| {
        desc(pr, "defRPr")
            .and_then(|r| number(r, "sz"))
            .map(|v| (v / 100.).clamp(4., 96.))
    };
    c.font_size = child(root, "txPr").and_then(font);
    if let Some(title) = child(ch, "title") {
        c.title_size = child(title, "txPr").and_then(font).or_else(|| {
            desc(title, "rPr")
                .and_then(|r| number(r, "sz"))
                .map(|x| x / 100.)
        });
    }
    c.title = title(ch);
    c.legend = child(ch, "legend").map_or(Legend::None, |l| match value(l, "legendPos") {
        Some("l") => Legend::Left,
        Some("t") => Legend::Top,
        Some("b") => Legend::Bottom,
        _ => Legend::Right,
    });
    c.labels = labels(first).unwrap_or_default();
    c.gap = num(first, "gapWidth").unwrap_or(150.).clamp(0., 500.) as f32;
    c.overlap = num(first, "overlap").unwrap_or(0.).clamp(-100., 100.) as f32;
    c.hole = num(first, "holeSize").unwrap_or(50.).clamp(10., 90.) as f32;
    c.start_angle = num(first, "firstSliceAng").unwrap_or(0.).rem_euclid(360.) as f32;
    c.background_image = PictureFill::read(root, owner);
    c.plot_image = PictureFill::read(plot, owner);
    c.background = color(root, theme, false).map(|v| v.color);
    c.plot_fill = color(plot, theme, false).map(|v| v.color);
    c.edge = child(root, "spPr")
        .and_then(|p| child(p, "ln"))
        .and_then(|l| Some((theme.solid(l)?.color, points(l, "w").unwrap_or(0.75))));
    c.blanks = value(ch, "dispBlanksAs").unwrap_or("gap").to_owned();
    let palette = colors::read(owner, theme);
    c.palette = palette;
    let main_axes = first
        .children()
        .filter(|v| tag(*v, "axId"))
        .filter_map(|v| attr(v, "val"))
        .collect::<Vec<_>>();
    let mut main_value = None;
    let mut x_value = None;
    for n in plot
        .children()
        .filter(|n| tag(*n, "valAx") || tag(*n, "catAx") || tag(*n, "dateAx"))
    {
        let primary =
            main_axes.is_empty() || value(n, "axId").is_some_and(|id| main_axes.contains(&id));
        let x = !tag(n, "valAx")
            || kind.xy()
                && (matches!(value(n, "axPos"), Some("b" | "t"))
                    || main_axes.first().copied() == value(n, "axId"));
        if x && primary {
            x_value = Some(axis(n));
        } else if !x && primary && main_value.is_none() {
            main_value = Some(axis(n));
        } else if !x {
            c.secondary_axis = axis(n);
        }
    }
    c.y_axis = main_value.unwrap_or_default();
    c.x_axis = x_value.unwrap_or_default();
    let style = num(root, "style").unwrap_or(2.) as usize;
    let mut work = 0;
    for (g, kind) in groups {
        let is_3d = g.tag_name().name().contains("3D");
        if is_3d && c.kind.has_3d() {
            c.view_3d = Some(ChartView3D::read(ch, g));
        }
        if tag(g, "ofPieChart") && c.kind == ChartKind::Pie {
            c.pie_detail = Some(PieDetail::read(g));
        }
        if kind == ChartKind::Surface {
            c.contour = !is_3d || child(ch, "view3D").is_some_and(|v| num(v, "rotX") == Some(90.));
            c.wireframe = yes(g, "wireframe");
            if let Some(bands) = child(g, "bandFmts") {
                for band in bands.children().filter(|b| tag(*b, "bandFmt")) {
                    if let (Some(i), Some(fill)) = (num(band, "idx"), color(band, theme, false))
                        && let Some(slot) = c.palette.get_mut(i as usize)
                    {
                        *slot = fill.color;
                    }
                }
            }
        }
        if kind == ChartKind::Stock
            && let Some(bars) = child(g, "upDownBars")
        {
            c.gap = num(bars, "gapWidth").unwrap_or(150.).clamp(0., 500.) as f32;
            for (tag, out) in [("upBars", &mut c.stock_up), ("downBars", &mut c.stock_down)] {
                if let Some(fill) = child(bars, tag).and_then(|v| color(v, theme, false)) {
                    *out = fill.color;
                }
            }
        }
        let second = !main_axes.is_empty()
            && g.children()
                .filter(|v| tag(*v, "axId"))
                .filter_map(|v| attr(v, "val"))
                .any(|v| !main_axes.contains(&v));
        let count = g.children().filter(|s| tag(*s, "ser")).count();
        let grouping = match value(g, "grouping") {
            Some("stacked") => ChartGrouping::Stacked,
            Some("percentStacked") => ChartGrouping::Percent,
            _ => ChartGrouping::Clustered,
        };
        for s in g.children().filter(|s| tag(*s, "ser")) {
            if c.series.len() >= MAX_SERIES {
                return None;
            }
            let i = c.series.len();
            let names = source.points(s, "tx")?;
            let name = names.into_iter().flatten().next().unwrap_or_default();
            let axis = if kind.xy() { "yVal" } else { "val" };
            let values = source.numbers(s, axis)?;
            work += values.len();
            if work > MAX_VALUES {
                return None;
            }
            if !kind.xy() && c.categories.is_empty() {
                let labels = source.points(s, "cat")?;
                c.categories = labels.into_iter().map(|n| n.unwrap_or_default()).collect();
            }
            let line_kind = matches!(
                kind,
                ChartKind::Line | ChartKind::Radar | ChartKind::Scatter | ChartKind::Stock
            );
            let explicit = color(s, theme, line_kind);
            let k = style.saturating_sub(1) % 8;
            let fallback = if k < 2 {
                palette[i % 8]
            } else {
                let base = palette[k - 2];
                let t = i as f32 / count.saturating_sub(1).max(1) as f32;
                if count == 1 {
                    base
                } else if t < 0.35 {
                    blend(base, 0, 0.3 - t * 0.8)
                } else {
                    blend(base, 0xffffff, (t - 0.35) * 0.96)
                }
            };
            let mut series =
                ChartSeries::new(kind, name, explicit.map_or(fallback, |v| v.color), values);
            if owner.is_some_and(|(_, p)| p.starts_with("xl/")) {
                series.references = [
                    "tx",
                    if kind.xy() { "xVal" } else { "cat" },
                    axis,
                    "bubbleSize",
                ]
                .map(|key| {
                    let reference = desc(child(s, key)?, "f")?.text()?;
                    source.reference(reference)
                });
            }
            series.alpha = explicit.map_or(1., |v| v.alpha);
            series.secondary = second;
            series.grouping = grouping;
            series.labels = labels(s).or_else(|| labels(g));
            series.label_pos = child(s, "dLbls")
                .or_else(|| child(g, "dLbls"))
                .and_then(|v| value(v, "dLblPos"))
                .unwrap_or("")
                .to_owned();
            series.format = child(s, axis)
                .and_then(|v| desc(v, "formatCode"))
                .and_then(|v| v.text())
                .unwrap_or("")
                .to_string();
            series.explosion = num(s, "explosion").unwrap_or(0.).clamp(0., 400.) as f32;
            series.vary =
                child(g, "varyColors").map_or(kind.pie(), |v| flag(v, "val") != Some(false));
            if kind.xy() {
                series.x = source.numbers(s, "xVal")?;
                series.sizes = source.numbers(s, "bubbleSize")?;
                // Empty Y data is valid for a partially configured bubble chart.
                if series.values.is_empty() {
                    series
                        .values
                        .resize(series.x.len().max(series.sizes.len()).max(1), None);
                }
            }
            if let Some(ln) = child(s, "spPr").and_then(|p| child(p, "ln")) {
                series.stroke = points(ln, "w").unwrap_or(2.25).clamp(0., 48.);
                series.dashed =
                    child(ln, "prstDash").is_some_and(|v| attr(v, "val") != Some("solid"));
                series.line = child(ln, "noFill").is_none();
            } else if kind == ChartKind::Scatter {
                series.line = !matches!(value(g, "scatterStyle"), Some("marker" | "none"));
            }
            if let Some(m) = child(s, "marker") {
                series.marker = value(m, "symbol") != Some("none");
                series.marker_size = num(m, "size").unwrap_or(5.).clamp(2., 72.) as f32;
            } else {
                series.marker = yes(g, "marker")
                    || matches!(
                        value(g, "scatterStyle"),
                        Some("marker" | "lineMarker" | "smoothMarker")
                    )
                    || value(g, "radarStyle") == Some("marker");
            }
            series.smooth = yes(s, "smooth")
                || matches!(value(g, "scatterStyle"), Some("smooth" | "smoothMarker"));
            series.filled = value(g, "radarStyle") == Some("filled");
            for pt in s.children().filter(|n| tag(*n, "dPt")) {
                if let (Some(j), Some(fill)) = (num(pt, "idx"), color(pt, theme, false)) {
                    series.point_colors.insert(j as usize, fill.color);
                }
            }
            if let Some(dl) = child(s, "dLbls").or_else(|| child(g, "dLbls")) {
                for label in dl.children().filter(|n| tag(*n, "dLbl")) {
                    if let Some(i) = num(label, "idx") {
                        let custom = desc(label, "tx").map(|v| {
                            v.descendants()
                                .filter(|n| tag(*n, "t") || tag(*n, "v"))
                                .filter_map(|n| n.text())
                                .collect::<String>()
                        });
                        if let Some(t) = custom.or_else(|| yes(label, "delete").then(String::new)) {
                            series.point_labels.insert(i as usize, t);
                        }
                    }
                }
            }
            c.series.push(series);
        }
    }
    if volume {
        c.series.sort_by_key(|s| s.kind != ChartKind::Column);
    }
    if c.title.is_empty()
        && child(ch, "title").is_some()
        && value(ch, "autoTitleDeleted") == Some("0")
        && c.series.len() == 1
    {
        c.title = c.series[0].name.clone();
    }
    if c.series.is_empty() {
        // Excel can store a deliberately empty chart. Keep a blank series
        // for the data editor without inventing an observation.
        c.series
            .push(ChartSeries::new(kind, "", c.palette[0], vec![None]));
    }
    c.validate().ok()?;
    Some(c)
}
