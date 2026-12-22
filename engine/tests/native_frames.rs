//! Native slide graphic frames, including save/reopen and copy isolation.
use anyhow::Result;
use qingban_engine::office::{Package, slides::*};
use roxmltree::Document;
use std::io::{Cursor, Read};
use zip::ZipArchive;

fn blank() -> Result<Deck> {
    let mut d = load(include_bytes!("../assets/blank.pptx").to_vec())?;
    d.slides.truncate(1);
    d.slides[0].shapes.clear();
    Ok(d)
}
fn load(bytes: Vec<u8>) -> Result<Deck> {
    Deck::read(Package::new(bytes)?)
}
fn part(bytes: &[u8], name: &str) -> String {
    let mut s = String::new();
    ZipArchive::new(Cursor::new(bytes))
        .unwrap()
        .by_name(name)
        .unwrap()
        .read_to_string(&mut s)
        .unwrap();
    s
}
fn table(shape: &Shape) -> &SlideTable {
    match shape.graphic().unwrap() {
        Graphic::Table(t) => t,
        _ => panic!("expected native table"),
    }
}
#[test]
fn table_ranges_formatting_and_reopen() -> Result<()> {
    let mut d = blank()?;
    let mut t = SlideTable::new(2, 2)?;
    t.paste(0, 0, "地区\tQ1\tQ2\r\n香港\t42\t35\r\n上海\t56\t81\r\n")?;
    assert_eq!((t.rows(), t.cols()), (3, 3));
    let a = TableSpan {
        row: 1,
        col: 1,
        rows: 2,
        cols: 2,
    };
    t.merge(a)?;
    assert!(t.merge(a).is_err());
    assert!(t.paste(1, 0, "1\t2").is_err());
    t.cells[1][0].set_fill(Some(0x8266cf));
    t.cells[1][0].body.style.bold = true;
    t.cells[1][0].body.style.color = 0xffeeee;
    t.cells[1][0].set_border(Some(0x222222), 2.);
    t.widths[0] = 240.;
    assert_eq!(t.cell_at(0.97, 0.94), (1, 1));
    d.slides[0].shapes.push(Shape::from_graphic(
        [20., 20., 600., 180.],
        Graphic::Table(t),
    )?);
    let first = d.bytes()?;
    if let Some(dir) = std::env::var_os("QINGBAN_GRAPHIC_QA") {
        std::fs::write(std::path::Path::new(&dir).join("table.pptx"), &first)?;
    }
    let xml = part(&first, "ppt/slides/slide1.xml");
    let doc = Document::parse(&xml)?;
    assert!(
        doc.descendants()
            .any(|n| n.attribute("gridSpan") == Some("2") && n.attribute("rowSpan") == Some("2"))
    );
    assert!(
        doc.descendants()
            .any(|n| n.attribute("vMerge") == Some("1") && n.attribute("hMerge") == Some("1"))
    );
    let mut d = load(first.clone())?;
    assert_eq!(d.bytes()?, first);
    let mut t = table(&d.slides[0].shapes[0]).clone();
    assert_eq!(t.span_at(2, 2), a);
    assert_eq!(t.cells[1][1].body.text, "42\n35\n56\n81");
    assert_eq!(t.cells[1][0].body.fill, Some(0x8266cf));
    assert!(t.cells[1][0].body.style.bold);
    assert_eq!(t.cells[1][0].edges[3].unwrap().width, 2.);
    assert_eq!(t.widths[0], 300.);
    t.insert_row(2)?;
    t.insert_column(2)?;
    t.remove_row(1)?;
    t.remove_column(1)?;
    assert_eq!(t.cells[1][1].body.text, "42\n35\n56\n81");
    assert!(t.split(2, 2));
    t.cells[2][1].set_text("<本季> & \"结算\"");
    t.cells[1][0].body.style.size = 15.;
    d.slides[0].shapes[0].set_graphic(Graphic::Table(t))?;
    d.slides[0].shapes[0].w = 400.;
    let d = load(d.bytes()?)?;
    let t = table(&d.slides[0].shapes[0]);
    assert_eq!(t.cells[2][1].body.text, "<本季> & \"结算\"");
    assert_eq!(t.cells[1][0].body.style.size, 15.);
    assert!(t.spans().is_empty());
    assert!((t.widths.iter().sum::<f32>() - 400.).abs() < 0.01);
    Ok(())
}

fn chart(shape: &Shape) -> &Chart {
    if let Some(Graphic::Chart(c)) = shape.graphic() {
        c
    } else {
        panic!("expected native chart")
    }
}

#[test]
fn chart_families_embed_data_and_roundtrip() -> Result<()> {
    let mut d = blank()?;
    for (i, k) in ChartKind::INSERT.into_iter().enumerate() {
        let mut data = Chart::new(k);
        data.title = format!("销售 & 利润 · {}", k.label());
        data.legend = if i % 2 == 0 {
            Legend::Right
        } else {
            Legend::Bottom
        };
        if k == ChartKind::Combo {
            data.series[1].secondary = true;
            data.series[1].values[0] = Some(250.0);
        }
        if k == ChartKind::Bar {
            data.set_grouping(ChartGrouping::Percent);
        }
        if k == ChartKind::Area {
            data.set_grouping(ChartGrouping::Stacked);
        }
        if i > 0 {
            d.slides.push(d.blank_after(i - 1)?);
        }
        let frame = Shape::from_graphic(
            [
                d.width * 0.06,
                d.height * 0.08,
                d.width * 0.88,
                d.height * 0.84,
            ],
            Graphic::chart(data),
        )?;
        d.slides[i].shapes.push(frame);
    }
    let bytes = d.bytes()?;
    if let Some(dir) = std::env::var_os("QINGBAN_GRAPHIC_QA") {
        std::fs::write(std::path::Path::new(&dir).join("charts.pptx"), &bytes)?;
    }
    let again = load(bytes.clone())?;
    assert_eq!(again.bytes()?, bytes);
    for (i, k) in ChartKind::INSERT.into_iter().enumerate() {
        let o = &again.slides[i].shapes[0];
        let data = chart(o);
        let src = chart(&d.slides[i].shapes[0]);
        assert_eq!(data.kind, k);
        assert_eq!(data.legend, src.legend);
        assert_eq!(data.tsv(), src.tsv());
        assert_eq!(data.title, src.title);
        assert_eq!(data.series[0].grouping, src.series[0].grouping);
        if k == ChartKind::Combo {
            assert!(data.series[1].secondary);
        }
        let display = o.design.group.as_ref().unwrap();
        assert!(display.objects.len() > 4);
        for p in &display.objects {
            assert!([p.x, p.y, p.w, p.h].iter().all(|v| v.is_finite()) && p.w > 0. && p.h > 0.);
        }
        let xml = part(&bytes, &format!("ppt/charts/chart{}.xml", i + 1));
        assert!(xml.contains("externalData") && xml.contains("Sheet1!$"));
        assert!(!xml.contains(".app/") && !xml.contains("TargetMode=\"External\""));
        let mut wb = vec![];
        ZipArchive::new(Cursor::new(&bytes))?
            .by_name(&format!("ppt/embeddings/Workbook{}.xlsx", i + 1))?
            .read_to_end(&mut wb)?;
        let book = qingban_engine::office::sheet::Book::read(Package::new(wb)?)?;
        assert_eq!(book.sheets[0].input((0, 1)), src.series[0].name);
        assert_eq!(
            book.sheets[0].input((1, 1)),
            src.series[0].values[0].unwrap().to_string()
        );
    }
    Ok(())
}
#[test]
fn chart_changes_are_atomic_and_copies_are_independent() -> Result<()> {
    let mut d = blank()?;
    let mut c = Chart::new(ChartKind::Line);
    c.replace_tsv("标签\t=销售\t利润\n一月\t-2\t1\n二月\t\t2\n=1+1\t12%\t-3")?;
    let before = c.clone();
    assert!(c.replace_tsv("A\tB\nx\tNaN").is_err());
    assert_eq!(c, before);
    d.slides[0].shapes.push(Shape::from_graphic(
        [40., 50., 500., 300.],
        Graphic::chart(c),
    )?);
    let bytes = d.bytes()?;
    let mut d = load(bytes)?;
    d.slides[0].duplicate_objects(&[0], [40., 40.])?;
    d.slides.push(d.slides[0].duplicate());
    let mut next = chart(&d.slides[0].shapes[0]).clone();
    assert_eq!(next.series[0].values, vec![Some(-2.), None, Some(0.12)]);
    next.title = "修订版".into();
    next.series[0].values[0] = Some(123.5);
    d.slides[0].shapes[0].set_graphic(Graphic::chart(next))?;
    let d = load(d.bytes()?)?;
    assert_eq!(
        chart(&d.slides[0].shapes[0]).series[0].values[0],
        Some(123.5)
    );
    for o in d.slides[0].shapes.iter().skip(1).chain(&d.slides[1].shapes) {
        assert_eq!(chart(o).series[0].values[0], Some(-2.));
    }
    Ok(())
}

fn diagram(shape: &Shape) -> &SmartArt {
    if let Some(Graphic::SmartArt(a)) = shape.graphic() {
        a
    } else {
        panic!("expected native diagram")
    }
}
#[test]
fn smartart_outline_and_subtree_operations() -> Result<()> {
    use qingban_engine::office::smartart::SmartArt;
    let mut a = SmartArt::new(SmartLayout::Hierarchy);
    a.replace_outline("父\n\t甲\n\t\t甲一\n\t乙\n\t丙")?;
    let before = a.outline();
    assert!(a.replace_outline("Root\n\t\tbad").is_err());
    assert_eq!(a.outline(), before);
    assert_eq!(a.move_node(1, false)?, 2);
    assert_eq!(a.outline(), "父\n\t乙\n\t甲\n\t\t甲一\n\t丙");
    a.indent(2, true)?;
    a.indent(2, false)?;
    a.remove(2)?;
    assert_eq!(a.outline(), "父\n\t乙\n\t甲一\n\t丙");
    assert_eq!(a.add_after(1, true)?, 2);
    assert!(a.indent(0, true).is_err());
    assert_eq!(a.nodes[2].level, 2);
    assert!(a.drawing([0., 0.]).is_err());
    Ok(())
}
#[test]
fn diagrams_write_semantics_and_vector_caches() -> Result<()> {
    let mut d = blank()?;
    for (i, layout) in SmartLayout::ALL.into_iter().enumerate() {
        let mut m = SmartArt::new(layout);
        m.reverse = i % 2 == 1;
        m.nodes[0].text = "甲 & 乙".into();
        m.nodes[1].color = Some(0x314a72);
        if i > 0 {
            d.slides.push(d.blank_after(i - 1)?);
        }
        let size = [d.width * 0.9, d.height * 0.78];
        let drawing = m.drawing(size)?;
        assert_eq!(
            drawing.elements.iter().filter(|e| e.node.is_some()).count(),
            m.nodes.len()
        );
        for e in drawing.elements {
            assert!(e.bounds.iter().all(|x| x.is_finite()));
            assert!(e.bounds[2] > 0. && e.bounds[3] > 0.);
        }
        d.slides[i].shapes.push(Shape::from_graphic(
            [d.width * 0.05, d.height * 0.11, size[0], size[1]],
            Graphic::SmartArt(m),
        )?);
    }
    let bytes = d.bytes()?;
    if let Some(dir) = std::env::var_os("QINGBAN_GRAPHIC_QA") {
        std::fs::write(std::path::Path::new(&dir).join("diagrams.pptx"), &bytes)?;
    }
    let again = load(bytes.clone())?;
    assert_eq!(again.bytes()?, bytes);
    for (i, layout) in SmartLayout::ALL.into_iter().enumerate() {
        let shape = &again.slides[i].shapes[0];
        let actual = diagram(shape);
        let expected = diagram(&d.slides[i].shapes[0]);
        assert_eq!(actual.layout, layout);
        assert_eq!(actual.nodes, expected.nodes);
        assert_eq!(actual.reverse, expected.reverse);
        assert!(actual.has_drawing());
        let objects = &shape.design.group.as_ref().unwrap().objects;
        assert!(objects.iter().any(|s| s.text == "甲 & 乙"));
        let xml = part(&bytes, &format!("ppt/diagrams/data{}.xml", i + 1));
        assert!(xml.contains("parOf") && xml.contains("presOf") && xml.contains("dataModelExt"));
    }
    Ok(())
}

#[test]
fn diagram_text_edits_and_copy_on_write() -> Result<()> {
    let mut d = blank()?;
    let model = SmartArt::new(SmartLayout::Hierarchy);
    d.slides[0].shapes.push(Shape::from_graphic(
        [10., 10., 500., 250.],
        Graphic::SmartArt(model),
    )?);
    let original = d.bytes()?;
    let mut d = load(original.clone())?;
    let obj = &mut d.slides[0].shapes[0];
    let mut edited = diagram(obj).clone();
    edited.nodes[1].text = "中国区\n设计 & 销售".into();
    obj.set_graphic(Graphic::SmartArt(edited))?;
    let bytes = d.bytes()?;
    for path in [
        "ppt/slides/slide1.xml",
        "ppt/diagrams/layout1.xml",
        "ppt/diagrams/colors1.xml",
    ] {
        assert_eq!(part(&original, path), part(&bytes, path));
    }
    for path in ["ppt/diagrams/data1.xml", "ppt/diagrams/drawing1.xml"] {
        assert!(part(&bytes, path).contains("设计 &amp; 销售"));
    }
    let mut d = load(bytes)?;
    d.slides[0].duplicate_objects(&[0], [40., 40.])?;
    let mut changed = diagram(&d.slides[0].shapes[1]).clone();
    changed.layout = SmartLayout::Cycle;
    changed.nodes[1].text = "第二个".into();
    d.slides[0].shapes[1].set_graphic(Graphic::SmartArt(changed))?;
    let new = load(d.bytes()?)?;
    let one = diagram(&new.slides[0].shapes[0]);
    let two = diagram(&new.slides[0].shapes[1]);
    assert_eq!(one.nodes[1].text, "中国区\n设计 & 销售");
    assert_eq!(two.nodes[1].text, "第二个");
    assert_eq!(two.layout, SmartLayout::Cycle);
    Ok(())
}

fn report(name: &str, bytes: &[u8]) -> Result<()> {
    if let Some(dir) = std::env::var_os("QINGBAN_GRAPHIC_QA") {
        std::fs::write(std::path::Path::new(&dir).join(name), bytes)?;
    }
    Ok(())
}
#[test]
fn word_inline_diagram_and_chart() -> Result<()> {
    use qingban_engine::office::{smartart, word::Word};
    let mut doc = Word::read(Package::new(
        include_bytes!("../assets/blank.docx").to_vec(),
    )?)?;
    let i = doc.insert_graphic(0, Graphic::SmartArt(SmartArt::new(SmartLayout::Chevron)))?;
    let j = doc.insert_graphic(i, Graphic::chart(Chart::new(ChartKind::Column)))?;
    let bytes = doc.bytes()?;
    report("frames.docx", &bytes)?;
    let pkg = Package::new(bytes.clone())?;
    assert_eq!(
        smartart::SmartArt::in_part(&pkg, "word/document.xml")?.len(),
        1
    );
    let mut doc = Word::read(pkg)?;
    assert_eq!(doc.bytes()?, bytes);
    let a = &mut doc.lines[i].drawings[0];
    let mut model = diagram(a.object().unwrap().shape()).clone();
    model.nodes[2].text = "变更 & 复核".into();
    a.update_object(Graphic::SmartArt(model))?;
    a.resize_object([400., 190.])?;
    let c = &mut doc.lines[j].drawings[0];
    let mut data = chart(c.object().unwrap().shape()).clone();
    data.title = "年终报告".into();
    data.series[0].values[0] = Some(19.);
    c.update_object(Graphic::chart(data))?;
    let bytes = doc.bytes()?;
    report("frames-edited.docx", &bytes)?;
    let mut doc = Word::read(Package::new(bytes)?)?;
    let d = &doc.lines[i].drawings[0];
    assert_eq!(
        diagram(d.object().unwrap().shape()).nodes[2].text,
        "变更 & 复核"
    );
    assert_eq!(d.size, [400., 190.]);
    let frame = d.object().unwrap().shape().design.group.as_ref().unwrap();
    for shape in &frame.objects {
        assert!(
            shape.x + shape.w <= 400.01 && shape.y + shape.h <= 190.01,
            "cached part kept the old frame"
        );
    }
    let c = chart(doc.lines[j].drawings[0].object().unwrap().shape());
    assert_eq!(c.title, "年终报告");
    assert_eq!(c.series[0].values[0], Some(19.));
    doc.remove_graphic(i, 0)?;
    let doc = Word::read(Package::new(doc.bytes()?)?)?;
    assert!(doc.lines[i].drawings.is_empty());
    assert_eq!(doc.lines[j].drawings.len(), 1);
    Ok(())
}

#[test]
fn workbook_anchors_and_live_references() -> Result<()> {
    use qingban_engine::office::{sheet::Book, smartart};
    let mut book = Book::read(Package::new(
        include_bytes!("../assets/blank.xlsx").to_vec(),
    )?)?;
    let sh = &mut book.sheets[0];
    sh.paste(
        (0, 0),
        "月份\t收入\t成本\n1月\t60\t40\n2月\t80\t44\n3月\t90\t53",
    )?;
    let c = sh.chart_from_range((0, 0), (3, 2), ChartKind::Combo)?;
    assert!(c.linked());
    assert_eq!(c.categories, ["1月", "2月", "3月"]);
    let j = sh.insert_graphic((5, 1), Graphic::chart(c))?;
    let i = sh.insert_graphic(
        (17, 1),
        Graphic::SmartArt(SmartArt::new(SmartLayout::Hierarchy)),
    )?;
    let bytes = book.bytes()?;
    report("frames.xlsx", &bytes)?;
    assert!(part(&bytes, "xl/charts/chart1.xml").contains("!$B$2:$B$4"));
    assert!(!part(&bytes, "xl/charts/chart1.xml").contains("externalData"));
    let pkg = Package::new(bytes.clone())?;
    assert_eq!(
        smartart::SmartArt::in_part(&pkg, "xl/drawings/drawing1.xml")?.len(),
        1
    );
    let mut book = Book::read(pkg)?;
    assert_eq!(book.bytes()?, bytes);
    let sh = &mut book.sheets[0];
    assert_eq!(sh.drawings().len(), 2);
    assert_eq!(sh.drawings()[i].from, (17, 1));
    let mut m = diagram(sh.drawings()[i].object.shape()).clone();
    m.nodes[2].text = "设计组".into();
    sh.update_graphic(i, Graphic::SmartArt(m))?;
    sh.move_graphic(i, (22, 2), [3., 8.], [380., 210.])?;
    assert!(sh.set((1, 1), "199".into()));
    assert_eq!(
        chart(sh.drawings()[j].object.shape()).series[0].values[0],
        Some(199.)
    );
    let bytes = book.bytes()?;
    report("frames-edited.xlsx", &bytes)?;
    let mut book = Book::read(Package::new(bytes)?)?;
    let sh = &mut book.sheets[0];
    let a = &sh.drawings()[i];
    assert_eq!(a.from, (22, 2));
    assert_eq!(a.offset, [3., 8.]);
    assert_eq!(a.object.size(), [380., 210.]);
    assert_eq!(diagram(a.object.shape()).nodes[2].text, "设计组");
    let c = chart(sh.drawings()[j].object.shape());
    assert_eq!(c.series[0].values[0], Some(199.));
    assert!(c.linked());
    sh.remove_graphic(j)?;
    let book = Book::read(Package::new(book.bytes()?)?)?;
    assert_eq!(book.sheets[0].drawings().len(), 1);
    Ok(())
}

#[test]
fn extended_charts_roundtrip_and_keep_linked_data() -> Result<()> {
    let mut d = blank()?;
    for (i, k) in ChartKind::EXTENDED.into_iter().enumerate() {
        let mut c = Chart::new(k);
        c.title = format!("{} · 结果", k.label());
        if !k.hierarchy() && k != ChartKind::Funnel {
            c.x_axis.title = "阶段".into();
            c.y_axis.title = "统计值".into();
            c.y_axis.min = Some(0.);
            c.y_axis.max = Some(if k.binned() { 10. } else { 100. });
            c.y_axis.step = Some(if k.binned() { 2. } else { 20. });
            c.y_axis.format = "#,##0".into();
            c.y_axis.grid = k != ChartKind::BoxWhisker;
        }
        c.set_palette([
            0x246c9e, 0xe27036, 0x257f72, 0xc69525, 0x823896, 0x2f7fbc, 0xa25975, 0x4d6375,
        ]);
        if k == ChartKind::BoxWhisker {
            c.series[0].inner_points = true;
            c.series[1].mean_marker = false;
        }
        if k == ChartKind::Funnel {
            c.series[0].point_colors.insert(2, 0x16897a);
        }
        if k == ChartKind::Waterfall {
            c.series[0].connectors = false;
            c.labels.value = true;
        }
        if k == ChartKind::Histogram {
            c.bins.width = Some(4.);
            c.bins.lower = Some(8.);
            c.bins.upper = Some(25.);
        }
        if k == ChartKind::Pareto {
            c.bins.count = Some(6);
        }
        if i > 0 {
            d.slides.push(d.blank_after(i - 1)?);
        }
        let obj = Shape::from_graphic(
            [
                d.width * 0.04,
                d.height * 0.08,
                d.width * 0.92,
                d.height * 0.84,
            ],
            Graphic::chart(c),
        )?;
        d.slides[i].shapes.push(obj);
    }
    let bytes = d.bytes()?;
    report("extended.pptx", &bytes)?;
    let mut reopened = load(bytes.clone())?;
    for (i, k) in ChartKind::EXTENDED.into_iter().enumerate() {
        let obj = &mut reopened.slides[i].shapes[0];
        let mut model = chart(obj).clone();
        let expected = chart(&d.slides[i].shapes[0]);
        assert_eq!(model.kind, k);
        assert_eq!(model.tsv(), expected.tsv());
        assert_eq!(model.title, expected.title);
        assert_eq!(model.subtotals, expected.subtotals);
        assert_eq!(model.bins, expected.bins);
        assert_eq!(model.y_axis, expected.y_axis);
        assert_eq!(model.x_axis, expected.x_axis);
        assert_eq!(model.palette, expected.palette);
        assert_eq!(model.labels, expected.labels);
        for (actual, s) in model.series.iter().zip(&expected.series) {
            assert_eq!(actual.point_colors, s.point_colors);
            assert_eq!(actual.inner_points, s.inner_points);
            assert_eq!(actual.mean_marker, s.mean_marker);
            assert_eq!(actual.connectors, s.connectors);
        }
        assert!(obj.design.group.as_ref().unwrap().objects.len() > 3);
        model.title = "更新标题".into();
        obj.set_graphic(Graphic::chart(model))?;
    }
    let d = load(reopened.bytes()?)?;
    for s in &d.slides {
        assert_eq!(chart(&s.shapes[0]).title, "更新标题");
    }
    Ok(())
}

fn edit_part(bytes: Vec<u8>, name: &str, f: impl FnOnce(&str) -> String) -> Result<Vec<u8>> {
    use std::io::Write;
    let mut input = ZipArchive::new(Cursor::new(bytes))?;
    let mut output = zip::ZipWriter::new(Cursor::new(vec![]));
    let mut transform = Some(f);
    for n in 0..input.len() {
        let mut item = input.by_index(n)?;
        if item.name() == name {
            let mut xml = String::new();
            item.read_to_string(&mut xml)?;
            output.start_file(name, zip::write::SimpleFileOptions::default())?;
            output.write_all(transform.take().unwrap()(&xml).as_bytes())?;
        } else {
            output.raw_copy_file(item)?;
        }
    }
    assert!(transform.is_none());
    Ok(output.finish()?.into_inner())
}
fn with_preview(xml: &str, name: &str, fallback: &str) -> String {
    let doc = Document::parse(xml).unwrap();
    let range = doc
        .descendants()
        .find(|n| n.tag_name().name() == name)
        .unwrap()
        .range();
    let node = &xml[range.clone()];
    let mut result = xml.to_string();
    result.replace_range(range,&format!(r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:cx="http://schemas.microsoft.com/office/drawing/2014/chartex"><mc:Choice Requires="cx">{node}</mc:Choice><mc:Fallback>{fallback}</mc:Fallback></mc:AlternateContent>"#));
    result
}

#[test]
fn alternate_content_keeps_native_frames_and_backup() -> Result<()> {
    use qingban_engine::office::{sheet::Book, word::Word};
    let original = || Graphic::chart(Chart::new(ChartKind::Waterfall));
    let mut d = blank()?;
    d.slides[0]
        .shapes
        .push(Shape::from_graphic([15., 70., 500., 300.], original())?);
    let slide = "ppt/slides/slide1.xml";
    let backup = r#"<p:pic><p:nvPicPr><p:cNvPr id="77" name="Backup"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip/></p:blipFill><p:spPr/></p:pic>"#;
    let bytes = edit_part(d.bytes()?, slide, |s| {
        with_preview(s, "graphicFrame", backup)
    })?;
    let mut deck = load(bytes.clone())?;
    assert_eq!(deck.bytes()?, bytes);
    let frame = &mut deck.slides[0].shapes[0];
    assert!(!frame.design.locked);
    let mut c = chart(frame).clone();
    assert_eq!(c.kind, ChartKind::Waterfall);
    c.title = "新标题".into();
    frame.set_graphic(Graphic::chart(c))?;
    frame.x = 96.;
    let out = deck.bytes()?;
    assert!(part(&out, slide).contains(backup));
    let d = load(out)?;
    assert_eq!(d.slides[0].shapes.len(), 1);
    assert_eq!(d.slides[0].shapes[0].x, 96.);
    assert_eq!(chart(&d.slides[0].shapes[0]).title, "新标题");

    let mut b = Book::read(Package::new(
        include_bytes!("../assets/blank.xlsx").to_vec(),
    )?)?;
    b.sheets[0].insert_graphic((1, 1), original())?;
    let path = "xl/drawings/drawing1.xml";
    let bytes = edit_part(b.bytes()?, path, |s| {
        with_preview(s, "graphicFrame", "<xdr:pic/>").replace(
            "<xdr:clientData/>",
            r#"<xdr:clientData fPrintsWithSheet="0"/>"#,
        )
    })?;
    let mut b = Book::read(Package::new(bytes)?)?;
    b.sheets[0].move_graphic(0, (7, 4), [3., 4.], [375., 210.])?;
    let out = b.bytes()?;
    let xml = part(&out, path);
    assert!(
        xml.contains("<mc:Fallback><xdr:pic/></mc:Fallback>") && xml.contains("fPrintsWithSheet")
    );
    let b = Book::read(Package::new(out)?)?;
    let frame = &b.sheets[0].drawings()[0];
    assert_eq!(frame.from, (7, 4));
    assert_eq!(chart(frame.object.shape()).kind, ChartKind::Waterfall);

    let mut word = Word::read(Package::new(
        include_bytes!("../assets/blank.docx").to_vec(),
    )?)?;
    let i = word.insert_graphic(0, original())?;
    let part_name = "word/document.xml";
    let bytes = edit_part(word.bytes()?, part_name, |s| {
        with_preview(s, "drawing", "<w:pict/>")
    })?;
    let mut word = Word::read(Package::new(bytes)?)?;
    assert_eq!(word.lines[i].drawings.len(), 1);
    word.remove_graphic(i, 0)?;
    let xml = part(&word.bytes()?, part_name);
    assert!(!xml.contains("AlternateContent"));
    Ok(())
}

#[test]
fn pictures_and_assistants_follow_their_nodes() -> Result<()> {
    let mut d = blank()?;
    let mut m = SmartArt::new(SmartLayout::PictureStrip);
    let mut data = Cursor::new(vec![]);
    image::RgbImage::from_pixel(60, 40, image::Rgb([60, 140, 150]))
        .write_to(&mut data, image::ImageFormat::Png)?;
    let picture = qingban_engine::Picture::from_bytes(data.into_inner())?;
    m.nodes[0].set_picture(Some(picture.clone()));
    m.nodes[2].set_picture(Some(picture.clone()));
    m.background = Some(0xffefea);
    d.slides[0].shapes.push(Shape::from_graphic(
        [28., 40., 500., 300.],
        Graphic::SmartArt(m),
    )?);
    let bytes = d.bytes()?;
    report("pictures.pptx", &bytes)?;
    assert_eq!(
        ZipArchive::new(Cursor::new(&bytes))?
            .file_names()
            .filter(|s| s.starts_with("ppt/media/diagram"))
            .count(),
        1
    );
    let mut d = load(bytes)?;
    let s = &mut d.slides[0].shapes[0];
    let mut m = diagram(s).clone();
    assert!(m.has_drawing());
    assert_eq!(m.background, Some(0xffefea));
    assert_eq!(
        s.design
            .group
            .as_ref()
            .unwrap()
            .objects
            .iter()
            .filter(|o| o.image.is_some())
            .count(),
        2
    );
    assert_eq!(m.nodes[0].picture().unwrap().bytes, picture.bytes);
    m.move_node(0, false)?;
    m.nodes[1].text = "图像二".into();
    s.set_graphic(Graphic::SmartArt(m))?;
    let d = load(d.bytes()?)?;
    let m = diagram(&d.slides[0].shapes[0]);
    assert!(m.nodes[0].picture().is_none());
    assert!(m.nodes[1].picture().is_some());
    assert_eq!(m.nodes[1].text, "图像二");
    // Removing an earlier line must not discard a later node's picture.
    let mut edited = m.clone();
    let outline = m.outline();
    let kept = outline.split_once('\n').unwrap().1;
    edited.replace_outline(kept)?;
    assert_eq!(edited.nodes[0].picture().unwrap().bytes, picture.bytes);
    assert_eq!(edited.nodes[1].picture().unwrap().bytes, picture.bytes);
    assert!(edited.replace_outline("图像二").is_err());
    assert_eq!(edited.outline(), kept);
    let mut m = SmartArt::new(SmartLayout::Hierarchy);
    m.nodes[2].assistant = true;
    let draw = m.drawing([600., 360.])?;
    let pos = |i| {
        draw.elements
            .iter()
            .find(|e| e.node == Some(i))
            .unwrap()
            .bounds[1]
    };
    assert!(pos(0) < pos(2) && pos(2) < pos(1));
    Ok(())
}

#[test]
fn sheet_hierarchy_ranges_blanks_and_reverting_edits() -> Result<()> {
    use qingban_engine::office::sheet::Book;
    let mut book = Book::read(Package::new(
        include_bytes!("../assets/blank.xlsx").to_vec(),
    )?)?;
    let sheet = &mut book.sheets[0];
    sheet.paste(
        (0, 0),
        "区域\t城市\t渠道\t金额\n华东\t杭州\t门店\t42\n华东\t杭州\t线上\t\n华南\t深圳\t门店\t30",
    )?;
    let outline = sheet.diagram_from_range((1, 0), (3, 2), SmartLayout::Hierarchy)?;
    assert_eq!(
        outline.outline(),
        "华东\n\t杭州\n\t\t门店\n\t\t线上\n华南\n\t深圳\n\t\t门店"
    );
    let c = sheet.chart_from_range((0, 0), (3, 3), ChartKind::Sunburst)?;
    assert_eq!(c.categories, ["门店", "线上", "门店"]);
    assert_eq!(c.levels[0], ["杭州", "杭州", "深圳"]);
    assert_eq!(c.levels[1], ["华东", "华东", "华南"]);
    assert_eq!(c.series[0].values, [Some(42.), None, Some(30.)]);
    let id = sheet.insert_graphic((0, 4), Graphic::chart(c))?;
    let hist = sheet.chart_from_range((0, 3), (3, 3), ChartKind::Histogram)?;
    assert_eq!(hist.series[0].values, [Some(42.), None, Some(30.)]);
    sheet.insert_graphic((14, 4), Graphic::chart(hist))?;
    let bytes = book.bytes()?;
    assert!(part(&bytes, "xl/charts/chartEx1.xml").contains("!$A$2:$C$4"));
    let mut book = Book::read(Package::new(bytes)?)?;
    let sheet = &mut book.sheets[0];
    assert!(sheet.set((1, 1), "宁波".into()));
    assert!(sheet.set((1, 3), "3.4".into()));
    let mut data = chart(sheet.drawings()[id].object.shape()).clone();
    assert_eq!(data.levels[0][0], "宁波");
    assert_eq!(data.series[0].values[0], Some(3.4));
    data.title = "地区份额".into();
    sheet.update_graphic(id, Graphic::chart(data))?;
    assert!(sheet.set((1, 1), "杭州".into()));
    assert!(sheet.set((1, 3), "42".into()));
    let restored = chart(sheet.drawings()[id].object.shape());
    assert_eq!(restored.levels[0][0], "杭州");
    assert_eq!(restored.series[0].values[0], Some(42.));
    assert_eq!(restored.title, "地区份额");
    sheet.set((2, 3), "38".into());
    let bytes = book.bytes()?;
    report("hierarchy.xlsx", &bytes)?;
    let b = Book::read(Package::new(bytes)?)?;
    let items = b.sheets[0].drawings();
    assert_eq!(items.len(), 2);
    for item in items {
        assert_eq!(
            chart(item.object.shape()).series[0].values,
            [Some(42.), Some(38.), Some(30.)]
        );
    }
    Ok(())
}

#[test]
fn edits_preserve_sparse_rows_and_point_styles() -> Result<()> {
    let mut c = Chart::new(ChartKind::Waterfall);
    c.replace_tsv("月份\t收入变化\n一月\t1,000\n二月\t-5.5%\n三月\t\n四月\t945")?;
    assert_eq!(
        c.series[0].values,
        [Some(1000.), Some(-0.055), None, Some(945.)]
    );
    assert!(c.with_cell(1, 1, "1,2").is_err());
    assert!(c.with_cell(1, 1, "NaN").is_err());
    c.subtotals = vec![0, 3];
    c.series[0].point_colors.insert(3, 0x188a9a);
    c = c.with_cell(3, 1, "-12.05")?.without_point(1)?;
    assert_eq!(c.series[0].values, [Some(1000.), Some(-12.05), Some(945.)]);
    assert_eq!(c.series[0].point_colors.get(&2), Some(&0x188a9a));
    assert_eq!(c.subtotals, [0, 2]);
    let mut c = Chart::new(ChartKind::TreeMap);
    c.replace_tsv("类别\t金额\n华东 › 杭州\t100\n其他\t10")?;
    assert_eq!(c.categories, ["杭州", "其他"]);
    assert_eq!(c.levels[0], ["华东", ""]);
    let c = c.with_cell(2, 0, "海外 › 欧洲 › 巴黎")?;
    assert_eq!(c.categories, ["杭州", "巴黎"]);
    assert_eq!(c.levels[1], ["", "海外"]);
    Ok(())
}

#[test]
fn charts_refresh_across_sheets_and_undo_snapshots() -> Result<()> {
    use qingban_engine::office::sheet::Book;
    let mut b = Book::read(Package::new(
        include_bytes!("../assets/blank.xlsx").to_vec(),
    )?)?;
    b.sheets[0].paste((0, 0), "商品\t金额\nA\t23\nB\t52")?;
    let c = b.sheets[0].chart_from_range((0, 0), (2, 1), ChartKind::Column)?;
    let page = b.add_sheet();
    b.sheets[page].insert_graphic((2, 2), Graphic::chart(c))?;
    let mut b = Book::read(Package::new(b.bytes()?)?)?;
    let series = |b: &Book| {
        chart(b.drawings(page)[0].object.shape()).series[0]
            .values
            .clone()
    };
    assert_eq!(series(&b), [Some(23.), Some(52.)]);
    let before = b.clone();
    b.sheets[0].set((2, 1), "128".into());
    assert_eq!(series(&b), [Some(23.), Some(128.)]);
    assert!(std::sync::Arc::ptr_eq(&b.drawings(page), &b.drawings(page)));
    let edited = b.clone();
    b.sheets[0].set((2, 1), "319".into());
    let mut c = chart(b.drawings(page)[0].object.shape()).clone();
    c.title = "销售金额".into();
    b.sheets[page].update_graphic(0, Graphic::chart(c))?;
    assert_eq!(series(&b), [Some(23.), Some(319.)]);
    assert_eq!(series(&before), [Some(23.), Some(52.)]);
    assert_eq!(series(&edited), [Some(23.), Some(128.)]);
    let reopened = Book::read(Package::new(b.bytes()?)?)?;
    assert_eq!(series(&reopened), [Some(23.), Some(319.)]);
    assert_eq!(
        chart(reopened.drawings(page)[0].object.shape()).title,
        "销售金额"
    );
    b.sheets[0].set((2, 1), "52".into());
    assert_eq!(series(&b), [Some(23.), Some(52.)]);
    Ok(())
}

#[test]
fn stock_and_surface_variants_preserve_scale_and_order() -> Result<()> {
    let mut d = blank()?;
    let mut prices = Chart::new(ChartKind::Stock);
    let before = prices.clone();
    assert!(
        prices
            .replace_tsv("日期\t成交量\t收盘\n周一\t9\t10")
            .is_err()
    );
    assert_eq!(prices, before);
    prices.replace_tsv(
        "日期\t最高\t最低\t收盘\n周一\t32\t25\t31\n周二\t35\t29\t33\n周三\t33\t26\t27",
    )?;
    let mut hlc = prices.clone();
    hlc.replace_tsv("日期\t成交量\t最高\t最低\t收盘\n周一\t900\t32\t25\t31\n周二\t400\t35\t29\t33\n周三\t750\t33\t26\t27")?;
    hlc.set_volume(true)?;
    assert!(hlc.has_volume());
    let mut ohlc = before;
    ohlc.replace_tsv("日期\t成交量\t开盘\t最高\t最低\t收盘\n周一\t900\t27\t32\t25\t31\n周二\t400\t31\t35\t29\t33\n周三\t750\t33\t33\t26\t27")?;
    assert!(ohlc.has_volume());
    ohlc.stock_up = 0xaa392e;
    ohlc.stock_down = 0x2e9c6b;
    let mut models = vec![prices, hlc, ohlc];
    for (wireframe, contour) in [(false, true), (true, false), (true, true)] {
        let mut mesh = Chart::new(ChartKind::Surface);
        mesh.wireframe = wireframe;
        mesh.contour = contour;
        models.push(mesh);
    }
    for (i, data) in models.iter().enumerate() {
        if i > 0 {
            d.slides.push(d.blank_after(i - 1)?);
        }
        let bounds = [
            d.width * 0.05,
            d.height * 0.05,
            d.width * 0.9,
            d.height * 0.9,
        ];
        d.slides[i]
            .shapes
            .push(Shape::from_graphic(bounds, Graphic::chart(data.clone()))?);
    }
    let bytes = d.bytes()?;
    if let Some(dir) = std::env::var_os("QINGBAN_GRAPHIC_QA") {
        std::fs::write(std::path::Path::new(&dir).join("variants.pptx"), &bytes)?;
    }
    let again = load(bytes)?;
    for (i, src) in models.iter().enumerate() {
        let shape = &again.slides[i].shapes[0];
        let obj = chart(shape);
        assert_eq!(src.kind, obj.kind);
        assert_eq!(src.has_volume(), obj.has_volume());
        assert_eq!((src.wireframe, src.contour), (obj.wireframe, obj.contour));
        if src.kind == ChartKind::Surface {
            assert_eq!(src.palette, obj.palette);
        }
        if i == 2 {
            assert_eq!((obj.stock_up, obj.stock_down), (0xaa392e, 0x2e9c6b));
        }
        assert_eq!(src.tsv(), obj.tsv());
        assert!(shape.design.group.as_ref().unwrap().objects.len() > 10);
    }
    Ok(())
}

#[test]
fn table_tsv_keeps_quoted_multiline_cells() -> Result<()> {
    let mut t = SlideTable::new(1, 1)?;
    t.paste(
        0,
        0,
        "项目\t说明\r\n\"一\t二\"\t\"第一行\n\"\"第二行\"\"\"\r\n",
    )?;
    assert_eq!((t.rows(), t.cols()), (2, 2));
    assert_eq!(t.cells[1][0].body.text, "一\t二");
    assert_eq!(t.cells[1][1].body.text, "第一行\n\"第二行\"");
    let mut next = SlideTable::new(1, 1)?;
    next.paste(0, 0, &t.tsv())?;
    assert_eq!(next.tsv(), t.tsv());
    Ok(())
}

#[test]
fn three_dimensional_and_split_pie_remain_native() -> Result<()> {
    let mut d = blank()?;
    let mut models = vec![];
    for (kind, shape, label) in [
        (ChartKind::Column, BarShape::Box, "簇状柱形"),
        (ChartKind::Bar, BarShape::Cylinder, "圆柱条形"),
        (ChartKind::Column, BarShape::Cone, "圆锥柱形"),
        (ChartKind::Column, BarShape::Pyramid, "棱锥柱形"),
        (ChartKind::Area, BarShape::Box, "面积"),
        (ChartKind::Line, BarShape::Box, "折线"),
        (ChartKind::Pie, BarShape::Box, "饼图"),
    ] {
        let mut c = Chart::new(kind);
        c.view_3d = Some(ChartView3D {
            shape,
            elevation: 35,
            rotation: 26,
            separate_series: shape == BarShape::Pyramid,
            ..Default::default()
        });
        c.title = format!("三维{label}");
        models.push(c);
    }
    for (i, split) in [
        PieSplit::Last(3),
        PieSplit::Percent(9.),
        PieSplit::Selected(vec![1, 3]),
        PieSplit::Below(20.),
        PieSplit::Auto,
    ]
    .into_iter()
    .enumerate()
    {
        let mut c = Chart::new(ChartKind::Pie);
        c.replace_tsv("品类\t份额\n服饰\t50\n食品\t22\n家具\t13\n家电\t8\n户外\t4\n图书\t3")?;
        let bar = i % 2 == 1;
        c.title = if bar {
            "复合条饼图"
        } else {
            "复合饼图"
        }
        .into();
        c.pie_detail = Some(PieDetail {
            bar,
            split,
            size: 72,
            connectors: i != 4,
        });
        models.push(c);
    }
    for (i, c) in models.iter().enumerate() {
        if i > 0 {
            d.slides.push(d.blank_after(i - 1)?);
        }
        d.slides[i].shapes.push(Shape::from_graphic(
            [
                d.width * 0.05,
                d.height * 0.06,
                d.width * 0.9,
                d.height * 0.88,
            ],
            Graphic::chart(c.clone()),
        )?);
    }
    let bytes = d.bytes()?;
    report("depth.pptx", &bytes)?;
    let mut d = load(bytes)?;
    for (i, c) in models.iter_mut().enumerate() {
        let shape = &mut d.slides[i].shapes[0];
        let actual = chart(shape);
        assert_eq!(actual.tsv(), c.tsv());
        assert_eq!(actual.view_3d, c.view_3d);
        assert_eq!(actual.pie_detail, c.pie_detail);
        let mut edited = actual.clone();
        edited.set_palette([
            0x206a87, 0xecad68, 0x5485c2, 0xa73548, 0x652070, 0xaa9951, 0x147e58, 0x526475,
        ]);
        c.palette = edited.palette;
        shape.set_graphic(Graphic::chart(edited))?;
    }
    let twice = load(d.bytes()?)?;
    for (i, c) in models.iter().enumerate() {
        let shape = &twice.slides[i].shapes[0];
        let actual = chart(shape);
        assert_eq!(actual.palette, c.palette);
        assert_eq!(actual.tsv(), c.tsv());
        assert_eq!(actual.view_3d, c.view_3d);
        assert_eq!(actual.pie_detail, c.pie_detail);
        assert!(shape.design.group.as_ref().unwrap().objects.len() > 6);
    }
    Ok(())
}

// All three editors use the same quarterly figures. These fixtures are also
// useful for opening in another suite when checking Office interoperability.
#[test]
fn quarterly_report_in_all_three_editors() -> Result<()> {
    use qingban_engine::{
        Align, Style,
        office::{
            sheet::Book,
            word::{Paragraph, TableAction, Word},
        },
    };
    const INK: u32 = 0x163649;
    const GREEN: u32 = 0x087766;
    const MINT: u32 = 0xdef2eb;
    const SLATE: u32 = 0x557084;
    const DATA: &str = "季度\t收入\t支出\t结余\n一季度\t120\t88\t32\n二季度\t148\t101\t47\n三季度\t159\t105\t54\n四季度\t186\t118\t68";
    const TITLE: &str = "四季度结余 68 万元，较一季度增加 36 万元";
    const FLOW: &str = "导入流水\n核对收支\n复核差异\n确认结余";
    let palette = [
        GREEN, 0x87afc7, 0xe08745, 0x3a7297, 0x68b5a2, INK, 0xb9975e, 0x8f526d,
    ];
    let mut flow = SmartArt::new(SmartLayout::Chevron);
    flow.replace_outline(FLOW)?;
    flow.font_size = 18.;
    flow.set_palette([INK, 0x22596b, 0x14706e, GREEN, SLATE, 0x28835b]);
    let mut book = Book::read(Package::new(
        include_bytes!("../assets/blank.xlsx").to_vec(),
    )?)?;
    let sheet = &mut book.sheets[0];
    sheet.paste((0, 0), DATA)?;
    for r in 1..=4 {
        sheet.set((r, 3), format!("=B{}-C{}", r + 1, r + 1));
    }
    sheet.set((5, 0), "全年合计".into());
    for (j, col) in ["B", "C", "D"].iter().enumerate() {
        sheet.set((5, j + 1), format!("=SUM({col}2:{col}5)"));
    }
    for col in 0..4 {
        sheet.set_width(col, 142.);
        for r in 0..=5 {
            let mut f = sheet.style((r, col));
            f.bold = r == 0 || r == 5 || col == 3;
            f.color = if r == 0 {
                0xffffff
            } else if col == 3 {
                GREEN
            } else {
                INK
            };
            f.fill = Some(if r == 0 {
                INK
            } else if r == 5 {
                MINT
            } else if r % 2 == 1 {
                0xf0f5f7
            } else {
                0xffffff
            });
            f.align = Some(Align::Center);
            sheet.set_style((r, col), f);
        }
    }
    let mut graph = sheet.chart_from_range((0, 0), (4, 2), ChartKind::Column)?;
    graph.title = "季度收支（万元）".to_owned();
    graph.set_palette(palette);
    graph.gap = 95.;
    graph.y_axis.step = Some(50.);
    graph.y_axis.max = Some(200.);
    let i = sheet.insert_graphic((7, 0), Graphic::chart(graph.clone()))?;
    sheet.move_graphic(i, (7, 0), [0., 0.], [420., 211.])?;
    let j = sheet.insert_graphic((18, 0), Graphic::SmartArt(flow.clone()))?;
    sheet.move_graphic(j, (18, 0), [0., 0.], [420., 78.])?;
    let bytes = book.bytes()?;
    report("quarterly.xlsx", &bytes)?;
    let mut reopened = Book::read(Package::new(bytes)?)?;
    assert_eq!(reopened.drawings(0).len(), 2);
    reopened.sheets[0].set((4, 1), "205".into());
    assert_eq!(
        chart(reopened.drawings(0)[0].object.shape()).series[0].values[3],
        Some(205.)
    );

    let mut deck = blank()?;
    let shapes = &mut deck.slides[0].shapes;
    let title = |x, y, w, h, s: &str, size, color, bold| {
        let mut item = Shape::textbox(x, y, w, h, s);
        item.style = Style {
            size,
            bold,
            color,
            ..Default::default()
        };
        item
    };
    shapes.push(title(
        42.,
        20.,
        800.,
        22.,
        "年度经营简报    /    模拟数据",
        13.,
        GREEN,
        true,
    ));
    shapes.push(title(40., 52., 885., 51., TITLE, 31., INK, true));
    shapes.push(title(
        42.,
        138.,
        380.,
        26.,
        "季度明细（万元）",
        16.,
        SLATE,
        true,
    ));
    let mut t = SlideTable::new(5, 4)?;
    t.paste(0, 0, DATA)?;
    t.apply_style(INK, true, false);
    t.widths = vec![102., 89., 89., 89.];
    t.heights = vec![38.; 5];
    for (r, row) in t.cells.iter_mut().enumerate() {
        for (col, cell) in row.iter_mut().enumerate() {
            if r > 0 {
                cell.set_fill(Some(if col == 3 {
                    MINT
                } else if r % 2 == 1 {
                    0xf0f5f7
                } else {
                    0xf8fafb
                }));
                cell.body.style.color = if col == 3 { GREEN } else { INK };
                cell.body.style.bold = col == 3;
            }
            cell.body.style.align = Align::Center;
            cell.body.style.size = 15.;
            cell.body.sync_text();
        }
    }
    shapes.push(Shape::from_graphic(
        [42., 174., 369., 190.],
        Graphic::Table(t),
    )?);
    shapes.push(Shape::from_graphic(
        [437., 122., 481., 256.],
        Graphic::chart(graph.clone()),
    )?);
    shapes.push(title(42., 399., 400., 24., "对账流程", 15., SLATE, true));
    shapes.push(Shape::from_graphic(
        [42., 434., 876., 70.],
        Graphic::SmartArt(flow.clone()),
    )?);
    let bytes = deck.bytes()?;
    report("quarterly.pptx", &bytes)?;
    let again = load(bytes)?;
    let frames = again.slides[0]
        .shapes
        .iter()
        .filter(|s| s.graphic().is_some())
        .collect::<Vec<_>>();
    assert_eq!(frames.len(), 3);
    assert_eq!(table(frames[0]).tsv(), DATA);
    assert_eq!(chart(frames[1]).tsv(), graph.tsv());
    assert_eq!(diagram(frames[2]).outline(), FLOW);

    let mut doc = Word::read(Package::new(
        include_bytes!("../assets/blank.docx").to_vec(),
    )?)?;
    fn para(text: &str, size: f32, color: u32, bold: bool) -> Paragraph {
        let mut p = Paragraph::default();
        p.text = text.into();
        p.style = Style {
            size,
            color,
            bold,
            ..Default::default()
        };
        p.after = 6.;
        p
    }
    doc.lines[0].text = "年度经营简报    /    模拟数据".into();
    doc.lines[0].style = Style {
        size: 11.,
        color: GREEN,
        bold: true,
        ..Default::default()
    };
    doc.lines.push(para(TITLE, 18., INK, true));
    doc.lines.push(para(
        "全年收入 613 万元，支出 412 万元，结余 201 万元。",
        12.,
        SLATE,
        false,
    ));
    let start = doc.table(2, TableAction::Insert { rows: 5, cols: 4 })?;
    for (i, s) in DATA.split(['\t', '\n']).enumerate() {
        let p = &mut doc.lines[start + i];
        p.text = s.into();
        p.style = Style {
            align: Align::Center,
            size: 11.,
            color: if i % 4 == 3 { GREEN } else { INK },
            bold: i < 4 || i % 4 == 3,
            ..Default::default()
        };
    }
    let after = start + 20;
    let chart_line = doc.insert_graphic(after, Graphic::chart(graph.clone()))?;
    doc.lines[chart_line].drawings[0].resize_object([404., 204.])?;
    let next = chart_line + 1;
    doc.lines[next] = para("对账流程", 13., GREEN, true);
    flow.font_size = 12.;
    let flow_line = doc.insert_graphic(next, Graphic::SmartArt(flow))?;
    doc.lines[flow_line].drawings[0].resize_object([410., 62.])?;
    let bytes = doc.bytes()?;
    report("quarterly.docx", &bytes)?;
    let again = Word::read(Package::new(bytes)?)?;
    let frames = again
        .lines
        .iter()
        .flat_map(|p| &p.drawings)
        .filter_map(|d| d.object())
        .collect::<Vec<_>>();
    assert_eq!(again.lines.iter().filter(|p| p.cell.is_some()).count(), 20);
    assert_eq!(chart(frames[0].shape()).tsv(), graph.tsv());
    assert_eq!(diagram(frames[1].shape()).outline(), FLOW);
    Ok(())
}
