//! A job owns an immutable snapshot. Selection-only jobs keep just the
//! authorized sheet; all indexing is through the approved view coordinates.
use super::*;
use access::Grant;
use qingban::{
    analysis::{
        engine::{Engine, Reports},
        output,
        script::{self, Plan},
        source::{self, Source, Window},
    },
    office::sheet::Sheet,
};
use std::{collections::BTreeMap, sync::OnceLock};

pub(super) struct Job {
    call: Call,
    workbook: String,
    source_name: String,
    scope: Scope,
    full: bool,
    areas: Vec<Area>,
    aligned: OnceLock<Vec<usize>>,
    active: Area,
    map: Option<Arc<Vec<usize>>>,
    sheets: Vec<Sheet>,
    index: usize,
    revoked: Arc<AtomicBool>,
    columns: ColumnCache,
    cancelled: Arc<AtomicBool>,
    session: Arc<transport::Session>,
    busy: Arc<AtomicBool>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.busy.store(false, Relaxed);
    }
}
impl Job {
    pub fn new(
        grant: &Grant,
        book: &Book,
        req: &transport::Request,
        busy: Arc<AtomicBool>,
    ) -> Result<Self> {
        // With full control the workbook may contain other highlighted areas.
        // Let a single analysis opt into a smaller set without changing the grant.
        let subset = match &req.call {
            Call::RunAnalysis { selections, .. } if !selections.is_empty() => {
                Some(choose_areas(&grant.areas, selections)?)
            }
            _ => None,
        };
        let scope = if subset.is_some() {
            Scope::Selection
        } else {
            grant.scope
        };
        ensure!(
            !busy.swap(true, Relaxed),
            "轻办正在分析其他数据，请稍后重试"
        );
        let i = grant.target.index;
        let (sheets, index) = if matches!(req.call, Call::CreateChart(_)) {
            // Chart creation consumes a compact analysis result, never raw cells.
            (Vec::new(), 0)
        } else if scope == Scope::Workbook {
            (book.sheets.clone(), i)
        } else {
            (vec![book.sheets[i].clone()], 0)
        };
        Ok(Self {
            call: req.call.clone(),
            workbook: grant.target.id.clone(),
            source_name: grant.target.name.clone(),
            scope,
            full: grant.full && subset.is_none(),
            areas: subset.unwrap_or_else(|| grant.areas.clone()),
            aligned: OnceLock::new(),
            map: grant.target.rows.clone(),
            active: grant.target.active,
            sheets,
            index,
            revoked: grant.revoked.clone(),
            columns: grant.columns.clone(),
            cancelled: req.cancelled.clone(),
            session: req.session.clone(),
            busy,
        })
    }
    fn check(&self) -> Result<()> {
        ensure!(
            self.session.live.load(Relaxed)
                && !self.revoked.load(Relaxed)
                && !self.cancelled.load(Relaxed),
            "授权已撤销或请求已取消"
        );
        Ok(())
    }
    fn rows(&self) -> Option<&[usize]> {
        self.map.as_deref().map(Vec::as_slice)
    }
    fn area(&self, name: Option<&str>) -> Result<Area> {
        ensure!(
            self.scope == Scope::Selection || self.full,
            "读取颜色选区需要 selection 授权"
        );
        if let Some(s) = name {
            self.areas
                .iter()
                .find(|&&a| matches_area(a, s))
                .copied()
                .context("该选区不在授权范围内，请按授权返回的编号或颜色读取")
        } else {
            ensure!(self.areas.len() == 1, "请指定一个已授权的选区编号或颜色");
            Ok(self.areas[0])
        }
    }
    fn cells(&self, name: Option<&str>, offset: usize, limit: usize) -> Result<Value> {
        let area = self.area(name)?;
        let sheet = &self.sheets[self.index];
        let count = area.hi.0 + 1 - area.lo.0;
        ensure!(offset <= count, "offset 超出选区");
        let end = (offset + limit).min(count);
        let width = area.hi.1 + 1 - area.lo.1;
        ensure!(
            width <= 256,
            "单次读取最多 256 列，请缩小选区或使用 run_analysis 指定列"
        );
        let mut rows = vec![];
        let mut budget = 96 * 1024usize;
        let mut formulas = 0;
        let mut missing = 0;
        for i in offset..end {
            self.check()?;
            let v = area.lo.0 + i;
            let r = self.rows().map_or(v, |map| map[v]);
            if !sheet.ready(r) {
                sheet.prepare(r..r + 1, &self.revoked)?;
            }
            let mut values = Vec::with_capacity(width);
            for c in area.lo.1..=area.hi.1 {
                let (cell, formula) = source::cell_value(sheet, (r, c));
                budget = budget
                    .checked_sub(cell.len() + 4)
                    .context("结果过长，请减少 limit 或选区列数")?;
                formulas += usize::from(formula);
                missing += usize::from(formula && cell.is_empty());
                values.push(cell.into_owned());
            }
            rows.push(json!({"row":r+1,"values":values}));
        }
        Ok(
            json!({"sheet":sheet.name,"selection":selection_json(area,self.active,self.rows()),"rows":rows,
            "offset":offset,"next_offset":(end<count).then_some(end),"formula_cells":formulas,"missing_formula_values":missing}),
        )
    }
    fn bind<'a>(&'a self, spec: &Source) -> Result<(&'a Sheet, Option<Window<'a>>)> {
        if self.scope == Scope::Selection || (self.full && spec.input != "data") {
            if spec.input == "selection" {
                let first = self.areas.first().context("没有已授权选区")?;
                ensure!(
                    self.areas
                        .iter()
                        .all(|a| a.lo.0 == first.lo.0 && a.hi.0 == first.hi.0),
                    "合并选区必须有相同的起止行，请按颜色分别读取"
                );
                let columns = self.aligned.get_or_init(|| {
                    let mut cols = self
                        .areas
                        .iter()
                        .flat_map(|a| a.lo.1..=a.hi.1)
                        .collect::<Vec<_>>();
                    cols.sort_unstable();
                    cols.dedup();
                    cols
                });
                return Ok((
                    &self.sheets[self.index],
                    Some(Window {
                        lo: (first.lo.0, columns[0]),
                        hi: (first.hi.0, *columns.last().unwrap()),
                        visible: self.rows(),
                        columns: Some(columns),
                    }),
                ));
            }
            let area = self.area(Some(&spec.input))?;
            ensure!(spec.sheet.is_none(), "选区授权不允许切换到其他工作表");
            return Ok((
                &self.sheets[self.index],
                Some(Window {
                    lo: area.lo,
                    hi: area.hi,
                    visible: self.rows(),
                    columns: None,
                }),
            ));
        }
        ensure!(
            spec.input == "data",
            "工作簿授权请用 qb.read('data')，不接受文件路径"
        );
        let sh = match &spec.sheet {
            Some(source::SheetRef::Name(name)) => self.sheets.iter().find(|s| s.name == *name),
            Some(source::SheetRef::Number(n)) => n.checked_sub(1).and_then(|i| self.sheets.get(i)),
            None => self.sheets.get(self.index),
        }
        .context("找不到工作表，序号从 1 开始")?;
        Ok((sh, None))
    }
    fn execute(&self, plans: Reports, inspect: bool, preview: usize) -> Result<Value> {
        let start = Instant::now();
        let mut budget = 512 * 1024 * 1024usize;
        // An inspection is a bounded sample. Only complete column imports
        // may be reused, and a failed analysis must not populate the cache.
        let mut cache = (!inspect).then(|| self.columns.query(&self.revoked, &self.sheets));
        let engine = Engine::bind(&plans, |specs| {
            self.check()?;
            let inputs = specs
                .iter()
                .map(|spec| {
                    let (sheet, window) = self.bind(spec)?;
                    Ok(source::ViewInput {
                        sheet,
                        window,
                        source: spec,
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            match &mut cache {
                Some(q) => q.read_views(&inputs, &mut budget),
                None => source::read_views(&inputs, Some(1024), &self.revoked, &mut budget),
            }
        })?;
        let mut reports = BTreeMap::new();
        let mut preview_bytes = 96 * 1024;
        let mut chart_bytes = charts::RESULT_BUDGET;
        let mut collected = Vec::new();
        for (name, p) in plans {
            self.check()?;
            let table = engine.execute(&p)?;
            ensure!(
                table.columns.len() <= 1024,
                "结果超过 1024 列，请 select 需要的列"
            );
            let mut report = output::preview(&table, preview, &mut preview_bytes);
            if !inspect {
                if let Some(data) = output::chart_source(&table, chart_bytes) {
                    chart_bytes -= data.bytes;
                    collected.push((name.clone(), data));
                } else {
                    report["chart_hint"] =
                        json!("空结果或超过制图缓存上限，请先汇总或 select、limit 后重新分析");
                }
            }
            reports.insert(name, report);
        }
        let mut out = json!({"reports":reports,"sources":engine.stats,"sample_only":inspect,
            "threads":rayon::current_num_threads(),"elapsed_ms":source::millis(start)});
        if let Some(cache) = cache {
            self.check()?;
            out["cache"] = serde_json::to_value(cache.commit()?)?;
        }
        if self.scope == Scope::Workbook && inspect {
            out["sheets"] = json!(self.sheets.iter().map(|s| &s.name).collect::<Vec<_>>());
        }
        if !collected.is_empty() && serde_json::to_vec(&out)?.len() <= MAX_RESULT {
            self.check()?;
            let ids = self
                .session
                .charts
                .lock()
                .unwrap()
                .save_results(&self.revoked, collected)?;
            for (name, id) in ids {
                out["reports"][&name]["result_id"] = json!(id);
            }
        }
        Ok(out)
    }
    fn calculate(&self) -> Result<Value> {
        self.check()?;
        match &self.call {
            Call::CreateChart(spec) => {
                let data = self
                    .session
                    .charts
                    .lock()
                    .unwrap()
                    .result(&self.revoked, &spec.result_id)?;
                let chart = charts::Data::new(spec, &data, &self.source_name)?;
                let id = format!(
                    "{}/{}",
                    self.workbook.split_once('/').context("工作簿标识无效")?.0,
                    token()?
                );
                let reply = chart.describe(&id)?;
                self.check()?;
                self.session
                    .charts
                    .lock()
                    .unwrap()
                    .save_chart(&self.revoked, id, chart)?;
                Ok(reply)
            }
            Call::ReadSelection {
                selection,
                offset,
                limit,
                ..
            } => self.cells(selection.as_deref(), *offset, limit.unwrap_or(20)),
            Call::InspectWorkbook {
                source,
                sheet,
                header,
                preview,
                ..
            } => {
                let input = match (source, self.scope) {
                    (Some(s), _) => s.clone(),
                    (_, Scope::Workbook) => "data".to_owned(),
                    (_, Scope::Selection) => format!("s{}", self.area(None)?.number()),
                };
                let mut source = Source::new(input);
                source.sheet = sheet.as_ref().map(|s| match s {
                    SheetRef::Name(s) => source::SheetRef::Name(s.clone()),
                    SheetRef::Number(n) => source::SheetRef::Number(*n),
                });
                if let Some(h) = header {
                    source.header = *h;
                    source.explicit_header = true;
                }
                let plans = Reports::from([(
                    "result".to_owned(),
                    Plan {
                        source,
                        steps: vec![],
                    },
                )]);
                self.execute(plans, true, preview.unwrap_or(0))
            }
            Call::RunAnalysis {
                script, preview, ..
            } => self.execute(script::compile(script)?, false, preview.unwrap_or(10)),
            _ => bail!("该方法不执行分析"),
        }
    }
    pub fn run(&self) -> Result<Value> {
        static POOL: OnceLock<std::result::Result<rayon::ThreadPool, String>> = OnceLock::new();
        let pool = POOL
            .get_or_init(|| {
                let cores = std::thread::available_parallelism().map_or(1, usize::from);
                rayon::ThreadPoolBuilder::new()
                    .num_threads(cores.saturating_sub(1).clamp(1, 16))
                    .thread_name(|i| format!("qingban-data-{i}"))
                    .build()
                    .map_err(|e| e.to_string())
            })
            .as_ref()
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            pool.install(|| self.calculate())
        }))
        .map_err(|_| anyhow::anyhow!("分析异常，已中止本次请求"))?;
        self.check()?;
        result
    }
}
