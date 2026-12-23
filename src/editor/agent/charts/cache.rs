//! Short-lived, connection-local handles. Releasing a grant also releases
//! every derived result bound to its exact snapshot, even in full-control mode.
use super::*;
use std::collections::VecDeque;

const TTL: Duration = Duration::from_secs(600);
pub(in crate::editor::agent) const RESULT_BUDGET: usize = 2 * 1024 * 1024;

struct Entry<T> {
    id: String,
    revoked: Arc<AtomicBool>,
    created: Instant,
    data: Arc<T>,
}

impl<T> Entry<T> {
    fn valid(&self) -> bool {
        !self.revoked.load(Relaxed) && self.created.elapsed() < TTL
    }
}

#[derive(Default)]
pub(in crate::editor::agent) struct Cache {
    results: VecDeque<Entry<ChartSource>>,
    charts: VecDeque<Entry<Data>>,
}

impl Cache {
    pub fn prune(&mut self) {
        self.results.retain(Entry::valid);
        self.charts.retain(Entry::valid);
    }

    pub fn save_results(
        &mut self,
        revoked: &Arc<AtomicBool>,
        results: Vec<(String, ChartSource)>,
    ) -> Result<Vec<(String, String)>> {
        ensure!(!revoked.load(Relaxed), "授权已撤销");
        self.prune();
        let created = Instant::now();
        let mut bytes = self.results.iter().map(|e| e.data.bytes).sum::<usize>();
        let mut ids = Vec::with_capacity(results.len());
        for (name, data) in results {
            // A cache hit must compare the entire result in view order, not
            // the preview or the script alone. Never reuse another grant's ID.
            let entry = if let Some(index) = self.results.iter().position(|e| {
                Arc::ptr_eq(&e.revoked, revoked) && e.data.bytes == data.bytes && *e.data == data
            }) {
                let mut hit = self.results.remove(index).unwrap();
                hit.created = created;
                hit
            } else {
                bytes += data.bytes;
                Entry {
                    id: token()?,
                    revoked: revoked.clone(),
                    created,
                    data: Arc::new(data),
                }
            };
            ids.push((name, entry.id.clone()));
            self.results.push_back(entry);
        }
        while self.results.len() > 16 || bytes > RESULT_BUDGET {
            if let Some(old) = self.results.pop_front() {
                bytes -= old.data.bytes;
            } else {
                break;
            }
        }
        Ok(ids)
    }

    pub fn result(&self, revoked: &Arc<AtomicBool>, id: &str) -> Result<Arc<ChartSource>> {
        self.results
            .iter()
            .find(|e| e.id == id && Arc::ptr_eq(&e.revoked, revoked) && e.valid())
            .map(|e| e.data.clone())
            .context("分析结果已过期、授权已变化或不属于当前连接，请重新运行 run_analysis")
    }

    pub fn save_chart(&mut self, revoked: &Arc<AtomicBool>, id: String, data: Data) -> Result<()> {
        ensure!(!revoked.load(Relaxed), "授权已撤销");
        self.prune();
        if self.charts.len() >= 8 {
            self.charts.pop_front();
        }
        self.charts.push_back(Entry {
            id,
            revoked: revoked.clone(),
            created: Instant::now(),
            data: Arc::new(data),
        });
        Ok(())
    }

    pub fn chart(&self, id: &str) -> Result<Arc<Data>> {
        self.charts
            .iter()
            .find(|e| e.id == id && e.valid())
            .map(|e| e.data.clone())
            .context("图表已过期、授权已变化或不属于当前连接，请重新生成")
    }
}
