//! Read each chosen source once per invocation. Keep only requested columns.
use super::table::Table;
use super::{
    cache::{Cache, Entry, Formulas},
    column::{Column, DICT_SAMPLE, Data, Dictionary, Kind, Text, Value},
};
use crate::office::sheet::{self, Book};
use ahash::AHashSet;
use anyhow::{Context, Result, ensure};
use rayon::prelude::*;
use serde::Serialize;
use std::{borrow::Cow, collections::BTreeMap, path::Path, time::Instant};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub enum SheetRef {
    Number(usize),
    Name(String),
}
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Source {
    pub input: String,
    pub sheet: Option<SheetRef>,
    pub header: usize,
    pub explicit_header: bool,
    pub columns: Vec<String>,
    pub types: BTreeMap<String, String>,
    pub delimiter: u8,
    pub gbk: bool,
    pub count_only: bool,
}
impl Source {
    pub fn new(input: String) -> Self {
        Self {
            input,
            sheet: None,
            header: 1,
            explicit_header: false,
            columns: Vec::new(),
            types: BTreeMap::new(),
            delimiter: b',',
            gbk: false,
            count_only: false,
        }
    }
}

#[derive(Serialize, Default, Clone)]
pub struct Load {
    input: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    sheets: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sheet: Option<String>,
    pub rows: usize,
    #[serde(skip_serializing_if = "String::is_empty")]
    import_warning: String,
    columns: usize,
    cached_formulas: usize,
    recalculated_formulas: usize,
    missing_formula_values: usize,
    column_bytes: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache: Option<CacheStats>,
    pub load_ms: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared_scan: Option<usize>,
}
pub fn millis(start: Instant) -> f64 {
    (start.elapsed().as_micros() as f64) / 1000.
}

#[derive(Serialize, Default, Clone)]
struct CacheStats {
    hit_columns: usize,
    written_columns: usize,
    skipped_columns: usize,
    write_errors: usize,
}

// Explicit numeric types are converted while scanning. For inferred columns
// we retain the original bytes until every record has been checked.
enum Values {
    Infer(Text),
    Direct(Data),
    Labels(Dictionary),
    Cached(Data),
    #[cfg(feature = "mcp")]
    Shared(std::sync::Arc<Data>),
}
struct Field {
    index: usize,
    name: String,
    values: Values,
    entry: Option<Entry>,
    formulas: Formulas,
    #[cfg(feature = "mcp")]
    requested: Option<Kind>,
    #[cfg(feature = "mcp")]
    raw_bytes: usize,
}
impl Field {
    fn new((index, name, kind): (usize, String, Option<Kind>), cache: Option<&Cache>) -> Self {
        let entry = cache.map(|c| c.column(&name, kind));
        let (values, formulas) =
            if let Some((data, counts)) = entry.as_ref().and_then(|f| f.load(kind).ok()) {
                (Values::Cached(data), counts)
            } else {
                let v = match kind {
                    Some(k) => Values::Direct(Data::empty(k, 0)),
                    None => Values::Infer(Text::default()),
                };
                (v, Formulas::default())
            };
        Self {
            index,
            name,
            values,
            entry,
            formulas,
            #[cfg(feature = "mcp")]
            requested: kind,
            #[cfg(feature = "mcp")]
            raw_bytes: 0,
        }
    }
    fn pad(&mut self, n: usize) -> Result<()> {
        if let Values::Labels(dict) = &self.values {
            ensure!(dict.len() <= n, "工作表行号重复或顺序错误");
            for row in dict.len()..n {
                self.push("", row)?;
            }
            return Ok(());
        }
        match &mut self.values {
            Values::Infer(t) => {
                ensure!(t.len() <= n, "工作表行号重复或顺序错误");
                t.reserve_nulls(n);
            }
            Values::Direct(data) => {
                ensure!(data.len() <= n, "工作表行号重复或顺序错误");
                while data.len() < n {
                    data.push(Value::Null)?;
                }
            }
            Values::Cached(_) | Values::Labels(_) => unreachable!(),
            #[cfg(feature = "mcp")]
            Values::Shared(_) => unreachable!(),
        }
        Ok(())
    }
    fn push(&mut self, text: &str, row: usize) -> Result<()> {
        let candidate = match &self.values {
            Values::Infer(t) if t.len() == DICT_SAMPLE && t.definitely_text() => Some(t),
            Values::Direct(Data::Text(t)) if t.len() == DICT_SAMPLE => Some(t),
            _ => None,
        };
        if let Some(dict) = candidate.and_then(Dictionary::from_text) {
            self.values = Values::Labels(dict);
        }
        if let Values::Labels(dict) = &mut self.values {
            if dict.append(text) {
                return Ok(());
            }
            self.values = Values::Direct(Data::Text(dict.expand()?));
        }
        match &mut self.values {
            Values::Infer(t) => t.push(text),
            Values::Direct(data) => {
                let value = data
                    .kind()
                    .parse_value(text)
                    .with_context(|| format!("列「{}」第 {row} 行", self.name))?;
                data.push(value)
            }
            Values::Cached(_) | Values::Labels(_) => unreachable!(),
            #[cfg(feature = "mcp")]
            Values::Shared(_) => unreachable!(),
        }
    }
}

struct Import {
    fields: Vec<Field>,
    active: Vec<usize>,
    count_only: Option<usize>,
}
impl Import {
    fn new(spec: &Source, header: Vec<String>, cache: Option<&Cache>) -> Result<Self> {
        ensure!(
            !header.is_empty() && header.len() <= sheet::COLS,
            "找不到表头或列数超过上限"
        );
        if spec.count_only {
            return Ok(Self {
                fields: vec![],
                active: vec![],
                count_only: Some(0),
            });
        }
        let mut used = AHashSet::new();
        let names: Vec<String> = header
            .into_iter()
            .enumerate()
            .map(|(i, s)| {
                let s = s.trim();
                let base = if s.is_empty() {
                    format!("column_{}", sheet::column(i))
                } else {
                    s.to_owned()
                };
                let mut name = base.clone();
                let mut next = 2;
                while !used.insert(name.clone()) {
                    name = format!("{base}#{next}");
                    next += 1;
                }
                name
            })
            .collect();
        let selected = if spec.columns.is_empty() {
            &names
        } else {
            &spec.columns
        };
        let indices: ahash::AHashMap<&str, usize> = names
            .iter()
            .enumerate()
            .map(|(i, s)| (s.as_str(), i))
            .collect();
        let mut fields = vec![];
        let mut seen = AHashSet::new();
        for name in selected {
            ensure!(seen.insert(name), "重复选择了列「{name}」");
            let idx = *indices.get(name.as_str()).with_context(|| {
                format!("{} 找不到列「{name}」，请先 inspect 检查表头", spec.input)
            })?;
            let kind = spec.types.get(name).map(|s| Kind::parse(s)).transpose()?;
            fields.push((idx, name.clone(), kind));
        }
        for name in spec.types.keys() {
            ensure!(seen.contains(name), "类型配置中的「{name}」未选中或不存在");
        }
        let fields: Vec<_> = fields
            .into_par_iter()
            .map(|f| Field::new(f, cache))
            .collect();
        let active = fields
            .iter()
            .enumerate()
            .filter_map(|(i, f)| (!matches!(f.values, Values::Cached(_))).then_some(i))
            .collect();
        Ok(Self {
            fields,
            active,
            count_only: None,
        })
    }
    fn finish(self, first: usize, info: &mut Load) -> Result<Table> {
        if let Some(rows) = self.count_only {
            return Ok(Table::only_rows(rows));
        }
        let finished = self
            .fields
            .into_par_iter()
            .map(|f| {
                let hit = matches!(f.values, Values::Cached(_));
                let column = match f.values {
                    Values::Infer(t) => t.into_column(f.name, None, first)?,
                    Values::Labels(d) => Column::new(f.name, d.finish()),
                    Values::Direct(data) | Values::Cached(data) => Column::new(f.name, data),
                    #[cfg(feature = "mcp")]
                    Values::Shared(data) => Column { name: f.name, data },
                };
                Ok((column, f.entry, hit, f.formulas))
            })
            .collect::<Result<Vec<_>>>()?;
        let mut columns = Vec::with_capacity(finished.len());
        for (col, entry, hit, formulas) in finished {
            info.cached_formulas += formulas.count as usize;
            info.recalculated_formulas += formulas.calculated as usize;
            info.missing_formula_values += formulas.missing as usize;
            info.column_bytes += col.data.bytes();
            if let (Some(entry), Some(stats)) = (entry, &mut info.cache) {
                if hit {
                    stats.hit_columns += 1;
                } else {
                    match entry.save(&col.data, formulas) {
                        Ok(true) => stats.written_columns += 1,
                        Ok(false) => stats.skipped_columns += 1,
                        Err(_) => stats.write_errors += 1,
                    }
                }
            }
            columns.push(col);
        }
        Table::new(columns)
    }
}

pub fn read(
    path: &Path,
    spec: &Source,
    limit: Option<usize>,
    cache_dir: Option<&Path>,
) -> Result<(Table, Load)> {
    let start = Instant::now();
    ensure!(
        (1..=u32::MAX as usize).contains(&spec.header),
        "表头行号从 1 开始"
    );
    let mut info = Load {
        input: spec.input.clone(),
        ..Default::default()
    };
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    ensure!(
        ext.eq_ignore_ascii_case("xlsx")
            || ext.eq_ignore_ascii_case("xls")
            || ext.eq_ignore_ascii_case("csv"),
        "仅支持 .xls、.xlsx 和 .csv 文件"
    );
    let cache = cache_dir
        .filter(|_| limit.is_none() && !spec.count_only)
        .map(|root| Cache::open(root, path, spec, ext))
        .transpose()?;
    info.cache = cache.as_ref().map(|_| CacheStats::default());
    let imported = if !ext.eq_ignore_ascii_case("csv") {
        read_excel(path, spec, limit, &mut info, cache.as_ref())?
    } else {
        read_csv(path, spec, limit, cache.as_ref())?
    };
    if let Some(c) = cache {
        c.validate_source(path)?;
    }
    let table = imported.finish(spec.header + 1, &mut info)?;
    info.rows = table.len();
    info.columns = table.columns.len();
    info.load_ms = millis(start);
    Ok((table, info))
}

fn decode(bytes: &[u8], gbk: bool) -> Result<Cow<'_, str>> {
    if gbk {
        encoding_rs::GBK
            .decode_without_bom_handling_and_without_replacement(bytes)
            .context("不是有效的 GBK 文本")
    } else {
        Ok(Cow::Borrowed(
            std::str::from_utf8(bytes).context("CSV 不是 UTF-8，请检查编码或指定 gbk")?,
        ))
    }
}
fn read_csv(
    path: &Path,
    spec: &Source,
    limit: Option<usize>,
    cache: Option<&Cache>,
) -> Result<Import> {
    ensure!(spec.sheet.is_none(), "CSV 没有工作表，请移除 sheet 参数");
    ensure!(
        matches!(spec.delimiter, b',' | b';' | b'\t' | b'|'),
        "CSV 分隔符应为逗号、分号、制表符或竖线"
    );
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .delimiter(spec.delimiter)
        .flexible(true)
        .buffer_capacity(512 * 1024)
        .from_path(path)?;
    let mut row = csv::ByteRecord::new();
    for _ in 0..spec.header {
        ensure!(reader.read_byte_record(&mut row)?, "CSV 表头行不存在");
    }
    let width = row.len();
    let header = row
        .iter()
        .map(|b| Ok(decode(b, spec.gbk)?.into_owned()))
        .collect::<Result<_>>()?;
    let mut data = Import::new(spec, header, cache)?;
    if data.active.is_empty() && !spec.count_only {
        return Ok(data);
    }
    let mut n = 0;
    while limit.is_none_or(|l| n < l) && reader.read_byte_record(&mut row)? {
        ensure!(n < u32::MAX as usize, "CSV 行数超过上限");
        ensure!(
            row.len() <= width,
            "CSV 第 {} 条记录列数多于表头，请检查分隔符",
            spec.header + n + 1
        );
        for &active in &data.active {
            let field = &mut data.fields[active];
            let s = decode(row.get(field.index).unwrap_or_default(), spec.gbk)
                .with_context(|| format!("CSV 第 {} 条记录", spec.header + n + 1))?;
            field.push(&s, spec.header + n + 1)?;
        }
        n += 1;
    }
    if spec.count_only {
        data.count_only = Some(n);
    }
    Ok(data)
}
fn read_excel(
    path: &Path,
    spec: &Source,
    limit: Option<usize>,
    info: &mut Load,
    cache: Option<&Cache>,
) -> Result<Import> {
    ensure!(
        !spec.gbk && spec.delimiter == b',',
        "编码与分隔符仅适用于 CSV"
    );
    ensure!(spec.header <= sheet::ROWS, "表头行号超出范围");
    let (book, warning) = Book::open_for_analysis_with_warning(path)?;
    info.import_warning = warning;
    let sheet = match &spec.sheet {
        Some(SheetRef::Name(name)) => book.sheets.iter().find(|s| s.name == *name),
        Some(SheetRef::Number(n)) => n.checked_sub(1).and_then(|i| book.sheets.get(i)),
        None => book.sheets.get(book.active),
    }
    .context("找不到工作表，序号从 1 开始，也可以使用表名")?;
    info.sheets = book.sheets.iter().map(|s| s.name.clone()).collect();
    info.sheet = Some(sheet.name.clone());
    let h = spec.header - 1;
    sheet.prepare(h..h + 1, &Default::default())?;
    let mut header: Vec<_> = (0..=sheet.view_extent().1)
        .map(|c| {
            sheet
                .cached((h, c))
                .unwrap_or_else(|| sheet.input((h, c)))
                .into_owned()
        })
        .collect();
    while header.last().is_some_and(|s| s.trim().is_empty()) {
        header.pop();
    }
    ensure!(
        !header.is_empty(),
        "第 {} 行没有表头，请设置 header",
        spec.header
    );
    let mut data = Import::new(spec, header, cache)?;
    if data.active.is_empty() && !spec.count_only {
        return Ok(data);
    }
    let cols: Vec<usize> = data.active.iter().map(|&i| data.fields[i].index).collect();
    let mut lookup = vec![usize::MAX; sheet::COLS];
    for (i, &c) in cols.iter().enumerate() {
        lookup[c] = data.active[i];
    }
    let end = limit.map_or(sheet::ROWS, |limit| {
        spec.header.saturating_add(limit).min(sheet::ROWS)
    });
    let after = sheet.visit_saved_columns(spec.header..end, &cols, |(r, c), s, formula| {
        let field = &mut data.fields[lookup[c]];
        if formula {
            field.formulas.count += 1;
            field.formulas.missing += u32::from(s.is_empty());
        }
        field.pad(r - spec.header)?;
        field.push(s, r + 1)
    })?;
    let count = after.saturating_sub(spec.header);
    if spec.count_only {
        data.count_only = Some(count);
    }
    for &i in &data.active {
        data.fields[i].pad(count)?;
    }
    Ok(data)
}

#[cfg(feature = "mcp")]
mod live;
#[cfg(feature = "mcp")]
pub use live::{
    FormulaState, LiveValues, ViewInput, Window, cell_value, inspect_views,
    memory::{CacheReport, CachedQuery, ColumnCache},
    read_views,
};
