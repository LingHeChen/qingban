//! Small key sets use local tables and an ordered merge. Larger key sets
//! partition logical row indices so a group only needs one accumulator.
//! Neither locks nor a shared hash table appear in the parallel row loop.
use super::column::{Column, Data, Kind, Value};
use super::table::{Key, Table};
use ahash::{AHashMap, AHashSet, RandomState};
use anyhow::{Context, Result, ensure};
use rayon::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Count,
    Sum,
    Avg,
    Min,
    Max,
}
#[derive(Clone, Debug)]
pub struct Measure {
    pub name: String,
    pub op: Op,
    pub col: Option<String>,
}

struct Bound<'a> {
    op: Op,
    col: Option<&'a Data>,
    kind: Kind,
}
impl<'a> Bound<'a> {
    fn new(t: &'a Table, measure: &Measure) -> Result<Self> {
        let col = measure.col.as_deref().map(|s| t.data(s)).transpose()?;
        ensure!(measure.op == Op::Count || col.is_some(), "聚合需要列名");
        let kind = col.map_or(Kind::Int(0), Data::kind);
        ensure!(
            !(kind == Kind::Text && matches!(measure.op, Op::Sum | Op::Avg)),
            "列「{}」是文本，不能求和或平均，请检查值并指定数值类型",
            measure.col.as_deref().unwrap_or("")
        );
        Ok(Self {
            col,
            kind,
            op: measure.op,
        })
    }
    fn output(&self) -> Kind {
        match self.op {
            Op::Count => Kind::Int(0),
            Op::Avg => Kind::Float,
            _ => self.kind,
        }
    }
    #[inline]
    fn add(&self, s: &mut State, id: u32) {
        let value = match self.col {
            None => {
                s.count += 1;
                return;
            }
            Some(col) => col.at(id as usize),
        };
        if value.is_null() {
            return;
        }
        match self.op {
            Op::Count => (),
            Op::Min | Op::Max => self.best(s, id),
            Op::Sum | Op::Avg => match value {
                Value::Int(i) => s.whole += i128::from(i),
                Value::Float(f) => s.accumulate(f),
                _ => unreachable!(),
            },
        }
        s.count += 1;
    }
    fn best(&self, s: &mut State, id: u32) {
        if s.count == 0 {
            s.best = id;
            return;
        }
        let col = self.col.unwrap();
        let ord = col.at(id as usize).cmp(col.at(s.best as usize));
        if if self.op == Op::Min {
            ord.is_lt()
        } else {
            ord.is_gt()
        } {
            s.best = id;
        }
    }
    fn merge(&self, s: &mut State, part: &State) {
        if part.count == 0 {
            return;
        }
        match self.op {
            Op::Count => (),
            Op::Min | Op::Max => self.best(s, part.best),
            Op::Sum | Op::Avg => {
                if self.kind == Kind::Float {
                    s.accumulate(part.sum);
                    s.accumulate(part.correction);
                } else {
                    s.whole += part.whole;
                }
            }
        }
        s.count += part.count;
    }
    fn single(&self, id: u32) -> Result<Value<'a>> {
        let mut state = State::default();
        self.add(&mut state, id);
        self.finish(&state)
    }
    fn finish(&self, s: &State) -> Result<Value<'a>> {
        if self.op == Op::Count {
            return Ok(Value::Int(s.count as i64));
        }
        if s.count == 0 {
            return Ok(Value::Null);
        }
        Ok(match self.op {
            Op::Min | Op::Max => self.col.unwrap().at(s.best as usize),
            Op::Sum if self.kind != Kind::Float => {
                Value::Int(i64::try_from(s.whole).context("合计超出 64 位定点范围")?)
            }
            Op::Sum => Value::Float(s.sum + s.correction),
            Op::Avg => {
                let total = match self.kind {
                    Kind::Int(scale) => s.whole as f64 / 10f64.powi(scale as i32),
                    _ => s.sum + s.correction,
                };
                Value::Float(total / s.count as f64)
            }
            Op::Count => unreachable!(),
        })
    }
}

#[derive(Default, Clone, Copy)]
struct State {
    whole: i128,
    sum: f64,
    correction: f64,
    count: u64,
    best: u32,
}
impl State {
    fn accumulate(&mut self, n: f64) {
        let t = self.sum + n;
        self.correction += if self.sum.abs() >= n.abs() {
            (self.sum - t) + n
        } else {
            (n - t) + self.sum
        };
        self.sum = t;
    }
}

#[derive(Default)]
struct Partial {
    first: Vec<u32>,
    // All measures of one group occupy adjacent slots.
    states: Vec<State>,
}
impl Partial {
    fn slot<'s, 'a>(
        &'s mut self,
        index: &mut AHashMap<Key<'a>, usize>,
        key: Key<'a>,
        n: usize,
    ) -> &'s mut [State] {
        let group = if key.cols.is_empty() {
            0
        } else {
            *index.entry(key).or_insert_with(|| self.first.len())
        };
        self.at(group, key.id, n)
    }
    fn at(&mut self, group: usize, first: u32, n: usize) -> &mut [State] {
        if group == self.first.len() {
            self.first.push(first);
            self.states.resize(self.states.len() + n, State::default());
        }
        &mut self.states[group * n..(group + 1) * n]
    }
}

// A reference into a partition. We sort only this small descriptor, never
// the underlying records, keys or accumulator arrays.
struct GroupRow {
    first: u32,
    shard: u32,
    slot: u32,
}

const SINGLE: u32 = u32::MAX;
struct Groups {
    parts: Vec<Vec<State>>,
    order: Vec<GroupRow>,
}
const SHARDS: usize = 64;
type Bins = [Vec<u32>; SHARDS];

fn many_keys(t: &Table, cols: &[&Data]) -> bool {
    if cols.is_empty() || t.len() < 2 * super::table::BATCH {
        return false;
    }
    let mut seen = AHashSet::with_capacity(256);
    for start in [0, t.len() / 3, 2 * t.len() / 3, t.len() - 512] {
        for i in start..start + 512 {
            seen.insert(Key { cols, id: t.id(i) });
            if seen.len() >= 256 {
                return true;
            }
        }
    }
    false
}

// A bounded integer range (including negative values and a separate null
// bucket) can use direct addressing. Sparse or composite keys use hashing.
fn dense_range(t: &Table, cols: &[&Data]) -> Option<(i64, usize)> {
    let [Data::Ints { values, valid, .. }] = cols else {
        return None;
    };
    let (min, max) = t
        .blocks()
        .map(|range| {
            let (mut lo, mut hi) = (i64::MAX, i64::MIN);
            for i in range {
                let pos = t.id(i) as usize;
                if valid[pos] {
                    lo = lo.min(values[pos]);
                    hi = hi.max(values[pos]);
                }
            }
            (lo, hi)
        })
        .reduce_with(|(a, b), (c, d)| (a.min(c), b.max(d)))?;
    let size = usize::try_from(i128::from(max) - i128::from(min) + 2).ok()?;
    (size <= t.len().saturating_mul(2).min(4_194_304)).then_some((min, size))
}

impl Table {
    // None means that every input row was proven to have a unique key.
    fn partitioned(&self, cols: &[&Data], aggs: &[Bound<'_>]) -> Option<Groups> {
        let n = aggs.len();
        let dense = dense_range(self, cols);
        let hash = RandomState::new();
        let bucket = |id: u32| {
            if let Some((lo, _)) = dense {
                match cols[0].at(id as usize) {
                    Value::Int(x) => (x - lo) as usize + 1,
                    _ => 0,
                }
            } else {
                hash.hash_one(Key { cols, id }) as usize
            }
        };
        let batches: Vec<Bins> = self
            .blocks()
            .map(|range| {
                let cap = range.len().div_ceil(SHARDS);
                let mut bins: Bins = std::array::from_fn(|_| Vec::with_capacity(cap));
                for i in range {
                    let part = bucket(self.id(i)) % SHARDS;
                    bins[part].push(i as u32);
                }
                bins
            })
            .collect();

        let parts: Vec<_> = (0..SHARDS)
            .into_par_iter()
            .map(|p| {
                let mut groups = Vec::<GroupRow>::new();
                let mut states = Vec::<State>::new();
                let mut index = AHashMap::new();
                let mut slots = vec![u32::MAX; dense.map_or(0, |(_, size)| size.div_ceil(SHARDS))];
                for bin in &batches {
                    for &logical in &bin[p] {
                        let id = self.id(logical as usize);
                        let group = if dense.is_some() {
                            let slot = &mut slots[bucket(id) / SHARDS];
                            if *slot == u32::MAX {
                                *slot = groups.len() as u32;
                            }
                            *slot as usize
                        } else {
                            *index
                                .entry(Key { cols, id })
                                .or_insert_with(|| groups.len())
                        };
                        if group == groups.len() {
                            groups.push(GroupRow {
                                first: logical,
                                shard: p as u32,
                                slot: SINGLE,
                            });
                            continue;
                        }
                        if n == 0 {
                            continue;
                        }
                        // Allocate measure state only when the group repeats.
                        let row = &mut groups[group];
                        if row.slot == SINGLE {
                            row.slot = (states.len() / n) as u32;
                            let start = states.len();
                            states.resize(start + n, State::default());
                            let first = self.id(row.first as usize);
                            for (agg, state) in aggs.iter().zip(&mut states[start..]) {
                                agg.add(state, first);
                            }
                        }
                        let start = row.slot as usize * n;
                        for (agg, state) in aggs.iter().zip(&mut states[start..start + n]) {
                            agg.add(state, id);
                        }
                    }
                }
                (states, groups)
            })
            .collect();
        let total = parts.iter().map(|(_, g)| g.len()).sum::<usize>();
        if total == self.len() {
            return None;
        }
        let mut order = Vec::with_capacity(total);
        let mut accumulators = Vec::with_capacity(SHARDS);
        for (states, mut rows) in parts {
            order.append(&mut rows);
            accumulators.push(states);
        }
        order.par_sort_unstable_by_key(|r| r.first);
        for item in &mut order {
            item.first = self.id(item.first as usize);
        }
        Some(Groups {
            parts: accumulators,
            order,
        })
    }

    fn local_groups(&self, cols: &[&Data], aggs: &[Bound<'_>]) -> Groups {
        let n = aggs.len();
        let mut parts = self
            .blocks()
            .map(|range| {
                let mut part = Partial::default();
                let mut index = AHashMap::new();
                for i in range {
                    let id = self.id(i);
                    let cells = part.slot(&mut index, Key { cols, id }, n);
                    for (agg, state) in aggs.iter().zip(cells) {
                        agg.add(state, id);
                    }
                }
                part
            })
            .collect::<Vec<_>>();
        let mut result = Partial::default();
        if parts.len() == 1 {
            result = parts.pop().unwrap();
        } else {
            let mut index = AHashMap::new();
            if cols.is_empty() {
                result.slot(&mut index, Key { cols, id: 0 }, n);
            }
            for part in parts {
                for (i, id) in part.first.into_iter().enumerate() {
                    let cells = result.slot(&mut index, Key { cols, id }, n);
                    for (j, (agg, state)) in aggs.iter().zip(cells).enumerate() {
                        agg.merge(state, &part.states[i * n + j]);
                    }
                }
            }
        }

        let order = result
            .first
            .iter()
            .enumerate()
            .map(|(slot, &first)| GroupRow {
                first,
                shard: 0,
                slot: slot as u32,
            })
            .collect();
        Groups {
            parts: vec![result.states],
            order,
        }
    }

    fn single_groups(
        &self,
        names: &[String],
        measures: &[Measure],
        aggs: &[Bound<'_>],
    ) -> Result<Table> {
        if measures.is_empty() {
            return Ok(self.clone());
        }
        // Identity aggregates in a column without filtering share the input
        // storage. Otherwise gather just the selected rows in logical order.
        let columns = names
            .par_iter()
            .map(|name| {
                let col = self.column(name)?;
                if self.is_identity() {
                    Ok(col.clone())
                } else {
                    col.gather((0..self.len()).map(|i| Some(self.id(i))))
                }
            })
            .collect::<Result<Vec<_>>>()?;
        let computed = measures
            .par_iter()
            .zip(aggs)
            .map(|(m, a)| {
                if self.is_identity() && matches!(a.op, Op::Min | Op::Max | Op::Sum) {
                    let mut col = self.column(m.col.as_deref().unwrap())?.clone();
                    col.name = m.name.clone();
                    return Ok(col);
                }
                if a.col.is_none() {
                    return Ok(Column::new(
                        m.name.clone(),
                        Data::Ints {
                            values: vec![1; self.len()],
                            valid: vec![true; self.len()],
                            scale: 0,
                        },
                    ));
                }
                let mut data = Data::empty(a.output(), self.len());
                for i in 0..self.len() {
                    data.push(a.single(self.id(i))?)?;
                }
                Ok(Column::new(m.name.clone(), data))
            })
            .collect::<Result<Vec<_>>>()?;
        Table::new(columns.into_iter().chain(computed).collect())
    }

    // When measures are empty, return the first row for each distinct key.
    pub fn aggregate(&self, names: &[String], measures: &[Measure]) -> Result<Table> {
        ensure!(
            !names.is_empty() || !measures.is_empty(),
            "未指定分组或聚合"
        );
        let cols = self.keys(names)?;
        let aggs = measures
            .iter()
            .map(|m| Bound::new(self, m))
            .collect::<Result<Vec<_>>>()?;
        let n = aggs.len();

        if cols.is_empty() && aggs.iter().all(|a| a.col.is_none()) {
            let columns = measures
                .iter()
                .map(|m| {
                    Column::new(
                        m.name.clone(),
                        Data::Ints {
                            scale: 0,
                            values: vec![self.len() as i64],
                            valid: vec![true],
                        },
                    )
                })
                .collect();
            return Table::new(columns);
        }
        let Groups { parts, order } = if many_keys(self, &cols) {
            let Some(grouped) = self.partitioned(&cols, &aggs) else {
                return self.single_groups(names, measures, &aggs);
            };
            grouped
        } else {
            self.local_groups(&cols, &aggs)
        };
        if n == 0 {
            return Ok(self.with_rows(order.into_iter().map(|r| r.first).collect()));
        }
        let len = order.len();
        let mut columns: Vec<Column> = names
            .par_iter()
            .map(|name| {
                self.column(name)?
                    .gather(order.iter().map(|r| Some(r.first)))
            })
            .collect::<Result<_>>()?;
        let computed = aggs
            .par_iter()
            .enumerate()
            .map(|(j, agg)| {
                let mut data = Data::empty(agg.output(), len);
                for r in &order {
                    let value = if r.slot == SINGLE {
                        agg.single(r.first)?
                    } else {
                        agg.finish(&parts[r.shard as usize][r.slot as usize * n + j])?
                    };
                    data.push(value)?;
                }
                Ok(Column::new(measures[j].name.clone(), data))
            })
            .collect::<Result<Vec<_>>>()?;
        columns.extend(computed);
        Table::new(columns)
    }
}
