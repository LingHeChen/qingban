//! Optional batch client. Never included in the desktop bundle.
extern crate qingban_engine as qingban;
use anyhow::{Context, Result, bail, ensure};
use engine::{Engine, Reports};
use qingban::analysis::{engine, output, script, source};
use script::Plan;
use serde_json::{Value, json};
use source::{SheetRef, Source, millis};
use std::{
    collections::BTreeMap,
    env,
    fs::File,
    io::{self, Read, Write},
    path::PathBuf,
    process::ExitCode,
    time::Instant,
};

const USAGE: &str = r#"轻办数据分析 · qingban-data

  qingban-data inspect <文件.csv|文件.xls|文件.xlsx> [--sheet 表名或序号] [--header 行号]
      [--encoding utf8|gbk] [--delimiter ','|';'|'|'|tab] [--preview 行数]
  qingban-data run <脚本.luau|-> --input 别名=文件 [--input 别名=文件 ...]
      [--output 新文件.csv] [--report 报表名] [--preview 行数] [--threads 线程数] [--repeat 次数]
      [--cache-dir 本地缓存目录]

inspect 抽样推断类型。工作表序号和表头行从 1 开始。
run 读取 UTF-8 脚本，- 表示标准输入。脚本示例
  return qb.read("orders"):group_by("状态"):agg({n=count()})

标准输出为 JSON，默认最多预览 10 行，--preview 0 仅返回元数据。
--output 另存完整结果，不覆盖已有文件。多份报表导出时用 --report 指定一份。
--threads 指定 1 至 64 个计算线程。--repeat 重用同一输入测量 1 至 100 次计算。
--cache-dir 允许将选中的列保存在指定目录供后续脚本复用。缓存包含未加密的数据，默认关闭。
"#;

struct Job {
    plans: Reports,
    files: BTreeMap<String, PathBuf>,
    preview: usize,
    inspect: bool,
    threads: usize,
    repeat: usize,
    cache_dir: Option<PathBuf>,
    export: Option<(String, PathBuf)>,
}
fn read_script(path: &str) -> Result<String> {
    let file: Box<dyn Read> = if path == "-" {
        Box::new(io::stdin())
    } else {
        Box::new(File::open(path).context("无法打开 Luau 脚本")?)
    };
    let mut text = String::new();
    file.take(1024 * 1024 + 1)
        .read_to_string(&mut text)
        .context("请使用 UTF-8 编码的 Luau 脚本")?;
    Ok(text)
}
fn parse(cmd: &str, mut args: impl Iterator<Item = String>) -> Result<Job> {
    let inspect = match cmd {
        "inspect" => true,
        "run" => false,
        _ => bail!("命令应为 inspect 或 run，可用 --help 查看用法"),
    };
    let path = args.next().context("请提供文件名或脚本")?;
    let mut files = BTreeMap::new();
    let mut opts = Source::new("data".into());
    let mut report = None;
    let mut output = None;
    let mut cache_dir = None;
    let mut threads = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(16);
    let mut preview = 10usize;
    let mut repeat = 1usize;
    while let Some(arg) = args.next() {
        let v = args
            .next()
            .with_context(|| format!("选项 {arg} 缺少参数"))?;
        let number = || {
            v.parse::<usize>()
                .with_context(|| format!("{arg} 需要整数"))
        };
        match arg.as_str() {
            "--preview" => {
                preview = number()?;
                ensure!(preview <= 100, "预览行数应为 0 至 100");
            }
            "--threads" => {
                threads = number()?;
                ensure!((1..=64).contains(&threads), "线程数应为 1 至 64");
            }
            "--repeat" if !inspect => {
                repeat = number()?;
                ensure!((1..=100).contains(&repeat), "重复次数应为 1 至 100");
            }
            "--input" if !inspect => {
                let (alias, file) = v.split_once('=').context("--input 格式为 别名=文件路径")?;
                ensure!(
                    !alias.trim().is_empty() && !file.is_empty(),
                    "请提供别名和路径"
                );
                ensure!(
                    files
                        .insert(alias.to_owned(), PathBuf::from(file))
                        .is_none(),
                    "输入别名「{alias}」重复"
                );
            }
            "--cache-dir" if !inspect => {
                ensure!(cache_dir.is_none() && !v.is_empty(), "请指定一个缓存目录");
                cache_dir = Some(PathBuf::from(v));
            }
            "--output" if !inspect => {
                ensure!(output.is_none(), "每次仅能导出一份结果");
                let p = PathBuf::from(v);
                ensure!(
                    p.extension().is_some_and(|s| s.eq_ignore_ascii_case("csv")),
                    "输出文件应以 .csv 结尾"
                );
                ensure!(!p.try_exists()?, "输出文件已存在，请另选路径");
                output = Some(p);
            }
            "--report" if !inspect => report = Some(v),
            "--sheet" if inspect => {
                opts.sheet = Some(
                    v.parse::<usize>()
                        .map(SheetRef::Number)
                        .unwrap_or(SheetRef::Name(v)),
                )
            }
            "--header" if inspect => {
                opts.header = number()?;
                ensure!(opts.header > 0, "表头行号从 1 开始");
            }
            "--encoding" if inspect => {
                opts.gbk = match v.to_ascii_lowercase().as_str() {
                    "gbk" => true,
                    "utf-8" | "utf8" => false,
                    _ => bail!("编码支持 utf8 或 gbk"),
                }
            }
            "--delimiter" if inspect => {
                opts.delimiter = match v.as_str() {
                    "tab" | "\t" => b'\t',
                    "," | ";" | "|" => v.as_bytes()[0],
                    _ => bail!("分隔符应为逗号、分号、竖线或 tab"),
                }
            }
            _ => bail!("{cmd} 不支持选项 {arg}"),
        }
    }
    let plans = if inspect {
        files.insert(opts.input.clone(), PathBuf::from(path));
        BTreeMap::from([(
            "result".into(),
            Plan {
                source: opts,
                steps: vec![],
            },
        )])
    } else {
        ensure!(!files.is_empty(), "至少需要一个 --input 别名=文件路径");
        script::compile(&read_script(&path)?)?
    };
    ensure!(
        report.is_none() || output.is_some(),
        "--report 与 --output 一起使用"
    );
    let export = if let Some(path) = output {
        let name = match report {
            Some(name) => name,
            None if plans.len() == 1 => plans.keys().next().unwrap().clone(),
            None => bail!("脚本返回多份报表，请用 --report 指定要导出的名称"),
        };
        ensure!(plans.contains_key(&name), "没有名为「{name}」的报表");
        Some((name, path))
    } else {
        None
    };
    Ok(Job {
        plans,
        files,
        preview,
        inspect,
        threads,
        repeat,
        cache_dir,
        export,
    })
}

fn execute(job: &Job) -> Result<Value> {
    let engine = Engine::load(
        &job.plans,
        &job.files,
        job.inspect.then_some(job.preview.max(1)),
        job.cache_dir.as_deref(),
    )?;
    let mut times = Vec::new();
    let mut results = BTreeMap::new();
    let mut export = None;
    let mut bytes_left = 2 * 1024 * 1024;
    for iteration in 0..job.repeat {
        let mut compute = 0.;
        for (name, plan) in &job.plans {
            let start = Instant::now();
            let table = engine
                .execute(plan)
                .with_context(|| format!("报表「{name}」"))?;
            compute += millis(start);
            if iteration + 1 == job.repeat {
                results.insert(name, output::preview(&table, job.preview, &mut bytes_left));
                if let Some((report, _)) = &job.export
                    && report == name
                {
                    export = Some(table);
                }
            }
        }
        times.push(compute);
    }
    let saved = if let (Some(table), Some((name, path))) = (export, &job.export) {
        let start = Instant::now();
        output::export(&table, path)?;
        Some(json!({"report":name,"path":path,"rows":table.len(),"export_ms":millis(start)}))
    } else {
        None
    };
    Ok(
        json!({"threads":job.threads,"sources":engine.stats,"sample_only":job.inspect,
        "results":results,"compute_ms":times,"output":saved}),
    )
}

fn run() -> Result<()> {
    let mut args = env::args_os()
        .skip(1)
        .map(|s| {
            s.into_string()
                .map_err(|_| anyhow::anyhow!("参数必须为 UTF-8"))
        })
        .collect::<Result<Vec<_>>>()?
        .into_iter();
    let cmd = args.next().unwrap_or_default();
    if matches!(cmd.as_str(), "" | "--help" | "-h" | "help")
        || args
            .as_slice()
            .first()
            .is_some_and(|s| s == "--help" || s == "-h")
    {
        writeln!(io::stdout(), "{USAGE}")?;
        return Ok(());
    }
    let job = parse(&cmd, args)?;
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(job.threads)
        .build()?;
    let result = pool.install(|| execute(&job))?;
    writeln!(io::stdout().lock(), "{result}")?;
    Ok(())
}
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            let _ = writeln!(
                io::stderr().lock(),
                "{}",
                json!({"error":format!("{err:#}")})
            );
            ExitCode::FAILURE
        }
    }
}
