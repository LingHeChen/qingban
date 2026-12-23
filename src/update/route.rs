//! Stable versions form a DAG. Relaxing edges in increasing source order
//! minimizes total transferred bytes and, on ties, the number of patches.
use super::{Asset, CHANNEL, Delta, Error, Version, archive, is_hash, transfer, version};
use serde_json::Value;
use std::collections::BTreeMap;

fn stable(raw: &Value) -> Option<Version> {
    let v = version(raw.as_str()?).ok()?;
    (v.pre.is_empty() && v.build.is_empty()).then_some(v)
}

fn asset(record: &Value, sizes: &Value) -> Option<Asset> {
    let key = record["file"].as_str().filter(|k| transfer::valid_key(k))?;
    let size = sizes[key]
        .as_u64()
        .filter(|s| (1..=archive::LIMIT).contains(s))?;
    let hash = record["sha256"].as_str().filter(|s| is_hash(s))?;
    Some(Asset {
        key: key.into(),
        sha256: hash.to_ascii_lowercase(),
        size,
    })
}

type Edges = BTreeMap<(Version, Version), Option<Asset>>;

pub(super) fn select(
    item: &Value,
    sizes: &Value,
    current: &Version,
    latest: &Version,
    platform: &str,
    target: &str,
) -> Result<(Vec<Delta>, Option<Asset>), Error> {
    let mut edges = Edges::new();
    let mut full = None;
    let mut duplicate_full = false;
    let history = item["history"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| v["isPublic"] == true);
    for (index, row) in std::iter::once(item).chain(history).enumerate() {
        let Some(to) = stable(&row["version"]) else {
            continue;
        };
        if to <= *current || (index != 0 && to >= *latest) {
            continue;
        }
        let Some(files) = row["downloads"].as_array() else {
            if index == 0 {
                return Err(Error::Catalog);
            }
            continue;
        };
        let prefix = format!("Qingban-{to}-{target}-update");
        for file in files {
            if file["version"] != row["version"]
                || file["channel"] != CHANNEL
                || file["platform"] != platform
            {
                continue;
            }
            let Some(asset) = asset(file, sizes) else {
                continue;
            };
            if index == 0
                && file.get("from").is_some_and(Value::is_null)
                && file["filename"] == format!("{prefix}.zip")
            {
                duplicate_full |= full.replace(asset).is_some();
                continue;
            }
            let Some(from) = stable(&file["from"]) else {
                continue;
            };
            if from < *current
                || from >= to
                || file["filename"] != format!("{prefix}-from-{from}.zip")
            {
                continue;
            }
            // An ambiguous edge must not depend on catalog ordering.
            edges
                .entry((from, to.clone()))
                .and_modify(|a| *a = None)
                .or_insert(Some(asset));
        }
    }
    let full = full.filter(|_| !duplicate_full);
    let bound = full.as_ref().map_or(archive::LIMIT, |a| a.size - 1);
    Ok((cheapest(edges, current, latest, bound), full))
}

fn cheapest(edges: Edges, current: &Version, latest: &Version, bound: u64) -> Vec<Delta> {
    struct Path {
        cost: (u64, usize),
        last: Delta,
    }
    let mut best = BTreeMap::<Version, Path>::new();
    for ((from, to), asset) in edges {
        let Some(asset) = asset else { continue };
        let (bytes, hops) = if &from == current {
            (0, 0)
        } else if let Some(prior) = best.get(&from) {
            prior.cost
        } else {
            continue;
        };
        let cost = (bytes + asset.size, hops + 1);
        if cost.0 <= bound && best.get(&to).is_none_or(|old| cost < old.cost) {
            best.insert(
                to.clone(),
                Path {
                    cost,
                    last: Delta { from, to, asset },
                },
            );
        }
    }
    let mut route = Vec::new();
    let mut end = latest.clone();
    while let Some(path) = best.remove(&end) {
        end = path.last.from.clone();
        route.push(path.last);
    }
    route.reverse();
    route
}
