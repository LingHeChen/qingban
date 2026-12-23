use super::*;
use qingban::office::{
    sheet::Book,
    slides::{Chart, Graphic, Shape, Slide},
};

fn chart(g: &Graphic) -> &Chart {
    let Graphic::Chart(c) = g else {
        panic!("expected an editable chart")
    };
    c
}
fn book(t: &Tab) -> &Book {
    let Body::Sheet(b) = &t.body else { panic!() };
    b
}
fn create(d: &mut Desktop, p: &Arc<Peer>) -> (Value, Value) {
    let grant = d.request(p, json!({}), "允许读取选区");
    let id = &grant["grant_id"];
    let query = "return qb.read('selection'):calculate('差额','A','-','C'):sort('A','desc')";
    let results = d
        .tool(
            p,
            "run_analysis",
            json!({"grant_id":id,"script":query,"preview":1}),
        )
        .unwrap();
    let report = &results["reports"]["result"];
    assert_eq!(report["preview"].as_array().unwrap().len(), 1);
    assert_eq!(report["truncated"], true);
    let args = json!({"grant_id":id,"result_id":report["result_id"],"kind":"column","category":"A",
        "series":["差额"],"title":"按收入比较差额","show_values":true});
    let mut invalid = args.clone();
    invalid["series"] = json!(["B"]);
    assert!(d.tool(p, "create_chart", invalid).is_err());
    let response = d.tool(p, "create_chart", args).unwrap();
    assert_eq!(response["rows"], 3);
    assert_eq!(response["series"], json!(["差额"]));
    assert_eq!(response["inserted"], false);
    assert!(!response.to_string().contains("unselected"));
    #[cfg(target_os = "macos")]
    {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        let png = STANDARD
            .decode(response["preview_png"].as_str().expect("PNG preview"))
            .unwrap();
        let image = image::load_from_memory(&png).unwrap();
        assert!(image.width() >= 480 && image.height() > 200);
    }
    (id.clone(), response["chart_id"].clone())
}
fn approve(d: &mut Desktop, p: &Arc<Peer>, args: Value) -> Value {
    let work = d.start(p, "insert_chart", args, Arc::default());
    d.prompt();
    d.h.click_label("允许插入");
    let result = d.wait(work).unwrap();
    assert_eq!(result["inserted"], true);
    assert_eq!(result["saved"], false);
    assert!(d.h.tab().dirty());
    result
}
#[test]
fn mcp_chart_uses_complete_report_and_excel_links_survive_save_and_undo() {
    let mut d = Desktop::new();
    let p = Arc::new(Peer::default());
    let (grant, id) = create(&mut d, &p);
    d.h.run(Command::New(Kind::Sheet));
    let n = book(d.h.tab()).sheets.len();
    let targets = d.tool(&p, "list_chart_targets", json!({})).unwrap();
    assert_eq!(targets["targets"].as_array().unwrap().len(), 1);
    let target = &targets["targets"][0];
    assert_eq!(target["type"], "xlsx");
    let args = json!({"chart_id":id,"target_id":target["target_id"]});
    assert!(
        d.tool(&Arc::new(Peer::default()), "insert_chart", args.clone())
            .is_err()
    );
    let blocked = d.start(&p, "insert_chart", args.clone(), Arc::default());
    d.prompt();
    assert_eq!(book(d.h.tab()).sheets.len(), n);
    d.h.click_label("拒绝");
    assert!(d.wait(blocked).is_err());
    assert_eq!(book(d.h.tab()).sheets.len(), n);
    let receipt = approve(&mut d, &p, args.clone());
    assert_eq!(receipt["linked"], true);
    assert_eq!(receipt["data_range"], "A1:B4");
    assert_eq!(d.h.tab().view.index, n);
    let b = book(d.h.tab());
    let sh = &b.sheets[n];
    assert_eq!(sh.name, "图表数据");
    let c = chart(sh.drawings()[0].object.graphic());
    assert!(c.linked());
    assert_eq!(c.categories, ["30", "20", "10"]);
    assert_eq!(c.series[0].values, [Some(21.), Some(13.), Some(5.)]);
    let bytes = b.bytes().unwrap();
    let Body::Sheet(mut read) = Body::read(Kind::Sheet, bytes).unwrap() else {
        panic!()
    };
    assert_eq!(read.sheets[n].input((1, 1)), "21");
    assert!(read.sheets[n].set((1, 1), "88".into()));
    let changed = read.drawings(n);
    assert_eq!(
        chart(changed[0].object.graphic()).series[0].values[0],
        Some(88.)
    );
    assert!(
        d.tool(&p, "insert_chart", args.clone()).is_err(),
        "stale target"
    );
    d.h.run(Command::Undo(false));
    assert_eq!(book(d.h.tab()).sheets.len(), n);
    let mut placed = args.clone();
    placed["sheet"] = json!(1);
    placed["anchor"] = json!("H4");
    approve(&mut d, &p, placed);
    let b = book(d.h.tab());
    assert_eq!(b.sheets[0].drawings()[0].from, (3, 7));
    let Body::Sheet(mut read) = Body::read(Kind::Sheet, b.bytes().unwrap()).unwrap() else {
        panic!()
    };
    assert!(read.sheets[n].set((3, 1), "72".into()));
    let drawings = read.drawings(0);
    assert_eq!(
        chart(drawings[0].object.graphic()).series[0].values[2],
        Some(72.)
    );
    d.h.run(Command::Undo(false));
    d.tool(&p, "release_access", json!({"grant_id":grant}))
        .unwrap();
    assert!(d.tool(&p, "insert_chart", args).is_err());
    assert!(d.h.app.prompt.is_none());
}

#[test]
fn mcp_chart_targets_only_the_requested_open_presentation_and_page() {
    let mut d = Desktop::new();
    let p = Arc::new(Peer::default());
    let (_, id) = create(&mut d, &p);
    d.h.run(Command::New(Kind::Slides));
    let dest = d.h.app.current.unwrap();
    let t = &mut d.h.app.tabs[dest];
    let Body::Slides(deck) = &mut t.body else {
        panic!()
    };
    deck.slides.truncate(1);
    let mut page = Slide::blank();
    page.shapes
        .push(Shape::textbox(10., 10., 200., 40., "保留原来的标题"));
    deck.slides.push(page);
    t.view.edit();
    t.record();
    let name = t.name.clone();
    let first = deck_of(&d.h.app.tabs[dest]).slides[0].shapes.len();
    d.h.run(Command::New(Kind::Slides));
    let other = d.h.app.current.unwrap();
    let other_before = d.h.deck().bytes().unwrap();
    let targets = d.tool(&p, "list_chart_targets", json!({})).unwrap();
    assert!(!targets.to_string().contains("保留原来的标题"));
    let target = targets["targets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == name)
        .unwrap();
    assert_eq!(target["active"], false);
    assert_eq!(target["slide_count"], 2);
    let mut args = json!({"target_id":target["target_id"],"chart_id":id});
    assert!(d.tool(&p, "insert_chart", args.clone()).is_err());
    args["slide"] = json!(3);
    assert!(d.tool(&p, "insert_chart", args.clone()).is_err());
    args["slide"] = json!(2);
    args["rect"] = json!([0.1, 0.2, 0.8, 0.7]);
    let receipt = approve(&mut d, &p, args);
    assert_eq!(receipt["slide"], 2);
    assert_eq!(receipt["embedded_data"], true);
    assert_eq!(d.h.app.current, Some(dest));
    assert_eq!(d.h.tab().view.index, 1);
    assert_eq!(deck_of(&d.h.app.tabs[other]).bytes().unwrap(), other_before);
    let deck = d.h.deck();
    assert_eq!(deck.slides[0].shapes.len(), first);
    let obj = &deck.slides[1].shapes[1];
    assert!((obj.x - deck.width * 0.1).abs() < 0.01);
    assert!(!chart(obj.graphic().unwrap()).linked());
    let bytes = deck.bytes().unwrap();
    let zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    assert!(
        zip.file_names()
            .any(|f| f.starts_with("ppt/embeddings/") && f.ends_with(".xlsx"))
    );
    assert!(
        zip.file_names()
            .any(|f| f.starts_with("ppt/charts/chart") && f.ends_with(".xml"))
    );
    let Body::Slides(mut read) = Body::read(Kind::Slides, bytes).unwrap() else {
        panic!()
    };
    let page = &mut read.slides[1];
    assert_eq!(page.shapes[0].text, "保留原来的标题");
    let obj = &mut page.shapes[1];
    let original = chart(obj.graphic().unwrap());
    assert_eq!(original.title, "按收入比较差额");
    assert_eq!(original.series[0].values, [Some(21.), Some(13.), Some(5.)]);
    let edited = original.with_cell(1, 1, "67").unwrap();
    obj.set_graphic(Graphic::chart(edited)).unwrap();
    let Body::Slides(again) = Body::read(Kind::Slides, read.bytes().unwrap()).unwrap() else {
        panic!()
    };
    assert_eq!(
        chart(again.slides[1].shapes[1].graphic().unwrap()).series[0].values[0],
        Some(67.)
    );
    d.h.run(Command::Undo(false));
    assert_eq!(d.h.deck().slides[1].shapes.len(), 1);
}

#[test]
fn mcp_chart_transfer_requires_a_live_source_and_destination_approval() {
    let mut d = Desktop::new();
    let p = Arc::new(Peer::default());
    let (grant, id) = create(&mut d, &p);
    // Two desktop instances publish independent endpoints in the same profile.
    let mut dest = Desktop::new();
    dest.dir = d.dir.clone();
    dest.h.app.agent.test_start(&dest.h.ctx, &dest.dir);
    dest.h.run(Command::New(Kind::Slides));
    let list = d.start(&p, "list_chart_targets", json!({}), Arc::default());
    let start = Instant::now();
    while !list.is_finished() {
        d.h.frame(vec![]);
        dest.h.frame(vec![]);
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::yield_now();
    }
    let targets = list.join().unwrap().unwrap();
    let item = &targets["targets"][0];
    assert_eq!(item["type"], "pptx");
    let args = json!({"chart_id":id,"target_id":item["target_id"],"slide":1});
    let count = dest.h.deck().slides[0].shapes.len();
    approve(&mut dest, &p, args.clone());
    assert_eq!(dest.h.deck().slides[0].shapes.len(), count + 1);
    let shapes = &dest.h.deck().slides[0].shapes;
    let added = &shapes[count];
    assert!(
        shapes[..count]
            .iter()
            .all(|s| s.y + s.h <= added.y || added.y + added.h <= s.y),
        "automatic placement should keep title and subtitle visible"
    );
    dest.h.run(Command::Undo(false));
    let blocked = dest.start(&p, "insert_chart", args, Arc::default());
    dest.prompt();
    d.tool(&p, "release_access", json!({"grant_id":grant}))
        .unwrap();
    assert!(dest.wait(blocked).is_err());
    let start = Instant::now();
    while dest.h.app.prompt.is_some() {
        dest.h.frame(vec![]);
        assert!(start.elapsed() < Duration::from_secs(3));
        thread::yield_now();
    }
    assert_eq!(dest.h.deck().slides[0].shapes.len(), count);
}

// Use a file-backed source and the regular editor save path for both targets.
#[test]
fn mcp_chart_from_grouped_sales_can_be_saved_to_ppt_then_the_source_book() {
    use std::fs;
    let mut d = Desktop::new();
    let p = Arc::new(Peer::default());
    let xlsx = d.home.path().join("销售明细.xlsx");
    let pptx = d.home.path().join("销售月报.pptx");
    let Body::Sheet(mut src) = Body::read(Kind::Sheet, Kind::Sheet.template().to_vec()).unwrap()
    else {
        panic!()
    };
    let s = &mut src.sheets[0];
    for (row, cells) in [
        ["地区", "销售额（万元）"],
        ["华东", "85"],
        ["华南", "78"],
        ["华北", "61"],
        ["西南", "42"],
        ["华中", "53"],
        ["华东", "57"],
        ["华南", "36"],
        ["华北", "30"],
        ["华中", "20"],
        ["西南", "13"],
    ]
    .into_iter()
    .enumerate()
    {
        for (col, value) in cells.into_iter().enumerate() {
            assert!(s.set((row, col), value.into()));
            if row == 0 {
                let mut style = s.style((row, col));
                style.bold = true;
                style.fill = Some(0xe2f2ef);
                s.set_style((row, col), style);
            }
        }
    }
    s.set_width(1, 160.);
    let original = src.bytes().unwrap();
    fs::write(&xlsx, &original).unwrap();
    let Body::Slides(mut deck) =
        Body::read(Kind::Slides, Kind::Slides.template().to_vec()).unwrap()
    else {
        panic!()
    };
    let mut header = Shape::textbox(64., 26., 840., 50., "华东销售额最高，领先华南 28 万元");
    header.style.bold = true;
    header.style.size = 27.;
    header.style.color = 0x173f58;
    deck.slides[0].shapes = vec![header];
    let before = deck.bytes().unwrap();
    fs::write(&pptx, &before).unwrap();
    let pptx = pptx.canonicalize().unwrap();
    let xlsx = xlsx.canonicalize().unwrap();
    d.h.run(Command::Path(pptx.clone()));
    d.h.wait_for(|t| t.path.as_ref() == Some(&pptx));
    d.h.run(Command::Path(xlsx.clone()));
    d.h.wait_for(|t| t.path.as_ref() == Some(&xlsx));
    let targets = d.tool(&p, "list_chart_targets", json!({})).unwrap();
    let pick = |kind: &str| {
        targets["targets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["type"] == kind)
            .unwrap()
    };
    let grant = d.request(
        &p,
        json!({"workbook_id":pick("xlsx")["workbook_id"],"scope":"workbook"}),
        "允许读取整本",
    );
    let id = &grant["grant_id"];
    let script = "return qb.read('data',{sheet=1}):group_by('地区'):agg({['销售额']=sum('销售额（万元）')}):sort('销售额','desc')";
    let reports = d
        .tool(
            &p,
            "run_analysis",
            json!({"grant_id":id,"script":script,"preview":0}),
        )
        .unwrap();
    let result = &reports["reports"]["result"];
    assert_eq!(result["rows"], 5);
    let created = d
        .tool(
            &p,
            "create_chart",
            json!({"grant_id":id,"result_id":result["result_id"],
        "category":"地区","series":["销售额"],"title":"各地区销售额（万元）","show_values":true}),
        )
        .unwrap();
    let chart_id = &created["chart_id"];
    approve(
        &mut d,
        &p,
        json!({"target_id":pick("pptx")["target_id"],"chart_id":chart_id,"slide":1,"rect":[0.065,0.17,0.87,0.77]}),
    );
    assert_eq!(fs::read(&pptx).unwrap(), before);
    d.h.run(Command::Save(false));
    d.h.wait_for(|t| !t.dirty());
    approve(
        &mut d,
        &p,
        json!({"target_id":pick("xlsx")["target_id"],"chart_id":chart_id,"sheet":1,"anchor":"A14"}),
    );
    assert_eq!(fs::read(&xlsx).unwrap(), original);
    d.h.run(Command::Save(false));
    d.h.wait_for(|t| !t.dirty());
    let Body::Slides(deck) = Body::read(Kind::Slides, fs::read(&pptx).unwrap()).unwrap() else {
        panic!()
    };
    let Body::Sheet(b) = Body::read(Kind::Sheet, fs::read(&xlsx).unwrap()).unwrap() else {
        panic!()
    };
    assert_eq!(b.sheets[0].input((1, 1)), "85");
    let drawings = b.drawings(0);
    let x = chart(drawings[0].object.graphic());
    let y = chart(deck.slides[0].shapes.last().unwrap().graphic().unwrap());
    assert_eq!(x.tsv(), y.tsv());
    assert_eq!(x.categories, ["华东", "华南", "华北", "华中", "西南"]);
    assert_eq!(
        x.series[0].values,
        [Some(142.), Some(114.), Some(91.), Some(73.), Some(55.)]
    );
    if let Some(dir) = std::env::var_os("QINGBAN_CHART_QA") {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        let dir = Path::new(&dir);
        fs::copy(xlsx, dir.join("销售明细.xlsx")).unwrap();
        fs::copy(pptx, dir.join("销售月报.pptx")).unwrap();
        if let Some(preview) = created["preview_png"].as_str() {
            fs::write(
                dir.join("各地区销售额.png"),
                STANDARD.decode(preview).unwrap(),
            )
            .unwrap();
        }
    }
}

fn deck_of(t: &Tab) -> &Deck {
    let Body::Slides(d) = &t.body else { panic!() };
    d
}
