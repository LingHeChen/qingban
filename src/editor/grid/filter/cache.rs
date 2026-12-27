//! Shared across tabs. A handle owns a cache entry, not its data: eviction can
//! release an inactive document's memory without waking its view.
use std::{
    any::Any,
    collections::VecDeque,
    marker::PhantomData,
    sync::{Mutex, Once, atomic::{AtomicBool, Ordering::Relaxed}},
    time::{Duration, Instant},
};

const LIMIT: usize = 128 * 1024 * 1024;
const IDLE: Duration = Duration::from_secs(180);
static PRESSURE: AtomicBool = AtomicBool::new(false);
static POOL: Mutex<Pool> = Mutex::new(Pool { entries: VecDeque::new(), next: 0, bytes: 0 });

struct Entry {
    id: u64,
    bytes: usize,
    used: Instant,
    data: Box<dyn Any + Send>,
}
struct Pool {
    entries: VecDeque<Entry>,
    next: u64,
    bytes: usize,
}
impl Pool {
    fn remove(&mut self, id: u64) -> Option<Entry> {
        let pos = self.entries.iter().position(|e| e.id == id)?;
        let entry = self.entries.remove(pos)?;
        self.bytes -= entry.bytes;
        Some(entry)
    }
    fn trim(&mut self, limit: usize) -> Vec<Entry> {
        let mut retired = Vec::new();
        while self.entries.front().is_some_and(|e| self.bytes > limit || e.used.elapsed() >= IDLE) {
            let entry = self.entries.pop_front().unwrap();
            self.bytes -= entry.bytes;
            retired.push(entry);
        }
        retired
    }
}

#[cfg(target_os = "macos")]
fn pressure() -> bool {
    let mut level: libc::c_int = 0;
    let mut len = size_of_val(&level);
    // SAFETY: read-only sysctl with an int-sized output buffer and valid length.
    let rc = unsafe { libc::sysctlbyname(c"kern.memorystatus_vm_pressure_level".as_ptr(),
        (&mut level as *mut libc::c_int).cast(), &mut len, std::ptr::null_mut(), 0) };
    rc == 0 && level > 1
}
#[cfg(target_os = "linux")]
fn pressure() -> bool {
    std::fs::read_to_string("/proc/meminfo").ok().and_then(|s| {
        s.lines().find_map(|line| line.strip_prefix("MemAvailable:")?.split_whitespace().next()?.parse::<usize>().ok())
    }).is_some_and(|kb| kb < 512 * 1024)
}
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn pressure() -> bool { false }

fn monitor() {
    static START: Once = Once::new();
    START.call_once(|| {
        let _ = std::thread::Builder::new().name("filter-cache".into()).spawn(|| loop {
            let low = pressure();
            PRESSURE.store(low, Relaxed);
            let retired = POOL.lock().unwrap().trim(if low { 0 } else { LIMIT });
            drop(retired);
            std::thread::sleep(Duration::from_secs(10));
        });
    });
}

pub(super) fn can_preload() -> bool {
    monitor();
    !PRESSURE.load(Relaxed) && !pressure()
}

pub(super) struct Ticket<T>(u64, PhantomData<T>);
impl<T> Drop for Ticket<T> {
    fn drop(&mut self) {
        let retired = POOL.lock().unwrap().remove(self.0);
        drop(retired);
    }
}
impl<T: Send + 'static> Ticket<T> {
    pub(super) fn put(data: T, bytes: usize) -> Option<Self> {
        monitor();
        if bytes > LIMIT || PRESSURE.load(Relaxed) { return None; }
        let mut pool = POOL.lock().unwrap();
        let retired = pool.trim(LIMIT - bytes);
        pool.next += 1;
        let id = pool.next;
        pool.bytes += bytes;
        pool.entries.push_back(Entry { id, bytes, used: Instant::now(), data: Box::new(data) });
        drop(pool);
        drop(retired);
        Some(Self(id, PhantomData))
    }
    pub(super) fn matches(&self, test: impl FnOnce(&T) -> bool) -> Option<bool> {
        let pool = POOL.lock().unwrap();
        let entry = pool.entries.iter().find(|e| e.id == self.0)?;
        Some(test(entry.data.downcast_ref()?))
    }
    pub(super) fn take(self) -> Option<T> {
        let entry = POOL.lock().unwrap().remove(self.0)?;
        Some(*entry.data.downcast().ok()?)
    }
    pub(super) fn get(&self) -> Option<T> where T: Clone {
        let mut pool = POOL.lock().unwrap();
        let mut entry = pool.remove(self.0)?;
        entry.used = Instant::now();
        let value = entry.data.downcast_ref::<T>()?.clone();
        pool.bytes += entry.bytes;
        pool.entries.push_back(entry);
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filter_cache_evicts_by_bytes_and_idle_time() {
        let mut pool = Pool { entries: VecDeque::new(), bytes: 0, next: 0 };
        for bytes in [10, 50, 5] {
            pool.entries.push_back(Entry { id: bytes as u64, bytes, used: Instant::now(), data: Box::new(()) });
            pool.bytes += bytes;
        }
        assert_eq!(pool.trim(54).len(), 2);
        assert_eq!(pool.bytes, 5);
        pool.entries[0].used = Instant::now() - IDLE;
        assert_eq!(pool.trim(100).len(), 1);
        assert_eq!(pool.bytes, 0);
    }
}
