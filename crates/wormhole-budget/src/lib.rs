// SPDX-License-Identifier: GPL-3.0-only
//! A process-local admission ledger with nonblocking and opt-in bounded waiting.
//! The caller supplies conservative byte and concurrency ceilings; this is
//! not a physical allocation, OS reservation or GPU residency guarantee.

use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

pub mod scheduler;
pub mod singleflight;
#[cfg(target_os = "linux")]
pub mod disk_cache;
#[cfg(target_os = "linux")]
pub mod compiler;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    pub bytes: u64,
    pub jobs: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub limits: Limits,
    pub reserved_bytes: u64,
    pub active_jobs: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Denied {
    ZeroRequest,
    JobLimit,
    ByteLimit,
    LargeLimit,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WaitDenied {
    Admission(Denied),
    WaiterLimit,
    Timeout,
}

#[derive(Debug)]
struct State {
    snapshot: Snapshot,
    large_jobs: usize,
}

#[derive(Clone, Copy, Debug)]
struct LargeLimit {
    threshold: u64,
    jobs: usize,
}

#[derive(Debug)]
pub struct Budget {
    state: Mutex<State>,
    large_limit: Option<LargeLimit>,
    wake: Condvar,
    waiters: AtomicUsize,
}

struct Waiter<'a>(&'a AtomicUsize);
impl Drop for Waiter<'_> {
    fn drop(&mut self) { self.0.fetch_sub(1, Ordering::Relaxed); }
}

/// A reservation owns both its requested bytes and one active job slot.
/// Keep it alive for the entire lifetime of the accounted workload.
/// It cannot be cloned. Dropping it releases both counters together.
#[derive(Debug)]
#[must_use = "retain the lease until the accounted work is finished"]
pub struct Lease<'a> {
    owner: &'a Budget,
    bytes: u64,
}

/// An owned reservation can move to a long-lived worker or bounded queue.
/// Cloning the budget does not clone its reservation.
#[derive(Debug)]
#[must_use = "retain the lease until the accounted work is finished"]
pub struct OwnedLease {
    owner: Arc<Budget>,
    bytes: u64,
}

impl Budget {
    pub fn new(limits: Limits) -> Self {
        Self::with_policy(limits, None)
    }

    /// A fixed additional ceiling for jobs at or above the input-size threshold.
    /// All three charges use the same lock and the same RAII lease. A job that
    /// cannot enter the large class holds neither a general slot nor bytes.
    pub fn with_large_limit(limits: Limits, threshold: u64, jobs: usize) -> Self {
        assert!(threshold > 0, "large-job threshold must be nonzero");
        Self::with_policy(limits, Some(LargeLimit { threshold, jobs }))
    }

    fn with_policy(limits: Limits, large_limit: Option<LargeLimit>) -> Self {
        Self {
            state: Mutex::new(State {
                snapshot: Snapshot { limits, reserved_bytes: 0, active_jobs: 0 },
                large_jobs: 0,
            }),
            large_limit,
            wake: Condvar::new(),
            waiters: AtomicUsize::new(0),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // No guest callback, allocation or other fallible operation is
        // performed under this lock. The private counter updates cannot
        // overflow. Fail closed if an invariant violation poisons the lock.
        self.state.lock().expect("budget state poisoned")
    }

    pub fn snapshot(&self) -> Snapshot {
        self.lock().snapshot
    }

    /// Shrinking never revokes existing leases. While over either ceiling,
    /// further admissions remain denied until outstanding work drains.
    pub fn set_limits(&self, limits: Limits) {
        let mut state = self.lock();
        state.snapshot.limits = limits;
        self.notify_waiters();
    }

    /// Admission is atomic across both dimensions. There are no waits for
    /// capacity, filesystem accesses, allocations or worker spawns here.
    /// The small mutex only serializes the accounting transaction.
    pub fn try_reserve(&self, bytes: u64) -> Result<Lease<'_>, Denied> {
        self.acquire(bytes, Limits { bytes: 0, jobs: 0 })?;
        Ok(Lease { owner: self, bytes })
    }

    /// Keep a portion of the current ceilings free for higher-priority
    /// admissions. The same lock protects both the limit check and charge.
    fn acquire(&self, bytes: u64, keep: Limits) -> Result<(), Denied> {
        self.acquire_locked(&mut self.lock(), bytes, keep)
    }

    fn acquire_locked(&self, state: &mut State, bytes: u64, keep: Limits) -> Result<(), Denied> {
        if bytes == 0 {
            return Err(Denied::ZeroRequest);
        }
        let snapshot = &mut state.snapshot;
        let jobs = snapshot.limits.jobs.saturating_sub(keep.jobs);
        if snapshot.active_jobs >= jobs {
            return Err(Denied::JobLimit);
        }
        let remaining = snapshot.limits.bytes.saturating_sub(keep.bytes)
            .checked_sub(snapshot.reserved_bytes)
            .ok_or(Denied::ByteLimit)?;
        if bytes > remaining {
            return Err(Denied::ByteLimit);
        }
        if let Some(policy) = self.large_limit.filter(|p| bytes >= p.threshold) {
            if state.large_jobs >= policy.jobs {
                return Err(Denied::LargeLimit);
            }
            state.large_jobs += 1;
        }
        snapshot.reserved_bytes += bytes;
        snapshot.active_jobs += 1;
        Ok(())
    }

    fn impossible(&self, state: &State, bytes: u64) -> bool {
        bytes == 0 || state.snapshot.limits.jobs == 0 || bytes > state.snapshot.limits.bytes
            || self.large_limit.is_some_and(|p| bytes >= p.threshold && p.jobs == 0)
    }

    /// Wait only for capacity, never run callbacks under the mutex.
    /// Callers must establish that blocking is legal in their own lock graph.
    /// The caller retains its inputs; the ledger never queues jobs or closures.
    /// No FIFO guarantee. A request exceeding the current total ceiling is
    /// rejected immediately. Shrinkage may also make a waiting request impossible.
    pub fn reserve_for(&self, bytes: u64, timeout: Duration, max_waiters: usize)
        -> Result<Lease<'_>, WaitDenied>
    {
        const KEEP: Limits = Limits { bytes: 0, jobs: 0 };
        let started = Instant::now();
        let mut state = self.lock();
        match self.acquire_locked(&mut state, bytes, KEEP) {
            Ok(()) => return Ok(Lease { owner: self, bytes }),
            Err(why) if timeout.is_zero() || self.impossible(&state, bytes) => return Err(WaitDenied::Admission(why)),
            Err(_) => {}
        }
        // Registration and release notifications share the state mutex,
        // preventing a lost wake between checking capacity and sleeping.
        if self.waiters.load(Ordering::Relaxed) >= max_waiters {
            return Err(WaitDenied::WaiterLimit);
        }
        self.waiters.fetch_add(1, Ordering::Relaxed);
        let _registration = Waiter(&self.waiters);
        loop {
            let remaining = timeout.saturating_sub(started.elapsed());
            if remaining.is_zero() { return Err(WaitDenied::Timeout); }
            let (next, _) = self.wake.wait_timeout(state, remaining)
                .expect("budget state poisoned while waiting");
            state = next;
            // Do not admit a request after its wait deadline has expired.
            if started.elapsed() >= timeout { return Err(WaitDenied::Timeout); }
            match self.acquire_locked(&mut state, bytes, KEEP) {
                Ok(()) => return Ok(Lease { owner: self, bytes }),
                Err(why) if self.impossible(&state, bytes) =>
                    return Err(WaitDenied::Admission(why)),
                Err(_) => {}
            }
        }
    }

    /// Approximate observation; useful for diagnostics, not admission.
    pub fn waiting(&self) -> usize {
        self.waiters.load(Ordering::Relaxed)
    }

    // Called while holding the state mutex. Nonwaiting users avoid the
    // condition-variable wake entirely.
    fn notify_waiters(&self) {
        if self.waiters.load(Ordering::Relaxed) != 0 { self.wake.notify_all(); }
    }

    fn reserve_owned(self: &Arc<Self>, bytes: u64, keep: Limits) -> Result<OwnedLease, Denied> {
        self.acquire(bytes, keep)?;
        Ok(OwnedLease { owner: Arc::clone(self), bytes })
    }

    fn release(&self, bytes: u64) {
        let mut state = self.lock();
        state.snapshot.reserved_bytes -= bytes;
        state.snapshot.active_jobs -= 1;
        if self.large_limit.is_some_and(|p| bytes >= p.threshold) {
            state.large_jobs -= 1;
        }
        self.notify_waiters();
    }
}

impl Lease<'_> {
    pub fn bytes(&self) -> u64 {
        self.bytes
    }
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        self.owner.release(self.bytes);
    }
}

impl OwnedLease {
    pub fn bytes(&self) -> u64 {
        self.bytes
    }
}

impl Drop for OwnedLease {
    fn drop(&mut self) {
        self.owner.release(self.bytes);
    }
}

#[cfg(test)]
mod large_tests {
    use super::*;
    use std::thread;

    #[test]
    fn large_rejection_does_not_consume_small_capacity() {
        let b = Budget::with_large_limit(Limits { bytes: 1000, jobs: 2 }, 100, 1);
        let big = b.try_reserve(100).unwrap();
        assert!(matches!(b.try_reserve(100), Err(Denied::LargeLimit)));
        assert_eq!(b.snapshot().reserved_bytes, 100);
        let small = b.try_reserve(99).unwrap();
        assert_eq!(b.snapshot().active_jobs, 2);
        drop(big);
        let big = b.try_reserve(100).unwrap();
        drop(small);
        drop(big);
        assert_eq!(b.snapshot().reserved_bytes, 0);
    }

    #[test]
    fn waiting_large_does_not_hold_general_slot() {
        let b = Budget::with_large_limit(Limits { bytes: 1000, jobs: 2 }, 100, 1);
        let big = b.try_reserve(100).unwrap();
        thread::scope(|s| {
            let other = s.spawn(|| b.reserve_for(100, Duration::from_secs(3), 4).map(|l| l.bytes()));
            let start = Instant::now();
            while b.waiting() == 0 && start.elapsed() < Duration::from_secs(1) { thread::yield_now(); }
            let registered = b.waiting() == 1;
            let small = b.try_reserve(99);
            drop(big);
            let result = other.join().unwrap();
            assert!(registered);
            assert!(small.is_ok());
            assert_eq!(result.unwrap(), 100);
        });
        assert_eq!(b.waiting(), 0);
        assert_eq!(b.snapshot().active_jobs, 0);
    }

    #[test]
    fn disabled_class_is_impossible_and_owned_leases_release_class() {
        let disabled = Budget::with_large_limit(Limits { bytes: 1000, jobs: 2 }, 100, 0);
        assert!(matches!(disabled.reserve_for(100, Duration::from_secs(1), 4),
            Err(WaitDenied::Admission(Denied::LargeLimit))));
        assert_eq!(disabled.waiting(), 0);
        assert!(disabled.try_reserve(99).is_ok());
        let b = Arc::new(Budget::with_large_limit(Limits { bytes: 1000, jobs: 2 }, 100, 1));
        let big = b.reserve_owned(100, Limits { bytes: 0, jobs: 0 }).unwrap();
        assert!(matches!(b.try_reserve(100), Err(Denied::LargeLimit)));
        drop(big);
        assert!(b.try_reserve(100).is_ok());
    }
}

#[cfg(test)]
mod waiting_tests {
    use super::*;
    use std::thread;

    fn ready(b: &Budget, count: usize) {
        let start = Instant::now();
        while b.waiting() != count {
            assert!(start.elapsed() < Duration::from_secs(2), "waiter registration timeout");
            thread::yield_now();
        }
    }

    #[test]
    fn wake_after_release_and_enforce_waiter_limit() {
        let b = Budget::new(Limits { bytes: 100, jobs: 1 });
        let held = b.try_reserve(100).unwrap();
        thread::scope(|s| {
            let waiter = s.spawn(|| b.reserve_for(60, Duration::from_secs(5), 1).unwrap().bytes());
            ready(&b, 1);
            let denied = b.reserve_for(1, Duration::from_secs(1), 1);
            drop(held);
            assert!(matches!(denied, Err(WaitDenied::WaiterLimit)));
            assert_eq!(waiter.join().unwrap(), 60);
        });
        assert_eq!(b.waiting(), 0);
        assert_eq!(b.snapshot().active_jobs, 0);
    }

    #[test]
    fn timeout_and_impossible_request_leave_no_registration() {
        let b = Budget::new(Limits { bytes: 100, jobs: 1 });
        let held = b.try_reserve(100).unwrap();
        assert!(matches!(b.reserve_for(101, Duration::from_secs(1), 1),
            Err(WaitDenied::Admission(_))));
        assert!(matches!(b.reserve_for(1, Duration::ZERO, 1),
            Err(WaitDenied::Admission(Denied::JobLimit))));
        assert!(matches!(b.reserve_for(1, Duration::from_millis(20), 1),
            Err(WaitDenied::Timeout)));
        assert_eq!(b.waiting(), 0);
        drop(held);
        assert!(b.reserve_for(100, Duration::ZERO, 0).is_ok());
    }

    #[test]
    fn limits_changes_wake_waiters_and_never_revoke() {
        let b = Budget::new(Limits { bytes: 100, jobs: 2 });
        let held = b.try_reserve(80).unwrap();
        thread::scope(|s| {
            let waiter = s.spawn(|| b.reserve_for(30, Duration::from_secs(5), 1).unwrap().bytes());
            ready(&b, 1);
            b.set_limits(Limits { bytes: 110, jobs: 2 });
            assert_eq!(waiter.join().unwrap(), 30);
        });
        thread::scope(|s| {
            let waiter = s.spawn(|| b.reserve_for(100, Duration::from_secs(5), 1));
            ready(&b, 1);
            b.set_limits(Limits { bytes: 40, jobs: 1 });
            assert!(matches!(waiter.join().unwrap(), Err(WaitDenied::Admission(_))));
        });
        assert_eq!(b.snapshot().reserved_bytes, 80);
        drop(held);
        assert_eq!(b.waiting(), 0);
        assert_eq!(b.snapshot().reserved_bytes, 0);
    }

    #[test]
    fn concurrent_waiters_never_exceed_capacity() {
        let b = Budget::new(Limits { bytes: 30, jobs: 3 });
        thread::scope(|s| {
            for _ in 0..8 {
                let b = &b;
                s.spawn(move || {
                    for _ in 0..100 {
                        let lease = b.reserve_for(10, Duration::from_secs(5), 8).unwrap();
                        let snapshot = b.snapshot();
                        assert!(snapshot.active_jobs <= 3 && snapshot.reserved_bytes <= 30);
                        thread::yield_now();
                        drop(lease);
                    }
                });
            }
        });
        assert_eq!(b.waiting(), 0);
        assert_eq!(b.snapshot().active_jobs, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    fn budget(bytes: u64, jobs: usize) -> Budget {
        Budget::new(Limits { bytes, jobs })
    }

    #[test]
    fn exact_boundary_and_release() {
        let b = budget(100, 2);
        let a = b.try_reserve(60).unwrap();
        let c = b.try_reserve(40).unwrap();
        assert_eq!(a.bytes(), 60);
        assert_eq!(b.snapshot().reserved_bytes, 100);
        assert!(matches!(b.try_reserve(1), Err(Denied::JobLimit)));
        drop(a);
        assert!(matches!(b.try_reserve(61), Err(Denied::ByteLimit)));
        let d = b.try_reserve(60).unwrap();
        drop(c);
        drop(d);
        assert_eq!(b.snapshot().reserved_bytes, 0);
        assert_eq!(b.snapshot().active_jobs, 0);
    }

    #[test]
    fn zero_limits_and_overflow() {
        let b = budget(u64::MAX, usize::MAX);
        assert!(matches!(b.try_reserve(0), Err(Denied::ZeroRequest)));
        let a = b.try_reserve(u64::MAX).unwrap();
        assert!(matches!(b.try_reserve(1), Err(Denied::ByteLimit)));
        drop(a);
        b.set_limits(Limits { bytes: 0, jobs: 1 });
        assert!(matches!(b.try_reserve(1), Err(Denied::ByteLimit)));
        b.set_limits(Limits { bytes: u64::MAX, jobs: 0 });
        assert!(matches!(b.try_reserve(1), Err(Denied::JobLimit)));
    }

    #[test]
    fn shrink_and_grow_preserve_ownership() {
        let b = budget(100, 4);
        let a = b.try_reserve(70).unwrap();
        b.set_limits(Limits { bytes: 50, jobs: 3 });
        assert!(matches!(b.try_reserve(1), Err(Denied::ByteLimit)));
        assert_eq!(b.snapshot().reserved_bytes, 70);
        b.set_limits(Limits { bytes: 100, jobs: 1 });
        assert!(matches!(b.try_reserve(1), Err(Denied::JobLimit)));
        drop(a);
        let _a = b.try_reserve(100).unwrap();
    }

    #[test]
    fn unwinding_releases_lease() {
        let b = budget(12, 1);
        let result = std::panic::catch_unwind(|| {
            let _lease = b.try_reserve(12).unwrap();
            panic!("synthetic worker failure");
        });
        assert!(result.is_err());
        assert_eq!(b.snapshot().active_jobs, 0);
        assert_eq!(b.snapshot().reserved_bytes, 0);
        let _lease = b.try_reserve(12).unwrap();
    }

    #[test]
    fn concurrent_admissions_do_not_overcommit() {
        let b = budget(40, 6);
        let acquired = Barrier::new(9);
        let release = Barrier::new(9);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    let lease = b.try_reserve(10);
                    acquired.wait();
                    release.wait();
                    drop(lease);
                });
            }
            acquired.wait();
            let sample = b.snapshot();
            // Always release the workers before asserting, even on failure.
            release.wait();
            assert_eq!(sample.active_jobs, 4);
            assert_eq!(sample.reserved_bytes, 40);
        });
        assert_eq!(b.snapshot().active_jobs, 0);
        assert_eq!(b.snapshot().reserved_bytes, 0);
    }

    #[test]
    fn concurrent_reuse() {
        let b = budget(128, 3);
        std::thread::scope(|scope| {
            let b = &b;
            for worker in 0..8u64 {
                scope.spawn(move || {
                    for i in 0..2000u64 {
                        let amount = 1 + (i + worker) % 100;
                        if let Ok(lease) = b.try_reserve(amount) {
                            let s = b.snapshot();
                            assert!(s.reserved_bytes <= 128);
                            assert!(s.active_jobs <= 3);
                            assert!(s.reserved_bytes >= lease.bytes());
                            std::hint::black_box(lease.bytes());
                        }
                    }
                });
            }
        });
        assert_eq!(b.snapshot().active_jobs, 0);
        assert_eq!(b.snapshot().reserved_bytes, 0);
    }
}
