use super::{Dialect, Schedule};
use crate::core::{
    CALENDAR_PERIOD, CivilDate, CivilDateTime, MAX_CIVIL, MIN_CIVIL, Policies, ResolveError,
    TimeZoneResolver, Timestamp, Window, days_in_month, resolve,
};
use ::core::{
    fmt,
    iter::FusedIterator,
    ops::{Bound, RangeBounds},
};

#[cfg(test)]
use tests::record_calendar_visit;

#[cfg(not(test))]
#[inline(always)]
fn record_calendar_visit() {}

impl Schedule {
    /// Find the last local clock reading that matches at or before `local`.
    ///
    /// This query does not convert timezones.
    /// Returns `None` when no earlier match exists within the supported calendar or for `@reboot`.
    #[must_use]
    pub fn previous_matching(&self, local: CivilDateTime) -> Option<CivilDateTime> {
        if self.reboot {
            return None;
        }
        if let Some(second) = self.second.previous(local.second())
            && self.minute.contains(local.minute())
            && self.hour.contains(local.hour())
            && self.years.contains(local.year())
            && self.month.contains(local.month())
            && self.days.matches(local.date())
        {
            record_calendar_visit();
            return Some(compiled_clock(
                local.date(),
                local.hour(),
                local.minute(),
                second,
            ));
        }
        let deadline = if self.years.explicit || self.dialect == Dialect::AwsEventBridge {
            MIN_CIVIL
        } else {
            local.unix_seconds().saturating_sub(CALENDAR_PERIOD)
        };
        let month_only = self.days.month_only();
        let mut date = local.date();
        loop {
            record_calendar_visit();
            let year = self.years.previous(date.year())?;
            if year != date.year() {
                date = last_date(year, 12);
            }
            let Some(month) = self.month.previous(date.month()) else {
                // #[gamma::skip(stmt.delete_assign, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
                date = CivilDate::new(date.year() - 1, 12, 31).ok()?;
                continue;
            };
            if month != date.month() {
                date = last_date(date.year(), month);
            }
            if
            // #[gamma::skip(relational.lt_to_le, tag = "equivalent", reason = "An implicit calendar cannot first match only at the repeated-cycle endpoint; explicit searches use midnight at the civil minimum.")]
            date.unix_days() *
                // #[gamma::skip(literal.int_decrement, tag = "equivalent", reason = "This conservative date cutoff changes only the repeated-cycle tail or dates below the supported minimum; the exact candidate cutoff remains unchanged.")]
                86_400 +
                // #[gamma::skip(literal.int_decrement, literal.int_increment, literal.int_to_one, literal.int_to_zero, tag = "equivalent", reason = "Changing the day-end estimate affects only an empty repeated-cycle tail; explicit searches still admit every representable date.")]
                86_399
                < deadline
            {
                return None;
            }
            if month_only {
                let Some(day) = self.days.previous_month_day(date) else {
                    // #[gamma::skip(stmt.delete_assign, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
                    date = if date.month() == 1 {
                        CivilDate::new(date.year() - 1, 12, 31).ok()?
                    } else {
                        last_date(date.year(), date.month() - 1)
                    };
                    continue;
                };
                // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "The month-day bitmask already restricts day to the actual length of this validated month.")]
                date = CivilDate::new(date.year(), date.month(), day).ok()?;
            }
            if month_only || self.days.matches(date) {
                let floor = if date == local.date() {
                    local
                } else {
                    compiled_clock(date, 23, 59, 59)
                };
                let mut hour = self.hour.previous(floor.hour());
                while let Some(h) = hour {
                    let mut minute = self.minute.previous(if h == floor.hour() {
                        floor.minute()
                    } else {
                        // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "Validated minute masks have no bit sixty.")]
                        59
                    });
                    while let Some(m) = minute {
                        if let Some(s) =
                            self.second
                                .previous(if h == floor.hour() && m == floor.minute() {
                                    floor.second()
                                } else {
                                    // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "Validated second masks have no bit sixty.")]
                                    59
                                })
                        {
                            let found = compiled_clock(date, h, m, s);
                            return (found.unix_seconds() >= deadline).then_some(found);
                        }
                        // #[gamma::skip(literal.int_decrement, stmt.delete_assign, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
                        minute = m.checked_sub(1).and_then(|v| self.minute.previous(v));
                    }
                    // #[gamma::skip(literal.int_decrement, stmt.delete_assign, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
                    hour = h.checked_sub(1).and_then(|v| self.hour.previous(v));
                }
            }
            // #[gamma::skip(expr.increment, literal.int_decrement, stmt.delete_assign, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
            date = date.checked_add_days(-1)?;
        }
    }

    /// Last scheduled instant strictly before `before`.
    ///
    /// Use this query to display the previous scheduled run or inspect a missed run.
    /// The result respects the supplied gap and fold policies.
    /// The query does not allocate or store the forward occurrence history.
    /// Returns `None` when no earlier occurrence remains within the supported calendar or for `@reboot`.
    ///
    /// This example inspects the previous daily run, excluding the query boundary:
    ///
    /// ```
    /// use chronoweave::{
    ///     core::{CivilDateTime, Policies, Timestamp, Utc},
    ///     cron::{Dialect, Schedule},
    /// };
    ///
    /// let schedule = Schedule::parse("0 0 * * *", Dialect::Vixie)?;
    /// let boundary = Timestamp(CivilDateTime::new(2024, 1, 2, 0, 0, 0)?.unix_seconds());
    /// let previous = Timestamp(CivilDateTime::new(2024, 1, 1, 0, 0, 0)?.unix_seconds());
    /// assert_eq!(schedule.previous_before(boundary, &Utc, Policies::default())?, Some(previous));
    /// assert_eq!(schedule.previous_at_or_before(boundary, &Utc, Policies::default())?, Some(boundary));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// Returns resolver failures and rejects invalid offset bounds or resolutions.
    pub fn previous_before<Z: TimeZoneResolver + ?Sized>(
        &self,
        before: Timestamp,
        zone: &Z,
        policies: Policies,
    ) -> Result<Option<Timestamp>, ResolveError> {
        if self.reboot {
            return Ok(None);
        }
        let (mut min, mut max) = zone.offset_bounds();
        if min > max {
            return Err(ResolveError::InvalidResolution);
        }
        let global = (min, max);
        if min != max
            && let Ok(local) = zone.local_at(Timestamp(before.0.saturating_sub(1)))
            && let Some(candidate) = self.previous_matching(local)
            && let Ok(resolved) = resolve(zone, candidate, policies)
            && let Some(lower) = resolved
                .into_iter()
                .flatten()
                .filter(|instant| *instant < before)
                .max()
        {
            let lookback = if policies.gap == crate::core::GapPolicy::ShiftForward {
                Timestamp(lower.0.saturating_sub(i64::from(max) - i64::from(min)))
            } else {
                lower
            };
            if let Ok((low, high)) = zone.offset_bounds_in(lookback..=before) {
                (min, max) = (low <= high && low >= min && high <= max)
                    .then_some((low, high))
                    .ok_or(ResolveError::InvalidResolution)?;
            }
        }
        // #[gamma::skip(iter.min_to_max, tag = "timeout", reason = "Campaign e1ef05142793 timed out after replacing the civil upper clamp with a search from the calendar maximum.")]
        let wall = before
            .0
            .saturating_add(i64::from(max))
            .saturating_sub(1)
            .min(MAX_CIVIL);
        if wall < MIN_CIVIL {
            return Ok(None);
        }
        let mut floor = bounded_civil(wall);
        if global == (0, 0) && zone.guarantees_utc() {
            return Ok(self
                .previous_matching(floor)
                .map(|local| Timestamp(local.unix_seconds())));
        }
        let mut best = None;
        while let Some(local) = self.previous_matching(floor) {
            // #[gamma::skip(cond.always_false, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
            if best.is_some_and(|t: Timestamp| {
                // #[gamma::skip(arith.add_to_mul, relational.lt_to_gt, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
                i128::from(local.unix_seconds()) < i128::from(t.0) + i128::from(min)
            }) {
                // #[gamma::skip(loop.break_to_continue, loop.delete_break, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
                break;
            }
            for instant in resolve(zone, local, policies)?.into_iter().flatten() {
                let offset = i128::from(local.unix_seconds()) - i128::from(instant.0);
                if offset < i128::from(global.0) || offset > i128::from(global.1) {
                    return Err(ResolveError::InvalidResolution);
                }
                // #[gamma::skip(logical.and_remove_right, tag = "timeout", reason = "Campaign 9f696e7b3cd0 timed out when older matches repeatedly replaced the best instant and prevented the search cutoff.")]
                if instant < before
                    && best.is_none_or(|old|
                    // #[gamma::skip(relational.gt_to_ge, tag = "equivalent", reason = "Replacing the best Timestamp with an equal Timestamp leaves the returned value unchanged.")]
                    instant > old)
                {
                    best = Some(instant);
                }
            }
            if
            // #[gamma::skip(logical.and_remove_right, tag = "equivalent", reason = "A validated constant-offset interval always resolves its first matching civil time to an instant before the strict bound.")]
            min == max && best.is_some() {
                // #[gamma::skip(loop.break_to_continue, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
                break;
            }
            // #[gamma::skip(expr.increment, literal.int_decrement, unary.remove_neg, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
            let Some(previous) = local.checked_add_seconds(-1) else {
                // #[gamma::skip(loop.break_to_continue, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
                break;
            };
            // #[gamma::skip(stmt.delete_assign, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
            floor = previous;
        }
        Ok(best)
    }

    /// Last scheduled instant at or before `at`.
    ///
    /// # Errors
    /// Returns the same resolver errors as [`Self::previous_before`].
    pub fn previous_at_or_before<Z: TimeZoneResolver + ?Sized>(
        &self,
        at: Timestamp,
        zone: &Z,
        policies: Policies,
    ) -> Result<Option<Timestamp>, ResolveError> {
        self.previous_before(Timestamp(at.0.saturating_add(1)), zone, policies)
    }

    /// Iterate backward from an excluded UTC boundary.
    ///
    /// Instants decrease strictly. The cursor returns an error once, then stops.
    ///
    /// ```
    /// use chronoweave::{
    ///     core::{Policies, Timestamp, Utc},
    ///     cron::{Dialect, Schedule},
    /// };
    /// let schedule = Schedule::parse("* * * * *", Dialect::Vixie)?;
    /// let times: Result<Vec<_>, _> = schedule
    ///     .reverse_cursor(Timestamp(180), &Utc, Policies::default()).take(3).collect();
    /// assert_eq!(times?, [Timestamp(120), Timestamp(60), Timestamp(0)]);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub const fn reverse_cursor<'a, Z: TimeZoneResolver + ?Sized>(
        &'a self,
        before: Timestamp,
        zone: &'a Z,
        policies: Policies,
    ) -> ReverseCursor<'a, Z> {
        ReverseCursor {
            schedule: self,
            zone,
            before,
            policies,
            done: false,
        }
    }

    /// Iterate backward, including the initial UTC boundary if it matches.
    pub const fn reverse_cursor_inclusive<'a, Z: TimeZoneResolver + ?Sized>(
        &'a self,
        at: Timestamp,
        zone: &'a Z,
        policies: Policies,
    ) -> ReverseCursor<'a, Z> {
        self.reverse_cursor(Timestamp(at.0.saturating_add(1)), zone, policies)
    }

    /// Return scheduled UTC instants in a date range, up to `limit` results.
    ///
    /// Use [`Bound::Included`] or [`Bound::Excluded`] to select each boundary's inclusion.
    /// Reversed windows and zero limits return no occurrences.
    /// Equal endpoints return no occurrences unless both endpoints are included.
    /// The iterator returns resolver errors once, then stops.
    /// The query does not allocate.
    pub fn between<'a, Z: TimeZoneResolver + ?Sized>(
        &'a self,
        range: impl RangeBounds<Timestamp>,
        limit: usize,
        zone: &'a Z,
        policies: Policies,
    ) -> Window<super::Cursor<'a, Z>> {
        let lower = range.start_bound().cloned();
        let upper = range.end_bound().cloned();
        let after = match lower {
            Bound::Included(t) => Timestamp(t.0.saturating_sub(1)),
            Bound::Excluded(t) => t,
            Bound::Unbounded => Timestamp(
                // #[gamma::skip(expr.increment, tag = "equivalent", reason = "Both integer-minimum bounds clamp to the same much later civil minimum.")]
                i64::MIN,
            ),
        };
        Window::new(
            self.cursor(after, zone, policies),
            lower,
            upper,
            limit,
            |value| value.as_ref().ok().copied(),
        )
    }
}

/// Iterate over scheduled UTC instants in strictly decreasing order.
///
/// The cursor removes duplicate instants and stops after exhaustion or its first error.
/// It does not allocate.
pub struct ReverseCursor<'a, Z: TimeZoneResolver + ?Sized> {
    schedule: &'a Schedule,
    zone: &'a Z,
    before: Timestamp,
    policies: Policies,
    done: bool,
}

impl<Z: TimeZoneResolver + ?Sized> fmt::Debug for ReverseCursor<'_, Z> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReverseCursor")
            .field("before", &self.before)
            .field("done", &self.done)
            .finish_non_exhaustive()
    }
}
impl<Z: TimeZoneResolver + ?Sized> Iterator for ReverseCursor<'_, Z> {
    type Item = Result<Timestamp, ResolveError>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        match self
            .schedule
            .previous_before(self.before, self.zone, self.policies)
        {
            Ok(Some(t)) => {
                self.before = t;
                Some(Ok(t))
            }
            Ok(None) => {
                self.done = true;
                None
            }
            Err(e) => {
                self.done = true;
                Some(Err(e))
            }
        }
    }
}
impl<Z: TimeZoneResolver + ?Sized> FusedIterator for ReverseCursor<'_, Z> {}

fn last_date(year: i32, month: u8) -> CivilDate {
    CivilDate::new(year, month, days_in_month(year, month))
        .expect("compiled years and months are calendar bounded")
}

fn compiled_clock(date: CivilDate, hour: u8, minute: u8, second: u8) -> CivilDateTime {
    CivilDateTime::from_date(date, hour, minute, second).expect("compiled clock fields are valid")
}

fn bounded_civil(seconds: i64) -> CivilDateTime {
    CivilDateTime::from_unix_seconds(seconds).expect("wall clock was bounded to the calendar")
}

#[cfg(test)]
mod tests {
    use super::{CivilDateTime, Dialect, Schedule};
    use crate::cron::days::tests::{day_queries, reset_day_queries};
    use core::cell::Cell;
    use std::thread_local;

    thread_local! {
        static VISITS: Cell<usize> = const { Cell::new(0) };
        static LIMIT: Cell<usize> = const { Cell::new(usize::MAX) };
    }

    pub(super) fn record_calendar_visit() {
        VISITS.set(VISITS.get() + 1);
        assert!(
            VISITS.get() <= LIMIT.get(),
            "reverse search exceeded its calendar bound"
        );
    }

    #[test]
    fn impossible_reverse_dates_stop_after_one_gregorian_cycle() {
        let schedule = Schedule::parse("0 0 30 FEB *", Dialect::Vixie).expect("schedule");
        let start = CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("start");
        VISITS.set(0);
        LIMIT.set(900);
        assert_eq!(schedule.previous_matching(start), None);
        LIMIT.set(usize::MAX);
        assert!((1..=900).contains(&VISITS.get()));
    }

    #[test]
    fn a_fixed_offset_reverse_match_needs_no_second_calendar_search() {
        use crate::core::{FixedOffset, Policies, TimeZoneResolver, Timestamp, Utc};
        let schedule = Schedule::parse("* * * * * *", Dialect::Vixie).expect("schedule");
        let start = CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("start");
        let offset = FixedOffset::new(1).expect("offset");
        for (zone, shift) in [(&Utc as &dyn TimeZoneResolver, 0), (&offset, 1)] {
            VISITS.set(0);
            let expected = Timestamp(start.unix_seconds() - shift);
            assert_eq!(
                schedule.previous_before(Timestamp(expected.0 + 1), zone, Policies::default()),
                Ok(Some(expected))
            );
            assert_eq!(VISITS.get(), 1);
        }
    }
    #[test]
    fn reverse_month_days_skip_nonmatching_dates_like_forward_searches() {
        let boundary = CivilDateTime::new(2025, 1, 1, 0, 0, 0).expect("date");
        let leap = Schedule::parse("0 0 29 2 *", Dialect::Vixie).expect("schedule");
        reset_day_queries();
        assert_eq!(
            leap.previous_matching(boundary),
            Some(CivilDateTime::new(2024, 2, 29, 0, 0, 0).expect("date"))
        );
        assert_eq!(day_queries(), 0);
        reset_day_queries();
        assert_eq!(
            leap.next_matching(boundary),
            Some(CivilDateTime::new(2028, 2, 29, 0, 0, 0).expect("date"))
        );
        assert_eq!(day_queries(), 0);
        let impossible = Schedule::parse("0 0 30 2 *", Dialect::Vixie).expect("schedule");
        reset_day_queries();
        assert_eq!(impossible.previous_matching(boundary), None);
        assert_eq!(day_queries(), 0);
        assert_eq!(impossible.next_matching(boundary), None);
        assert_eq!(day_queries(), 0);
    }
}
