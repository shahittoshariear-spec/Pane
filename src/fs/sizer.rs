//! Background recursive folder sizing.
//!
//! A fixed pool of worker threads walks directories with the NT scanner, never
//! follows reparse points/junctions, streams partial totals for animated bars,
//! and stores completed sizes in an LRU cache keyed by
//! `(volume_serial, file_id, mtime)`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
use parking_lot::Mutex;

use super::scanner::{StableKey, scan_directory, stable_key};

pub const MAX_CACHE_ENTRIES: usize = 12_000;
pub const DEFAULT_WORKERS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizeScope {
    /// Folder-size bars for the tab identified by the wrapped generation.
    Bars(u64),
    /// Breakdown rows for the inspector generation.
    Inspect(u64),
}

#[derive(Clone, Debug)]
pub enum SizeEvent {
    Progress {
        scope: SizeScope,
        path: PathBuf,
        bytes: u64,
    },
    Done {
        scope: SizeScope,
        path: PathBuf,
        bytes: u64,
    },
}

struct CacheEntry {
    bytes: u64,
    tick: u64,
    path: PathBuf,
}

#[derive(Default)]
struct CacheInner {
    map: HashMap<StableKey, CacheEntry>,
    tick: u64,
}

/// Thread-safe folder-size cache with simple clock-based LRU eviction.
#[derive(Default)]
pub struct SizeCache {
    inner: Mutex<CacheInner>,
}

impl SizeCache {
    pub fn get(&self, path: &Path) -> Option<u64> {
        let key = stable_key(path)?;
        let mut inner = self.inner.lock();
        inner.tick += 1;
        let tick = inner.tick;
        let entry = inner.map.get_mut(&key)?;
        entry.tick = tick;
        Some(entry.bytes)
    }

    pub fn put(&self, path: &Path, bytes: u64) {
        let Some(key) = stable_key(path) else {
            return;
        };
        let mut inner = self.inner.lock();
        inner.tick += 1;
        let tick = inner.tick;
        inner.map.insert(
            key,
            CacheEntry {
                bytes,
                tick,
                path: path.to_path_buf(),
            },
        );
        if inner.map.len() > MAX_CACHE_ENTRIES {
            let mut oldest: Option<(StableKey, u64)> = None;
            for (key, entry) in &inner.map {
                if oldest.map(|(_, t)| entry.tick < t).unwrap_or(true) {
                    oldest = Some((*key, entry.tick));
                }
            }
            if let Some((key, _)) = oldest {
                inner.map.remove(&key);
            }
        }
    }

    /// Drops cached sizes for a path and all of its ancestors.
    pub fn invalidate(&self, path: &Path) {
        let mut inner = self.inner.lock();
        inner
            .map
            .retain(|_, entry| !(entry.path.starts_with(path) || path.starts_with(&entry.path)));
    }
}

struct Job {
    path: PathBuf,
    scope: SizeScope,
    cancel: Arc<AtomicBool>,
}

/// Fixed-size worker pool for recursive sizing jobs.
pub struct SizePool {
    job_tx: Sender<Job>,
    shutdown: Arc<AtomicBool>,
    workers: Vec<thread::JoinHandle<()>>,
}

impl SizePool {
    pub fn new(out: Sender<SizeEvent>, cache: Arc<SizeCache>, workers: usize) -> Self {
        let (job_tx, job_rx) = unbounded::<Job>();
        let shutdown = Arc::new(AtomicBool::new(false));
        let mut handles = Vec::with_capacity(workers);
        for index in 0..workers.max(1) {
            let rx = job_rx.clone();
            let shutdown = shutdown.clone();
            let cache = cache.clone();
            let out = out.clone();
            let handle = thread::Builder::new()
                .name(format!("pane-sizer-{index}"))
                .spawn(move || worker_loop(rx, shutdown, cache, out))
                .expect("spawn sizing worker");
            handles.push(handle);
        }
        Self {
            job_tx,
            shutdown,
            workers: handles,
        }
    }

    pub fn submit(&self, path: PathBuf, scope: SizeScope, cancel: Arc<AtomicBool>) {
        let _ = self.job_tx.send(Job {
            path,
            scope,
            cancel,
        });
    }
}

impl Drop for SizePool {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        // Wake every worker with a pre-cancelled job, then join.
        for _ in 0..self.workers.len() {
            let _ = self.job_tx.send(Job {
                path: PathBuf::new(),
                scope: SizeScope::Bars(0),
                cancel: Arc::new(AtomicBool::new(true)),
            });
        }
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

fn worker_loop(
    rx: Receiver<Job>,
    shutdown: Arc<AtomicBool>,
    cache: Arc<SizeCache>,
    out: Sender<SizeEvent>,
) {
    while let Ok(job) = rx.recv() {
        if shutdown.load(Ordering::Relaxed) {
            break;
        }
        if job.cancel.load(Ordering::Relaxed) || job.path.as_os_str().is_empty() {
            continue;
        }
        if let Some(bytes) = cache.get(&job.path) {
            let _ = out.send(SizeEvent::Done {
                scope: job.scope,
                path: job.path,
                bytes,
            });
            continue;
        }

        let mut last = Instant::now();
        let total = walk_size(&job.path, &job.cancel, &shutdown, |bytes| {
            if last.elapsed() >= Duration::from_millis(250) {
                last = Instant::now();
                let _ = out.send(SizeEvent::Progress {
                    scope: job.scope,
                    path: job.path.clone(),
                    bytes,
                });
            }
        });
        if job.cancel.load(Ordering::Relaxed) || shutdown.load(Ordering::Relaxed) {
            continue;
        }
        if let Some(bytes) = total {
            cache.put(&job.path, bytes);
            let _ = out.send(SizeEvent::Done {
                scope: job.scope,
                path: job.path.clone(),
                bytes,
            });
        }
    }
}

/// Recursively totals file bytes. Reparse points are never traversed and are
/// excluded from totals so junctions cannot double-count or loop.
pub fn walk_size(
    root: &Path,
    cancel: &AtomicBool,
    shutdown: &AtomicBool,
    mut on_progress: impl FnMut(u64),
) -> Option<u64> {
    let mut total = 0u64;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) || shutdown.load(Ordering::Relaxed) {
            return None;
        }
        let Ok(entries) = scan_directory(&dir) else {
            continue;
        };
        for entry in entries {
            if cancel.load(Ordering::Relaxed) || shutdown.load(Ordering::Relaxed) {
                return None;
            }
            if entry.is_reparse {
                continue;
            }
            if entry.is_dir {
                stack.push(entry.path);
            } else {
                total = total.saturating_add(entry.size);
            }
        }
        on_progress(total);
    }
    Some(total)
}
