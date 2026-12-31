use super::Error;
#[cfg(any(test, not(target_has_atomic = "ptr")))]
use ::core::cell::Cell;
#[cfg(target_has_atomic = "ptr")]
use ::core::sync::atomic::{AtomicUsize, Ordering};

/// A caller-owned, shared limit on recurrence query work.
///
/// One unit counts a period preparation, inspected date or candidate, resolution attempt,
/// or explicit inclusion/exclusion inspection. Cursor copies share the same counter.
/// Construction and the caller's timezone backend internals are outside this limit.
/// Reusing a budget shares its remaining allowance. Create a new budget for an independent query.
/// Targets without atomic operations for pointer-sized values use `Cell`, so all RRULE cursors are non-Send on those targets.
///
/// ```
/// use chronoweave::{core::{CivilDateTime, Utc}, rrule::{Error, Rule, Start, TimeDomain, WorkBudget}};
/// let start = Start::new(CivilDateTime::from_unix_seconds(0)?, TimeDomain::Utc);
/// let budget = WorkBudget::new(0);
/// let rule = Rule::parse("FREQ=DAILY")?;
/// let mut cursor = rule.cursor_with_work_budget(start, &Utc, &budget)?;
/// assert_eq!(cursor.next(), Some(Err(Error::WorkLimit)));
/// assert_eq!(cursor.next(), None);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug)]
pub struct WorkBudget {
    limit: usize,
    #[cfg(target_has_atomic = "ptr")]
    used: AtomicUsize,
    #[cfg(not(target_has_atomic = "ptr"))]
    used: Cell<usize>,
}

impl WorkBudget {
    /// Allow at most `limit` work units. Zero rejects the first attempted operation.
    #[must_use]
    pub const fn new(limit: usize) -> Self {
        Self {
            limit,
            #[cfg(target_has_atomic = "ptr")]
            used: AtomicUsize::new(0),
            #[cfg(not(target_has_atomic = "ptr"))]
            used: Cell::new(0),
        }
    }

    /// Consumed work units, never greater than the configured limit.
    #[must_use]
    pub fn used(&self) -> usize {
        #[cfg(target_has_atomic = "ptr")]
        {
            self.used.load(Ordering::Relaxed)
        }
        #[cfg(not(target_has_atomic = "ptr"))]
        self.used.get()
    }

    /// Work units still available.
    #[must_use]
    pub fn remaining(&self) -> usize {
        self.limit - self.used()
    }

    pub(super) fn charge(&self) -> Result<(), Error> {
        #[cfg(target_has_atomic = "ptr")]
        {
            self.reserve(self.used())
        }
        #[cfg(not(target_has_atomic = "ptr"))]
        {
            charge_local(&self.used, self.limit)
        }
    }

    #[cfg(target_has_atomic = "ptr")]
    // #[gamma::skip(parameter.default_shadow, tag = "equivalent", reason = "A stale zero estimate only adds a failed compare-exchange; the retry uses the actual monotonic counter.")]
    fn reserve(&self, observed: usize) -> Result<(), Error> {
        charge_atomic(self.limit, observed, |used| {
            self.used
                .compare_exchange_weak(used, used + 1, Ordering::Relaxed, Ordering::Relaxed)
                .map(|_| ())
        })
    }
}

#[cfg(any(test, not(target_has_atomic = "ptr")))]
fn charge_local(counter: &Cell<usize>, limit: usize) -> Result<(), Error> {
    let used = counter.get();
    if used >= limit {
        return Err(Error::WorkLimit);
    }
    counter.set(used + 1);
    Ok(())
}

#[cfg(test)]
#[test]
fn local_limit_stays_exhausted() {
    for limit in [0, 1] {
        let counter = Cell::new(0);
        let budget = WorkBudget::new(limit);
        for _ in 0..limit {
            assert_eq!(charge_local(&counter, limit), Ok(()));
            assert_eq!(budget.charge(), Ok(()));
        }
        for _ in 0..2 {
            assert_eq!(charge_local(&counter, limit), Err(Error::WorkLimit));
            assert_eq!(budget.charge(), Err(Error::WorkLimit));
            assert_eq!(counter.get(), limit);
            assert_eq!(budget.used(), counter.get());
            assert_eq!(budget.remaining(), 0);
        }
    }
}

#[cfg(target_has_atomic = "ptr")]
fn charge_atomic(
    limit: usize,
    mut used: usize,
    mut update: impl FnMut(usize) -> Result<(), usize>,
) -> Result<(), Error> {
    loop {
        if used >= limit {
            return Err(Error::WorkLimit);
        }
        match update(used) {
            Ok(()) => return Ok(()),
            Err(actual) => used = actual,
        }
    }
}

#[cfg(all(test, target_has_atomic = "ptr"))]
mod tests {
    use super::{Error, WorkBudget, charge_atomic};
    use core::cell::Cell;
    use std::{sync::Barrier, thread};

    #[test]
    fn only_one_caller_reserves_the_last_unit() {
        let budget = WorkBudget::new(1);
        let barrier = Barrier::new(2);
        let reserve = || {
            let observed = budget.used();
            barrier.wait();
            budget.reserve(observed)
        };
        thread::scope(|scope| {
            let other = scope.spawn(reserve);
            let results = [reserve(), other.join().expect("worker")];
            assert!(results.contains(&Ok(())));
            assert!(results.contains(&Err(Error::WorkLimit)));
        });
        assert_eq!(budget.used(), 1);
        assert_eq!(budget.remaining(), 0);
    }

    #[test]
    fn competing_reservations_retry_without_exceeding_the_limit() {
        let mut attempts = 0;
        let mut reservation = |used| {
            attempts += 1;
            if attempts == 1 {
                Err(1)
            } else {
                assert_eq!(used, 1);
                Ok(())
            }
        };
        assert_eq!(charge_atomic(2, 0, &mut reservation), Ok(()));
        assert_eq!(charge_atomic(1, 1, &mut reservation), Err(Error::WorkLimit));
        assert_eq!(attempts, 2);
        assert_eq!(charge_atomic(1, 0, |_| Err(1)), Err(Error::WorkLimit));
        let called = Cell::new(false);
        let mut reserve = |_| {
            called.set(true);
            Ok(())
        };
        assert_eq!(charge_atomic(1, 0, &mut reserve), Ok(()));
        assert!(called.get());
        called.set(false);
        assert_eq!(
            charge_atomic(usize::MAX, usize::MAX, reserve),
            Err(Error::WorkLimit)
        );
        assert!(!called.get());
    }
}
