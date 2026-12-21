//! Opt-in, headless desktop test. Real executable + stdio + local IPC + GPUI.
//! Run through scripts/check_large.py. Never print a cell, token or path.
use super::*;
use qingban::analysis::source::millis;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

fn input(name: &str) -> PathBuf {
    std::env::var_os(name)
        .expect("missing benchmark variable")
        .into()
}

fn measure(client: &mut std::process::Child, tasks: Vec<Value>) -> thread::JoinHandle<Vec<Value>> {
    let mut tx = client.stdin.take().unwrap();
    let mut rx = BufReader::new(client.stdout.take().unwrap());
    thread::spawn(move || {
        let mut id = 0;
        let mut rpc = |method: &str, params: Value| {
            id += 1;
            let message = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
            writeln!(tx, "{message}").unwrap();
            tx.flush().unwrap();
            let mut line = String::new();
            rx.read_line(&mut line).unwrap();
            let mut reply: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(reply["id"], id);
            assert!(reply.get("error").is_none(), "MCP protocol error");
            let result = &mut reply["result"];
            if result["isError"] == true {
                let message = result["content"][0]["text"].as_str().unwrap_or_default();
                assert!(
                    message.contains("分析数据过大") || message.contains("分析的单元格过多"),
                    "unexpected benchmark failure at request {id}"
                );
                return json!({"input_budget":true});
            }
            result["structuredContent"].take()
        };
        rpc(
            "initialize",
            json!({"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"Qingban benchmark","version":"1"}}),
        );
        let books = rpc(
            "tools/call",
            json!({"name":"list_workbooks","arguments":{}}),
        );
        let items = books["workbooks"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert!(items[0]["access"].is_null());
        let granted = rpc(
            "tools/call",
            json!({"name":"request_access","arguments":{
                "workbook_id":items[0]["workbook_id"],"scope":"workbook","reason":"本机隔离测试"
            }}),
        );
        assert_eq!(granted["mode"], "full_control");
        let grant = &granted["grant_id"];
        let mut metrics = vec![];
        for task in tasks {
            let args = json!({"name":"run_analysis","arguments":{"grant_id":grant,"script":task["script"],"preview":100}});
            let started = Instant::now();
            let result = rpc("tools/call", args);
            let elapsed = millis(started);
            if result["input_budget"] == true {
                assert_eq!(task["case"], "all49", "unexpected budget error");
                metrics.push(json!({"case":"all49", "rpc_ms":elapsed, "input_budget":true}));
                continue;
            }
            // Hash *all* report data. Comparing only the first rows could hide
            // differences in the middle of an aggregate or a truncated preview.
            let mut rows = BTreeMap::new();
            let mut n = 0usize;
            for (key, t) in result["reports"].as_object().unwrap() {
                assert_eq!(t["truncated"], false, "benchmark output truncated");
                let count = t["preview"].as_array().unwrap().len();
                assert_eq!(t["rows"], count);
                n += count;
                rows.insert(key, &t["preview"]);
            }
            // GPUI enables serde_json/preserve_order. The independent oracle
            // orders object keys lexically, while row order remains significant.
            let mut canonical = serde_json::to_value(rows).unwrap();
            let raw = serde_json::to_vec(&canonical).unwrap();
            canonical.sort_all_objects();
            let bytes = serde_json::to_vec(&canonical).unwrap();
            let rearranged = raw != bytes;
            let digest = format!("{:x}", Sha256::digest(bytes));
            if let Some(reference) = task.get("expected") {
                assert!(
                    canonical.get("result") == Some(reference),
                    "unexpected report data for {}",
                    task["case"]
                );
            }
            let src = result["sources"].as_array().unwrap();
            // These plans bind a single source per sheet. For shared scans
            // load_ms values overlap and must not be summed.
            assert!(src.iter().all(|s| s.get("shared_scan").is_none()));
            let load: f64 = src.iter().map(|s| s["load_ms"].as_f64().unwrap()).sum();
            let bytes: u64 = src
                .iter()
                .map(|s| s["column_bytes"].as_u64().unwrap())
                .sum();
            let shapes: Vec<_> = src
                .iter()
                .map(|s| json!([s["rows"], s["columns"]]))
                .collect();
            metrics.push(
                json!({"case":task["case"],"rpc_ms":elapsed,"engine_ms":result["elapsed_ms"],
                "load_ms":load,"rows":n,"sha256":digest,"threads":result["threads"],"reordered_keys":rearranged,
                "column_bytes":bytes,"inputs":shapes,"cache":result["cache"]}),
            );
        }
        rpc(
            "tools/call",
            json!({"name":"release_access","arguments":{"grant_id":grant}}),
        );
        metrics
    })
}

#[test]
#[ignore = "opt-in isolated mining benchmark; run scripts/check_large.py"]
fn desktop_mining() {
    let mut h = Harness::new();
    let home = tempfile::tempdir().unwrap();
    let tasks: Vec<Value> =
        serde_json::from_reader(std::fs::File::open(input("QINGBAN_BENCH_PLAN")).unwrap()).unwrap();
    assert!(!tasks.is_empty());
    let path = input("QINGBAN_TEST_XLSX");
    let started = Instant::now();
    h.run(Command::Path(path));
    h.wait_for(|t| matches!(&t.body, Body::Sheet(b) if b.sheets[t.view.index].ready(16)));
    let open_ms = millis(started);
    let edit = std::env::var_os("QINGBAN_BENCH_EDIT").is_some();
    let edit_start = Instant::now();
    let indexed = tasks[0]["case"] == "indexed";
    if edit || indexed {
        let t = &mut h.app.tabs[0];
        let Body::Sheet(book) = &mut t.body else {
            unreachable!()
        };
        let sheet = &mut book.sheets[0];
        assert_eq!(
            sheet.name, "orders",
            "edits are only for the generated fixture"
        );
        // All controls finish the index. Compare a clean snapshot, an
        // unrelated note edit and a cost edit that changes the ranking.
        assert_eq!(sheet.input((0, 12)), "note");
        sheet.finish_index(&AtomicBool::new(false)).unwrap();
        if edit {
            if tasks[0]["case"] == "patch" {
                assert_eq!(sheet.input((0, 8)), "cost");
                assert!(sheet.set((1, 8), "1000000000".to_owned()));
            } else {
                assert!(sheet.set((1, 12), "test change".to_owned()));
            }
            t.view.edit();
            t.record();
        }
        h.idle();
    }
    let edit_ms = if edit || indexed {
        millis(edit_start)
    } else {
        0.
    };
    #[cfg(windows)]
    let dir = home.path().join("QingbanGPUI/mcp");
    #[cfg(unix)]
    let dir = home
        .path()
        .join("Library/Application Support/QingbanGPUI/mcp");
    h.app.agent.test_start(&h.ctx, &dir);
    let mut d = Desktop { h, home, dir };
    let mut child = Process::new(input("QINGBAN_MCP_BINARY"))
        .env_remove("QINGBAN_GPUI_PROFILE")
        .env("HOME", d.home.path())
        .env("LOCALAPPDATA", d.home.path())
        .arg("--mcp")
        .stdout(Stdio::piped())
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let watchdog = Instant::now();
    let worker = measure(&mut child, tasks);
    d.prompt();
    d.h.click_label("完全控制 · 本次连接免重复确认");
    d.h.click_label("开启完全控制");
    let mut frames = vec![];
    while !worker.is_finished() {
        let t = Instant::now();
        d.h.frame(vec![]);
        frames.push(millis(t));
        assert!(
            d.h.app.prompt.is_none(),
            "unexpected second permission prompt"
        );
        if watchdog.elapsed() > Duration::from_secs(180) {
            let _ = child.kill();
            panic!("MCP test exceeded deadline");
        }
        // Pace the headless event loop. Frame timing excludes this delay.
        thread::sleep(Duration::from_micros(16_667).saturating_sub(t.elapsed()));
    }
    let results = worker.join().unwrap();
    assert!(child.wait().unwrap().success());
    assert_eq!(d.h.tab().dirty(), edit);
    frames.sort_by(f64::total_cmp);
    let over_16 = frames.iter().filter(|&&ms| ms > 16.667).count();
    let report = json!({"open_ms":open_ms,"edit_ms":edit_ms,"edited":edit,"results":results,
        "frames":frames.len(),"over_16ms":over_16,
        "frame_max_ms":frames.last(),"frame_p95_ms":frames.get(frames.len()*95/100)});
    println!("QBM {report}");
}
