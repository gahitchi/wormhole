// SPDX-License-Identifier: GPL-3.0-only
// One completed readback buffer per queue, with a process-wide idle byte cap.
// In-flight GPU work is not subject to this cache budget.
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

const CAP: u64 = 64 << 20;
const TTL: Duration = Duration::from_secs(1);

struct Budget {
    bytes: AtomicU64,
    cap: u64,
}
impl Budget {
    const fn new(cap: u64) -> Self {
        Self { bytes: AtomicU64::new(0), cap }
    }
    fn reserve(&'static self, size: u64) -> Option<Lease> {
        // Charge aligned logical capacity, not driver-reported residency.
        let bytes = size.checked_next_multiple_of(65536)?;
        if bytes == 0 { return None; }
        self.bytes.fetch_update(Relaxed, Relaxed, |old| {
            old.checked_add(bytes).filter(|&n| n <= self.cap)
        }).ok()?;
        Some(Lease { budget: self, bytes })
    }
}
struct Lease {
    budget: &'static Budget,
    bytes: u64,
}
impl Drop for Lease {
    fn drop(&mut self) { self.budget.bytes.fetch_sub(self.bytes, Relaxed); }
}
static BUDGET: Budget = Budget::new(CAP);
static DISABLED: Budget = Budget::new(0);
struct Entry<T> {
    item: T,
    size: u64,
    at: Instant,
    _lease: Lease,
}

pub(super) struct Spares<T> {
    slot: Mutex<Option<Entry<T>>>,
    budget: &'static Budget,
}
impl<T> Default for Spares<T> {
    fn default() -> Self {
        static ENABLED: OnceLock<bool> = OnceLock::new();
        let enabled = *ENABLED.get_or_init(|| std::env::var_os("WORMHOLE_READBACK_REUSE")
            .is_none_or(|v| v != "0"));
        Self::new(if enabled { &BUDGET } else { &DISABLED })
    }
}
impl<T> Spares<T> {
    fn new(budget: &'static Budget) -> Self {
        Self { slot: Mutex::new(None), budget }
    }
    pub(super) fn take(&self, size: u64, now: Instant) -> Option<T> {
        let entry = {
            let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
            if slot.as_ref().is_some_and(|e| now.saturating_duration_since(e.at) >= TTL || e.size == size) {
                slot.take()
            } else { None }
        }?;
        // Never drop a native resource while holding the pool mutex.
        if now.saturating_duration_since(entry.at) >= TTL { return None; }
        Some(entry.item)
    }
    pub(super) fn put(&self, item: T, size: u64, now: Instant) {
        // A too-large publication must not evict the small reusable buffer.
        if size == 0 || size > self.budget.cap { return; }
        let old = self.slot.lock().unwrap_or_else(|e| e.into_inner()).take();
        drop(old);
        let Some(lease) = self.budget.reserve(size) else { return };
        let entry = Entry { item, size, at: now, _lease: lease };
        let old = self.slot.lock().unwrap_or_else(|e| e.into_inner()).replace(entry);
        drop(old);
    }
    pub(super) fn remaining(&self, now: Instant) -> Option<Duration> {
        self.slot.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
            .map(|e| TTL.saturating_sub(now.saturating_duration_since(e.at)))
    }
    pub(super) fn expire(&self, now: Instant) {
        let old = {
            let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
            if slot.as_ref().is_some_and(|e| now.saturating_duration_since(e.at) >= TTL) {
                slot.take()
            } else { None }
        };
        drop(old);
    }
}

static IN_FLIGHT: AtomicU64 = AtomicU64::new(0);
static CREATED: AtomicU64 = AtomicU64::new(0);
static REUSED: AtomicU64 = AtomicU64::new(0);
pub(super) struct Flight(u64);
impl Flight {
    pub(super) fn new(bytes: u64, reused: bool, enabled: bool) -> Self {
        if !enabled { return Self(0); }
        IN_FLIGHT.fetch_add(bytes, Relaxed);
        if reused { REUSED.fetch_add(1, Relaxed); } else { CREATED.fetch_add(1, Relaxed); }
        Self(bytes)
    }
}
impl Drop for Flight {
    fn drop(&mut self) {
        if self.0 != 0 { IN_FLIGHT.fetch_sub(self.0, Relaxed); }
    }
}
pub(crate) fn snapshot() -> (u64, u64, u64, u64) {
    (BUDGET.bytes.load(Relaxed), IN_FLIGHT.load(Relaxed), CREATED.load(Relaxed), REUSED.load(Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_match_global_cap_expiration_and_drop() {
        static B: Budget = Budget::new(64 << 20);
        let a = Spares::new(&B);
        let b = Spares::new(&B);
        let t = Instant::now();
        a.put(1, 48 << 20, t);
        b.put(2, 32 << 20, t);
        assert!(b.take(32 << 20, t).is_none());
        assert_eq!(B.bytes.load(Relaxed), 48 << 20);
        assert!(a.take(47 << 20, t).is_none());
        a.put(9, 65 << 20, t);
        assert_eq!(a.take(48 << 20, t), Some(1));
        assert_eq!(B.bytes.load(Relaxed), 0);
        b.put(3, 32 << 20, t);
        assert_eq!(b.remaining(t), Some(TTL));
        b.expire(t + TTL);
        assert_eq!(b.remaining(t), None);
        a.put(4, 1, t);
        assert_eq!(B.bytes.load(Relaxed), 65536);
        assert!(a.take(1, t + TTL).is_none());
        assert_eq!(B.bytes.load(Relaxed), 0);
        a.put(5, 16 << 20, t);
        a.put(6, 32 << 20, t);
        assert_eq!(B.bytes.load(Relaxed), 32 << 20);
        drop(a);
        assert_eq!(B.bytes.load(Relaxed), 0);
    }
    #[test]
    fn concurrent_queues_cannot_exceed_budget() {
        static B: Budget = Budget::new(64 << 20);
        let barrier = std::sync::Barrier::new(16);
        std::thread::scope(|scope| {
            for _ in 0..16 {
                let barrier = &barrier;
                scope.spawn(move || {
                    let s = Spares::new(&B);
                    barrier.wait();
                    s.put(1, 8 << 20, Instant::now());
                    barrier.wait();
                    assert!(B.bytes.load(Relaxed) <= 64 << 20);
                    barrier.wait();
                });
            }
        });
        assert_eq!(B.bytes.load(Relaxed), 0);
    }
    #[test]
    fn flight_accounting_is_balanced_and_optional() {
        let before = snapshot();
        let off = Flight::new(999, false, false);
        assert_eq!(snapshot().1, before.1);
        let a = Flight::new(4096, false, true);
        let b = Flight::new(8192, true, true);
        assert_eq!(snapshot().1, before.1 + 12288);
        drop((off, a, b));
        assert_eq!(snapshot().1, before.1);
        assert_eq!(snapshot().2, before.2 + 1);
        assert_eq!(snapshot().3, before.3 + 1);
    }
}
