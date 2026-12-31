use crate::core::{CivilDateTime, LocalResolution, ResolveError, TimeZoneResolver, Timestamp};
use ::jiff::{
    Timestamp as JiffTimestamp,
    civil::DateTime,
    tz::{AmbiguousOffset, Offset, TimeZone, TimeZoneTransition},
};
#[cfg(test)]
use tests::record_gap_transition;

#[cfg(not(test))]
#[inline(always)]
fn record_gap_transition() {}

/// Reuse a Jiff timezone to resolve local readings and run recurrence queries.
#[derive(Clone, Debug)]
pub struct JiffResolver {
    zone: TimeZone,
    bounds: (i32, i32),
}

crate::core::resolver_methods!(JiffResolver);

impl From<TimeZone> for JiffResolver {
    fn from(zone: TimeZone) -> Self {
        Self::from_timezone(zone)
    }
}

impl JiffResolver {
    /// Look up an IANA timezone name once using Jiff's configured database.
    ///
    /// # Errors
    /// Returns Jiff's lookup error for an unknown or unavailable timezone.
    pub fn new(name: impl AsRef<str>) -> Result<Self, ::jiff::Error> {
        TimeZone::get(name.as_ref()).map(Self::from_timezone)
    }

    /// Use an already loaded timezone, without database lookup.
    #[must_use]
    pub fn from_timezone(zone: TimeZone) -> Self {
        let initial = zone.to_offset(JiffTimestamp::MIN).seconds();
        let mut bounds = (initial, initial);
        // Include every representable transition, including recurring POSIX
        // rules beyond the TZif table. Construction pays this cost only once.
        for transition in Self::following(&zone, JiffTimestamp::MIN) {
            let offset = transition.offset().seconds();
            bounds.0 = bounds.0.min(offset);
            bounds.1 = bounds.1.max(offset);
        }
        Self { zone, bounds }
    }

    fn gap(
        &self,
        wall: i64,
        before_offset: i32,
        after_offset: i32,
    ) -> Result<LocalResolution, ResolveError> {
        if before_offset >= after_offset {
            return Err(ResolveError::InvalidResolution);
        }
        // The post-transition offset maps a skipped reading to a UTC instant
        // strictly before the transition, even for full-day date-line jumps.
        let earlier = timestamp(wall - i64::from(after_offset))?;
        let latest = wall - i64::from(before_offset);
        for transition in Self::following(&self.zone, earlier) {
            // #[gamma::skip(call_result.default, tag = "equivalent", reason = "The counter call still executes and its unit result is already the default.")]
            record_gap_transition();
            let after = transition.timestamp().as_second();
            if after > latest {
                break;
            }
            let before = after - 1;
            // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "Following whole-second transitions strictly exceed the already representable earlier timestamp, so after minus one second remains representable.")]
            if self.zone.to_offset(timestamp(before)?).seconds() != before_offset
                || transition.offset().seconds() != after_offset
            {
                continue;
            }
            local_from_offset(before, before_offset)?;
            // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "Jiff timestamps reserve room for every valid offset. The positive offset jump and validated before-local value also guarantee the after-local lower calendar bound.")]
            local_from_offset(
                after,
                // #[gamma::skip(expr.decrement, tag = "equivalent", reason = "The validated before-local reading and positive offset jump leave at least two seconds above the civil minimum; subtracting one cannot invalidate the otherwise ignored after-local reading.")]
                after_offset,
            )?;
            return Ok(LocalResolution::Gap {
                before: Timestamp(before),
                after: Timestamp(after),
            });
        }
        Err(ResolveError::InvalidResolution)
    }

    fn following(
        zone: &TimeZone,
        start: JiffTimestamp,
    ) -> impl Iterator<Item = TimeZoneTransition<'_>> {
        let mut previous = start;
        // Finite TZif tables can repeat their final transition instead of ending.
        zone.following(start).take_while(move |transition| {
            let at = transition.timestamp();
            // #[gamma::skip(relational.gt_to_ge, tag = "timeout", reason = "Recorded nontermination when a finite TZif table repeats its final transition.")]
            let increasing = at > previous;
            // #[gamma::skip(stmt.delete_assign, tag = "timeout", reason = "Recorded nontermination without advancing the transition watermark.")]
            previous = at;
            increasing
        })
    }

    #[inline]
    fn resolve_datetime(
        &self,
        wall: i64,
        datetime: Result<DateTime, ::jiff::Error>,
    ) -> Result<LocalResolution, ResolveError> {
        let dt = datetime.map_err(|_error| ResolveError::OutOfRange)?;
        self.resolve_offset(wall, self.zone.to_ambiguous_timestamp(dt).offset())
    }

    fn resolve_offset(
        &self,
        wall: i64,
        offset: AmbiguousOffset,
    ) -> Result<LocalResolution, ResolveError> {
        let at = |offset: Offset| {
            timestamp(wall - i64::from(offset.seconds())).map(|t| Timestamp(t.as_second()))
        };
        match offset {
            AmbiguousOffset::Unambiguous { offset } => at(offset).map(LocalResolution::Unique),
            AmbiguousOffset::Fold { before, after } => {
                let first = at(before)?;
                let second = at(after)?;
                if first == second {
                    return Err(ResolveError::InvalidResolution);
                }
                Ok(LocalResolution::Fold {
                    earlier: first.min(second),
                    later: first.max(second),
                })
            }
            AmbiguousOffset::Gap { before, after } => {
                self.gap(wall, before.seconds(), after.seconds())
            }
        }
    }
}

fn timestamp(second: i64) -> Result<JiffTimestamp, ResolveError> {
    // Reject invalid values before Jiff constructs an allocating error.
    if !(JiffTimestamp::MIN.as_second()..=JiffTimestamp::MAX.as_second()).contains(&second) {
        return Err(ResolveError::OutOfRange);
    }
    JiffTimestamp::from_second(second).map_err(|_error| ResolveError::OutOfRange)
}

fn local_from_offset(second: i64, offset: i32) -> Result<CivilDateTime, ResolveError> {
    let seconds = second
        .checked_add(i64::from(offset))
        .ok_or(ResolveError::OutOfRange)?;
    CivilDateTime::from_unix_seconds(seconds).map_err(Into::into)
}

impl TimeZoneResolver for JiffResolver {
    fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
        let instant_jiff = timestamp(instant.0)?;
        local_from_offset(instant.0, self.zone.to_offset(instant_jiff).seconds())
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_possible_wrap,
        reason = "Validated years 1..=9999 and calendar/clock fields at most 59 fit Jiff's signed inputs."
    )]
    fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        let dt = DateTime::new(
            local.year() as i16,
            local.month() as i8,
            local.day() as i8,
            local.hour() as i8,
            local.minute() as i8,
            local.second() as i8,
            // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "One nanosecond cannot change whole-second TZif/POSIX offset classification; returned instants discard fractions.")]
            0,
        );
        self.resolve_datetime(local.unix_seconds(), dt)
    }

    fn offset_bounds(&self) -> (i32, i32) {
        self.bounds
    }

    fn offset_bounds_between(
        &self,
        start: Timestamp,
        end: Timestamp,
    ) -> Result<(i32, i32), ResolveError> {
        if start > end {
            return Err(ResolveError::OutOfRange);
        }
        let start_jiff = timestamp(start.0)?;
        let initial = self.zone.to_offset(start_jiff).seconds();
        local_from_offset(start.0, initial)?;
        self.local_at(end)?;
        let mut bounds = (initial, initial);
        for transition in Self::following(&self.zone, start_jiff)
            .take_while(|transition| transition.timestamp().as_second() <= end.0)
        {
            let second = transition.timestamp().as_second();
            // Span starts catch lower-bound failures. Jiff's timestamp and offset
            // limits keep every span below the core's upper calendar bound.
            self.local_at(Timestamp(second))?;
            let offset = transition.offset().seconds();
            bounds.0 = bounds.0.min(offset);
            bounds.1 = bounds.1.max(offset);
        }
        Ok(bounds)
    }
}

#[cfg(test)]
mod tests {
    use super::{JiffResolver, JiffTimestamp, local_from_offset};
    use crate::core::{CivilDateTime, LocalResolution, ResolveError, Timestamp};
    use ::core::cell::Cell;
    use ::jiff::civil::DateTime;
    use ::jiff::tz::{AmbiguousOffset, Offset, TimeZone};
    use std::thread_local;

    thread_local! {
        static GAP_TRANSITIONS: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn record_gap_transition() {
        GAP_TRANSITIONS.set(GAP_TRANSITIONS.get() + 1);
    }

    #[test]
    fn invalid_gap_searches_stop_before_unrelated_future_transitions() {
        let zone = JiffResolver::new("America/New_York").expect("timezone");
        let wall = CivilDateTime::new(2024, 3, 10, 1, 59, 59)
            .expect("before gap")
            .unix_seconds();
        GAP_TRANSITIONS.set(0);
        assert_eq!(
            zone.gap(wall, -18_000, -14_400),
            Err(ResolveError::InvalidResolution)
        );
        assert_eq!(GAP_TRANSITIONS.get(), 1);
        for after in [-18_000, -19_000] {
            GAP_TRANSITIONS.set(0);
            assert_eq!(
                zone.gap(wall, -18_000, after),
                Err(ResolveError::InvalidResolution)
            );
            assert_eq!(GAP_TRANSITIONS.get(), 0);
        }
    }

    #[test]
    fn invalid_gap_offsets_and_collapsed_folds_are_rejected() {
        let zone = JiffResolver::new("America/New_York").expect("timezone");
        let wall = CivilDateTime::new(2024, 3, 10, 2, 30, 0)
            .expect("gap")
            .unix_seconds();
        assert_eq!(
            zone.gap(wall, -14_400, -14_400),
            Err(ResolveError::InvalidResolution)
        );
        assert_eq!(
            zone.gap(wall, -17_999, -14_400),
            Err(ResolveError::InvalidResolution)
        );
        let before_gap = CivilDateTime::new(2024, 3, 10, 1, 59, 59)
            .expect("before the gap")
            .unix_seconds();
        assert_eq!(
            zone.gap(before_gap, -18_000, -14_400),
            Err(ResolveError::InvalidResolution),
        );
        let end = CivilDateTime::new(2024, 3, 10, 3, 0, 0)
            .expect("gap end")
            .unix_seconds();
        assert_eq!(
            zone.gap(end, -18_000, -14_400),
            Err(ResolveError::InvalidResolution)
        );
        assert_eq!(
            zone.gap(end, -18_000, -12_600),
            Err(ResolveError::InvalidResolution),
        );
        let utc = JiffResolver::from_timezone(TimeZone::UTC);
        assert_eq!(utc.gap(wall, 0, 3600), Err(ResolveError::InvalidResolution));
        assert_eq!(
            utc.resolve_offset(
                wall,
                AmbiguousOffset::Fold {
                    before: Offset::ZERO,
                    after: Offset::ZERO
                }
            ),
            Err(ResolveError::InvalidResolution),
        );
        let before = Offset::from_seconds(-18_000).expect("offset");
        let after = Offset::from_seconds(-14_400).expect("offset");
        let transition = CivilDateTime::new(2024, 3, 10, 7, 0, 0)
            .expect("UTC transition")
            .unix_seconds();
        assert_eq!(
            zone.resolve_offset(wall, AmbiguousOffset::Gap { before, after }),
            Ok(LocalResolution::Gap {
                before: Timestamp(transition - 1),
                after: Timestamp(transition),
            })
        );
        assert_eq!(
            utc.resolve_offset(
                0,
                AmbiguousOffset::Unambiguous {
                    offset: Offset::ZERO
                }
            ),
            Ok(LocalResolution::Unique(Timestamp(0)))
        );
        let offset = Offset::from_seconds(-3600).expect("offset");
        for (before, after) in [(Offset::ZERO, offset), (offset, Offset::ZERO)] {
            assert_eq!(
                utc.resolve_offset(0, AmbiguousOffset::Fold { before, after }),
                Ok(LocalResolution::Fold {
                    earlier: Timestamp(0),
                    later: Timestamp(3600),
                })
            );
        }
    }

    #[test]
    fn backend_constructor_errors_and_supported_calendar_boundaries() {
        let utc = JiffResolver::from_timezone(TimeZone::UTC);
        for (year, month, day, hour) in [(2024, 2, 30, 12), (10_000, 1, 1, 0), (2024, 1, 1, 24)] {
            assert_eq!(
                utc.resolve_datetime(0, DateTime::new(year, month, day, hour, 0, 0, 0)),
                Err(ResolveError::OutOfRange)
            );
        }
        for (year, month, day) in [(1, 1, 1), (2000, 2, 29), (9999, 12, 30)] {
            let local = CivilDateTime::new(year, month, day, 12, 34, 56).expect("date");
            assert_eq!(
                utc.resolve(local),
                Ok(LocalResolution::Unique(Timestamp(local.unix_seconds())))
            );
        }
        let maximum = JiffTimestamp::MAX.as_second();
        let local = CivilDateTime::from_unix_seconds(maximum).expect("maximum");
        assert_eq!(
            utc.resolve(local),
            Ok(LocalResolution::Unique(Timestamp(maximum)))
        );
        assert_eq!(
            utc.resolve(local.checked_add_seconds(1).expect("beyond backend limit")),
            Err(ResolveError::OutOfRange)
        );
    }

    #[test]
    fn clock_arithmetic_rejects_overflow_before_civil_conversion() {
        for (second, offset) in [(i64::MAX, 1), (i64::MIN, -1)] {
            assert_eq!(
                local_from_offset(second, offset),
                Err(ResolveError::OutOfRange)
            );
        }
    }

    #[test]
    fn fold_conversion_propagates_either_native_timestamp_failure() {
        let utc = JiffResolver::from_timezone(TimeZone::UTC);
        let wall = JiffTimestamp::MAX.as_second() + 1;
        for (before, after) in [(-3600, -7200), (3600, 0)] {
            assert_eq!(
                utc.resolve_offset(
                    wall,
                    AmbiguousOffset::Fold {
                        before: Offset::from_seconds(before).expect("offset"),
                        after: Offset::from_seconds(after).expect("offset"),
                    },
                ),
                Err(ResolveError::OutOfRange),
            );
        }
    }
}
