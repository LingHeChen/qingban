//! Office 2016+ chart data (ChartEx). Category levels are stored from
//! leaf to root, exactly as in cx:strDim. Workbook columns run in reverse.
use super::*;
pub(super) const NS: &str = "http://schemas.microsoft.com/office/drawing/2014/chartex";
pub(super) const RELATION: &str = "http://schemas.microsoft.com/office/2014/relationships/chartEx";
pub(super) const TYPE: &str = "application/vnd.ms-office.chartex+xml";

fn layout(k: ChartKind) -> &'static str {
    match k {
        ChartKind::Sunburst => "sunburst",
        ChartKind::TreeMap => "treemap",
        ChartKind::BoxWhisker => "boxWhisker",
        ChartKind::Waterfall => "waterfall",
        ChartKind::Funnel => "funnel",
        ChartKind::Histogram | ChartKind::Pareto => "clusteredColumn",
        _ => unreachable!("standard chart"),
    }
}
fn level(l: Node) -> Option<Vec<String>> {
    let n = attr(l, "ptCount")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or_default();
    if n > MAX_POINTS {
        return None;
    }
    let mut values = vec![String::new(); n];
    for pt in l.children().filter(|v| tag(*v, "pt")) {
        let i = attr(pt, "idx")?.parse::<usize>().ok()?;
        let v = pt.text().unwrap_or_default();
        if i >= MAX_POINTS || v.len() > 8192 {
            return None;
        }
        if values.len() <= i {
            values.resize(i + 1, String::new());
        }
        values[i] = v.to_string();
    }
    Some(values)
}
pub(super) fn read(root: Node, theme: &Theme, owner: Option<(&Package, &str)>) -> Option<Chart> {
    let ch = child(root, "chart")?;
    let plot = child(ch, "plotArea")?;
    let region = child(plot, "plotAreaRegion")?;
    let first = child(region, "series")?;
    let kind = ChartKind::EXTENDED
        .into_iter()
        .find(|&k| attr(first, "layoutId") == Some(layout(k)))?;
    let kind = if kind == ChartKind::Histogram
        && region
            .children()
            .any(|n| attr(n, "layoutId") == Some("paretoLine"))
    {
        ChartKind::Pareto
    } else {
        kind
    };
    let data = child(root, "chartData")?;
    let sets = data
        .children()
        .filter(|n| tag(*n, "data"))
        .filter_map(|n| Some((attr(n, "id")?, n)))
        .collect::<HashMap<_, _>>();
    let mut c = Chart::new(kind);
    c.series.clear();
    c.levels.clear();
    c.subtotals.clear();
    c.categories.clear();
    c.source = owner.map(|(_, p)| p.to_string());
    c.title = read::title(ch);
    c.background_image = PictureFill::read(root, owner);
    c.plot_image = PictureFill::read(plot, owner);
    c.background = read::color(root, theme, false).map(|v| v.color);
    c.plot_fill = read::color(plot, theme, false).map(|v| v.color);
    c.ink = theme.value("tx1").unwrap_or(c.ink);
    c.legend = child(ch, "legend").map_or(Legend::None, |v| match attr(v, "pos") {
        Some("t") => Legend::Top,
        Some("b") => Legend::Bottom,
        Some("l") => Legend::Left,
        _ => Legend::Right,
    });
    c.palette = colors::read(owner, theme);
    let mut primary = false;
    for n in plot.children().filter(|n| tag(*n, "axis")) {
        let mut axis = ChartAxis {
            title: read::title(n),
            hidden: flag(n, "hidden") == Some(true),
            grid: child(n, "majorGridlines").is_some(),
            format: child(n, "numFmt")
                .and_then(|v| attr(v, "formatCode"))
                .unwrap_or_default()
                .into(),
            ..Default::default()
        };
        if let Some(scale) = child(n, "valScaling") {
            let get = |k| attr(scale, k)?.parse().ok().filter(|&v| valid(v));
            axis.min = get("min");
            axis.max = get("max");
            axis.step = get("majorUnit").filter(|&v| v > 0.);
            if primary {
                c.secondary_axis = axis;
            } else {
                c.y_axis = axis;
                primary = true;
            }
        } else if child(n, "catScaling").is_some() {
            c.x_axis = axis;
        }
    }
    c.exclusive =
        desc(first, "statistics").is_none_or(|n| attr(n, "quartileMethod") != Some("inclusive"));
    c.font = theme.font("+mn-lt", false);
    if let Some(gap) = desc(root, "catScaling").and_then(|n| number(n, "gapWidth")) {
        c.gap = (gap * 100.).clamp(0., 500.);
    }
    if kind.binned() {
        if let Some(b) = desc(first, "binning") {
            let edge = |k| attr(b, k)?.parse::<f64>().ok().filter(|v| valid(*v));
            let val = |k| {
                let n = child(b, k)?;
                attr(n, "val").or_else(|| n.text())
            };
            c.bins = Binning {
                width: val("binSize")
                    .and_then(|s| s.parse().ok())
                    .filter(|&v| valid(v) && v > 0.),
                count: val("binCount")
                    .and_then(|s| s.parse().ok())
                    .filter(|n| (1..=MAX_POINTS).contains(n)),
                lower: edge("underflow"),
                upper: edge("overflow"),
                left_closed: attr(b, "intervalClosed") == Some("l"),
                by_category: false,
            };
        } else {
            c.bins.by_category = desc(first, "aggregation").is_some();
        }
    }
    if let Some(t) = desc(first, "subtotals") {
        c.subtotals = t
            .children()
            .filter(|n| tag(*n, "idx"))
            .filter_map(|n| attr(n, "val").or_else(|| n.text())?.parse().ok())
            .take(MAX_POINTS)
            .collect();
    }
    if let Some(vis) = child(first, "dataLabels").and_then(|n| child(n, "visibility")) {
        c.labels = ChartLabels {
            category: flag(vis, "categoryName") == Some(true),
            value: flag(vis, "value") == Some(true),
            name: flag(vis, "seriesName") == Some(true),
            percent: false,
        };
    }
    let source = read::Data::new(owner, child(data, "externalData").and_then(rid));
    let mut count = 0;
    for s in region
        .children()
        .filter(|n| tag(*n, "series") && attr(*n, "layoutId") == Some(layout(kind)))
    {
        let i = c.series.len();
        if i >= MAX_SERIES {
            return None;
        }
        let data = *sets.get(attr(child(s, "dataId")?, "val")?)?;
        let nums = child(data, "numDim")?;
        let strings = child(data, "strDim");
        let numbers = if let Some(cache) = child(nums, "lvl") {
            level(cache)?
        } else {
            source
                .local(nums)
                .unwrap_or_default()
                .into_iter()
                .map(Option::unwrap_or_default)
                .collect()
        };
        let mut values = numbers
            .into_iter()
            .map(|s| s.parse::<f64>().ok().filter(|v| valid(*v)))
            .collect::<Vec<_>>();
        if values.is_empty() {
            values.push(None);
        }
        count += values.len();
        if count > MAX_VALUES {
            return None;
        }
        let tx = child(s, "tx");
        let name = tx
            .and_then(|v| desc(v, "v"))
            .and_then(|v| v.text())
            .unwrap_or("");
        let color = child(s, "spPr")
            .and_then(|n| child(n, "solidFill"))
            .and_then(|n| theme.color(n, None))
            .map_or_else(|| c.palette_color(i), |v| v.color);
        let mut series = ChartSeries::new(kind, name, color, values);
        if let Some(v) = child(s, "layoutPr").and_then(|p| child(p, "visibility")) {
            series.mean_marker = flag(v, "meanMarker").unwrap_or(true);
            series.outliers = flag(v, "outliers").unwrap_or(true);
            series.inner_points = flag(v, "nonoutliers").unwrap_or(false);
            series.mean_line = flag(v, "meanLine").unwrap_or(false);
            series.connectors = flag(v, "connectorLines").unwrap_or(true);
        }
        for p in s.children().filter(|v| tag(*v, "dataPt")).take(MAX_POINTS) {
            if let Some(j) = attr(p, "idx")
                .and_then(|s| s.parse::<usize>().ok())
                .filter(|&j| j < MAX_POINTS)
                && let Some(color) = read::color(p, theme, false)
            {
                series.point_colors.insert(j, color.color);
            }
        }
        if let Some(vis) = child(s, "dataLabels").and_then(|d| child(d, "visibility")) {
            let flags = ChartLabels {
                value: flag(vis, "value") == Some(true),
                category: flag(vis, "categoryName") == Some(true),
                name: flag(vis, "seriesName") == Some(true),
                percent: false,
            };
            series.labels = (flags != c.labels).then_some(flags);
        }
        if owner.is_some_and(|(_, p)| p.starts_with("xl/")) {
            series.references =
                [tx, strings, Some(nums), None].map(|n| source.reference(desc(n?, "f")?.text()?));
        }
        if i == 0
            && let Some(dim) = strings
        {
            let mut levels = dim
                .children()
                .filter(|n| tag(*n, "lvl"))
                .take(16)
                .map(level);
            c.categories = levels.next().unwrap_or(Some(Vec::new()))?;
            if c.categories.is_empty()
                && let Some(local) = source.local(dim)
            {
                c.categories = local.into_iter().map(Option::unwrap_or_default).collect();
            }
            if kind.hierarchy() {
                c.levels = levels.collect::<Option<Vec<_>>>()?;
                if c.levels.is_empty()
                    && c.categories.is_empty()
                    && let Some(mut table) = source.hierarchy(dim)
                {
                    c.categories = table.remove(0);
                    c.levels = table;
                }
            }
        }
        c.series.push(series);
    }
    c.validate().ok()?;
    Some(c)
}
fn title(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    format!(
        r#"<cx:title xmlns:cx="{NS}" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" pos="t" align="ctr" overlay="0"><cx:tx><cx:rich><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>{}</a:t></a:r></a:p></cx:rich></cx:tx></cx:title>"#,
        esc(text)
    )
}
pub(super) fn revise(xml: &str, old: &Chart, new: &Chart) -> Result<Option<String>> {
    let mut compare = old.clone();
    compare.title.clone_from(&new.title);
    if &compare != new {
        return Ok(None);
    }
    let doc = Document::parse(xml)?;
    let chart = child(doc.root_element(), "chart").context("缺少图表节点")?;
    let pos = chart.range().start + opening(chart).len() + 1;
    let r = child(chart, "title").map_or(pos..pos, |n| n.range());
    Ok(Some(patch(xml, vec![(r, title(&new.title))])?))
}
fn axis_xml(axis: &ChartAxis, id: usize, gap: f32) -> String {
    let mut s = format!(r#"<cx:axis id="{id}" hidden="{}">"#, axis.hidden as u8);
    if id == 0 {
        s.push_str(&format!(r#"<cx:catScaling gapWidth="{}"/>"#, gap / 100.));
    } else {
        s.push_str("<cx:valScaling");
        for (key, v) in [
            ("min", axis.min),
            ("max", axis.max),
            ("majorUnit", axis.step),
        ] {
            if let Some(n) = v {
                s.push_str(&format!(r#" {key}="{n}""#));
            }
        }
        s.push_str("/>");
    }
    if !axis.title.is_empty() {
        s.push_str(&format!("<cx:title><cx:tx><cx:rich><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>{}</a:t></a:r></a:p></cx:rich></cx:tx></cx:title>",esc(&axis.title)));
    }
    if axis.grid {
        s.push_str("<cx:majorGridlines/>");
    }
    if !axis.hidden {
        s.push_str("<cx:tickLabels/>");
    }
    if !axis.format.is_empty() {
        s.push_str(&format!(
            r#"<cx:numFmt formatCode="{}" sourceLinked="0"/>"#,
            esc(&axis.format)
        ));
    }
    s.push_str("</cx:axis>");
    s
}
fn levels(values: &[String]) -> String {
    let mut s = format!(r#"<cx:lvl ptCount="{}">"#, values.len());
    for (i, v) in values.iter().enumerate() {
        s.push_str(&format!(r#"<cx:pt idx="{i}">{}</cx:pt>"#, esc(v)));
    }
    s.push_str("</cx:lvl>");
    s
}
pub(super) fn xml(c: &Chart, sheet: bool, book: &str) -> String {
    let mut data = String::new();
    if !sheet {
        data.push_str(&format!(
            r#"<cx:externalData r:id="{book}" autoUpdate="0"/>"#
        ));
    }
    let mut series = String::new();
    let kind = layout(c.kind);
    let n = c.points() + 1;
    let last = sheet::column(c.levels.len());
    for (i, s) in c.series.iter().enumerate() {
        let col = sheet::column(i + c.levels.len() + 1);
        let formula = |j: usize, v: String| {
            if !sheet {
                return format!("<cx:f>{v}</cx:f>");
            }
            s.references[j]
                .as_ref()
                .map(|s| format!("<cx:f>{}</cx:f>", esc(s)))
                .unwrap_or_default()
        };
        let names = formula(0, format!("Sheet1!${col}$1"));
        let labels = formula(1, format!("Sheet1!$A$2:${last}${n}"));
        let values = formula(2, format!("Sheet1!${col}$2:${col}${n}"));
        data.push_str(&format!(
            r#"<cx:data id="{i}"><cx:strDim type="cat">{labels}{}"#,
            levels(&c.categories)
        ));
        for dim in &c.levels {
            data.push_str(&levels(dim));
        }
        let role = if c.kind.hierarchy() { "size" } else { "val" };
        data.push_str(&format!(r#"</cx:strDim><cx:numDim type="{role}">{values}<cx:lvl ptCount="{}" formatCode="General">"#,s.values.len()));
        for (j, value) in s.values.iter().enumerate() {
            if let Some(v) = value {
                data.push_str(&format!(r#"<cx:pt idx="{j}">{v}</cx:pt>"#));
            }
        }
        data.push_str("</cx:lvl></cx:numDim></cx:data>");
        let flags = s.labels.unwrap_or(c.labels);
        let mut points = String::new();
        for (j, color) in &s.point_colors {
            points.push_str(&format!(r#"<cx:dataPt idx="{j}"><cx:spPr><a:solidFill><a:srgbClr val="{:06X}"/></a:solidFill></cx:spPr></cx:dataPt>"#,color&0xffffff));
        }
        series.push_str(&format!(r#"<cx:series layoutId="{kind}"><cx:tx><cx:txData>{names}<cx:v>{}</cx:v></cx:txData></cx:tx><cx:spPr><a:solidFill><a:srgbClr val="{:06X}"/></a:solidFill></cx:spPr>{points}<cx:dataLabels><cx:visibility seriesName="{}" categoryName="{}" value="{}"/></cx:dataLabels><cx:dataId val="{i}"/>"#,esc(&s.name),s.color&0xffffff,flags.name as u8,flags.category as u8,flags.value as u8));
        if c.kind == ChartKind::BoxWhisker {
            series.push_str(&format!(r#"<cx:layoutPr><cx:visibility meanMarker="{}" outliers="{}" meanLine="{}" nonoutliers="{}"/><cx:statistics quartileMethod="{}"/></cx:layoutPr>"#,s.mean_marker as u8,s.outliers as u8,s.mean_line as u8,s.inner_points as u8,if c.exclusive{"exclusive"}else{"inclusive"}));
        } else if c.kind == ChartKind::Waterfall {
            series.push_str(&format!(
                r#"<cx:layoutPr><cx:visibility connectorLines="{}"/><cx:subtotals>"#,
                s.connectors as u8
            ));
            for j in &c.subtotals {
                series.push_str(&format!(r#"<cx:idx val="{j}"/>"#));
            }
            series.push_str("</cx:subtotals></cx:layoutPr>");
        } else if c.kind.binned() {
            let b = c.bins;
            series.push_str("<cx:layoutPr>");
            if b.by_category {
                series.push_str("<cx:aggregation/>");
            } else {
                let side = if b.left_closed { "l" } else { "r" };
                series.push_str(&format!(r#"<cx:binning intervalClosed="{side}""#));
                if let Some(lo) = b.lower {
                    series.push_str(&format!(r#" underflow="{lo}""#));
                }
                if let Some(hi) = b.upper {
                    series.push_str(&format!(r#" overflow="{hi}""#));
                }
                series.push('>');
                if let Some(v) = b.width {
                    series.push_str(&format!("<cx:binSize>{v}</cx:binSize>"));
                }
                if let Some(n) = b.count {
                    series.push_str(&format!("<cx:binCount>{n}</cx:binCount>"));
                }
                series.push_str("</cx:binning>");
            }
            series.push_str("</cx:layoutPr><cx:axisId>1</cx:axisId>");
        }
        series.push_str("</cx:series>");
        if c.kind == ChartKind::Pareto {
            series.push_str(r#"<cx:series layoutId="paretoLine" ownerIdx="0"><cx:axisId>2</cx:axisId></cx:series>"#);
        }
    }
    let mut axes = if c.kind.hierarchy() || c.kind == ChartKind::Funnel {
        String::new()
    } else {
        axis_xml(&c.x_axis, 0, c.gap) + &axis_xml(&c.y_axis, 1, c.gap)
    };
    if c.kind == ChartKind::Pareto {
        axes.push_str(&axis_xml(&c.pareto_axis(), 2, c.gap));
    }
    let style = |picture: &Option<PictureFill>, fill: Option<u32>| {
        let content = picture
            .as_ref()
            .map(PictureFill::xml)
            .unwrap_or_else(|| crate::office::slides::write::fill_xml(fill));
        format!("<cx:spPr>{content}</cx:spPr>")
    };
    let plot_style = style(&c.plot_image, c.plot_fill);
    let chart_style = style(&c.background_image, c.background);
    let legend = if c.legend == Legend::None {
        String::new()
    } else {
        let side = match c.legend {
            Legend::Top => "t",
            Legend::Left => "l",
            Legend::Right => "r",
            _ => "b",
        };
        format!(r#"<cx:legend pos="{side}" align="ctr" overlay="0"/>"#)
    };
    format!(
        r#"<cx:chartSpace xmlns:cx="{NS}" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="{REL}"><cx:chartData>{data}</cx:chartData><cx:chart>{}<cx:plotArea><cx:plotAreaRegion>{series}</cx:plotAreaRegion>{axes}{plot_style}</cx:plotArea>{legend}</cx:chart>{chart_style}</cx:chartSpace>"#,
        title(&c.title)
    )
}
