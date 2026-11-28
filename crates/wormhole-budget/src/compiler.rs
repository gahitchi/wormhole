// SPDX-License-Identifier: GPL-3.0-only
//! Unified native compilation path. No new worker, queue or hidden wait.
//! The caller supplies canonical identities, semantic validation and a
//! conservative reservation covering the complete temporary workload,
//! including cache reads. Persistent output residency is separate.
use crate::{
    disk_cache::DiskCache,
    scheduler::{Priority, Scheduler},
    singleflight::{Admission, Follower, Key, Registry, Rejected},
};
use std::sync::{Arc, atomic::{AtomicU64, Ordering}};

#[derive(Debug, PartialEq, Eq)]
pub enum Failure<E> {
    Compiler(E),
    InvalidOutput,
}

pub type Artifact<E> = Arc<Result<Vec<u8>, Failure<E>>>;

#[must_use]
pub enum Request<E> {
    Ready(Artifact<E>),
    Pending(Follower<Vec<u8>, Failure<E>>),
    Rejected(Rejected),
}

#[derive(Default)]
struct Counters {
    hits: AtomicU64,
    misses: AtomicU64,
    joined: AtomicU64,
    compiled: AtomicU64,
    read_errors: AtomicU64,
    write_errors: AtomicU64,
    invalid_cached: AtomicU64,
    invalid_output: AtomicU64,
    rejected: AtomicU64,
}

/// Relaxed, independent counters: a snapshot is not a transactional view.
/// Counters wrap after u64::MAX events.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Metrics {
    pub hits: u64,
    pub misses: u64,
    pub joined: u64,
    pub compiled: u64,
    pub read_errors: u64,
    pub write_errors: u64,
    pub invalid_cached: u64,
    pub invalid_output: u64,
    pub rejected: u64,
}

pub struct Compiler<E> {
    flights: Registry<Vec<u8>, Failure<E>>,
    cache: Option<DiskCache>,
    counters: Counters,
}

fn inc(n: &AtomicU64) { n.fetch_add(1, Ordering::Relaxed); }

impl<E> Compiler<E> {
    pub fn new(scheduler: Arc<Scheduler>, max_flights: usize, cache: Option<DiskCache>) -> Self {
        Self { flights: Registry::new(scheduler, max_flights), cache, counters: Counters::default() }
    }

    pub fn metrics(&self) -> Metrics {
        let c = &self.counters;
        let load = |n: &AtomicU64| n.load(Ordering::Relaxed);
        Metrics {
            hits: load(&c.hits), misses: load(&c.misses),
            joined: load(&c.joined), compiled: load(&c.compiled),
            read_errors: load(&c.read_errors), write_errors: load(&c.write_errors),
            invalid_cached: load(&c.invalid_cached), invalid_output: load(&c.invalid_output),
            rejected: load(&c.rejected),
        }
    }

    /// The producer performs cache I/O or compilation synchronously on the
    /// calling thread, outside registry locks. Followers return immediately.
    /// No cache read occurs without admission: this trades a small hit-path
    /// bookkeeping cost for bounded simultaneous reads and no duplicated I/O.
    ///
    /// Both closures must be equivalent for all callers of the same key.
    /// Construct expensive input only inside compile, not in its captures.
    /// Validate cached AND new artifacts. Cache I/O failures are recoverable.
    /// Compile must retire temporary resources before it returns.
    pub fn request<V, C>(&self, key: Key, estimate: u64, priority: Priority,
                         validate: V, compile: C) -> Request<E>
    where V: Fn(&[u8]) -> bool, C: FnOnce() -> Result<Vec<u8>, E>
    {
        let leader = match self.flights.admit(key, estimate, priority) {
            Ok(Admission::Leader(l)) => l,
            Ok(Admission::Follower(f)) => {
                inc(&self.counters.joined);
                return Request::Pending(f);
            }
            Err(e) => {
                inc(&self.counters.rejected);
                return Request::Rejected(e);
            }
        };

        if let Some(cache) = &self.cache {
            match cache.load(&key) {
                Ok(Some(bytes)) => {
                    if validate(&bytes) {
                        inc(&self.counters.hits);
                        return Request::Ready(leader.finish(Ok(bytes)));
                    }
                    inc(&self.counters.invalid_cached);
                }
                Ok(None) => (),
                Err(_) => inc(&self.counters.read_errors),
            }
        }
        inc(&self.counters.misses);
        inc(&self.counters.compiled);
        let value = match compile() {
            Err(e) => Err(Failure::Compiler(e)),
            Ok(bytes) if !validate(&bytes) => {
                inc(&self.counters.invalid_output);
                Err(Failure::InvalidOutput)
            }
            Ok(bytes) => {
                // Publication precedes flight retirement, so a later
                // producer sees this record rather than a publication gap.
                if let Some(cache) = &self.cache {
                    if cache.store(key, &bytes).is_err() {
                        inc(&self.counters.write_errors);
                    }
                }
                Ok(bytes)
            }
        };
        Request::Ready(leader.finish(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Limits, disk_cache::CacheLimits, scheduler::Policy, singleflight::Outcome};
    use std::{fs, path::PathBuf, num::NonZeroU32, sync::mpsc, time::Duration};

    static NEXT: AtomicU64 = AtomicU64::new(0);
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            loop {
                let p = std::env::temp_dir().join(format!("wormhole-compiler-{}-{}",
                    std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
                match fs::create_dir(&p) {
                    Ok(()) => return Self(p),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => panic!("temp dir: {e}"),
                }
            }
        }
    }
    impl Drop for Temp { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }

    fn scheduler() -> Arc<Scheduler> {
        let limits = Limits { bytes: 4096, jobs: 2 };
        let s = Arc::new(Scheduler::new(Policy {
            maximum: limits,
            foreground_headroom: Limits { bytes: 0, jobs: 0 },
            recovery_samples: NonZeroU32::new(1).unwrap(),
        }));
        s.observe(Some(limits));
        s
    }
    fn cache(t: &Temp, max_payload: usize) -> DiskCache {
        DiskCache::open(&t.0, CacheLimits { max_payload, max_bytes: 4096, max_entries: 8 }).unwrap()
    }
    fn ready<E>(r: Request<E>) -> Artifact<E> {
        match r { Request::Ready(v) => v, _ => panic!("expected ready") }
    }
    fn valid(b: &[u8]) -> bool { b.starts_with(b"valid") }
    const KEY: Key = [7;32];
    const P: Priority = Priority::Foreground;

    #[test]
    fn cold_warm_and_restart_compile_only_once() {
        let t = Temp::new();
        let s = scheduler();
        let c: Compiler<()> = Compiler::new(Arc::clone(&s), 2, Some(cache(&t, 128)));
        let v = ready(c.request(KEY, 512, P, valid, || Ok(b"valid artifact".to_vec())));
        assert_eq!(v.as_ref().as_ref().unwrap(), b"valid artifact");
        let v = ready(c.request(KEY, 512, P, valid, || panic!("warm recompilation")));
        assert_eq!(v.as_ref().as_ref().unwrap(), b"valid artifact");
        assert_eq!(c.metrics().compiled, 1);
        assert_eq!(c.metrics().hits, 1);
        drop(c);
        let c: Compiler<()> = Compiler::new(Arc::clone(&s), 2, Some(cache(&t, 128)));
        let v = ready(c.request(KEY, 512, P, valid, || panic!("restart recompilation")));
        assert_eq!(v.as_ref().as_ref().unwrap(), b"valid artifact");
        assert_eq!(c.metrics().compiled, 0);
        assert_eq!(c.metrics().hits, 1);
        assert_eq!(s.snapshot().reserved_bytes, 0);
    }

    #[test]
    fn shared_concurrent_result_and_publication_before_retirement() {
        let t = Temp::new();
        let s = scheduler();
        let c: Compiler<()> = Compiler::new(Arc::clone(&s), 2, Some(cache(&t,128)));
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        std::thread::scope(|scope| {
            let c = &c;
            let producer = scope.spawn(move || ready(c.request(KEY, 4096, P, valid, || {
                entered_tx.send(()).unwrap();
                release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                Ok(b"valid shared".to_vec())
            })));
            entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            let follower = match c.request(KEY, 4096, P, valid, || panic!("duplicate compile")) {
                Request::Pending(f) => f,
                _ => panic!("expected follower"),
            };
            assert_eq!(s.snapshot().reserved_bytes, 4096);
            release_tx.send(()).unwrap();
            let v = producer.join().unwrap();
            match follower.wait_timeout(Duration::from_secs(5)) {
                Some(Outcome::Completed(f)) => assert!(Arc::ptr_eq(&v,&f)),
                _ => panic!("expected shared output"),
            }
            let warm = ready(c.request(KEY, 512, P, valid, || panic!("publication gap")));
            assert_eq!(warm, v);
        });
        assert_eq!(c.metrics().joined, 1);
        assert_eq!(c.metrics().compiled, 1);
        assert_eq!(c.metrics().hits, 1);
        assert_eq!(s.snapshot().reserved_bytes, 0);
    }

    #[test]
    fn semantically_invalid_cached_record_is_replaced() {
        let t = Temp::new();
        let disk = cache(&t,128);
        disk.store(KEY,b"invalid but checksummed").unwrap();
        let c: Compiler<()> = Compiler::new(scheduler(),2,Some(disk));
        let v = ready(c.request(KEY,512,P,valid,||Ok(b"valid repair".to_vec())));
        assert_eq!(v.as_ref().as_ref().unwrap(),b"valid repair");
        assert_eq!(c.metrics().invalid_cached,1);
        assert_eq!(c.metrics().compiled,1);
        let _v = ready(c.request(KEY,512,P,valid,||panic!("repair not persisted")));
        assert_eq!(c.metrics().hits,1);
    }

    #[test]
    fn failed_and_invalid_compilations_are_not_cached() {
        let t = Temp::new();
        let c = Compiler::new(scheduler(),2,Some(cache(&t,128)));
        let v = ready(c.request(KEY,512,P,valid,||Err("synthetic compiler error")));
        assert_eq!(v.as_ref(),&Err(Failure::Compiler("synthetic compiler error")));
        let v = ready(c.request(KEY,512,P,valid,||Ok(b"bad".to_vec())));
        assert_eq!(v.as_ref(),&Err(Failure::InvalidOutput));
        let _v = ready(c.request(KEY,512,P,valid,||Ok(b"valid".to_vec())));
        assert_eq!(c.metrics().compiled,3);
        assert_eq!(c.metrics().invalid_output,1);
    }

    #[test]
    fn cache_failure_does_not_discard_successful_compilation() {
        let t = Temp::new();
        let c: Compiler<()> = Compiler::new(scheduler(),2,Some(cache(&t,4)));
        let v = ready(c.request(KEY,512,P,valid,||Ok(b"valid".to_vec())));
        assert_eq!(v.as_ref().as_ref().unwrap(),b"valid");
        assert_eq!(c.metrics().write_errors,1);
        assert_eq!(c.metrics().compiled,1);
    }

    #[test]
    fn admission_rejection_runs_neither_closure() {
        let s = scheduler();
        s.observe(None);
        let c: Compiler<()> = Compiler::new(s,2,None);
        assert!(matches!(c.request(KEY,512,P,|_|panic!("validator"),||panic!("compiler")),
            Request::Rejected(_)));
        assert_eq!(c.metrics().rejected,1);
        assert_eq!(c.metrics().compiled,0);
    }

    #[test]
    fn producer_panic_releases_reservation_and_allows_retry() {
        let s = scheduler();
        let c: Compiler<()> = Compiler::new(Arc::clone(&s),2,None);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _r = c.request(KEY,512,P,valid,||panic!("synthetic panic"));
        }));
        assert!(result.is_err());
        assert_eq!(s.snapshot().reserved_bytes,0);
        let v = ready(c.request(KEY,512,P,valid,||Ok(b"valid retry".to_vec())));
        assert_eq!(v.as_ref().as_ref().unwrap(),b"valid retry");
    }
}
