//! Bounded LRU for the desktop. A grant's revocation flag is also the
//! identity of one immutable snapshot. No path, grant string or cell value
//! goes to disk. A cloned Arc<Data> can outlive eviction in a running query.
use super::*;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, MutexGuard},
};

const LIMIT: usize = 320 * 1024 * 1024;
const MAX_COLUMNS: usize = 512;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct RangeKey {
    sheet: usize,
    begin: usize,
    end: usize,
    // Even the same projected column may have different formula dependencies
    // when the client requests a smaller subset of a multi-area grant.
    selection: Option<SelectionKey>,
}
#[derive(Clone, PartialEq, Eq)]
struct SelectionKey {
    lo: Coord,
    hi: Coord,
    columns: Option<Arc<[usize]>>,
}

#[derive(Clone, PartialEq, Eq)]
struct Key {
    rows: RangeKey,
    column: usize,
    // Inferred values must not silently satisfy a request for a different
    // type, including a different fixed-point scale.
    requested: Option<Kind>,
}

struct Stored {
    owner: Arc<AtomicBool>,
    key: Key,
    data: Arc<Data>,
    formulas: Formulas,
    // Always charge the original input budget, even on a dictionary hit.
    input_bytes: usize,
    cost: usize,
}

#[derive(Default)]
struct Pool {
    items: VecDeque<Stored>,
    bytes: usize,
}

impl Pool {
    fn find(&self, owner: &Arc<AtomicBool>, key: &Key) -> Option<usize> {
        self.items.iter().rposition(|item| {
            if !Arc::ptr_eq(owner, &item.owner) {
                return false;
            }
            let old = &item.key;
            // The validated projection already grants this physical
            // column. Plain values cannot depend on other selected cells.
            old.column == key.column
                && old.requested == key.requested
                && old.rows.sheet == key.rows.sheet
                && old.rows.begin == key.rows.begin
                && old.rows.end == key.rows.end
                && if item.formulas.count == 0 {
                    old.rows.selection.is_some() == key.rows.selection.is_some()
                } else {
                    old.rows.selection == key.rows.selection
                }
        })
    }

    fn insert(&mut self, item: Stored, cap: usize) -> bool {
        if item.cost > cap || self.find(&item.owner, &item.key).is_some() {
            return false;
        }
        while self.bytes + item.cost > cap || self.items.len() >= MAX_COLUMNS {
            self.bytes -= self.items.pop_front().unwrap().cost;
        }
        self.bytes += item.cost;
        self.items.push_back(item);
        true
    }
}

/// One pool per desktop window. Cloning it shares the same overall cap.
#[derive(Clone)]
pub struct ColumnCache {
    pool: Arc<Mutex<Pool>>,
    cap: usize,
}

impl Default for ColumnCache {
    fn default() -> Self {
        Self {
            pool: Arc::default(),
            cap: LIMIT,
        }
    }
}

impl ColumnCache {
    #[cfg(test)]
    pub(super) fn with_capacity(cap: usize) -> Self {
        Self {
            cap,
            ..Self::default()
        }
    }

    fn lock(&self) -> MutexGuard<'_, Pool> {
        self.pool.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// Invalidate before releasing the lock. A worker still computing a
    /// result for the old view cannot publish columns back into the pool.
    pub fn revoke(&self, owner: &Arc<AtomicBool>) {
        owner.store(true, Relaxed);
        let mut pool = self.lock();
        let Pool { items, bytes } = &mut *pool;
        items.retain(|item| {
            if Arc::ptr_eq(owner, &item.owner) {
                *bytes -= item.cost;
                false
            } else {
                true
            }
        });
    }

    /// The host supplies the approved sheets and a unique flag for this
    /// grant revision. Both the sheet set and the row view are frozen.
    pub fn query<'a>(&'a self, owner: &'a Arc<AtomicBool>, sheets: &'a [Sheet]) -> CachedQuery<'a> {
        CachedQuery {
            cache: self,
            owner,
            sheets,
            staged: Vec::new(),
            hits: 0,
            misses: 0,
        }
    }
}

pub struct CachedQuery<'a> {
    cache: &'a ColumnCache,
    owner: &'a Arc<AtomicBool>,
    sheets: &'a [Sheet],
    staged: Vec<Stored>,
    hits: usize,
    misses: usize,
}

#[derive(Serialize)]
pub struct CacheReport {
    storage: &'static str,
    pub hit_columns: usize,
    pub miss_columns: usize,
    pub inserted_columns: usize,
    // This grant only. Don't expose activity of other workbooks or clients.
    pub retained_bytes: usize,
    pub capacity_bytes: usize,
}

impl CachedQuery<'_> {
    pub fn read_views(
        &mut self,
        inputs: &[ViewInput<'_>],
        bytes_left: &mut usize,
    ) -> Result<Vec<(Table, Load)>> {
        let stop = self.owner;
        read_impl(inputs, None, stop, bytes_left, self.sheets, Some(self))
    }

    pub(super) fn range(&self, input: ViewInput<'_>, begin: usize, end: usize) -> Result<RangeKey> {
        let sheet = self
            .sheets
            .iter()
            .position(|sh| std::ptr::eq(sh, input.sheet))
            .context("工作表不在本次授权快照内")?;
        // The host freezes the sheet set and visible row map per grant
        // revision. Full-sheet and rectangular reads remain distinct.
        Ok(RangeKey {
            sheet,
            begin,
            end,
            selection: input.window.map(|w| SelectionKey {
                lo: w.lo,
                hi: w.hi,
                columns: w.columns.map(Arc::from),
            }),
        })
    }

    /// A count-only import may use the known physical end without reading
    /// any cell values. It neither creates nor charges a projected column.
    pub(super) fn row_count(&self, rows: &RangeKey) -> Option<usize> {
        self.cache
            .lock()
            .items
            .iter()
            .rev()
            .find(|item| Arc::ptr_eq(self.owner, &item.owner) && &item.key.rows == rows)
            .map(|item| item.data.len())
    }

    pub(super) fn restore(
        &mut self,
        rows: &RangeKey,
        field: &mut Field,
        budget: &mut usize,
    ) -> Result<Option<usize>> {
        let key = Key {
            rows: rows.clone(),
            column: field.index,
            requested: field.requested,
        };
        let mut pool = self.cache.lock();
        let Some(index) = pool.find(self.owner, &key) else {
            self.misses += 1;
            return Ok(None);
        };
        let hit = &pool.items[index];
        *budget = budget
            .checked_sub(hit.input_bytes)
            .context("分析数据过大，请减少列数或选区")?;
        let count = hit.data.len();
        field.values = Values::Shared(hit.data.clone());
        field.formulas = hit.formulas;
        self.hits += 1;
        let item = pool.items.remove(index).unwrap();
        pool.items.push_back(item);
        Ok(Some(count))
    }

    pub(super) fn stage(&mut self, rows: &RangeKey, pending: Pending, data: &Arc<Data>) {
        let cost = data.allocated_bytes()
            + size_of::<Data>()
            + size_of::<Stored>()
            + 2 * size_of::<usize>();
        if cost > self.cache.cap || self.staged.len() >= MAX_COLUMNS {
            return;
        }
        self.staged.push(Stored {
            owner: self.owner.clone(),
            key: Key {
                rows: rows.clone(),
                column: pending.index,
                requested: pending.requested,
            },
            data: data.clone(),
            formulas: pending.formulas,
            input_bytes: pending.raw_bytes + 9 * data.len(),
            cost,
        });
    }

    /// Call only after all inputs and reports succeeded. A failed or
    /// cancelled query simply drops its staged references.
    pub fn commit(self) -> Result<CacheReport> {
        let mut pool = self.cache.lock();
        ensure!(!self.owner.load(Relaxed), "授权已撤销");
        let mut inserted = 0;
        for item in self.staged {
            inserted += usize::from(pool.insert(item, self.cache.cap));
        }
        let retained_bytes = pool
            .items
            .iter()
            .filter(|e| Arc::ptr_eq(&e.owner, self.owner))
            .map(|e| e.cost)
            .sum();
        Ok(CacheReport {
            storage: "memory",
            hit_columns: self.hits,
            miss_columns: self.misses,
            inserted_columns: inserted,
            retained_bytes,
            capacity_bytes: self.cache.cap,
        })
    }
}

/// Capture per-column metadata before the importer consumes the field.
pub(super) struct Pending {
    index: usize,
    requested: Option<Kind>,
    raw_bytes: usize,
    formulas: Formulas,
}
impl Pending {
    pub(super) fn from_field(field: &Field) -> Option<Self> {
        (!matches!(field.values, Values::Shared(_))).then_some(Self {
            index: field.index,
            requested: field.requested,
            raw_bytes: field.raw_bytes,
            formulas: field.formulas,
        })
    }
}
