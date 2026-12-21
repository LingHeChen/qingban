#![cfg(feature = "analysis")]

use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{BufWriter, Cursor, Write},
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::{TempDir, tempdir};

fn invoke(dir: &Path, args: &[&str], input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_qingban-data"))
        .current_dir(dir)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}
fn success(out: Output) -> Value {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stderr.is_empty());
    serde_json::from_slice(&out.stdout).unwrap()
}
fn error(out: Output, msg: &str) {
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    let err: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert!(
        err["error"].as_str().unwrap().contains(msg),
        "{err}, expected {msg}"
    );
}
fn csv(data: impl AsRef<[u8]>) -> TempDir {
    let d = tempdir().unwrap();
    fs::write(d.path().join("a.csv"), data).unwrap();
    d
}
fn run(dir: &Path, script: &str, extra: &[&str]) -> Output {
    let mut args = vec!["run", "-", "--input", "a=a.csv"];
    args.extend_from_slice(extra);
    invoke(dir, &args, script)
}

#[test]
fn real_example_multi_report_and_safe_export() {
    let tmp = tempdir().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let source = include_bytes!("../../assets/example.csv");
    fs::write(tmp.path().join("源.csv"), source).unwrap();
    let script = root.join("examples/analysis/reconcile.luau");
    let args = [
        "run",
        script.to_str().unwrap(),
        "--input",
        "orders=源.csv",
        "--output",
        "异常 明细.csv",
        "--report",
        "detail",
        "--repeat",
        "2",
    ];
    let result = success(invoke(tmp.path(), &args, ""));
    assert_eq!(result["sources"].as_array().unwrap().len(), 1);
    assert_eq!(result["sources"][0]["columns"], 4);
    assert_eq!(result["compute_ms"].as_array().unwrap().len(), 2);
    assert_eq!(
        result["results"]["summary"]["preview"][0],
        json!({"异常单数":3,"可计算单数":3,"差额合计":"170.00"})
    );
    assert_eq!(
        result["results"]["detail"]["preview"][0]["订单号"],
        "000004"
    );
    assert_eq!(
        result["results"]["by_event"]["preview"][0]["差额合计"],
        "160.00"
    );
    let out = tmp.path().join("异常 明细.csv");
    let before = fs::read_to_string(&out).unwrap();
    assert!(before.starts_with("\u{feff}订单号,活动,应收,实收,差额\r\n000004,"));
    error(invoke(tmp.path(), &args, ""), "已存在");
    assert_eq!(before, fs::read_to_string(&out).unwrap());
    assert_eq!(fs::read(tmp.path().join("源.csv")).unwrap(), source);
}

#[test]
fn inspect_handles_quoted_fields_and_encodings() {
    let d = csv(
        "\u{feff}说明\n编号,名称,名称,金额\n001,\"含,逗号\n和\"\"引号\",备注,-1.50\n002,无\n003,甲,乙,1.2\n",
    );
    let result = success(invoke(
        d.path(),
        &["inspect", "a.csv", "--header", "2", "--preview", "2"],
        "",
    ));
    assert_eq!(result["sample_only"], true);
    assert_eq!(result["sources"][0]["rows"], 2);
    let rows = &result["results"]["result"]["preview"];
    assert_eq!(
        rows[0],
        json!({"编号":"001","名称":"含,逗号\n和\"引号","名称#2":"备注","金额":-1.5})
    );
    assert_eq!(rows[1]["金额"], Value::Null);
    let gbk = encoding_rs::GBK.encode("姓名;金额\n小张;100.01\n").0;
    let d = csv(gbk);
    error(run(d.path(), r#"return qb.read("a")"#, &[]), "UTF-8");
    let r = success(run(
        d.path(),
        r#"return qb.read("a",{encoding="gbk",delimiter=";",types={["金额"]="decimal:2"}})"#,
        &[],
    ));
    assert_eq!(
        r["results"]["result"]["preview"][0],
        json!({"姓名":"小张","金额":"100.01"})
    );
}

#[test]
fn joins_are_many_to_one_and_union_aligns_by_name() {
    let d = csv("id,key,label\n1,01,a\n2,01,b\n3,02,c\n4,,d\n");
    fs::write(d.path().join("b.csv"), "key,label\n01,文\n,空\n").unwrap();
    let args = ["--input", "b=b.csv"];
    let script = r#"
      local a,b=qb.read("a"),qb.read("b")
      return {
        left=a:join(b,"key"):select("id","right.label"),
        inner=a:join(b,{"key"},"inner"):select("id"),
        missing=a:join(b,"key","anti"):select("id"),
        both=a:select("label","key"):union_all(b),
        first=a:sort("id","desc"):distinct("key"):select("id")
      }"#;
    let data = success(run(d.path(), script, &args));
    let r = &data["results"];
    assert_eq!(
        r["left"]["preview"],
        json!([{"id":1,"right.label":"文"},{"id":2,"right.label":"文"},{"id":3,"right.label":null},{"id":4,"right.label":null}])
    );
    assert_eq!(r["inner"]["rows"], 2);
    assert_eq!(r["missing"]["preview"], json!([{"id":3},{"id":4}]));
    assert_eq!(r["both"]["preview"][4], json!({"key":"01","label":"文"}));
    assert_eq!(r["first"]["preview"], json!([{"id":4},{"id":3},{"id":2}]));
    fs::write(d.path().join("b.csv"), "key,label\n01,文\n01,字\n").unwrap();
    error(run(d.path(), script, &args), "右表键不唯一");
    error(
        run(
            d.path(),
            r#"return qb.read("a"):union_all(qb.read("b"))"#,
            &args,
        ),
        "列数不同",
    );
}

#[test]
fn arithmetic_filter_and_null_semantics() {
    let d = csv("x,y,z\n12.30,10.1,a1\n0.00,0.0,a2\n,10,a3\n,,b\n");
    let script = r#"
      local t=qb.read("a",{types={x="decimal:2", y="decimal:1"}})
      local c=t:calculate("sum","x","+","y"):calculate("product","x","*","y"):calculate("ratio","x","/","y")
      return {
        numbers=c:filter(col("z"):starts_with("a")):filter("x",">=","0.00"):sort("x","desc"),
        stats=c:agg({n=count(),valid=count("x"),total=sum("x"),mean=avg("x"),lo=min("z"),hi=max("x")}),
        blank=c:filter(col("x"):is_null()):agg({n=count(),mean=avg("x"),total=sum("x")}),
        empty=c:filter("z","contains","none"):agg({n=count(),x=sum("x"),y=min("y")}),
        sorted=c:sort("y","desc"):select("z")
      }"#;
    let data = success(run(d.path(), script, &[]));
    let r = &data["results"];
    assert_eq!(r["numbers"]["rows"], 2);
    assert_eq!(r["numbers"]["preview"][0]["sum"], "22.40");
    assert_eq!(r["numbers"]["preview"][0]["product"], "124.230");
    assert_eq!(r["numbers"]["preview"][1]["ratio"], Value::Null);
    assert_eq!(
        r["stats"]["preview"][0],
        json!({"n":4,"valid":2,"total":"12.30","mean":6.15,"lo":"a1","hi":"12.30"})
    );
    assert_eq!(
        r["blank"]["preview"][0],
        json!({"n":2,"mean":null,"total":null})
    );
    assert_eq!(r["empty"]["preview"][0], json!({"n":0,"x":null,"y":null}));
    assert_eq!(
        r["sorted"]["preview"],
        json!([{"z":"a1"},{"z":"a3"},{"z":"a2"},{"z":"b"}])
    );
}

#[test]
fn luau_source_runs_with_a_read_only_query_environment() {
    let d = csv("号,值\n甲,1\n乙,2\n丙,3\n");
    let script = r#"
        local n: number = 1
        n += 1
        assert(io == nil and os == nil and debug == nil and require == nil)
        assert(_G == nil and getfenv == nil and setfenv == nil and loadstring == nil)
        assert(rawset == nil and getmetatable == nil and setmetatable == nil)
        assert(pcall == nil and xpcall == nil and loadfile == nil and dofile == nil)
        return qb.read('a'):limit(if n > 0 then n else 1)"#;
    let r = success(run(d.path(), script, &[]));
    assert_eq!(r["results"]["result"]["rows"], 2);
    let r = success(run(d.path(), "qb.read('a'):limit(1)", &[]));
    assert_eq!(r["results"]["result"]["rows"], 1);
    for bad in ["qb.read = nil", "string.sub = nil", "leaked = 1"] {
        let script = format!("{bad}\nreturn qb.read('a')");
        error(run(d.path(), &script, &[]), "readonly");
    }
    // Exercise actual calls as well as lookups. Luau compiles common builtins
    // differently when their result is consumed directly.
    for expr in [
        "rawset({}, 'key', 1)",
        "rawget({}, 'key')",
        "getmetatable(qb.read('a'))",
        "setmetatable({}, {})",
    ] {
        let script = format!("local value = {expr}\nreturn qb.read('a')");
        error(run(d.path(), &script, &[]), "attempt to call");
    }
    error(run(d.path(), &" ".repeat(1024 * 1024 + 1), &[]), "1 MiB");
}

#[test]
fn typing_projection_and_overflow_are_explicit() {
    let d = csv("id,v,k\n9007199254740992,1.2345,0\n9007199254740993,1.1,1\n");
    let r = success(run(
        d.path(),
        r#"return qb.read("a"):filter("k",">=",0):select("id")"#,
        &[],
    ));
    assert_eq!(r["sources"][0]["columns"], 2);
    assert_eq!(
        r["results"]["result"]["preview"][0]["id"],
        "9007199254740992"
    );
    let r = success(run(
        d.path(),
        "return qb.read('a',{types={id='text'}}):filter(col('id'):eq('9007199254740993'))",
        &[],
    ));
    assert_eq!(r["results"]["result"]["rows"], 1);
    assert_eq!(
        r["results"]["result"]["preview"][0]["id"],
        "9007199254740993"
    );
    for n in ["9007199254740993", "-9007199254740993", "1e30"] {
        let script = format!("return qb.read('a'):filter(col('id'):eq({n}))");
        error(run(d.path(), &script, &[]), "精确整数范围");
    }
    error(
        run(
            d.path(),
            r#"return qb.read("a",{types={v="decimal:2"}})"#,
            &[],
        ),
        "列「v」第 2 行",
    );
    let d = csv("n\n9223372036854775807\n1\n");
    error(
        run(
            d.path(),
            r#"return qb.read("a",{types={n="int"}}):agg({s=sum("n")})"#,
            &[],
        ),
        "合计超出",
    );
    error(
        run(
            d.path(),
            r#"return qb.read("a",{types={n="int"}}):calculate("s","n","+","n")"#,
            &[],
        ),
        "计算溢出",
    );
    let r = success(run(
        d.path(),
        r#"return qb.read("a",{types={n="int"}}):filter("n","==",1):calculate("s","n","+","n")"#,
        &[],
    ));
    assert_eq!(r["results"]["result"]["preview"][0]["s"], 2);
}

#[test]
fn limited_script_environment_and_invalid_bindings() {
    let d = csv("k,v\n5,6\n");
    let dir = d.path();
    success(run(
        dir,
        r#"
        assert(os==nil and io==nil and package==nil and debug==nil and require==nil)
        assert(load==nil and dofile==nil and loadfile==nil and _G==nil and pcall==nil)
        return qb.read("a")
    "#,
        &[],
    ));
    error(run(dir, "while true do end", &[]), "指令预算");
    error(
        run(
            dir,
            r#"local t=qb.read("a"):limit(1); t.prev=t; return t"#,
            &[],
        ),
        "循环",
    );
    error(run(dir, r#"return qb.read("a.csv")"#, &[]), "未绑定输入");
    error(
        run(dir, r#"return qb.read("a",{sheet=1})"#, &[]),
        "CSV 没有工作表",
    );
    error(
        run(dir, r#"return qb.read("a"):filter("v","!=",nil)"#, &[]),
        "缺少参数",
    );
    error(
        run(dir, r#"return qb.read("a"):select("unknown")"#, &[]),
        "找不到列",
    );
    error(
        run(dir, r#"return qb.read("a")"#, &["--output", "a.csv"]),
        "已存在",
    );
    error(
        run(dir, r#"return qb.read("a")"#, &["--threads", "0"]),
        "线程数",
    );
    assert_eq!(fs::read_to_string(dir.join("a.csv")).unwrap(), "k,v\n5,6\n");
}

fn workbook(dir: &Path, large: bool) {
    let mut src = zip::ZipArchive::new(Cursor::new(
        include_bytes!("../../assets/example.xlsx").as_slice(),
    ))
    .unwrap();
    let mut book = zip::ZipWriter::new(File::create(dir.join("核对.xlsx")).unwrap());
    for i in 0..src.len() {
        let orig = src.by_index(i).unwrap();
        if orig.name() != "xl/worksheets/sheet1.xml" {
            book.raw_copy_file(orig).unwrap();
            continue;
        }
        book.start_file(orig.name(), zip::write::SimpleFileOptions::default())
            .unwrap();
        let prefix = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><dimension ref="A1:C6"/><sheetData>
          <row r="2"><c r="A2" t="inlineStr"><is><t>编号</t></is></c><c r="C2" t="inlineStr"><is><t>金额</t></is></c></row>
          <row r="3"><c r="A3" t="inlineStr"><is><t>0007</t></is></c><c r="C3"><f>2+2</f><v>4</v></c></row>
          <row r="5"><c r="A5" t="inlineStr"><is><t>0009</t></is></c><c r="C5"><f>5+5</f></c></row>
          <row r="6"><c r="A6" t="inlineStr"><is><t>0010</t></is></c></row>
        </sheetData>"#;
        book.write_all(prefix.as_bytes()).unwrap();
        if large {
            book.write_all(&vec![b' '; 6 * 1024 * 1024]).unwrap();
        }
        book.write_all(b"</worksheet>").unwrap();
    }
    book.finish().unwrap();
}

#[test]
fn xlsx_stored_values_and_sparse_rows_in_both_readers() {
    for large in [false, true] {
        let d = tempdir().unwrap();
        workbook(d.path(), large);
        let inspected = success(invoke(
            d.path(),
            &[
                "inspect",
                "核对.xlsx",
                "--header",
                "2",
                "--sheet",
                "1",
                "--preview",
                "1",
            ],
            "",
        ));
        assert_eq!(inspected["sources"][0]["rows"], 1);
        assert_eq!(inspected["results"]["result"]["preview"][0]["编号"], "0007");
        let result = success(invoke(
            d.path(),
            &["run", "-", "--input", "a=核对.xlsx"],
            r#"
           return qb.read("a",{sheet="活动预算",header=2,types={["金额"]="decimal:2"}}):select("金额")
        "#,
        ));
        assert_eq!(result["sources"][0]["cached_formulas"], 2);
        assert_eq!(result["sources"][0]["missing_formula_values"], 1);
        assert_eq!(
            result["results"]["result"]["preview"],
            json!([{"金额":"4.00"},{"金额":null},{"金额":null},{"金额":null}])
        );
    }
}

#[test]
fn parallel_grouping_distinct_and_top_are_stable() {
    let d = tempdir().unwrap();
    let mut file = BufWriter::new(File::create(d.path().join("a.csv")).unwrap());
    writeln!(file, "id,shop,v,amount").unwrap();
    let mut reference = [[0u64; 2]; 37];
    for i in 0..110_000usize {
        let key = (i * 7) % 37;
        let val = (i * 3) % 97;
        reference[key][0] += 1;
        reference[key][1] += val as u64;
        writeln!(file, "{i},{key},{val},{val}.1").unwrap();
    }
    drop(file);
    let script = r#"
        local t=qb.read("a")
        return {
          g=t:group_by("shop"):agg({n=count(),total=sum("v"),floating=sum("amount"),max=max("v")}):sort("shop"),
          top=t:sort("v","desc"):limit(5):select("id","v"),
          first=t:distinct("shop"):select("id"),
          unique=t:group_by("id"):agg({n=count(),v=sum("v")}):sort("id","desc"):limit(5)
        }"#;
    let check = |threads: &str| {
        success(run(
            d.path(),
            script,
            &["--threads", threads, "--preview", "100", "--repeat", "2"],
        ))["results"]
            .clone()
    };
    let r = check("1");
    assert_eq!(r, check("4"));
    for (key, [n, total]) in reference.iter().enumerate() {
        let row = &r["g"]["preview"][key];
        assert_eq!(row["shop"], key);
        assert_eq!(row["n"], *n);
        assert_eq!(row["total"], *total);
        assert_eq!(row["max"], 96);
        assert_eq!(r["first"]["preview"][key]["id"], key);
    }
    assert_eq!(
        r["top"]["preview"],
        json!([{"id":32,"v":96},{"id":129,"v":96},{"id":226,"v":96},{"id":323,"v":96},{"id":420,"v":96}])
    );
    assert_eq!(r["unique"]["preview"][0]["id"], 109999);
}

#[test]
fn cache_is_opt_in_columnwise_and_content_validated() {
    let original = "id,name,v,qty,ratio\n01,甲,1.23,2,0.5\n02,乙,-0.02,,\n03,丙,0.11,4,-1.25\n";
    let d = csv(original);
    let opts = ["--cache-dir", "private"];
    let dir = d.path().join("private/qingban-columns-v1");
    let query = r#"return qb.read("a",{types={v="decimal:2"}})"#;
    let check = |script: &str| success(run(d.path(), script, &opts));
    let expected = success(run(d.path(), query, &[]));
    assert!(!dir.exists());
    let initial = check(query);
    assert_eq!(initial["sources"][0]["cache"]["written_columns"], 5);
    assert_eq!(initial["results"], expected["results"]);
    let hit = check(query);
    assert_eq!(hit["sources"][0]["cache"]["hit_columns"], 5);
    assert_eq!(hit["results"], expected["results"]);
    let subset = check(r#"return qb.read("a"):select("name","qty")"#);
    assert_eq!(subset["sources"][0]["cache"]["hit_columns"], 2);
    assert_eq!(
        subset["results"]["result"]["preview"][1],
        json!({"name":"乙","qty":null})
    );
    let retyped = check(r#"return qb.read("a",{types={qty="text"}}):select("name","qty")"#);
    assert_eq!(retyped["sources"][0]["cache"]["hit_columns"], 1);
    assert_eq!(retyped["sources"][0]["cache"]["written_columns"], 1);
    assert_eq!(retyped["results"]["result"]["preview"][0]["qty"], "2");

    // Corrupt the checksum itself. That column must be rebuilt from source.
    for file in fs::read_dir(&dir).unwrap() {
        let path = file.unwrap().path();
        let mut bytes = fs::read(&path).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(path, bytes).unwrap();
    }
    let repair = check(query);
    assert_eq!(repair["sources"][0]["cache"]["written_columns"], 5);
    assert_eq!(repair["results"], expected["results"]);
    assert_eq!(check(query)["sources"][0]["cache"]["hit_columns"], 5);

    let source = d.path().join("a.csv");
    let original_time = source.metadata().unwrap().modified().unwrap();
    fs::write(&source, original.replace("1.23", "9.31")).unwrap();
    File::options()
        .write(true)
        .open(&source)
        .unwrap()
        .set_modified(original_time)
        .unwrap();
    let changed = check(query);
    assert_eq!(changed["sources"][0]["cache"]["hit_columns"], 0);
    assert_eq!(changed["results"]["result"]["preview"][0]["v"], "9.31");
    assert_eq!(
        changed["sources"][0]["column_bytes"],
        expected["sources"][0]["column_bytes"]
    );
}

#[test]
fn xlsx_partial_cache_preserves_formula_and_sparse_metadata() {
    let d = tempdir().unwrap();
    workbook(d.path(), true);
    let query = |s: &str| {
        success(invoke(
            d.path(),
            &["run", "-", "--input", "a=核对.xlsx", "--cache-dir", "local"],
            s,
        ))
    };
    let subset = query(r#"return qb.read("a",{sheet=1,header=2}):select("金额")"#);
    let full = r#"return qb.read("a",{sheet=1,header=2}):select("编号","金额")"#;
    let partial = query(full);
    let hit = query(full);
    assert_eq!(partial["sources"][0]["cache"]["hit_columns"], 1);
    assert_eq!(partial["sources"][0]["cache"]["written_columns"], 1);
    assert_eq!(hit["sources"][0]["cache"]["hit_columns"], 2);
    assert_eq!(hit["results"], partial["results"]);
    for r in [&subset, &partial, &hit] {
        assert_eq!(r["sources"][0]["missing_formula_values"], 1);
        assert_eq!(r["sources"][0]["cached_formulas"], 2);
        assert_eq!(r["results"]["result"]["rows"], 4);
        assert_eq!(r["results"]["result"]["preview"][0]["金额"], 4);
    }
}

#[test]
fn count_only_does_not_materialize_columns_and_handles_csv_beyond_excel_limit() {
    let d = tempdir().unwrap();
    let n = 1_048_590;
    let mut f = BufWriter::new(File::create(d.path().join("a.csv")).unwrap());
    f.write_all(b"v,k\n").unwrap();
    for _ in 0..n {
        f.write_all(b"1,x\n").unwrap();
    }
    drop(f);
    let r = success(run(
        d.path(),
        r#"return qb.read("a"):agg({n=count()})"#,
        &[],
    ));
    assert_eq!(r["sources"][0]["column_bytes"], 0);
    assert_eq!(r["results"]["result"]["preview"][0]["n"], n);
    workbook(d.path(), true);
    let r = success(invoke(
        d.path(),
        &["run", "-", "--input", "a=核对.xlsx"],
        r#"local t=qb.read("a",{header=2}); return {all=t:agg({n=count()}),limited=t:limit(2):agg({n=count()})}"#,
    ));
    assert_eq!(r["sources"][0]["columns"], 0);
    assert_eq!(r["results"]["all"]["preview"][0]["n"], 4);
    assert_eq!(r["results"]["limited"]["preview"][0]["n"], 2);
}

#[test]
fn encoded_labels_cache_and_late_new_values_are_lossless() {
    let d = tempdir().unwrap();
    let mut f = BufWriter::new(File::create(d.path().join("a.csv")).unwrap());
    writeln!(f, "i,state,late").unwrap();
    for i in 0..12000 {
        let state = match i % 3 {
            0 => "成功",
            1 => "失败",
            _ => "",
        };
        let late = if i < 9000 {
            "原始文本".into()
        } else {
            format!("序号{i}")
        };
        writeln!(f, "{i},{state},{late}").unwrap();
    }
    drop(f);
    let script = r#"
      local t=qb.read("a")
      return {
        grouped=t:group_by("state"):agg({n=count()}),
        has=t:filter(col("state"):contains("成")):agg({n=count()}),
        blank=t:filter(col("state"):is_null()):agg({n=count()}),
        last=t:sort("i","desc"):limit(1):select("late")
      }"#;
    let first = success(run(d.path(), script, &["--cache-dir", "local"]));
    let hit = success(run(d.path(), script, &["--cache-dir", "local"]));
    assert_eq!(first["results"], hit["results"]);
    assert_eq!(hit["sources"][0]["cache"]["hit_columns"], 3);
    assert_eq!(
        hit["results"]["grouped"]["preview"],
        json!([
           {"state":"成功","n":4000},{"state":"失败","n":4000},{"state":null,"n":4000}
        ])
    );
    assert_eq!(hit["results"]["has"]["preview"][0]["n"], 4000);
    assert_eq!(hit["results"]["blank"]["preview"][0]["n"], 4000);
    assert_eq!(hit["results"]["last"]["preview"][0]["late"], "序号11999");
    let labels = success(run(
        d.path(),
        r#"return qb.read("a"):select("state")"#,
        &["--cache-dir", "local"],
    ));
    assert!(labels["sources"][0]["column_bytes"].as_u64().unwrap() < 12100);
}

#[test]
fn partitioning_handles_composite_text_keys_negative_numbers_and_nulls() {
    let d = tempdir().unwrap();
    let mut f = BufWriter::new(File::create(d.path().join("a.csv")).unwrap());
    writeln!(f, "id,seq,region").unwrap();
    for i in 0..80000 {
        let seq = if i % 500 == 0 {
            String::new()
        } else {
            (i % 500 - 250).to_string()
        };
        writeln!(f, "{i},{seq},区{}", i % 7).unwrap();
    }
    drop(f);
    let script = r#"
        local t=qb.read("a"):sort("id","desc")
        return {
            first=t:distinct("seq","region"):limit(10):select("id"),
            g=t:group_by("seq","region"):agg({n=count(),v=sum("id")}):limit(10),
            nulls=t:group_by("seq"):agg({n=count()}):filter(col("seq"):is_null()),
            negative=t:group_by("seq"):agg({n=count()}):sort("seq"):limit(3)
        }
    "#;
    let check =
        |threads: &str| success(run(d.path(), script, &["--threads", threads]))["results"].clone();
    let r = check("1");
    assert_eq!(r, check("6"));
    for i in 0..10 {
        assert_eq!(r["first"]["preview"][i]["id"], 79999 - i);
        let top = 79999 - i;
        let expected: usize = (0..=top).rev().step_by(3500).sum();
        assert_eq!(r["g"]["preview"][i]["v"], expected);
    }
    assert_eq!(r["negative"]["preview"][0]["seq"], -249);
    assert_eq!(r["nulls"]["preview"], json!([{"seq":null,"n":160}]));
}

#[test]
fn singleton_and_repeated_groups_agree_on_nulls_and_order() {
    let d = tempdir().unwrap();
    let mut f = BufWriter::new(File::create(d.path().join("a.csv")).unwrap());
    writeln!(f, "id,amount,category").unwrap();
    for i in 0..70_000 {
        let amount = if i == 0 || i == 69999 { "" } else { "1.25" };
        writeln!(f, "{i},{amount},类别{}", i % 5).unwrap();
    }
    writeln!(f, "1,2.35,类别1").unwrap();
    drop(f);
    let script = r#"
       local t=qb.read("a",{types={amount="decimal:2"}})
       local m={n=count(),v=count("amount"),s=sum("amount"),a=avg("amount"),hi=max("category")}
       return {
         mixed=t:group_by("id"):agg(m):limit(3),
         reverse=t:limit(70000):sort("id","desc"):group_by("id"):agg(m):limit(2),
         forward=t:limit(70000):group_by("id"):agg(m):limit(3),
         ordered=t:limit(70000):distinct("id"):limit(2):select("id")
       }"#;
    let result = success(run(d.path(), script, &["--threads", "4"]));
    let r = &result["results"];
    assert_eq!(
        r["mixed"]["preview"][0],
        json!({"id":0,"n":1,"v":0,"s":null,"a":null,"hi":"类别0"})
    );
    assert_eq!(
        r["mixed"]["preview"][1],
        json!({"id":1,"n":2,"v":2,"s":"3.60","a":1.8,"hi":"类别1"})
    );
    assert_eq!(r["mixed"]["preview"][2], r["forward"]["preview"][2]);
    assert_eq!(
        r["reverse"]["preview"][0],
        json!({"id":69999,"n":1,"v":0,"s":null,"a":null,"hi":"类别4"})
    );
    assert_eq!(r["reverse"]["preview"][1]["s"], "1.25");
    assert_eq!(r["ordered"]["preview"], json!([{"id":0},{"id":1}]));
}
