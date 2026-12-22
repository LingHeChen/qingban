//! A native chart has two representations in Office: the DrawingML cache
//! and an embedded workbook. Build both from the same coordinate map.
use super::*;
use crate::office::slides::{frame::Store, write::fill_xml};
mod workbook;
const NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
const CHART_CT: &str = "application/vnd.openxmlformats-officedocument.drawingml.chart+xml";
const XLSX_CT: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
const BOOK_ID: &str = "rIdQBData";

fn val(key: &str, v: impl std::fmt::Display) -> String {
    format!(r#"<c:{key} val="{v}"/>"#)
}
fn title(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    format!(
        "<c:title><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>{}</a:t></a:r></a:p></c:rich></c:tx><c:overlay val=\"0\"/></c:title>",
        esc(text)
    )
}
fn labels(f: ChartLabels) -> String {
    let mut s = String::from("<c:dLbls>");
    for (k, v) in [
        ("showLegendKey", false),
        ("showVal", f.value),
        ("showCatName", f.category),
        ("showSerName", f.name),
        ("showPercent", f.percent),
        ("showBubbleSize", false),
    ] {
        s.push_str(&val(k, u8::from(v)));
    }
    s.push_str("</c:dLbls>");
    s
}

fn series_xml(chart: &Chart, s: &ChartSeries, i: usize, book: &workbook::Grid) -> String {
    let mut tx = format!(
        "<c:ser>{}{}{}",
        val("idx", i),
        val("order", i),
        book.name(i)
    );
    let fill = fill_xml(Some(s.color));
    tx.push_str("<c:spPr>");
    if matches!(
        s.kind,
        ChartKind::Line | ChartKind::Scatter | ChartKind::Radar | ChartKind::Stock
    ) {
        if s.filled {
            tx.push_str(&fill);
        }
        let dash = if s.dashed { "dash" } else { "solid" };
        let w = (s.stroke * 12700.).round() as u32;
        tx.push_str(&format!(
            r#"<a:ln w="{w}">{}<a:prstDash val="{dash}"/></a:ln>"#,
            if s.line { &fill } else { "<a:noFill/>" }
        ));
    } else {
        tx.push_str(&fill);
    }
    tx.push_str("</c:spPr>");
    if matches!(
        s.kind,
        ChartKind::Line | ChartKind::Radar | ChartKind::Scatter | ChartKind::Stock
    ) {
        if s.marker {
            tx.push_str(&format!(r#"<c:marker><c:symbol val="circle"/><c:size val="{}"/><c:spPr>{fill}<a:ln>{fill}</a:ln></c:spPr></c:marker>"#,s.marker_size.clamp(2.,72.).round()));
        } else {
            tx.push_str(r#"<c:marker><c:symbol val="none"/></c:marker>"#);
        }
    }
    if s.kind == ChartKind::Surface {
        tx.push_str(&book.refs(i));
        tx.push_str("</c:ser>");
        return tx;
    }
    if s.kind.pie() && s.explosion > 0. {
        tx.push_str(&val("explosion", s.explosion.round()));
    }
    for j in 0..s.values.len() {
        if let Some(color) = s
            .point_colors
            .get(&j)
            .copied()
            .or_else(|| s.vary.then(|| chart.palette_color(j)))
        {
            tx.push_str(&format!(
                "<c:dPt>{}<c:spPr>{}</c:spPr></c:dPt>",
                val("idx", j),
                fill_xml(Some(color))
            ));
        }
    }
    if let Some(f) = s.labels {
        tx.push_str(&labels(f));
    }
    tx.push_str(&book.refs(i));
    if matches!(
        s.kind,
        ChartKind::Line | ChartKind::Scatter | ChartKind::Stock
    ) {
        tx.push_str(&val("smooth", u8::from(s.smooth)));
    }
    tx.push_str("</c:ser>");
    tx
}

fn axes(chart: &Chart, side: bool) -> String {
    let mut xml = String::new();
    let ids = if side { [301, 302] } else { [101, 102] };
    for (i, axis) in [
        &chart.x_axis,
        if side {
            &chart.secondary_axis
        } else {
            &chart.y_axis
        },
    ]
    .into_iter()
    .enumerate()
    {
        let num = i == 1 || chart.kind.xy();
        let tag = if num { "valAx" } else { "catAx" };
        xml.push_str(&format!("<c:{tag}>{}<c:scaling>", val("axId", ids[i])));
        if let Some(log) = axis.log {
            xml.push_str(&val("logBase", log));
        }
        xml.push_str(&val(
            "orientation",
            if axis.reversed { "maxMin" } else { "minMax" },
        ));
        if let Some(v) = axis.max {
            xml.push_str(&val("max", v));
        }
        if let Some(v) = axis.min {
            xml.push_str(&val("min", v));
        }
        xml.push_str("</c:scaling>");
        xml.push_str(&val("delete", u8::from(axis.hidden || side && i == 0)));
        let horizontal = (chart.kind == ChartKind::Bar) == (i == 1);
        xml.push_str(&val(
            "axPos",
            match (horizontal, side) {
                (true, true) => "t",
                (true, false) => "b",
                (false, true) => "r",
                (false, false) => "l",
            },
        ));
        if axis.grid && !(side && i == 0) {
            xml.push_str("<c:majorGridlines/>");
        }
        if !side || i != 0 {
            xml.push_str(&title(&axis.title));
        }
        let pct = i == 1
            && chart
                .series
                .iter()
                .any(|s| s.secondary == side && s.grouping == ChartGrouping::Percent);
        let format = if pct {
            "0%"
        } else if axis.format.is_empty() {
            "General"
        } else {
            &axis.format
        };
        xml.push_str(&format!(
            r#"<c:numFmt formatCode="{}" sourceLinked="0"/>"#,
            esc(format)
        ));
        xml.push_str(&val("tickLblPos", "nextTo"));
        xml.push_str(&val("crossAx", ids[1 - i]));
        if let Some(v) = axis.cross {
            xml.push_str(&val("crossesAt", v));
        } else {
            xml.push_str(&val("crosses", if side { "max" } else { "autoZero" }));
        }
        if num {
            if !chart.kind.xy() {
                xml.push_str(&val(
                    "crossBetween",
                    if matches!(chart.kind, ChartKind::Line | ChartKind::Area) {
                        "midCat"
                    } else {
                        "between"
                    },
                ));
            }
            if let Some(v) = axis.step {
                xml.push_str(&val("majorUnit", v));
            }
        }
        xml.push_str(&format!("</c:{tag}>"));
    }
    xml
}

fn plot(chart: &Chart, book: &workbook::Grid) -> String {
    use ChartKind::*;
    let mut xml = String::from("<c:plotArea><c:layout/>");
    let mut groups = Vec::new();
    for s in &chart.series {
        let key = (s.kind, s.secondary, s.grouping);
        if !groups.contains(&key) {
            groups.push(key);
        }
    }
    for (kind, side, mode) in groups {
        let depth = chart.view_3d.is_some();
        let tag = match kind {
            Column | Bar if depth => "bar3DChart",
            Area if depth => "area3DChart",
            Line if depth => "line3DChart",
            Pie if depth => "pie3DChart",
            Pie if chart.pie_detail.is_some() => "ofPieChart",
            Column | Bar => "barChart",
            Area => "areaChart",
            Pie => "pieChart",
            Doughnut => "doughnutChart",
            Scatter => "scatterChart",
            Bubble => "bubbleChart",
            Radar => "radarChart",
            Stock => "stockChart",
            Surface => {
                if chart.contour {
                    "surfaceChart"
                } else {
                    "surface3DChart"
                }
            }
            Line | Combo => "lineChart",
            _ => unreachable!("extended chart"),
        };
        let same = |s: &ChartSeries| (s.kind, s.secondary, s.grouping) == (kind, side, mode);
        let first = chart.series.iter().find(|s| same(s)).unwrap();
        xml.push_str(&format!("<c:{tag}>"));
        if let Some(detail) = &chart.pie_detail {
            xml.push_str(&val("ofPieType", if detail.bar { "bar" } else { "pie" }));
        }
        let bar = matches!(kind, Column | Bar);
        if bar {
            xml.push_str(&val("barDir", if kind == Bar { "bar" } else { "col" }));
        }
        if kind.stackable() {
            xml.push_str(&val(
                "grouping",
                match mode {
                    ChartGrouping::Stacked => "stacked",
                    ChartGrouping::Percent => "percentStacked",
                    _ if bar && chart.view_3d.is_none_or(|v| !v.separate_series) => "clustered",
                    _ => "standard",
                },
            ));
        }
        if kind == Scatter {
            xml.push_str(&val(
                "scatterStyle",
                if first.line {
                    if first.smooth {
                        "smoothMarker"
                    } else {
                        "lineMarker"
                    }
                } else {
                    "marker"
                },
            ));
        }
        if kind == Radar {
            xml.push_str(&val(
                "radarStyle",
                if first.filled {
                    "filled"
                } else if first.marker {
                    "marker"
                } else {
                    "standard"
                },
            ));
        }
        if kind == Surface {
            xml.push_str(&val("wireframe", u8::from(chart.wireframe)));
        }
        if !matches!(kind, Stock | Surface) {
            xml.push_str(&val("varyColors", u8::from(first.vary)));
        }
        for (i, s) in chart.series.iter().enumerate().filter(|(_, s)| same(s)) {
            xml.push_str(&series_xml(chart, s, i, book));
        }
        if kind == Surface {
            xml.push_str("<c:bandFmts>");
            for (i, col) in chart.palette.into_iter().enumerate() {
                xml.push_str(&format!(
                    "<c:bandFmt>{}<c:spPr>{}</c:spPr></c:bandFmt>",
                    val("idx", i),
                    fill_xml(Some(col))
                ));
            }
            xml.push_str("</c:bandFmts>");
        } else {
            xml.push_str(&labels(chart.labels));
        }
        if kind == Stock {
            let line = format!("<a:ln w=\"12700\">{}</a:ln>", fill_xml(Some(chart.ink)));
            xml.push_str(&format!(
                "<c:hiLowLines><c:spPr>{line}</c:spPr></c:hiLowLines>"
            ));
            if chart.series.iter().filter(|s| same(s)).count() == 4 {
                xml.push_str("<c:upDownBars>");
                xml.push_str(&val("gapWidth", chart.gap.clamp(0., 500.).round()));
                for (tag, fill) in [("upBars", chart.stock_up), ("downBars", chart.stock_down)] {
                    xml.push_str(&format!(
                        "<c:{tag}><c:spPr>{}{line}</c:spPr></c:{tag}>",
                        fill_xml(Some(fill))
                    ));
                }
                xml.push_str("</c:upDownBars>");
            }
        }
        if bar {
            xml.push_str(&val("gapWidth", chart.gap.clamp(0., 500.).round()));
            if !depth {
                xml.push_str(&val(
                    "overlap",
                    if mode == ChartGrouping::Clustered {
                        chart.overlap.clamp(-100., 100.).round()
                    } else {
                        100.
                    },
                ));
            }
        }
        if let Some(view) = chart.view_3d
            && !kind.pie()
        {
            xml.push_str(&val("gapDepth", view.gap_depth));
            if bar {
                xml.push_str(&val("shape", view.shape.name()));
            }
        }
        if let Some(detail) = &chart.pie_detail {
            xml.push_str(&detail.xml(chart.gap));
        } else if kind.pie() && !depth {
            xml.push_str(&val(
                "firstSliceAng",
                chart.start_angle.rem_euclid(360.).round(),
            ));
            if kind == Doughnut {
                xml.push_str(&val("holeSize", chart.hole.clamp(10., 90.).round()));
            }
        } else if !kind.pie() {
            for id in if side { [301, 302] } else { [101, 102] } {
                xml.push_str(&val("axId", id));
            }
            if depth || kind == Surface && !chart.contour {
                xml.push_str(&val("axId", 103));
            }
        }
        xml.push_str(&format!("</c:{tag}>"));
    }
    if !chart.kind.pie() {
        xml.push_str(&axes(chart, false));
        if chart.series.iter().any(|s| s.secondary) {
            xml.push_str(&axes(chart, true));
        }
        if chart.view_3d.is_some() || chart.kind == Surface && !chart.contour {
            xml.push_str(r#"<c:serAx><c:axId val="103"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="b"/><c:tickLblPos val="nextTo"/><c:crossAx val="102"/><c:crosses val="autoZero"/></c:serAx>"#);
        }
    }
    if let Some(img) = &chart.plot_image {
        xml.push_str(&format!("<c:spPr>{}</c:spPr>", img.xml()));
    } else if let Some(pic) = chart.plot_fill {
        xml.push_str(&format!("<c:spPr>{}</c:spPr>", fill_xml(Some(pic))));
    }
    xml.push_str("</c:plotArea>");
    xml
}

fn chart_xml(c: &Chart, book: &workbook::Grid) -> String {
    let mut xml = format!(
        r#"<c:chartSpace xmlns:c="{NS}" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="{REL}"><c:lang val="zh-CN"/><c:chart>"#
    );
    xml.push_str(&title(&c.title));
    xml.push_str(&val("autoTitleDeleted", u8::from(c.title.is_empty())));
    if let Some(view) = c.view_3d {
        xml.push_str(&view.xml());
    } else if c.kind == ChartKind::Surface {
        xml.push_str("<c:view3D>");
        xml.push_str(&val("rotX", if c.contour { 90 } else { 20 }));
        xml.push_str(&val("rotY", if c.contour { 0 } else { 25 }));
        xml.push_str(r#"<c:rAngAx val="1"/></c:view3D>"#);
    }
    xml.push_str(&plot(c, book));
    if c.legend != Legend::None {
        let side = match c.legend {
            Legend::Left => "l",
            Legend::Right => "r",
            Legend::Top => "t",
            _ => "b",
        };
        xml.push_str(&format!(
            r#"<c:legend><c:legendPos val="{side}"/><c:overlay val="0"/></c:legend>"#
        ));
    }
    xml.push_str(&val("plotVisOnly", 1));
    xml.push_str(&val(
        "dispBlanksAs",
        match c.blanks.as_str() {
            "zero" => "zero",
            "span" => "span",
            _ => "gap",
        },
    ));
    xml.push_str("</c:chart><c:spPr>");
    xml.push_str(
        &c.background_image
            .as_ref()
            .map_or_else(|| fill_xml(c.background), PictureFill::xml),
    );
    if let Some((color, w)) = c.edge {
        xml.push_str(&format!(
            r#"<a:ln w="{}">{}</a:ln>"#,
            (w * 12700.).round(),
            fill_xml(Some(color))
        ));
    } else {
        xml.push_str("<a:ln><a:noFill/></a:ln>");
    }
    if book.sheet {
        xml.push_str("</c:spPr></c:chartSpace>");
        return xml;
    }
    xml.push_str(&format!(r#"</c:spPr><c:externalData r:id="{BOOK_ID}"><c:autoUpdate val="0"/></c:externalData></c:chartSpace>"#));
    xml
}

pub(in crate::office::slides) fn store(
    store: &mut Store,
    chart: &Chart,
    orig: Option<&Chart>,
) -> Result<Option<String>> {
    chart.validate()?;
    let root = store.root().to_string();
    let source = orig.and_then(|v| v.source.as_deref());
    let extended = chart.kind.extended();
    let same_format = orig.is_some_and(|old| old.kind.extended() == extended);
    let reuse = source.filter(|_| same_format).filter(|p| {
        store.unique(p)
            && p.starts_with(&format!("{root}/charts/"))
            && !store.changes.contains_key(*p)
    });
    let name = if let Some(p) = reuse {
        p.to_string()
    } else if extended {
        store.part("charts/chartEx", "xml", extended::TYPE)?
    } else {
        store.part("charts/chart", "xml", CHART_CT)?
    };
    let original = source.and_then(|p| store.pkg.xml(p).ok());
    let grid = workbook::Grid::new(chart, root == "xl");
    let original_rels = source.and_then(|p| store.pkg.xml(&rel_path(p)).ok());
    let mut refs = original_rels.clone().unwrap_or_else(new_rels);
    let mut xml = if extended {
        extended::xml(chart, grid.sheet, BOOK_ID)
    } else {
        chart_xml(chart, &grid)
    };
    let mut needs_book = !grid.sheet;
    if let (Some(old), Some(source_xml)) = (orig, original.as_deref()) {
        if old == chart {
            xml = source_xml.to_string();
            needs_book = false;
        } else if extended && same_format {
            if let Some(patched) = extended::revise(source_xml, old, chart)? {
                xml = patched;
                needs_book = false;
            }
        } else if same_format
            && let Some((patched, needs)) = workbook::revise(source_xml, old, chart, &grid)?
        {
            xml = patched;
            needs_book = needs;
        }
    }
    // Replace the one data relationship used by this chart. Keep unrelated
    // style, colour, image and drawing relationships intact. A copied chart
    // also gets its own workbook, even when no point has changed yet.
    let old_id = original.as_deref().and_then(|xml| {
        let doc = Document::parse(xml).ok()?;
        let root = doc.root_element();
        child(child(root, "chartData").unwrap_or(root), "externalData")
            .and_then(rid)
            .map(String::from)
    });
    let old_book = source
        .and_then(|p| store.pkg.rels(p).ok()?.remove(old_id.as_deref()?))
        .filter(|p| {
            p.starts_with(&format!("{root}/embeddings/"))
                && p.to_ascii_lowercase().ends_with(".xlsx")
        });
    let copy = if !grid.sheet && reuse.is_none() && !needs_book {
        old_book.as_deref().and_then(|p| store.pkg.get(p).ok())
    } else {
        None
    };
    if needs_book || copy.is_some() {
        if let Some(id) = &old_id {
            let doc = Document::parse(&refs)?;
            if let Some(rel) = doc
                .root_element()
                .children()
                .find(|n| attr(*n, "Id") == Some(id.as_str()))
            {
                refs = patch(&refs, vec![(rel.range(), String::new())])?;
            }
        }
        let mut id = old_id.clone().unwrap_or_else(|| BOOK_ID.to_owned());
        while refs.contains(&format!("\"{id}\"")) {
            id.push('x');
        }
        if needs_book && id != BOOK_ID {
            xml = xml.replace(
                &format!("r:id=\"{BOOK_ID}\""),
                &format!("r:id=\"{}\"", esc(&id)),
            );
        }
        // Foreign workbooks may contain formulas, extra sheets or be shared
        // by several charts. Only overwrite a private workbook we created.
        let private = old_book.filter(|p| {
            reuse.is_some()
                && p.starts_with(&format!("{root}/embeddings/Workbook"))
                && old_id.as_deref().is_some_and(|k| k.starts_with(BOOK_ID))
                && store.unique(p)
                && !store.changes.contains_key(p)
        });
        let book = match private {
            Some(p) => p,
            None => store.part("embeddings/Workbook", "xlsx", XLSX_CT)?,
        };
        let bytes = if let Some(bytes) = copy {
            bytes
        } else {
            grid.bytes()?
        };
        store.changes.insert(book.clone(), bytes);
        add_rel(
            &mut refs,
            &id,
            "package",
            &format!("../{}", book.split_once('/').context("图表数据位置无效")?.1),
        )?;
    }
    let mut has_images = false;
    for pic in [&chart.background_image, &chart.plot_image]
        .into_iter()
        .flatten()
    {
        pic.store(store, &name, &mut refs)?;
        has_images = true;
    }
    let changed_colors = orig.is_none_or(|v| v.palette != chart.palette);
    if changed_colors {
        colors::write(store, &name, &mut refs, chart.palette)?;
    }
    if original_rels.is_some() || needs_book || has_images || changed_colors {
        store.changes.insert(rel_path(&name), refs.into_bytes());
    }
    store.changes.insert(name.clone(), xml.into_bytes());
    if reuse.is_some() {
        return Ok(None);
    }
    if extended {
        let rel = store.link(extended::RELATION, &name)?;
        return Ok(Some(format!(
            r#"<a:graphicData xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" uri="{}"><cx:chart xmlns:cx="{}" xmlns:r="{REL}" r:id="{rel}"/></a:graphicData>"#,
            extended::NS,
            extended::NS
        )));
    }
    let rel = store.link("chart", &name)?;
    Ok(Some(format!(
        r#"<a:graphicData xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" uri="{NS}"><c:chart xmlns:c="{NS}" xmlns:r="{REL}" r:id="{rel}"/></a:graphicData>"#
    )))
}
