use super::*;
mod charts;
use crate::editor::agent::testing::Peer;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command as Process, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread,
};

struct Desktop {
    h: Harness,
    home: tempfile::TempDir,
    dir: PathBuf,
}
impl Desktop {
    fn new() -> Self {
        let mut h = Harness::new();
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("三列 演示.csv");
        std::fs::write(
            &file,
            "收入,备注,成本\n10,unselected-a,5\n20,unselected-b,7\n30,unselected-c,9\n",
        )
        .unwrap();
        h.run(Command::Path(file));
        h.wait_for(|t| matches!(t.body, Body::Sheet(_)));
        let id = h.app.current.unwrap();
        h.app.tabs[id]
            .view
            .grid
            .select_addresses("A2:A4,C2:C4")
            .unwrap();
        h.idle();
        assert!(!h.app.agent.enabled());
        #[cfg(windows)]
        let dir = home.path().join("QingbanGPUI/mcp");
        #[cfg(unix)]
        let dir = home
            .path()
            .join("Library/Application Support/QingbanGPUI/mcp");
        h.app.agent.test_start(&h.ctx, &dir);
        Self { h, home, dir }
    }
    fn wait<T>(&mut self, job: thread::JoinHandle<T>) -> T {
        let start = Instant::now();
        while !job.is_finished() {
            self.h.frame(vec![]);
            assert!(
                start.elapsed() < Duration::from_secs(15),
                "Agent request timeout"
            );
            thread::yield_now();
        }
        job.join().unwrap()
    }
    fn start(
        &self,
        p: &Arc<Peer>,
        name: &'static str,
        args: Value,
        stop: Arc<AtomicBool>,
    ) -> thread::JoinHandle<Result<Value, String>> {
        let p = p.clone();
        let dir = self.dir.clone();
        thread::spawn(move || p.call(&dir, name, args, &stop))
    }
    fn tool(&mut self, p: &Arc<Peer>, name: &'static str, args: Value) -> Result<Value, String> {
        let worker = self.start(p, name, args, Arc::default());
        self.wait(worker)
    }
    fn prompt(&mut self) {
        let start = Instant::now();
        while self.h.app.prompt != Some(Prompt::Access) {
            self.h.frame(vec![]);
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "no authorization dialog"
            );
            thread::yield_now();
        }
        self.h.idle();
    }
    fn request(&mut self, p: &Arc<Peer>, args: Value, label: &str) -> Value {
        let worker = self.start(p, "request_access", args, Arc::default());
        self.prompt();
        self.h.click_label(label);
        self.wait(worker).unwrap()
    }
    fn touch(&mut self, selector: &str) {
        let id = self.h.app.current.unwrap();
        self.h.app.tabs[id]
            .view
            .grid
            .select_addresses(selector)
            .unwrap();
        self.h.idle();
    }
}

#[test]
fn mcp_visible_colors_are_authorized_individually_and_revoked() {
    let mut d = Desktop::new();
    let p = Arc::new(Peer::default());
    let other = Arc::new(Peer::default());
    let list = d.tool(&p, "list_workbooks", json!({})).unwrap();
    let item = &list["workbooks"][0];
    assert_eq!(item["name"], "三列 演示.csv");
    assert!(item["path"].as_str().unwrap().ends_with("三列 演示.csv"));
    assert!(!list.to_string().contains("收入") && !list.to_string().contains("unselected"));
    assert!(item["access"].is_null());
    let ranges = &item["selections"];
    assert_eq!(ranges[0]["address"], "A2:A4");
    assert_eq!(ranges[1]["address"], "C2:C4");
    for (i, a) in d.h.tab().view.grid.areas().iter().enumerate() {
        let color = a.color();
        assert_eq!(
            ranges[i]["color_hex"],
            format!("#{:02X}{:02X}{:02X}", color.r(), color.g(), color.b())
        );
        assert_eq!(ranges[i]["color_name"], a.swatch().name);
        assert_eq!(ranges[i]["color"], a.swatch().english);
    }
    assert!(
        d.tool(
            &p,
            "read_selection",
            json!({"grant_id":item["workbook_id"]})
        )
        .is_err()
    );
    assert!(
        d.tool(&p, "request_access", json!({"path":item["path"]}))
            .is_err()
    );
    assert!(
        d.tool(&p, "request_access", json!({"selections":["紫色"]}))
            .is_err()
    );
    let g=d.request(&p,json!({"workbook_id":item["workbook_id"],"selections":["蓝色","orange"],"reason":"比较两列"}),"允许读取选区");
    let id = &g["grant_id"];
    assert_eq!(g["selections"], *ranges);
    let repeated = d
        .tool(
            &p,
            "request_access",
            json!({"workbook_id":item["workbook_id"],"selections":["blue","橙色"]}),
        )
        .unwrap();
    assert_eq!(repeated["grant_id"], *id);
    assert!(d.h.app.prompt.is_none());
    let read = json!({"grant_id":id,"selection":"橙色","offset":1,"limit":1});
    let cells = d.tool(&p, "read_selection", read.clone()).unwrap();
    assert_eq!(cells["rows"], json!([{"row":3,"values":["7"]}]));
    assert_eq!(cells["next_offset"], 2);
    assert!(d.tool(&other, "read_selection", read.clone()).is_err());
    assert!(
        d.tool(&other, "list_workbooks", json!({})).unwrap()["workbooks"][0]["access"].is_null()
    );
    let raw = d
        .tool(
            &p,
            "inspect_workbook",
            json!({"grant_id":id,"source":"s1","preview":2}),
        )
        .unwrap();
    assert_eq!(
        raw["reports"]["result"]["preview"],
        json!([{"A":10},{"A":20}])
    );
    let spec = "return {blue=qb.read('蓝色'):agg({s=sum('A')}), orange=qb.read('orange'):agg({s=sum('C')})}";
    let sums = d
        .tool(&p, "run_analysis", json!({"grant_id":id,"script":spec}))
        .unwrap();
    assert_eq!(sums["reports"]["blue"]["preview"][0]["s"], 60);
    assert_eq!(sums["reports"]["orange"]["preview"][0]["s"], 21);
    assert!(!sums.to_string().contains("unselected"));
    assert_eq!(sums["sources"][0]["shared_scan"], 2);
    let aligned=d.tool(&p,"run_analysis",json!({"grant_id":id,"script":"return qb.read('selection'):calculate('gap','A','-','C')"})).unwrap();
    assert_eq!(
        aligned["reports"]["result"]["preview"][0],
        json!({"A":10,"C":5,"gap":5})
    );
    assert!(!aligned.to_string().contains("unselected"));
    for bad in [
        "return qb.read('data')",
        "return qb.read('s1',{sheet=1})",
        "return qb.read('s1'):select('B')",
        "return qb.read('selection'):select('B')",
        "return qb.read('selection',{sheet=1})",
        "return qb.read('s1'):union_all(qb.read('data'))",
        "return qb.read('/tmp/x')",
        "return io.open('test')",
        "while true do end",
    ] {
        let err = d
            .tool(&p, "run_analysis", json!({"grant_id":id,"script":bad}))
            .unwrap_err();
        assert!(!err.contains("unselected"));
    }
    d.touch("A3:A4,C3:C4");
    assert!(!d.h.app.agent.granted());
    assert!(d.tool(&p, "read_selection", read).is_err());
}

#[test]
fn mcp_color_subset_deny_cancel_and_timeout() {
    let mut d = Desktop::new();
    let p = Arc::new(Peer::default());
    let g = d.request(&p, json!({"selections":["#D45A00"]}), "允许读取选区");
    assert_eq!(g["selections"].as_array().unwrap().len(), 1);
    assert_eq!(g["selections"][0]["id"], "s2");
    let id = &g["grant_id"];
    assert!(
        d.tool(
            &p,
            "read_selection",
            json!({"grant_id":id,"selection":"蓝色"})
        )
        .is_err()
    );
    assert_eq!(
        d.tool(&p, "read_selection", json!({"grant_id":id}))
            .unwrap()["rows"][0]["values"],
        json!(["5"])
    );
    d.h.activate("mcp");
    d.h.click_label("撤销");
    assert!(!d.h.app.agent.granted());
    d.h.key(Key::Escape, Modifiers::NONE);
    for action in 0..3 {
        let mut d = Desktop::new();
        let stop = Arc::new(AtomicBool::new(false));
        let task = d.start(&p, "request_access", json!({}), stop.clone());
        d.prompt();
        assert!(d.tool(&p, "request_access", json!({})).is_err());
        match action {
            0 => d.h.key(Key::Escape, Modifiers::NONE),
            1 => {
                d.h.app.agent.expire();
                d.h.idle();
            }
            _ => stop.store(true, Relaxed),
        }
        assert!(d.wait(task).is_err());
        let start = Instant::now();
        while d.h.app.prompt.is_some() && start.elapsed() < Duration::from_secs(2) {
            d.h.idle();
        }
        assert!(d.h.app.prompt.is_none() && !d.h.app.agent.granted());
    }
}

#[test]
fn mcp_selection_recomputes_edited_amounts_only_from_visible_cells() -> Result<()> {
    use std::io::Cursor;
    let mut archive = zip::ZipArchive::new(Cursor::new(Kind::Sheet.template()))?;
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        if entry.name() == "xl/worksheets/sheet1.xml" {
            out.start_file(entry.name(), zip::write::SimpleFileOptions::default())?;
            out.write_all(
                br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
              <dimension ref="A1:E3"/><cols><col min="2" max="2" hidden="1"/></cols><sheetData>
              <row r="1"><c r="A1"><v>10</v></c><c r="B1"><v>775</v></c>
              <c r="C1"><f>A1*2</f><v>20</v></c><c r="D1"><f>SUMPRODUCT(A1,C1)</f><v>200</v></c>
              <c r="E1"><f>B1</f></c></row>
              <row r="2" hidden="1"><c r="A2"><v>890</v></c></row>
              <row r="3"><c r="A3"><v>3</v></c><c r="C3"><f>A3*2</f><v>6</v></c>
              <c r="E3"><f>A2</f></c></row></sheetData></worksheet>"#,
            )?;
        } else {
            out.raw_copy_file(entry)?;
        }
    }
    let mut body = Body::read(Kind::Sheet, out.finish()?.into_inner())?;
    let Body::Sheet(book) = &mut body else {
        unreachable!()
    };
    book.sheets[0].set((0, 0), "20".into());
    let mut d = Desktop::new();
    d.h.app.add("核对.xlsx".into(), None, body);
    d.touch("A1:E3");
    let peer = Arc::new(Peer::default());
    let grant = d.request(&peer, json!({}), "允许读取选区");
    let id = &grant["grant_id"];
    let data = d
        .tool(&peer, "read_selection", json!({"grant_id":id}))
        .unwrap();
    assert_eq!(data["visible_columns"], json!(["A", "C", "D", "E"]));
    assert_eq!(
        data["rows"],
        json!([
            {"row":1,"values":["20","40","800",""]},
            {"row":3,"values":["3","6","",""]}
        ])
    );
    assert_eq!(data["recalculated_formulas"], 3);
    assert_eq!(data["missing_formula_values"], 2);
    let sample = d
        .tool(
            &peer,
            "inspect_workbook",
            json!({"grant_id":id,"preview":2}),
        )
        .unwrap();
    let preview = &sample["reports"]["result"]["preview"];
    assert_eq!(preview[0]["D"], 800);
    assert_eq!(preview[1]["A"], 3);
    assert!(preview[0].get("B").is_none());
    let script = "return qb.read('selection'):agg({a=sum('A'),c=sum('C'),d=sum('D'),e=count('E')})";
    for _ in 0..2 {
        let stats = d
            .tool(
                &peer,
                "run_analysis",
                json!({"grant_id":id,"script":script}),
            )
            .unwrap();
        assert_eq!(
            stats["reports"]["result"]["preview"][0],
            json!({"a":23,"c":46,"d":800,"e":0})
        );
        assert_eq!(stats["sources"][0]["missing_formula_values"], 2);
    }
    Ok(())
}

#[test]
fn mcp_whole_book_and_disconnect() {
    let mut d = Desktop::new();
    let p = Arc::new(Peer::default());
    let grant = d.request(&p, json!({"scope":"workbook"}), "允许读取整本");
    let id = &grant["grant_id"];
    let info = d
        .tool(&p, "inspect_workbook", json!({"grant_id":id}))
        .unwrap();
    assert_eq!(info["reports"]["result"]["columns"][0]["name"], "收入");
    assert_eq!(info["reports"]["result"]["preview"], json!([]));
    let data=d.tool(&p,"run_analysis",json!({"grant_id":id,"script":"return qb.read('data'):agg({n=count(),total=sum('成本')})"})).unwrap();
    assert_eq!(
        data["reports"]["result"]["preview"][0],
        json!({"n":3,"total":21})
    );
    assert!(d.h.app.agent.granted());
    drop(p);
    let start = Instant::now();
    while d.h.app.agent.granted() && start.elapsed() < Duration::from_secs(3) {
        d.h.idle();
    }
    assert!(!d.h.app.agent.granted());
}

#[test]
fn mcp_settings_from_home_and_sheet_are_flat_and_copy_configs() {
    let mut h = Harness::new();
    h.size = vec2(830., 555.);
    h.idle();
    h.activate("mcp");
    h.click_label("复制通用 JSON");
    let cfg = serde_json::from_str::<Value>(h.copied.as_deref().unwrap()).unwrap();
    assert_eq!(cfg["mcpServers"]["qingban_gpui"]["args"], json!(["--mcp"]));
    h.click_label("复制安装提示词");
    let prompt = h.copied.take().unwrap();
    assert_eq!(prompt.lines().count(), 1);
    assert!(
        prompt
            .contains("https://fuyaten.online/skiva/api/mcp/01a29e89-2b8c-773b-9681-575e293c60cd")
    );
    assert!(prompt.contains(&cfg["mcpServers"]["qingban_gpui"].to_string()));
    for name in [
        "qingban-analysis",
        "list_skills",
        "read_skill",
        "list_workbooks",
    ] {
        assert!(prompt.contains(name));
    }
    assert!(!h.app.agent.enabled());
    h.click_label("预览提示词");
    h.click_label("复制提示词");
    assert_eq!(h.copied.as_deref(), Some(prompt.as_str()));
    h.key(Key::Escape, Modifiers::NONE);
    h.run(Command::Example(Kind::Sheet));
    h.activate("mcp");
    h.click_label("复制 Codex 配置");
    assert!(
        h.copied
            .as_ref()
            .unwrap()
            .contains("[mcp_servers.qingban_gpui]")
    );
}

#[test]
fn mcp_small_window_keeps_configuration_and_revoke_actions_visible() {
    let mut d = Desktop::new();
    let peer = Arc::new(Peer::default());
    d.h.size = vec2(830., 555.);
    d.h.idle();
    let grant = d.request(&peer, json!({}), "允许读取选区");
    d.h.activate("mcp");
    let bounds = Rect::from_min_size(Location::ZERO, d.h.size).shrink(14.);
    for label in [
        "启用本机 MCP",
        "撤销",
        "预览提示词",
        "复制安装提示词",
        "复制通用 JSON",
        "复制 Codex 配置",
    ] {
        let output = d.h.rendered();
        assert!(
            output.shapes.iter().any(|s| {
                let Primitive::Text(t) = &s.shape else {
                    return false;
                };
                t.paragraph.text().trim_end() == label
                    && s.clip_rect
                        .intersect(bounds)
                        .contains_rect(t.visual_bounding_rect())
            }),
            "小窗口裁切了 {label}"
        );
    }
    d.h.click_label("复制安装提示词");
    let prompt = d.h.copied.as_deref().unwrap();
    assert!(!prompt.contains("三列 演示.csv"));
    assert!(!prompt.contains(grant["grant_id"].as_str().unwrap()));
    d.h.click_label("复制通用 JSON");
    let config: Value = serde_json::from_str(d.h.copied.as_deref().unwrap()).unwrap();
    assert_eq!(
        config["mcpServers"]["qingban_gpui"]["args"],
        json!(["--mcp"])
    );
    d.h.click_label("撤销");
    assert!(!d.h.app.agent.granted());
    assert!(
        d.tool(
            &peer,
            "read_selection",
            json!({"grant_id":grant["grant_id"],"selection":"蓝色"})
        )
        .is_err()
    );
}

#[test]
#[ignore = "set QINGBAN_MCP_BINARY to the built desktop executable"]
fn mcp_real_child_process() {
    check_desktop_binary(false);
    check_desktop_binary(true);
}

fn check_desktop_binary(full: bool) {
    let mut d = Desktop::new();
    d.h.run(Command::New(Kind::Sheet));
    d.h.run(Command::Switch(0));
    let mut child = Process::new(std::env::var_os("QINGBAN_MCP_BINARY").unwrap())
        .env_remove("QINGBAN_GPUI_PROFILE")
        .env("HOME", d.home.path())
        .env("LOCALAPPDATA", d.home.path())
        .arg("--mcp")
        .stdout(Stdio::piped())
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let worker = thread::spawn(move || {
        let mut rpc = |id: usize, method: &str, params: Value| {
            writeln!(
                input,
                "{}",
                json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
            )
            .unwrap();
            input.flush().unwrap();
            let mut data = String::new();
            output.read_line(&mut data).unwrap();
            let response: Value = serde_json::from_str(&data).unwrap();
            assert_eq!(response["id"], id);
            assert!(response.get("error").is_none(), "{response}");
            let reply = &response["result"];
            assert_ne!(reply["isError"], true, "{reply}");
            reply.clone()
        };
        let init = rpc(
            1,
            "initialize",
            json!({"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"QA","version":"1"}}),
        );
        assert_eq!(init["serverInfo"]["name"], "qingban");
        let names = rpc(2, "tools/list", json!({}));
        assert_eq!(names["tools"].as_array().unwrap().len(), 10);
        let list = rpc(
            3,
            "tools/call",
            json!({"name":"list_workbooks","arguments":{}}),
        );
        let item = &list["structuredContent"]["workbooks"][0];
        assert_eq!(item["selections"][1]["color_name"], "橙色");
        let grant = rpc(
            4,
            "tools/call",
            json!({"name":"request_access","arguments":{"workbook_id":item["workbook_id"],"selections":["蓝色","橙色"]}}),
        );
        let id = &grant["structuredContent"]["grant_id"];
        let mode = if full { "full_control" } else { "explicit" };
        assert_eq!(grant["structuredContent"]["mode"], mode);
        let data = rpc(
            5,
            "tools/call",
            json!({"name":"run_analysis","arguments":{"grant_id":id,"script":"local color: string = '蓝色'\nreturn qb.read(color):agg({s=sum('A')})"}}),
        );
        assert_eq!(
            data["structuredContent"]["reports"]["result"]["preview"][0]["s"],
            60
        );
        let data = rpc(
            51,
            "tools/call",
            json!({"name":"run_analysis","arguments":{
                "grant_id":id,"selections":["蓝色","橙色"],"script":"return qb.read('selection')","preview":0
            }}),
        );
        let report = &data["structuredContent"]["reports"]["result"];
        assert_eq!(report["preview"], json!([]));
        let chart = rpc(
            52,
            "tools/call",
            json!({"name":"create_chart","arguments":{
                "grant_id":id,"result_id":report["result_id"],"category":"A","series":["C"],"kind":"line"
            }}),
        );
        assert_eq!(chart["structuredContent"]["rows"], 3);
        assert!(chart["structuredContent"].get("preview_png").is_none());
        assert_eq!(chart["content"][0]["type"], "text");
        #[cfg(target_os = "macos")]
        {
            assert_eq!(chart["content"][1]["type"], "image");
            assert_eq!(chart["content"][1]["mimeType"], "image/png");
            assert!(
                chart["content"][1]["data"]
                    .as_str()
                    .unwrap()
                    .starts_with("iVBORw0KGgo")
            );
        }
        let targets = rpc(
            53,
            "tools/call",
            json!({"name":"list_chart_targets","arguments":{}}),
        );
        let target = &targets["structuredContent"]["targets"][0];
        let inserted = rpc(
            54,
            "tools/call",
            json!({"name":"insert_chart","arguments":{
                "chart_id":chart["structuredContent"]["chart_id"],"target_id":target["target_id"]
            }}),
        );
        assert_eq!(inserted["structuredContent"]["data_range"], "A1:B4");
        assert_eq!(inserted["structuredContent"]["saved"], false);
        let released = rpc(
            6,
            "tools/call",
            json!({"name":"release_access","arguments":{"grant_id":id}}),
        );
        assert_eq!(released["structuredContent"]["full_control"], full);
        let list = rpc(
            7,
            "tools/call",
            json!({"name":"list_workbooks","arguments":{}}),
        );
        let next = &list["structuredContent"]["workbooks"][0]["access"];
        if full {
            assert_eq!(next["mode"], "full_control");
            assert_ne!(&next["grant_id"], id);
            let second = rpc(
                8,
                "tools/call",
                json!({"name":"run_analysis","arguments":{
                    "grant_id":next["grant_id"],"selections":["蓝色","橙色"],
                    "script":"return qb.read('selection'):calculate('gap','A','-','C'):agg({difference=sum('gap')})"
                }}),
            );
            assert_eq!(
                second["structuredContent"]["reports"]["result"]["preview"][0]["difference"],
                39
            );
        } else {
            assert!(next.is_null());
        }
        // Closing the real stdio transport must end trust, even with a live grant.
    });
    d.prompt();
    if full {
        d.h.click_label("完全控制 · 本次连接免重复确认");
        d.h.click_label("开启完全控制");
    } else {
        d.h.click_label("允许读取选区");
    }
    // The real client must wait for a second, single-use write approval
    // even when it was given full control over read access.
    d.prompt();
    d.h.click_label("允许插入");
    d.wait(worker);
    assert_eq!(d.h.sheet().drawings().len(), 1);
    assert!(child.wait().unwrap().success());
    let start = Instant::now();
    while d.h.app.agent.granted() && start.elapsed() < Duration::from_secs(3) {
        d.h.idle();
    }
    assert!(d.h.app.prompt.is_none());
    assert!(!d.h.app.agent.granted());
}

#[test]
#[ignore = "requires QINGBAN_TEST_XLSX; scans selected columns without logging cell values"]
fn mcp_large_selected_columns() {
    use qingban::office::sheet::{ROWS, column};
    let path = PathBuf::from(std::env::var_os("QINGBAN_TEST_XLSX").unwrap());
    let mut d = Desktop::new();
    d.h.app.tabs.clear();
    d.h.app.current = None;
    d.h.run(Command::Path(path));
    d.h.wait_for(|t| matches!(t.body, Body::Sheet(_)));
    let Body::Sheet(b) = &d.h.tab().body else {
        unreachable!()
    };
    let i = b
        .sheets
        .iter()
        .rposition(|s| s.paged() && !s.hidden)
        .unwrap();
    let sh = b.sheets[i].clone();
    sh.prepare(0..2, &Default::default()).unwrap();
    let columns = sh.view_extent().1;
    let named = |names: &[&str]| {
        (0..=columns).find(|&c| names.iter().any(|&name| sh.input((0, c)) == name))
    };
    let first = named(&["我方输入Token", "order_id"]).unwrap_or(0);
    let last = named(&["我方输出Token", "amount_cents"]).unwrap_or(columns);
    assert_ne!(first, last);
    let mut expected = [0usize; 2];
    let mut sums = [Some(0i64); 2];
    let after = sh
        .visit_saved_columns(1..ROWS, &[first, last], |(_, c), text, _| {
            let idx = usize::from(c == last);
            if !text.is_empty() {
                expected[idx] += 1;
                sums[idx] = sums[idx].and_then(|s| s.checked_add(text.parse::<i64>().ok()?));
            }
            Ok(())
        })
        .unwrap();
    let first = column(first);
    let last = column(last);
    d.h.app.tabs[0].view.index = i;
    d.h.app.tabs[0].view.grid = Default::default();
    d.touch(&format!("{first}2:{first}{after},{last}2:{last}{after}"));
    let p = Arc::new(Peer::default());
    let grant = d.request(&p, json!({"selections":["蓝色","橙色"]}), "允许读取选区");
    let report = |area: &str, col: &str, n: usize| {
        let sum = if sums[n].is_some() {
            format!(",s=sum('{col}')")
        } else {
            String::new()
        };
        format!("qb.read('{area}'):agg({{n=count(),valid=count('{col}'){sum}}})")
    };
    let script = format!(
        "return {{first={},last={}}}",
        report("蓝色", &first, 0),
        report("橙色", &last, 1)
    );
    let result = d
        .tool(
            &p,
            "run_analysis",
            json!({"grant_id":grant["grant_id"],"script":script}),
        )
        .unwrap();
    assert_eq!(result["sources"][0]["shared_scan"], 2);
    for (k, key) in ["first", "last"].iter().enumerate() {
        let row = &result["reports"][*key]["preview"][0];
        assert!(
            row["n"] == after - 1 && row["valid"] == expected[k],
            "wrong counts"
        );
        if let Some(total) = sums[k] {
            assert!(row["s"] == total, "wrong sum");
        }
    }
    // Reading the same physical projection via a different alias and a
    // different report should reuse both columns, not the previous answer.
    assert_eq!(result["cache"]["hit_columns"], 0);
    assert_eq!(result["cache"]["miss_columns"], 2);
    let merged = format!(
        "return qb.read('selection'):agg({{n=count(),a=count('{first}'),b=count('{last}')}})"
    );
    let reused = d
        .tool(
            &p,
            "run_analysis",
            json!({"grant_id":grant["grant_id"],"script":merged}),
        )
        .unwrap();
    let totals = &reused["reports"]["result"]["preview"][0];
    assert!(totals["n"] == after - 1 && totals["a"] == expected[0] && totals["b"] == expected[1]);
    if sums.iter().all(Option::is_some) {
        assert_eq!(reused["cache"]["hit_columns"], 2);
        assert_eq!(reused["cache"]["miss_columns"], 0);
    }
    eprintln!(
        "checked two ranges of {} rows, {} analysis threads, {} ms, {} reused columns in {} ms",
        after - 1,
        result["threads"],
        result["elapsed_ms"],
        reused["cache"]["hit_columns"],
        reused["elapsed_ms"]
    );
    assert!(!d.h.tab().dirty());
    // A sparse, reversed projection must exclude gaps and preserve view order
    // even in the column-pushdown path.
    use qingban::analysis::{
        output,
        source::{Source, ViewInput, Window, read_views},
    };
    let rows = (1..after).step_by(3).rev().take(4_000).collect::<Vec<_>>();
    let mut budget = 32 * 1024 * 1024;
    let window = Window {
        lo: (0, 0),
        hi: (rows.len() - 1, 0),
        visible: Some(&rows),
        columns: None,
    };
    let mut src = Source::new("blue".into());
    src.types.insert("A".into(), "text".into());
    let (t, info) = read_views(
        &[ViewInput {
            sheet: &sh,
            window: Some(window),
            source: &src,
        }],
        None,
        &AtomicBool::new(false),
        &mut budget,
    )
    .unwrap()
    .pop()
    .unwrap();
    assert_eq!(info.rows, rows.len());
    let data = output::preview(&t, 3, &mut budget);
    for (i, &row) in rows.iter().take(3).enumerate() {
        let val = sh.input((row, 0));
        let actual = data["preview"][i]["A"].as_str().unwrap_or("");
        assert!(val == actual, "row order changed");
    }
}

#[test]
fn mcp_full_control_tracks_colors_and_new_books_for_that_connection_only() {
    let mut d = Desktop::new();
    d.h.size = vec2(830., 555.);
    d.h.idle();
    let p = Arc::new(Peer::default());
    let other = Arc::new(Peer::default());
    assert!(
        d.tool(&p, "request_access", json!({"scope":"full_control"}))
            .is_err()
    );
    assert!(d.tool(&p, "request_access", json!({"full":true})).is_err());
    let request = d.start(
        &p,
        "request_access",
        json!({"selections":["蓝色"]}),
        Arc::default(),
    );
    d.prompt();
    assert!(!d.h.app.agent.full_control());
    d.h.click_label("完全控制 · 本次连接免重复确认");
    d.h.click_label("开启完全控制");
    let grant = d.wait(request).unwrap();
    assert_eq!(grant["mode"], "full_control");
    let id = &grant["grant_id"];
    assert!(d.h.app.agent.full_control());
    assert_eq!(d.h.shell().1.find("mcp").unwrap().label(), "完全控制");
    let query = json!({"grant_id":id,"selection":"蓝色","limit":1});
    assert_eq!(
        d.tool(&p, "read_selection", query.clone()).unwrap()["rows"][0]["values"][0],
        "10"
    );
    d.touch("C2:C4,A3:A4");
    assert_eq!(
        d.tool(&p, "read_selection", query.clone()).unwrap()["rows"][0]["values"][0],
        "5"
    );
    assert!(d.tool(&other, "read_selection", query.clone()).is_err());
    let repeat = d
        .tool(&p, "request_access", json!({"scope":"workbook"}))
        .unwrap();
    assert_eq!(repeat["grant_id"], *id);
    assert_eq!(repeat["selections"][0]["address"], "C2:C4");
    assert!(d.h.app.prompt.is_none());
    d.h.run(Command::Example(Kind::Csv));
    let books = d.tool(&p, "list_workbooks", json!({})).unwrap();
    let list = books["workbooks"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert!(list.iter().all(|b| b["access"]["mode"] == "full_control"));
    let id2 = &list.iter().find(|b| b["active"] == true).unwrap()["access"]["grant_id"];
    let result = d
        .tool(
            &p,
            "run_analysis",
            json!({"grant_id":id2,"script":"return qb.read('data'):agg({n=count()})"}),
        )
        .unwrap();
    assert_eq!(result["reports"]["result"]["preview"][0]["n"], 7);
    let empty = d.tool(&other, "list_workbooks", json!({})).unwrap();
    assert!(
        empty["workbooks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|w| w["access"].is_null())
    );
    d.h.activate("mcp");
    d.h.click_label("退出完全控制");
    assert!(!d.h.app.agent.granted());
    assert!(d.tool(&p, "read_selection", query).is_err());
    assert!(
        d.tool(&p, "inspect_workbook", json!({"grant_id":id2}))
            .is_err()
    );
}

#[test]
fn mcp_full_control_can_be_enabled_from_settings_and_ends_on_eof() {
    let mut d = Desktop::new();
    let p = Arc::new(Peer::default());
    assert!(d.tool(&p, "list_workbooks", json!({})).unwrap()["workbooks"][0]["access"].is_null());
    d.h.activate("mcp");
    d.h.click_label("完全控制…");
    assert!(!d.h.app.agent.full_control());
    d.h.click_label("确认开启");
    assert!(d.h.app.agent.full_control());
    d.h.key(Key::Escape, Modifiers::NONE);
    let access = &d.tool(&p, "list_workbooks", json!({})).unwrap()["workbooks"][0]["access"];
    assert_eq!(access["mode"], "full_control");
    drop(p);
    let start = Instant::now();
    while d.h.app.agent.granted() && start.elapsed() < Duration::from_secs(3) {
        d.h.idle();
    }
    assert!(!d.h.app.agent.full_control() && !d.h.app.agent.granted());
    let p = Arc::new(Peer::default());
    assert!(d.tool(&p, "list_workbooks", json!({})).unwrap()["workbooks"][0]["access"].is_null());
}

#[test]
fn mcp_full_control_can_limit_one_analysis_and_stop_when_mcp_is_disabled() {
    let mut d = Desktop::new();
    let p = Arc::new(Peer::default());
    d.h.run(Command::Example(Kind::Csv));
    d.touch("D2:D8,E2:E8,G2:G5");
    let workbooks = d.tool(&p, "list_workbooks", json!({})).unwrap();
    let item = workbooks["workbooks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["active"] == true)
        .unwrap();
    d.h.activate("mcp");
    d.h.click_label("完全控制…");
    d.h.click_label("确认开启");
    d.h.key(Key::Escape, Modifiers::NONE);
    let grant = d
        .tool(
            &p,
            "request_access",
            json!({"workbook_id":item["workbook_id"],"selections":["蓝色","橙色"]}),
        )
        .unwrap();
    let id = &grant["grant_id"];
    let script = "return qb.read('selection'):calculate('差额','D','-','E'):filter(col('差额'):ne(0)):agg({n=count(),gap=sum('差额')})";
    let result = d
        .tool(
            &p,
            "run_analysis",
            json!({"grant_id":id, "selections":["蓝色","orange"],"script":script}),
        )
        .unwrap();
    let summary = &result["reports"]["result"]["preview"][0];
    assert_eq!(summary["n"], 3);
    assert_eq!(summary["gap"].as_f64(), Some(170.0));

    // Execute the same Luau example that ships in the Skill.
    let example = include_str!("../../../skills/qingban-analysis/examples/reconciliation.luau");
    let checked = d
        .tool(
            &p,
            "run_analysis",
            json!({"grant_id":id,"selections":["蓝色","橙色"],"script":example}),
        )
        .unwrap();
    assert_eq!(
        checked["reports"]["result"]["preview"][0],
        json!({"n":3,"paired":3,"gap":"170.00"})
    );
    // This individual query deliberately restricts a more powerful grant.
    for invalid in [
        "return qb.read('data')",
        "return qb.read('紫色')",
        "return qb.read('selection'):select('G')",
    ] {
        assert!(
            d.tool(
                &p,
                "run_analysis",
                json!({"grant_id":id,"selections":["s1","s2"],"script":invalid})
            )
            .is_err()
        );
    }
    assert!(
        d.tool(
            &p,
            "run_analysis",
            json!({"grant_id":id,"selections":["blue","s1"],"script":script})
        )
        .is_err()
    );
    let book = d
        .tool(
            &p,
            "run_analysis",
            json!({"grant_id":id,"script":"return qb.read('data'):agg({n=count()})"}),
        )
        .unwrap();
    assert_eq!(book["reports"]["result"]["preview"][0]["n"], 7);
    let release = d
        .tool(&p, "release_access", json!({"grant_id":id}))
        .unwrap();
    assert_eq!(release["full_control"], true);
    assert!(
        d.tool(&p, "inspect_workbook", json!({"grant_id":id}))
            .is_err()
    );
    let new_grant = d
        .tool(
            &p,
            "request_access",
            json!({"workbook_id":item["workbook_id"]}),
        )
        .unwrap();
    assert_ne!(new_grant["grant_id"], *id);
    assert_eq!(new_grant["mode"], "full_control");
    assert!(!d.h.tab().dirty());
    assert!(d.h.app.prompt.is_none());
    d.h.activate("mcp");
    d.h.click_label("启用本机 MCP");
    assert!(!d.h.app.agent.enabled() && !d.h.app.agent.granted());
    assert!(
        !std::fs::read_dir(&d.dir)
            .unwrap()
            .flatten()
            .any(|e| e.path().extension().is_some_and(|e| e == "instance"))
    );
    let off = d.tool(&p, "list_workbooks", json!({})).unwrap();
    assert_eq!(off["connected"], false);
    assert_eq!(off["workbooks"], json!([]));
    d.h.app.agent.test_start(&d.h.ctx, &d.dir);
    let fresh = d.tool(&p, "list_workbooks", json!({})).unwrap();
    assert!(
        fresh["workbooks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|b| b["access"].is_null())
    );
    assert!(
        d.tool(
            &p,
            "inspect_workbook",
            json!({"grant_id":new_grant["grant_id"]})
        )
        .is_err()
    );
}

#[test]
fn mcp_filtered_selection_returns_only_visible_original_rows_in_view_order() {
    let mut d = Desktop::new();
    let p = Arc::new(Peer::default());
    d.h.run(Command::Example(Kind::Csv));
    d.h.right("待核对");
    d.h.click_label("按此值筛选");
    d.h.wait_for(|t| t.view.grid.projected());
    d.h.right("F");
    d.h.click_label("降序");
    d.h.wait_for(|t| t.view.grid.rows().is_some_and(|rows| rows[1] == 4));
    d.h.click_label("A");
    let grant = d.request(&p, json!({}), "允许读取选区");
    let id = &grant["grant_id"];
    let a = &grant["selections"][0];
    assert_eq!(a["projected"], true);
    assert_eq!(a["source_rows"], json!([1, 5, 7, 3]));
    let cells = d
        .tool(&p, "read_selection", json!({"grant_id":id,"offset":1}))
        .unwrap();
    assert_eq!(
        cells["rows"],
        json!([{"row":5,"values":["000004"]},{"row":7,"values":["000006"]},{"row":3,"values":["000002"]}])
    );
    let result = d.tool(&p,"run_analysis",json!({"grant_id":id,"script":"return qb.read('s1',{header=1,types={['订单号']='text'}})"})).unwrap();
    assert_eq!(
        result["reports"]["result"]["preview"],
        json!([{"订单号":"000004"},{"订单号":"000006"},{"订单号":"000002"}])
    );
    let repeated = d.tool(&p,"run_analysis",json!({"grant_id":id,"script":"return qb.read('s1',{header=1,types={['订单号']='text'}})"})).unwrap();
    assert_eq!(repeated["cache"]["hit_columns"], 1);
    assert_eq!(repeated["reports"], result["reports"]);
    d.h.right("000004");
    d.h.click_label("恢复原表");
    assert!(!d.h.app.agent.granted());
    assert!(
        d.tool(&p, "read_selection", json!({"grant_id":id}))
            .is_err()
    );
}

#[test]
fn mcp_long_prompt_keeps_both_choices_visible_on_a_small_screen() {
    let mut d = Desktop::new();
    d.h.size = vec2(830., 555.);
    d.touch("A1,A2,A3,A4,B1,B2,B3,B4,C1,C2,C3,C4");
    let p = Arc::new(Peer::default());
    let job = d.start(
        &p,
        "request_access",
        json!({"reason":"核对".repeat(120)}),
        Arc::default(),
    );
    d.prompt();
    let screen = Rect::from_min_size(Location::ZERO, d.h.size).shrink(12.);
    for label in ["拒绝", "允许读取选区", "完全控制 · 本次连接免重复确认"] {
        assert!(d.h.painted(label, screen).is_some(), "missing {label}");
    }
    d.h.click_label("拒绝");
    assert!(d.wait(job).is_err());
    assert!(!d.h.app.agent.granted());
}

#[test]
fn mcp_unsaved_edits_revoke_ordinary_access_and_refresh_full_control() {
    let mut d = Desktop::new();
    let once = Arc::new(Peer::default());
    let trusted = Arc::new(Peer::default());
    let grant = d.request(&once, json!({"scope":"workbook"}), "允许读取整本");
    d.tool(&trusted, "list_workbooks", json!({})).unwrap();
    // Both clients have the same name. Only the second connection is trusted.
    d.h.activate("mcp");
    let buttons: Vec<_> =
        d.h.rendered()
            .shapes
            .iter()
            .filter_map(|s| {
                let Primitive::Text(t) = &s.shape else {
                    return None;
                };
                (t.paragraph.text() == "完全控制…").then(|| t.visual_bounding_rect().center())
            })
            .collect();
    assert_eq!(buttons.len(), 2);
    let button = buttons
        .into_iter()
        .max_by(|a, b| a.y.total_cmp(&b.y))
        .unwrap();
    d.h.click(button.x, button.y);
    d.h.click_label("确认开启");
    d.h.key(Key::Escape, Modifiers::NONE);
    let full = d.tool(&trusted, "list_workbooks", json!({})).unwrap();
    let id = &full["workbooks"][0]["access"]["grant_id"];
    assert!(id.is_string());
    let path = d.h.tab().path.clone().unwrap();
    let original = std::fs::read(&path).unwrap();
    let script = "return qb.read('data'):agg({total=sum('收入')})";
    let query = json!({"grant_id":id,"script":script});
    let other = d
        .tool(
            &once,
            "run_analysis",
            json!({"grant_id":grant["grant_id"],"script":script}),
        )
        .unwrap();
    assert_eq!(other["cache"]["inserted_columns"], 1);
    // Identical client names and the same tab still use independent owners.
    let first = d.tool(&trusted, "run_analysis", query.clone()).unwrap();
    assert_eq!(first["cache"]["hit_columns"], 0);
    let again = d.tool(&trusted, "run_analysis", query.clone()).unwrap();
    assert_eq!(again["cache"]["hit_columns"], 1);
    assert_eq!(first["reports"], again["reports"]);
    d.h.click_label("10");
    d.h.text("42");
    d.h.key(Key::Enter, Modifiers::NONE);
    assert!(d.h.tab().dirty());
    assert_eq!(d.h.sheet().input((1, 0)), "42");
    assert!(
        d.tool(
            &once,
            "inspect_workbook",
            json!({"grant_id":grant["grant_id"]})
        )
        .is_err()
    );
    let edited = d.tool(&trusted, "run_analysis", query.clone()).unwrap();
    assert_eq!(edited["reports"]["result"]["preview"][0]["total"], 92);
    assert_eq!(edited["cache"]["hit_columns"], 0);
    let warm = d.tool(&trusted, "run_analysis", query.clone()).unwrap();
    assert_eq!(warm["cache"]["hit_columns"], 1);
    assert_eq!(warm["reports"], edited["reports"]);
    d.h.key(Key::Z, Modifiers::COMMAND);
    let undone = d.tool(&trusted, "run_analysis", query).unwrap();
    assert_eq!(undone["reports"]["result"]["preview"][0]["total"], 60);
    assert_eq!(undone["cache"]["hit_columns"], 0);
    assert_eq!(std::fs::read(&path).unwrap(), original);
    assert!(d.h.app.prompt.is_none());
    d.h.run(Command::Close(0));
    assert!(d.h.app.tabs.is_empty());
    assert!(
        d.tool(&trusted, "inspect_workbook", json!({"grant_id":id}))
            .is_err()
    );
    assert!(d.h.app.agent.full_control());
}

#[test]
fn mcp_cache_never_bypasses_selected_columns_or_inspection_boundaries() {
    let mut d = Desktop::new();
    let p = Arc::new(Peer::default());
    let pending = d.start(&p, "request_access", json!({}), Arc::default());
    d.prompt();
    d.h.click_label("完全控制 · 本次连接免重复确认");
    d.h.click_label("开启完全控制");
    let grant = d.wait(pending).unwrap();
    let id = &grant["grant_id"];
    let sample = d
        .tool(&p, "inspect_workbook", json!({"grant_id":id,"preview":0}))
        .unwrap();
    assert!(sample.get("cache").is_none());
    let all = json!({"grant_id":id,"script":"return qb.read('data'):agg({cost=sum('成本'),total=sum('收入')})"});
    let cold = d.tool(&p, "run_analysis", all.clone()).unwrap();
    assert_eq!(cold["cache"]["hit_columns"], 0);
    assert_eq!(cold["cache"]["inserted_columns"], 2);
    let both = json!({"grant_id":id,"selections":["蓝色","橙色"],"script":"return qb.read('selection'):agg({revenue=sum('A'),cost=sum('C')})"});
    let first = d.tool(&p, "run_analysis", both.clone()).unwrap();
    assert_eq!(first["cache"]["hit_columns"], 0);
    let mut blue = both.clone();
    blue["selections"] = json!(["蓝色"]);
    assert!(d.tool(&p, "run_analysis", blue.clone()).is_err());
    blue["script"] = json!("return qb.read('selection'):agg({revenue=sum('A')})");
    let limited = d.tool(&p, "run_analysis", blue).unwrap();
    assert_eq!(limited["cache"]["hit_columns"], 1);
    assert_eq!(
        limited["reports"]["result"]["preview"][0],
        json!({"revenue":60})
    );
    let repeated = d.tool(&p, "run_analysis", both).unwrap();
    assert_eq!(repeated["cache"]["hit_columns"], 2);
    assert_eq!(first["reports"], repeated["reports"]);
    // A computed field with the wrong type fails after binding the input.
    let bad = json!({"grant_id":id,"script":"return qb.read('data',{columns={'备注'}}):agg({n=sum('备注')})"});
    assert!(d.tool(&p, "run_analysis", bad).is_err());
    let ok = json!({"grant_id":id,"script":"return qb.read('data',{columns={'备注'}}):agg({n=count('备注')})"});
    assert_eq!(
        d.tool(&p, "run_analysis", ok).unwrap()["cache"]["hit_columns"],
        0
    );
    d.touch("A3:A4,C3:C4");
    let newer = d
        .tool(
            &p,
            "run_analysis",
            json!({"grant_id":id,"script":"return qb.read('蓝色'):agg({revenue=sum('A')})"}),
        )
        .unwrap();
    assert_eq!(newer["cache"]["hit_columns"], 0);
    assert_eq!(newer["reports"]["result"]["preview"][0]["revenue"], 50);
    d.tool(&p, "run_analysis", all.clone()).unwrap();
    d.tool(&p, "release_access", json!({"grant_id":id}))
        .unwrap();
    assert!(d.tool(&p, "run_analysis", all.clone()).is_err());
    let fresh = d.tool(&p, "list_workbooks", json!({})).unwrap();
    let mut current = all;
    current["grant_id"] = fresh["workbooks"][0]["access"]["grant_id"].clone();
    assert_eq!(
        d.tool(&p, "run_analysis", current).unwrap()["cache"]["hit_columns"],
        0
    );
}

mod mining_bench;
