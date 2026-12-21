use super::column::{Column, Data, Kind, Value};
use ahash::{AHashMap, AHashSet};
use anyhow::{Context, Result, bail, ensure};
use rayon::prelude::*;
use std::{
    hash::{Hash, Hasher},
    ops::Range,
    sync::Arc,
};

// Chunk boundaries never depend on thread count. The logical order within
// and between chunks is preserved even when workers finish out of order.
pub const BATCH: usize = 32_768;
#[derive(Clone, Debug)]
pub struct Table {
    pub columns: Vec<Column>,
    pub physical: usize,
    rows: Option<Arc<Vec<u32>>>,
}
#[derive(Clone, Debug)]
pub enum Argument {
    Constant(String),
    Column(String),
    None,
}
#[derive(Clone, Debug)]
pub struct Predicate {
    pub col: String,
    pub op: String,
    pub arg: Argument,
}
#[derive(Clone, Copy)]
enum Test<'a> {
    Null(bool),
    Compare(&'a str, Value<'a>),
    CompareColumn(&'a str, &'a Data),
    Contains(&'a str),
    Prefix(&'a str),
}
#[inline]
fn matches(a: Value<'_>, op: &str, b: Value<'_>) -> bool {
    if op == "different" {
        return a != b;
    }
    if a.is_null() || b.is_null() {
        return false;
    }
    match op {
        "==" => a == b,
        "!=" => a != b,
        ">" => a.cmp(b).is_gt(),
        ">=" => a.cmp(b).is_ge(),
        "<" => a.cmp(b).is_lt(),
        "<=" => a.cmp(b).is_le(),
        _ => unreachable!(),
    }
}
impl Test<'_> {
    #[inline]
    fn test(&self, v: Value<'_>, row: usize) -> bool {
        match *self {
            Self::Null(want) => v.is_null() == want,
            Self::Compare(op, b) => matches(v, op, b),
            Self::CompareColumn(op, d) => matches(v, op, d.at(row)),
            Self::Contains(sub) => matches!(v,Value::Text(s) if s.contains(sub)),
            Self::Prefix(sub) => matches!(v,Value::Text(s) if s.starts_with(sub)),
        }
    }
}

// Constant predicates on category labels are evaluated once per label.
enum BoundTest<'a> {
    Cell(&'a Data, Test<'a>),
    Dictionary { codes: &'a [u8], accept: Vec<bool> },
}
impl BoundTest<'_> {
    #[inline]
    fn matches(&self, id: usize) -> bool {
        match self {
            Self::Cell(col, test) => test.test(col.at(id), id),
            Self::Dictionary { codes, accept } => accept[codes[id] as usize],
        }
    }
}

/// Hash a row without allocating tuples or copying strings. Column types
/// are checked before joining two tables. Empty join keys never match.
#[derive(Clone, Copy)]
pub struct Key<'a> {
    pub cols: &'a [&'a Data],
    pub id: u32,
}
impl Key<'_> {
    fn missing(&self) -> bool {
        self.cols.iter().any(|d| d.at(self.id as usize).is_null())
    }
}
impl PartialEq for Key<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.cols.len() == other.cols.len()
            && self
                .cols
                .iter()
                .zip(other.cols)
                .all(|(a, b)| a.at(self.id as usize) == b.at(other.id as usize))
    }
}
impl Eq for Key<'_> {}
impl Hash for Key<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        for c in self.cols {
            c.at(self.id as usize).hash_to(state);
        }
    }
}

impl Table {
    #[cfg(feature = "mcp")]
    pub(super) fn order_from_view(mut self, rows: Arc<Vec<u32>>) -> Self {
        debug_assert_eq!(rows.len(), self.physical);
        self.rows = Some(rows);
        self
    }
    pub fn is_identity(&self) -> bool {
        self.rows.is_none() && self.columns.iter().all(|c| c.data.len() == self.physical)
    }
    pub fn only_rows(n: usize) -> Self {
        Self {
            columns: Vec::new(),
            physical: n,
            rows: None,
        }
    }
    pub fn new(columns: Vec<Column>) -> Result<Self> {
        let n = columns.first().context("结果至少需要一列")?.data.len();
        ensure!(n <= u32::MAX as usize, "结果行数超过上限");
        let mut seen = AHashSet::new();
        for c in &columns {
            ensure!(
                !c.name.trim().is_empty() && seen.insert(&c.name),
                "列名为空或重复「{}」",
                c.name
            );
            ensure!(c.data.len() == n, "列长度不一致");
        }
        Ok(Self {
            columns,
            physical: n,
            rows: None,
        })
    }
    pub fn len(&self) -> usize {
        self.rows.as_ref().map_or(self.physical, |r| r.len())
    }
    #[inline]
    pub fn id(&self, i: usize) -> u32 {
        self.rows.as_ref().map_or(i as u32, |rows| rows[i])
    }
    pub fn column(&self, name: &str) -> Result<&Column> {
        self.columns
            .iter()
            .find(|c| c.name == name)
            .with_context(|| format!("找不到列「{name}」"))
    }
    pub fn data(&self, name: &str) -> Result<&Data> {
        Ok(&self.column(name)?.data)
    }
    pub fn keys(&self, names: &[String]) -> Result<Vec<&Data>> {
        let mut seen = AHashSet::new();
        names
            .iter()
            .map(|s| {
                ensure!(seen.insert(s), "重复的键「{s}」");
                self.data(s)
            })
            .collect()
    }
    pub fn blocks(&self) -> impl IndexedParallelIterator<Item = Range<usize>> {
        let len = self.len();
        (0..len.div_ceil(BATCH))
            .into_par_iter()
            .map(move |i| i * BATCH..((i + 1) * BATCH).min(len))
    }
    pub fn select(&self, names: &[String]) -> Result<Self> {
        ensure!(!names.is_empty(), "请指定要保留的列");
        self.keys(names)?;
        let columns = names
            .iter()
            .map(|s| self.column(s).cloned())
            .collect::<Result<_>>()?;
        Ok(Self {
            columns,
            ..self.clone()
        })
    }
    pub fn take(&self, n: usize) -> Self {
        let mut out = self.clone();
        if n >= self.len() {
            return out;
        }
        if let Some(ids) = &self.rows {
            out.rows = Some(Arc::new(ids[..n].to_vec()));
        } else {
            out.physical = n;
        }
        out
    }
    fn compile<'a>(&'a self, p: &'a Predicate) -> Result<BoundTest<'a>> {
        let col = self.data(&p.col)?;
        let op = p.op.as_str();
        let test = match (op, &p.arg) {
            ("is_null" | "not_null", Argument::None) => Test::Null(op == "is_null"),
            ("contains" | "starts_with", Argument::Constant(s)) if col.kind() == Kind::Text => {
                if op == "contains" {
                    Test::Contains(s)
                } else {
                    Test::Prefix(s)
                }
            }
            ("==" | "!=" | "<" | "<=" | ">" | ">=" | "different", arg) => match arg {
                Argument::Constant(s) => {
                    ensure!(!s.is_empty(), "空值请用 is_null 或 not_null");
                    Test::Compare(op, col.kind().parse_value(s)?)
                }
                Argument::Column(name) => {
                    let right = self.data(name)?;
                    ensure!(right.kind() == col.kind(), "比较两列需要相同类型和精度");
                    Test::CompareColumn(op, right)
                }
                _ => bail!("比较缺少参数"),
            },
            _ => bail!("不支持的筛选条件「{} {}」或参数类型错误", p.col, op),
        };
        if let Data::Dictionary { labels, codes } = col
            && !matches!(test, Test::CompareColumn(..))
        {
            let accept = (0..labels.len())
                .map(|i| test.test(labels.value(i), 0))
                .collect();
            return Ok(BoundTest::Dictionary { codes, accept });
        }
        Ok(BoundTest::Cell(col, test))
    }
    pub fn filter(&self, conditions: &[Predicate]) -> Result<Self> {
        let tests = conditions
            .iter()
            .map(|p| self.compile(p))
            .collect::<Result<Vec<_>>>()?;
        let batches: Vec<Vec<u32>> = self
            .blocks()
            .map(|range| {
                let mut keep = Vec::with_capacity(range.len() / 4);
                for i in range {
                    let id = self.id(i);
                    if tests.iter().all(|t| t.matches(id as usize)) {
                        keep.push(id);
                    }
                }
                keep
            })
            .collect();
        let mut rows = Vec::with_capacity(batches.iter().map(Vec::len).sum());
        for batch in batches {
            rows.extend(batch);
        }
        Ok(self.with_rows(rows))
    }
    pub fn with_rows(&self, rows: Vec<u32>) -> Self {
        Self {
            rows: Some(Arc::new(rows)),
            ..self.clone()
        }
    }
    pub fn sort(&self, name: &str, descending: bool, limit: Option<usize>) -> Result<Self> {
        let col = self.data(name)?;
        let cmp = |&a: &u32, &b: &u32| {
            let va = col.at(self.id(a as usize) as usize);
            let vb = col.at(self.id(b as usize) as usize);
            let ord = va.cmp(vb);
            let ord = if descending && !va.is_null() && !vb.is_null() {
                ord.reverse()
            } else {
                ord
            };
            ord.then_with(|| a.cmp(&b))
        };
        let n = limit.unwrap_or(self.len()).min(self.len());
        if n == 0 {
            return Ok(self.take(0));
        }
        // Compute local Top K in parallel before ordering the reduced candidates.
        let mut ids: Vec<u32> = if n < BATCH / 4 && self.len() > BATCH {
            let chunks: Vec<Vec<u32>> = self
                .blocks()
                .map(|range| {
                    let mut batch: Vec<_> = range.map(|i| i as u32).collect();
                    if batch.len() > n {
                        batch.select_nth_unstable_by(n, cmp);
                        batch.truncate(n);
                    }
                    batch
                })
                .collect();
            chunks.into_iter().flatten().collect()
        } else {
            (0..self.len() as u32).collect()
        };
        if ids.len() > n {
            ids.select_nth_unstable_by(n, cmp);
            ids.truncate(n);
        }
        ids.par_sort_unstable_by(cmp);
        if self.rows.is_some() {
            ids.par_iter_mut().for_each(|i| *i = self.id(*i as usize));
        }
        Ok(self.with_rows(ids))
    }
    pub fn union(&self, other: &Table) -> Result<Self> {
        let n = self.len() + other.len();
        ensure!(
            n <= u32::MAX as usize && self.columns.len() == other.columns.len(),
            "合并表的列数不同或结果过大"
        );
        let columns = self
            .columns
            .par_iter()
            .map(|c| {
                let b = other.data(&c.name)?;
                ensure!(
                    b.kind() == c.data.kind(),
                    "合并列「{}」的类型不同，请显式指定相同类型",
                    c.name
                );
                let mut values = Data::empty(c.data.kind(), n);
                for i in 0..self.len() {
                    values.push(c.data.at(self.id(i) as usize))?;
                }
                for i in 0..other.len() {
                    values.push(b.at(other.id(i) as usize))?;
                }
                Ok(Column::new(c.name.clone(), values))
            })
            .collect::<Result<_>>()?;
        Self::new(columns)
    }
    pub fn join(&self, right: &Table, names: &[String], how: &str) -> Result<Self> {
        ensure!(
            !names.is_empty() && matches!(how, "left" | "inner" | "anti"),
            "关联需要键和 left、inner 或 anti 模式"
        );
        let lhs = self.keys(names)?;
        let rhs = right.keys(names)?;
        for ((a, b), name) in lhs.iter().zip(&rhs).zip(names) {
            ensure!(a.kind() == b.kind(), "关联键「{name}」的类型不一致");
        }
        let mut index = AHashMap::with_capacity(right.len());
        for i in 0..right.len() {
            let key = Key {
                cols: &rhs,
                id: right.id(i),
            };
            if !key.missing() {
                let previous = index.insert(key, key.id);
                ensure!(
                    previous.is_none() || how == "anti",
                    "关联右表键不唯一，请先分组汇总或去重"
                );
            }
        }
        let batches: Vec<Vec<_>> = self
            .blocks()
            .map(|range| {
                let mut pairs = Vec::with_capacity(range.len());
                for i in range {
                    let id = self.id(i);
                    let key = Key { cols: &lhs, id };
                    let hit = if key.missing() {
                        None
                    } else {
                        index.get(&key).copied()
                    };
                    let include = match how {
                        "inner" => hit.is_some(),
                        "anti" => hit.is_none(),
                        _ => true,
                    };
                    if include {
                        pairs.push((id, hit));
                    }
                }
                pairs
            })
            .collect();
        let pairs: Vec<_> = batches.into_iter().flatten().collect();
        if how == "anti" {
            return Ok(self.with_rows(pairs.into_iter().map(|p| p.0).collect()));
        }
        let mut cols = self
            .columns
            .par_iter()
            .map(|c| c.gather(pairs.iter().map(|p| Some(p.0))))
            .collect::<Result<Vec<_>>>()?;
        let add: Vec<_> = right
            .columns
            .iter()
            .filter(|c| !names.contains(&c.name))
            .collect();
        let more = add
            .par_iter()
            .map(|c| {
                let mut out = c.gather(pairs.iter().map(|p| p.1))?;
                if self.column(&out.name).is_ok() {
                    out.name = format!("right.{}", out.name);
                }
                Ok(out)
            })
            .collect::<Result<Vec<_>>>()?;
        cols.extend(more);
        Self::new(cols)
    }
}
