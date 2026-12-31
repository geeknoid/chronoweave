use super::Timestamp;
use ::core::fmt;
use ::core::{iter::FusedIterator, ops::Bound};

/// Iterate over occurrences in a date range, up to a caller-supplied limit.
///
/// Endpoints use [`Bound`] to include or exclude each boundary.
/// Reversed windows and zero limits return no occurrences.
/// Equal endpoints return no occurrences unless both endpoints are included.
/// The iterator returns an error once, then stops.
/// The window itself does not allocate.
pub struct Window<I: Iterator> {
    iterator: I,
    lower: Bound<Timestamp>,
    upper: Bound<Timestamp>,
    remaining: usize,
    clock: fn(&I::Item) -> Option<Timestamp>,
    done: bool,
}

impl<I: Iterator> Window<I> {
    #[cfg(any(feature = "cron", feature = "rrule"))]
    pub(crate) fn new(
        iterator: I,
        lower: Bound<Timestamp>,
        upper: Bound<Timestamp>,
        limit: usize,
        clock: fn(&I::Item) -> Option<Timestamp>,
    ) -> Self {
        let done = match (lower, upper) {
            (Bound::Included(a), Bound::Included(b)) => a > b,
            (Bound::Included(a) | Bound::Excluded(a), Bound::Included(b) | Bound::Excluded(b)) => {
                a >= b
            }
            _ => false,
        };
        Self {
            iterator,
            lower,
            upper,
            remaining: limit,
            clock,
            done,
        }
    }
}

impl<I: Iterator> fmt::Debug for Window<I> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Window")
            .field("lower", &self.lower)
            .field("upper", &self.upper)
            .field("remaining", &self.remaining)
            .field("done", &self.done)
            .finish_non_exhaustive()
    }
}

impl<I: Iterator> Iterator for Window<I> {
    type Item = I::Item;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done || self.remaining == 0 {
            return None;
        }
        for item in self.iterator.by_ref() {
            let Some(instant) = (self.clock)(&item) else {
                self.done = true;
                return Some(item);
            };
            if match self.lower {
                Bound::Included(t) => instant < t,
                Bound::Excluded(t) => instant <= t,
                Bound::Unbounded => false,
            } {
                continue;
            }
            if match self.upper {
                Bound::Included(t) => instant > t,
                Bound::Excluded(t) => instant >= t,
                Bound::Unbounded => false,
            } {
                self.done = true;
                return None;
            }
            self.remaining -= 1;
            return Some(item);
        }
        self.done = true;
        None
    }
}

impl<I: Iterator> FusedIterator for Window<I> {}

#[cfg(all(test, any(feature = "cron", feature = "rrule")))]
mod tests {
    use super::{Bound, Timestamp, Window};
    use crate::core::ResolveError;

    fn clock(value: &Result<Timestamp, ResolveError>) -> Option<Timestamp> {
        value.as_ref().ok().copied()
    }

    #[test]
    fn empty_and_exhausted_windows_never_poll_the_source_again() {
        use ::core::{cell::Cell, iter};
        use std::format;
        let polls = Cell::new(0);
        for (lower, upper) in [
            (Bound::Excluded(Timestamp(1)), Bound::Included(Timestamp(1))),
            (Bound::Included(Timestamp(1)), Bound::Excluded(Timestamp(1))),
            (Bound::Excluded(Timestamp(1)), Bound::Excluded(Timestamp(1))),
            (Bound::Included(Timestamp(2)), Bound::Excluded(Timestamp(1))),
            (Bound::Unbounded, Bound::Included(Timestamp(0))),
            (Bound::Unbounded, Bound::Unbounded),
        ] {
            polls.set(0);
            let mut readings = [None, Some(Ok(Timestamp(1)))].into_iter();
            let iterator = iter::from_fn(|| {
                polls.set(polls.get() + 1);
                readings.next().flatten()
            });
            let mut window = Window::new(iterator, lower, upper, 2, clock);
            assert_eq!(window.next(), None);
            let count = polls.get();
            assert_eq!(window.next(), None);
            assert_eq!(polls.get(), count);
            if !matches!(lower, Bound::Unbounded) {
                assert_eq!(count, 0);
            }
        }
        let mut window = Window::new(
            [Ok(Timestamp(2)), Ok(Timestamp(0))].into_iter(),
            Bound::Unbounded,
            Bound::Included(Timestamp(1)),
            2,
            clock,
        );
        assert_eq!(window.next(), None);
        assert_eq!(window.next(), None);
        assert_eq!(
            format!("{window:?}"),
            "Window { lower: Unbounded, upper: Included(Timestamp(1)), remaining: 2, done: true, .. }"
        );
    }

    #[test]
    fn windows_filter_history_enforce_each_endpoint_and_fuse_errors() {
        let values = [Ok(Timestamp(0)), Ok(Timestamp(1)), Ok(Timestamp(2))];
        for (lower, upper, limit, input, expected) in [
            (
                Bound::Included(Timestamp(1)),
                Bound::Included(Timestamp(2)),
                3,
                values,
                &[Ok(Timestamp(1)), Ok(Timestamp(2))][..],
            ),
            (
                Bound::Included(Timestamp(1)),
                Bound::Excluded(Timestamp(2)),
                3,
                values,
                &[Ok(Timestamp(1))][..],
            ),
            (
                Bound::Excluded(Timestamp(1)),
                Bound::Included(Timestamp(1)),
                3,
                values,
                &[][..],
            ),
            (
                Bound::Excluded(Timestamp(0)),
                Bound::Included(Timestamp(1)),
                3,
                values,
                &[Ok(Timestamp(1))][..],
            ),
            (
                Bound::Unbounded,
                Bound::Unbounded,
                1,
                values,
                &[values[0]][..],
            ),
            (Bound::Unbounded, Bound::Unbounded, 0, values, &[][..]),
            (
                Bound::Included(Timestamp(2)),
                Bound::Included(Timestamp(1)),
                3,
                values,
                &[][..],
            ),
            (
                Bound::Unbounded,
                Bound::Unbounded,
                3,
                [Err(ResolveError::OutOfRange), values[1], values[2]],
                &[Err(ResolveError::OutOfRange)][..],
            ),
            (Bound::Unbounded, Bound::Unbounded, 3, values, &values[..]),
        ] {
            let mut window = Window::new(input.into_iter(), lower, upper, limit, clock);
            for value in expected {
                assert_eq!(window.next(), Some(*value));
            }
            assert_eq!(window.next(), None);
            assert_eq!(window.next(), None);
        }
    }
}
