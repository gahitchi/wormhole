// SPDX-License-Identifier: GPL-3.0-only
//! Single-flight compilation. An exact caller-supplied identity maps to one
//! active producer; followers share its immutable result. No completed cache.
//! Acquire before building owned work inputs. Never wait on the same flight
//! from its producer or from a worker required to complete that flight.
use crate::{scheduler::{Priority, Scheduler}, Denied, OwnedLease};
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// Canonical cryptographic digest of all inputs affecting the result,
/// including compiler/backend versions, options, layout and device identity.
/// The registry does not calculate or independently validate this identity.
pub type Key = [u8; 32];

#[derive(Debug)]
pub enum Outcome<T, E> {
    Completed(Arc<Result<T, E>>),
    Abandoned,
}

impl<T, E> Clone for Outcome<T, E> {
    fn clone(&self) -> Self {
        match self {
            Self::Completed(value) => Self::Completed(Arc::clone(value)),
            Self::Abandoned => Self::Abandoned,
        }
    }
}

struct Entry<T, E> {
    outcome: Mutex<Option<Outcome<T, E>>>,
    changed: Condvar,
}

impl<T, E> Entry<T, E> {
    fn new() -> Self {
        Self { outcome: Mutex::new(None), changed: Condvar::new() }
    }
}

struct Inner<T, E> {
    scheduler: Arc<Scheduler>,
    max_flights: usize,
    flights: Mutex<HashMap<Key, Arc<Entry<T, E>>>>,
}

pub struct Registry<T, E> {
    inner: Arc<Inner<T, E>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Rejected {
    FlightLimit,
    Budget(Denied),
}

#[must_use]
pub enum Admission<T, E> {
    Leader(Leader<T, E>),
    Follower(Follower<T, E>),
}

#[must_use = "retain producer ownership until compilation terminates"]
pub struct Leader<T, E> {
    inner: Arc<Inner<T, E>>,
    key: Key,
    entry: Arc<Entry<T, E>>,
    permit: Option<OwnedLease>,
}

pub struct Follower<T, E> {
    entry: Arc<Entry<T, E>>,
}

impl<T, E> Registry<T, E> {
    /// Limits distinct active identities independently of the scheduler.
    /// Zero disables new flights. The scheduler may also be used by other
    /// compilation paths; those consume the same admission budget.
    pub fn new(scheduler: Arc<Scheduler>, max_flights: usize) -> Self {
        Self {
            inner: Arc::new(Inner {
                scheduler,
                max_flights,
                flights: Mutex::new(HashMap::new()),
            }),
        }
    }

    pub fn active(&self) -> usize {
        self.inner.flights.lock().expect("flight map poisoned").len()
    }

    /// Join existing work even if current capacity is exhausted. For a new
    /// flight, reserve before allocating the entry. No internal worker or
    /// queue is created. Existing flights ignore the new estimate/priority;
    /// the first producer must have supplied a sufficient estimate.
    pub fn admit(&self, key: Key, bytes: u64, priority: Priority)
        -> Result<Admission<T, E>, Rejected>
    {
        let mut flights = self.inner.flights.lock().expect("flight map poisoned");
        if let Some(entry) = flights.get(&key) {
            return Ok(Admission::Follower(Follower { entry: Arc::clone(entry) }));
        }
        if flights.len() >= self.inner.max_flights {
            return Err(Rejected::FlightLimit);
        }
        let permit = self.inner.scheduler.try_admit(bytes, priority)
            .map_err(Rejected::Budget)?;
        let entry = Arc::new(Entry::new());
        flights.insert(key, Arc::clone(&entry));
        Ok(Admission::Leader(Leader {
            inner: Arc::clone(&self.inner), key, entry, permit: Some(permit),
        }))
    }
}

impl<T, E> Leader<T, E> {
    pub fn bytes(&self) -> u64 {
        self.permit.as_ref().expect("live producer").bytes()
    }

    /// Publish once, including compiler errors. Output storage is NOT charged
    /// after completion; the caller must separately account for result/cache
    /// memory. Only call after all temporary compilation resources retire.
    pub fn finish(mut self, value: Result<T, E>) -> Arc<Result<T, E>> {
        let value = Arc::new(value);
        self.publish(Outcome::Completed(Arc::clone(&value)));
        value
    }

    fn publish(&mut self, value: Outcome<T, E>) {
        // Global lock order: registry -> entry -> budget. Observers take only
        // scheduler locks; followers take only entry lock. No user callbacks.
        let mut flights = self.inner.flights.lock().expect("flight map poisoned");
        let mut outcome = self.entry.outcome.lock().expect("flight result poisoned");
        debug_assert!(outcome.is_none());
        debug_assert!(flights.get(&self.key).is_some_and(|e| Arc::ptr_eq(e, &self.entry)));
        // Publish and retire atomically with respect to another admission.
        // Our own Arc keeps the entry alive when the map drops its reference.
        *outcome = Some(value);
        drop(self.permit.take());
        flights.remove(&self.key);
        drop(outcome);
        drop(flights);
        self.entry.changed.notify_all();
    }
}

impl<T, E> Drop for Leader<T, E> {
    fn drop(&mut self) {
        if self.permit.is_some() {
            self.publish(Outcome::Abandoned);
        }
    }
}

impl<T, E> Follower<T, E> {
    /// Nonblocking with respect to result readiness (short mutex only).
    pub fn poll(&self) -> Option<Outcome<T, E>> {
        self.entry.outcome.lock().expect("flight result poisoned").clone()
    }

    /// Wait at most the supplied duration for publication, not for quota.
    /// A timeout neither cancels the producer nor modifies its reservation.
    /// Caller must not hold resource locks or block a required worker.
    pub fn wait_timeout(&self, timeout: Duration) -> Option<Outcome<T, E>> {
        let outcome = self.entry.outcome.lock().expect("flight result poisoned");
        let (outcome, _) = self.entry.changed.wait_timeout_while(
            outcome, timeout, |state| state.is_none()
        ).expect("flight result poisoned");
        outcome.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Limits, scheduler::Policy};
    use std::num::NonZeroU32;
    use std::sync::{Barrier, atomic::{AtomicUsize, Ordering}};

    fn setup(max_flights: usize) -> (Arc<Scheduler>, Registry<u64, &'static str>) {
        let limits = Limits { bytes: 100, jobs: 4 };
        let scheduler = Arc::new(Scheduler::new(Policy {
            maximum: limits,
            foreground_headroom: Limits { bytes: 20, jobs: 1 },
            recovery_samples: NonZeroU32::new(1).unwrap(),
        }));
        scheduler.observe(Some(limits));
        let registry = Registry::new(Arc::clone(&scheduler), max_flights);
        (scheduler, registry)
    }
    fn key(n: u8) -> Key { [n; 32] }
    fn leader(registry: &Registry<u64, &'static str>, n: u8, bytes: u64)
        -> Leader<u64, &'static str>
    {
        match registry.admit(key(n), bytes, Priority::Foreground).unwrap() {
            Admission::Leader(l) => l,
            Admission::Follower(_) => panic!("expected leader"),
        }
    }
    fn follower(registry: &Registry<u64, &'static str>, n: u8)
        -> Follower<u64, &'static str>
    {
        match registry.admit(key(n), 100, Priority::Foreground).unwrap() {
            Admission::Follower(f) => f,
            Admission::Leader(_) => panic!("expected follower"),
        }
    }
    fn completed<T, E>(outcome: Option<Outcome<T,E>>) -> Arc<Result<T,E>> {
        match outcome {
            Some(Outcome::Completed(v)) => v,
            _ => panic!("expected completion"),
        }
    }

    #[test]
    fn exact_identity_shares_result_and_only_one_charge() {
        let (scheduler, registry) = setup(4);
        let l = leader(&registry, 1, 80);
        let f = follower(&registry, 1);
        assert!(f.poll().is_none());
        assert_eq!(l.bytes(), 80);
        assert_eq!(scheduler.snapshot().reserved_bytes, 80);
        let value = l.finish(Ok(42));
        assert!(Arc::ptr_eq(&value, &completed(f.poll())));
        assert_eq!(*value, Ok(42));
        assert_eq!(registry.active(), 0);
        assert_eq!(scheduler.snapshot().reserved_bytes, 0);
        assert_eq!(scheduler.snapshot().active_jobs, 0);
        // No cache: a later request is a fresh generation.
        let next = leader(&registry, 1, 10);
        assert_eq!(*next.finish(Ok(43)), Ok(43));
        assert_eq!(*completed(f.poll()), Ok(42));
    }

    #[test]
    fn failures_are_shared_and_retry_is_possible() {
        let (scheduler, registry) = setup(4);
        let l = leader(&registry, 1, 20);
        let f = follower(&registry, 1);
        let v = l.finish(Err("compiler rejected input"));
        assert!(Arc::ptr_eq(&v, &completed(f.poll())));
        assert_eq!(*v, Err("compiler rejected input"));
        assert_eq!(scheduler.snapshot().active_jobs, 0);
        assert_eq!(*leader(&registry, 1, 20).finish(Ok(1)), Ok(1));
    }

    #[test]
    fn abandonment_during_unwind_releases_and_wakes() {
        let (scheduler, registry) = setup(4);
        let l = leader(&registry, 1, 50);
        let f = follower(&registry, 1);
        let result = std::panic::catch_unwind(move || {
            let _l = l;
            panic!("synthetic producer failure");
        });
        assert!(result.is_err());
        assert!(matches!(f.wait_timeout(Duration::ZERO), Some(Outcome::Abandoned)));
        assert_eq!(registry.active(), 0);
        assert_eq!(scheduler.snapshot().reserved_bytes, 0);
        drop(leader(&registry, 1, 50));
    }

    #[test]
    fn timeout_does_not_cancel_or_release() {
        let (scheduler, registry) = setup(4);
        let l = leader(&registry, 1, 60);
        let f = follower(&registry, 1);
        assert!(f.wait_timeout(Duration::from_millis(1)).is_none());
        assert_eq!(registry.active(), 1);
        assert_eq!(scheduler.snapshot().reserved_bytes, 60);
        drop(f);
        assert_eq!(scheduler.snapshot().reserved_bytes, 60);
        drop(l);
        assert_eq!(scheduler.snapshot().reserved_bytes, 0);
    }

    #[test]
    fn distinct_keys_bounded_and_pressure_does_not_break_join() {
        let (scheduler, registry) = setup(2);
        let a = leader(&registry, 1, 30);
        let b = leader(&registry, 2, 30);
        assert!(matches!(registry.admit(key(3), 1, Priority::Foreground), Err(Rejected::FlightLimit)));
        scheduler.observe(None);
        let f = follower(&registry, 1);
        drop(b);
        assert!(matches!(registry.admit(key(3), 1, Priority::Foreground), Err(Rejected::Budget(_))));
        let value = a.finish(Ok(1));
        assert!(Arc::ptr_eq(&value, &completed(f.poll())));
        assert_eq!(registry.active(), 0);
    }

    #[test]
    fn one_producer_under_simultaneous_requests() {
        let (scheduler, registry) = setup(4);
        let barrier = Barrier::new(8);
        let producers = AtomicUsize::new(0);
        let values = std::thread::scope(|scope| {
            let mut workers = Vec::new();
            for _ in 0..8 {
                workers.push(scope.spawn(|| {
                    let result = registry.admit(key(1), 100, Priority::Foreground);
                    barrier.wait();
                    match result.unwrap() {
                        Admission::Leader(l) => {
                            producers.fetch_add(1, Ordering::Relaxed);
                            l.finish(Ok(123))
                        },
                        Admission::Follower(f) => completed(f.wait_timeout(Duration::from_secs(5))),
                    }
                }));
            }
            workers.into_iter().map(|w| w.join().unwrap()).collect::<Vec<_>>()
        });
        assert_eq!(producers.load(Ordering::Relaxed), 1);
        assert!(values.iter().all(|v| Arc::ptr_eq(v, &values[0])));
        assert_eq!(*values[0], Ok(123));
        assert_eq!(registry.active(), 0);
        assert_eq!(scheduler.snapshot().reserved_bytes, 0);
    }

    #[test]
    fn repeated_generations_and_lifetime() {
        let (scheduler, registry) = setup(4);
        for n in 0..1000 {
            let l = leader(&registry, 1, 10);
            let f = follower(&registry, 1);
            if n % 2 == 0 {
                l.finish(Ok(n));
                assert_eq!(*completed(f.poll()), Ok(n));
            } else {
                drop(l);
                assert!(matches!(f.poll(), Some(Outcome::Abandoned)));
            }
        }
        let l = leader(&registry, 1, 50);
        let f = follower(&registry, 1);
        drop(registry);
        let result = std::thread::spawn(move || l.finish(Ok(2))).join().unwrap();
        assert!(Arc::ptr_eq(&result, &completed(f.poll())));
        assert_eq!(scheduler.snapshot().reserved_bytes, 0);
    }
}
