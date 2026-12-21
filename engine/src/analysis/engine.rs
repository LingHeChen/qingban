use super::{
    script::{Plan, Step},
    source::{self, Load, Source},
    table::{Argument, Table},
};
use anyhow::{Context, Result};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
};

pub type Reports = BTreeMap<String, Plan>;
type Needed = Option<BTreeSet<String>>;
pub struct Engine {
    inputs: HashMap<Source, Table>,
    pub stats: Vec<Load>,
}
impl Plan {
    /// Push a safe projection into the reader. Joins/unions may require the
    /// full schema. Explicit input columns always take precedence.
    fn needed(&self) -> Needed {
        let mut used: BTreeSet<_> = self.source.types.keys().cloned().collect();
        for step in &self.steps {
            match step {
                Step::Filter(tests) => {
                    for t in tests {
                        used.insert(t.col.clone());
                        if let Argument::Column(other) = &t.arg {
                            used.insert(other.clone());
                        }
                    }
                }
                Step::Limit(_) => (),
                Step::Sort(name, ..) => {
                    used.insert(name.clone());
                }
                Step::Distinct(keys) => used.extend(keys.iter().cloned()),
                Step::Select(names) => {
                    used.extend(names.iter().cloned());
                    return Some(used);
                }
                Step::Aggregate(keys, measures) => {
                    used.extend(keys.iter().cloned());
                    used.extend(measures.iter().filter_map(|m| m.col.clone()));
                    // An empty set is a count(*) with no referenced cells.
                    return Some(used);
                }
                _ => return None,
            }
        }
        None
    }
    fn collect_inputs<'a>(&'a self, list: &mut Vec<(&'a Source, Needed)>) {
        let want = self.needed();
        if let Some((_, current)) = list.iter_mut().find(|(src, _)| **src == self.source) {
            match (current, want) {
                (Some(all), Some(extra)) => all.extend(extra),
                (slot, None) => *slot = None,
                _ => (),
            }
        } else {
            list.push((&self.source, want));
        }
        for step in &self.steps {
            if let Step::Union(p) | Step::Join(p, ..) = step {
                p.collect_inputs(list);
            }
        }
    }
}
impl Engine {
    pub fn load(
        plans: &Reports,
        paths: &BTreeMap<String, PathBuf>,
        sample: Option<usize>,
        cache_dir: Option<&Path>,
    ) -> Result<Self> {
        Self::bind(plans, |reads| {
            reads
                .iter()
                .map(|read| {
                    let path = paths.get(&read.input).with_context(|| {
                        format!(
                            "未绑定输入「{}」，请用 --input {}=路径",
                            read.input, read.input
                        )
                    })?;
                    source::read(path, read, sample, cache_dir)
                        .with_context(|| format!("读取「{}」失败", read.input))
                })
                .collect()
        })
    }
    /// All sources, including both sides of a nested join, are resolved by
    /// the host. A GUI grant never provides a filesystem binding.
    pub fn bind(
        plans: &Reports,
        resolve: impl FnOnce(&[Source]) -> Result<Vec<(Table, Load)>>,
    ) -> Result<Self> {
        let mut inputs = HashMap::new();
        let mut stats = vec![];
        let mut required = vec![];
        for plan in plans.values() {
            plan.collect_inputs(&mut required);
        }
        let mut keys = vec![];
        let mut reads = vec![];
        for (source, cols) in required {
            keys.push(source);
            let mut read = source.clone();
            if read.columns.is_empty()
                && let Some(cols) = cols
            {
                read.count_only = cols.is_empty();
                read.columns = cols.into_iter().collect();
            }
            reads.push(read);
        }
        let tables = resolve(&reads)?;
        anyhow::ensure!(tables.len() == keys.len(), "绑定输入数不匹配");
        for (source, (table, info)) in keys.into_iter().zip(tables) {
            stats.push(info);
            inputs.insert(source.clone(), table);
        }
        Ok(Self { inputs, stats })
    }
    pub fn execute(&self, plan: &Plan) -> Result<Table> {
        let mut t = self.inputs[&plan.source].clone();
        for (i, step) in plan.steps.iter().enumerate() {
            t = match step {
                Step::Filter(tests) => t.filter(tests),
                Step::Select(names) => t.select(names),
                Step::Distinct(names) => t.aggregate(names, &[]),
                Step::Aggregate(names, measures) => t.aggregate(names, measures),
                Step::Sort(name, desc, n) => t.sort(name, *desc, *n),
                Step::Limit(n) => Ok(t.take(*n)),
                Step::Join(right, names, how) => t.join(&self.execute(right)?, names, how),
                Step::Union(other) => t.union(&self.execute(other)?),
                Step::Calculate(name, left, op, right) => t.calculate(name, left, op, right),
            }
            .with_context(|| format!("输入「{}」的第 {} 步", plan.source.input, i + 1))?;
        }
        Ok(t)
    }
}
