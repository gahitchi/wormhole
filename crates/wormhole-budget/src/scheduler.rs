// SPDX-License-Identifier: GPL-3.0-only
//! Admission controller for native shader/pipeline work. No internal queue,
//! worker creation or sleep. Acquire before building owned work payloads;
//! move the permit to an existing worker and keep it through completion.
use crate::{Budget, Denied, Limits, OwnedLease, Snapshot};
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Priority {
    Foreground,
    Background,
}

#[derive(Clone, Copy, Debug)]
pub struct Policy {
    pub maximum: Limits,
    /// Quota kept available by background admissions, not a separate pool.
    pub foreground_headroom: Limits,
    /// Consecutive valid observations required to raise either ceiling.
    pub recovery_samples: NonZeroU32,
}

#[derive(Debug)]
struct Recovery {
    count: u32,
    floor: Limits,
}

fn minimum(a: Limits, b: Limits) -> Limits {
    Limits { bytes: a.bytes.min(b.bytes), jobs: a.jobs.min(b.jobs) }
}

const ZERO: Limits = Limits { bytes: 0, jobs: 0 };

#[derive(Debug)]
pub struct Scheduler {
    policy: Policy,
    budget: Arc<Budget>,
    recovery: Mutex<Recovery>,
}

impl Scheduler {
    pub fn new(policy: Policy) -> Self {
        Self {
            policy,
            // No admission before reliable observations.
            budget: Arc::new(Budget::new(ZERO)),
            recovery: Mutex::new(Recovery { count: 0, floor: ZERO }),
        }
    }

    /// The caller must supply a conservative total outstanding-reservation
    /// ceiling, NOT a raw free-memory reading. Unknown/expired samples must
    /// be passed as None. The monitor is responsible for sample freshness.
    ///
    /// Lower immediately. Raise only after consecutive observations, using
    /// their componentwise minimum. An observation that lowers either
    /// ceiling resets recovery and does not permit any increase that tick.
    /// A single monitor should publish its samples in chronological order.
    pub fn observe(&self, sample: Option<Limits>) -> Limits {
        let mut recovery = self.recovery.lock().expect("recovery state poisoned");
        let target = sample.map(|s| minimum(s, self.policy.maximum)).unwrap_or(ZERO);
        let current = self.budget.snapshot().limits;
        let reduced = minimum(current, target);
        if sample.is_none() || reduced != current || target.bytes == 0 || target.jobs == 0 {
            recovery.count = 0;
            recovery.floor = ZERO;
            let effective = if target.bytes == 0 || target.jobs == 0 { ZERO } else { reduced };
            self.budget.set_limits(effective);
            return effective;
        }
        if target == current {
            recovery.count = 0;
            recovery.floor = ZERO;
            return current;
        }
        recovery.floor = if recovery.count == 0 { target } else { minimum(recovery.floor, target) };
        recovery.count += 1;
        if recovery.count >= self.policy.recovery_samples.get() {
            let next = recovery.floor;
            self.budget.set_limits(next);
            recovery.count = 0;
            recovery.floor = ZERO;
            next
        } else {
            current
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        self.budget.snapshot()
    }

    /// Does not wait for quota. A denied operation must not enqueue a
    /// retained payload; the caller can retry when conditions change.
    pub fn try_admit(&self, bytes: u64, priority: Priority) -> Result<OwnedLease, Denied> {
        let keep = match priority {
            Priority::Foreground => ZERO,
            Priority::Background => self.policy.foreground_headroom,
        };
        self.budget.reserve_owned(bytes, keep)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    fn limits(bytes: u64, jobs: usize) -> Limits { Limits { bytes, jobs } }
    fn scheduler() -> Scheduler {
        Scheduler::new(Policy {
            maximum: limits(100, 4),
            foreground_headroom: limits(20, 1),
            recovery_samples: NonZeroU32::new(3).unwrap(),
        })
    }

    fn ready(s: &Scheduler) {
        for _ in 0..3 { s.observe(Some(limits(100, 4))); }
    }

    #[test]
    fn fail_closed_and_recover_with_hysteresis() {
        let s = scheduler();
        assert!(s.try_admit(1, Priority::Foreground).is_err());
        assert_eq!(s.observe(Some(limits(100, 4))), ZERO);
        assert_eq!(s.observe(Some(limits(80, 3))), ZERO);
        assert_eq!(s.observe(Some(limits(200, 8))), limits(80, 3));
        assert_eq!(s.observe(None), ZERO);
        assert!(s.try_admit(1, Priority::Foreground).is_err());
        ready(&s);
        assert_eq!(s.snapshot().limits, limits(100, 4));
    }

    #[test]
    fn pressure_reduces_immediately_without_revoking() {
        let s = scheduler();
        ready(&s);
        let job = s.try_admit(90, Priority::Foreground).unwrap();
        assert_eq!(s.observe(Some(limits(40, 2))), limits(40, 2));
        assert_eq!(s.snapshot().reserved_bytes, 90);
        assert!(s.try_admit(1, Priority::Foreground).is_err());
        drop(job);
        let job = s.try_admit(40, Priority::Foreground).unwrap();
        assert_eq!(job.bytes(), 40);
    }

    #[test]
    fn background_leaves_bytes_and_slots_for_foreground() {
        let s = scheduler();
        ready(&s);
        let a = s.try_admit(80, Priority::Background).unwrap();
        assert!(matches!(s.try_admit(1, Priority::Background), Err(Denied::ByteLimit)));
        let b = s.try_admit(20, Priority::Foreground).unwrap();
        drop((a,b));
        let a = s.try_admit(1, Priority::Background).unwrap();
        let b = s.try_admit(1, Priority::Background).unwrap();
        let c = s.try_admit(1, Priority::Background).unwrap();
        assert!(matches!(s.try_admit(1, Priority::Background), Err(Denied::JobLimit)));
        let d = s.try_admit(1, Priority::Foreground).unwrap();
        drop((a,b,c,d));
        assert_eq!(s.snapshot().active_jobs, 0);
    }

    #[test]
    fn mixed_direction_changes_cannot_raise_on_reduction() {
        let s = scheduler();
        ready(&s);
        s.observe(Some(limits(60, 2)));
        assert_eq!(s.observe(Some(limits(90, 1))), limits(60, 1));
        assert_eq!(s.observe(Some(limits(90, 3))), limits(60, 1));
        assert_eq!(s.observe(Some(limits(80, 2))), limits(60, 1));
        assert_eq!(s.observe(Some(limits(100, 4))), limits(80, 2));
    }

    #[test]
    fn owned_permit_crosses_worker_and_scheduler_lifetime() {
        let s = scheduler();
        ready(&s);
        let permit = s.try_admit(30, Priority::Foreground).unwrap();
        std::thread::spawn(move || {
            assert_eq!(permit.bytes(), 30);
            drop(permit);
        }).join().unwrap();
        assert_eq!(s.snapshot().reserved_bytes, 0);
        let permit = s.try_admit(10, Priority::Foreground).unwrap();
        drop(s);
        drop(permit);
    }

    #[test]
    fn simultaneous_background_jobs_leave_foreground_capacity() {
        let s = scheduler();
        ready(&s);
        let acquired = Barrier::new(9);
        let release = Barrier::new(9);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    let permit = s.try_admit(20, Priority::Background);
                    acquired.wait();
                    release.wait();
                    drop(permit);
                });
            }
            acquired.wait();
            let before = s.snapshot();
            let foreground = s.try_admit(40, Priority::Foreground);
            release.wait();
            assert_eq!(before.active_jobs, 3);
            assert_eq!(before.reserved_bytes, 60);
            assert!(foreground.is_ok());
            drop(foreground);
        });
        assert_eq!(s.snapshot().active_jobs, 0);
        assert_eq!(s.snapshot().reserved_bytes, 0);
    }

    #[test]
    fn unknown_and_zero_reset_recovery() {
        let s = scheduler();
        for _ in 0..1000 {
            s.observe(Some(limits(100,4)));
            s.observe(Some(limits(100,4)));
            assert_eq!(s.observe(None), ZERO);
            assert_eq!(s.observe(Some(limits(100,4))), ZERO);
            assert_eq!(s.observe(Some(limits(0,4))), ZERO);
        }
    }
}
