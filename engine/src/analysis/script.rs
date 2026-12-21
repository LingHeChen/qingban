//! Luau compiles a bounded, declarative plan. Rust reads data only after
//! the Luau state has been dropped. Only the host resolves a source alias.
use super::{
    group::{Measure, Op},
    source::{SheetRef, Source},
    table::{Argument, Predicate},
};
use anyhow::{Context, Result, bail, ensure};
use mlua::{Lua, StdLib, Table, Value, VmState, chunk::ChunkMode};
use std::{cell::Cell, collections::BTreeMap};

#[derive(Debug)]
pub struct Plan {
    pub source: Source,
    pub steps: Vec<Step>,
}
#[derive(Debug)]
pub enum Step {
    Filter(Vec<Predicate>),
    Select(Vec<String>),
    Distinct(Vec<String>),
    Aggregate(Vec<String>, Vec<Measure>),
    Sort(String, bool, Option<usize>),
    Limit(usize),
    Union(Box<Plan>),
    Join(Box<Plan>, Vec<String>, String),
    Calculate(String, String, String, String),
}

fn list(t: Table) -> Result<Vec<String>> {
    let n = t.raw_len();
    ensure!(
        n <= 16_384 && t.clone().pairs::<Value, Value>().count() == n,
        "列名需要连续数组"
    );
    (1..=n).map(|i| Ok(t.raw_get::<String>(i)?)).collect()
}
fn options(t: &Table) -> Result<Source> {
    let alias: String = t.raw_get("input")?;
    let mut src = Source::new(alias);
    let opts: Table = t.raw_get("options")?;
    for pair in opts.pairs::<String, Value>() {
        let (name, v) = pair?;
        match (name.as_str(), v) {
            ("sheet", Value::Integer(n)) if n > 0 => src.sheet = Some(SheetRef::Number(n as usize)),
            ("sheet", Value::String(s)) => {
                src.sheet = Some(SheetRef::Name(s.to_str()?.to_string()))
            }
            ("header", Value::Integer(n)) if n > 0 => {
                src.header = n as usize;
                src.explicit_header = true;
            }
            ("columns", Value::Table(a)) => {
                src.columns = list(a)?;
                ensure!(!src.columns.is_empty(), "columns 至少要选一列");
            }
            ("types", Value::Table(a)) => {
                src.types = a.pairs::<String, String>().collect::<mlua::Result<_>>()?
            }
            ("delimiter", Value::String(s)) if s.as_bytes().len() == 1 => {
                src.delimiter = s.as_bytes()[0]
            }
            ("encoding", Value::String(s)) => match s.to_str()?.to_ascii_lowercase().as_str() {
                "gbk" => src.gbk = true,
                "utf8" | "utf-8" => src.gbk = false,
                _ => bail!("编码支持 utf8 或 gbk"),
            },
            _ => bail!("未知或无效的读取选项「{name}」"),
        }
    }
    Ok(src)
}
fn predicate(t: Table) -> Result<Predicate> {
    // A Luau numeric literal is a double. Beyond this boundary the digits
    // may already be rounded, even when mlua can convert the result to i64.
    const MAX_SAFE: u64 = (1 << 53) - 1;
    let col = t.raw_get("column")?;
    let op = t.raw_get("test")?;
    let arg = match t.raw_get::<Value>("arg")? {
        Value::String(s) => Argument::Constant(s.to_str()?.to_string()),
        Value::Integer(n) if n.unsigned_abs() <= MAX_SAFE => Argument::Constant(n.to_string()),
        Value::Number(f) if f.abs() <= MAX_SAFE as f64 => Argument::Constant(f.to_string()),
        Value::Integer(_) | Value::Number(_) => {
            bail!("数值不是有限数或已超出 Luau 精确整数范围，请给长编号加引号")
        }
        Value::Table(c) => Argument::Column(c.raw_get("column")?),
        Value::Nil => Argument::None,
        _ => bail!("筛选条件需要数字、字符串或 col(列名)"),
    };
    Ok(Predicate { col, op, arg })
}

fn measures(t: Table) -> Result<Vec<Measure>> {
    let fields: BTreeMap<String, Table> = t.pairs().collect::<mlua::Result<_>>()?;
    ensure!(
        (1..=128).contains(&fields.len()),
        "agg 需要 1 至 128 个命名指标"
    );
    fields
        .into_iter()
        .map(|(name, b)| {
            let op = match b.raw_get::<String>("fn")?.as_str() {
                "count" => Op::Count,
                "sum" => Op::Sum,
                "avg" => Op::Avg,
                "min" => Op::Min,
                "max" => Op::Max,
                _ => bail!("指标「{name}」使用了未知聚合函数"),
            };
            Ok(Measure {
                name,
                op,
                col: b.raw_get("column")?,
            })
        })
        .collect()
}
fn parse(mut t: Table, budget: &mut usize, depth: usize) -> Result<Plan> {
    ensure!(depth <= 24, "查询嵌套太深");
    let mut rev = Vec::new();
    let source = loop {
        *budget = budget.checked_sub(1).context("查询超过 256 步或存在循环")?;
        let op = t
            .raw_get::<String>("op")
            .context("脚本末尾需 return 查询，例如 return qb.read('data')")?;
        let names = || -> Result<_> { list(t.raw_get("names")?) };
        let step = match op.as_str() {
            "read" => break options(&t)?,
            "filter" => Step::Filter(vec![predicate(t.raw_get("condition")?)?]),
            "select" => Step::Select(names()?),
            "distinct" => Step::Distinct(names()?),
            "agg" => Step::Aggregate(names()?, measures(t.raw_get("measures")?)?),
            "limit" => {
                let Value::Integer(n) = t.raw_get("n")? else {
                    bail!("limit 需要非负整数")
                };
                Step::Limit(usize::try_from(n).context("limit 不能为负数")?)
            }
            "sort" => {
                let desc = match t.raw_get::<String>("direction")?.as_str() {
                    "asc" => false,
                    "desc" => true,
                    _ => bail!("排序方向为 asc 或 desc"),
                };
                Step::Sort(t.raw_get("name")?, desc, None)
            }
            "join" | "union" => {
                let rhs = Box::new(parse(t.raw_get("rhs")?, budget, depth + 1)?);
                if op == "union" {
                    Step::Union(rhs)
                } else {
                    Step::Join(rhs, names()?, t.raw_get("how")?)
                }
            }
            "calc" => Step::Calculate(
                t.raw_get("name")?,
                t.raw_get("left")?,
                t.raw_get("operator")?,
                t.raw_get("right")?,
            ),
            _ => bail!("不支持的查询操作「{op}」"),
        };
        rev.push(step);
        t = t.raw_get("prev")?;
    };
    let mut steps = Vec::new();
    for step in rev.into_iter().rev() {
        match (steps.last_mut(), step) {
            (Some(Step::Filter(conds)), Step::Filter(mut next)) => conds.append(&mut next),
            (Some(Step::Sort(_, _, limit)), Step::Limit(n)) => {
                *limit = Some(limit.unwrap_or(n).min(n))
            }
            (_, step) => steps.push(step),
        }
    }
    Ok(Plan { source, steps })
}

pub fn compile(script: &str) -> Result<BTreeMap<String, Plan>> {
    ensure!(script.len() <= 1024 * 1024, "脚本超过 1 MiB");
    let lua = Lua::new_with(
        StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8,
        Default::default(),
    )?;
    lua.set_memory_limit(16 * 1024 * 1024)?;
    // Luau checks interrupts at calls and loop backedges, not every N instructions.
    // The plan VM is short-lived and does not expose pcall or the host loader.
    let remaining = Cell::new(150_000_u32);
    lua.set_interrupt(move |_| {
        let Some(left) = remaining.get().checked_sub(1) else {
            return Err(mlua::Error::runtime(
                "脚本超过指令预算，请用批量算子代替逐行循环",
            ));
        };
        remaining.set(left);
        Ok(VmState::Continue)
    });
    let env = lua
        .load(include_bytes!(concat!(env!("OUT_DIR"), "/src/analysis/api.luauc")).as_slice())
        .set_mode(ChunkMode::Binary)
        .set_name("qingban-api")
        .eval::<Table>()?;
    let globals = lua.globals();
    for name in [
        "assert", "error", "ipairs", "pairs", "select", "tonumber", "tostring", "type", "math",
        "table", "string", "utf8",
    ] {
        env.set(name, globals.get::<Value>(name)?)?;
    }
    // Luau resolves imports against the thread globals at load time. Restrict
    // them too, then freeze the API (including qb) and the standard libraries.
    lua.set_globals(env.clone())?;
    lua.sandbox(true)?;
    // A Luau FASTCALL can invoke a builtin such as rawset without looking
    // up its name in a safeenv. Never assume a complete stdlib for input.
    env.set_safeenv(false);
    let script = script.trim_start_matches('\u{feff}');
    let source = lua
        .load(script)
        .set_name("analysis.luau")
        .set_mode(ChunkMode::Text)
        .set_environment(env);
    // eval first tries to compile "return <input>". Avoid compiling twice
    // for statements, while keeping the original expression shorthand.
    let root = match script.split_whitespace().next() {
        Some("return" | "local" | "for" | "while" | "repeat" | "do") => source.call::<Table>(()),
        _ => source.eval::<Table>(),
    }
    .context("Luau 需要返回一个查询计划，请在末尾写 return 查询")?;
    let mut budget = 256;
    if let Value::String(_) = root.raw_get::<Value>("op")? {
        return Ok(BTreeMap::from([(
            "result".into(),
            parse(root, &mut budget, 0)?,
        )]));
    }
    let mut reports = BTreeMap::new();
    for pair in root.pairs::<String, Table>() {
        let (name, t) = pair?;
        ensure!(
            !name.trim().is_empty() && reports.len() < 16,
            "需要 1 至 16 份命名报表"
        );
        let plan = parse(t, &mut budget, 0).with_context(|| format!("报表「{name}」"))?;
        reports.insert(name, plan);
    }
    ensure!(!reports.is_empty(), "脚本未返回查询");
    Ok(reports)
}
