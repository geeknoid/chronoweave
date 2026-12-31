use crate::core::{CivilDateTime, LocalResolution, ResolveError, TimeZoneResolver, Timestamp};
use ::chrono::{DateTime, LocalResult, NaiveDateTime, Offset, TimeZone, Utc};
use chrono_tz::{IANA_TZDB_VERSION, ParseError, Tz};

// Certificate for chrono-tz 0.10.4's complete 2025b transition data.
// Offset-changing transitions are at least 601200 seconds apart in every zone.
const CERTIFICATE_VERSION: &str = "2025b";
const MIN_TRANSITION_SPACING: i64 = 601_200;
const CERTIFIED_OFFSETS: (i32, i32) = (-57_368, 54_822);

/// Reuse a `chrono-tz` timezone to resolve local readings and run recurrence queries.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ChronoResolver {
    zone: Tz,
}

crate::core::resolver_methods!(ChronoResolver);

impl From<Tz> for ChronoResolver {
    fn from(zone: Tz) -> Self {
        Self::from_timezone(zone)
    }
}

impl ChronoResolver {
    /// Parse an IANA timezone name once against the compiled timezone database.
    ///
    /// # Errors
    /// Returns a parse error for an unknown timezone name.
    pub fn new(name: impl AsRef<str>) -> Result<Self, ParseError> {
        name.as_ref().parse().map(Self::from_timezone)
    }

    /// Use an already parsed timezone.
    #[must_use]
    pub const fn from_timezone(zone: Tz) -> Self {
        Self { zone }
    }

    fn local_result(self, wall: i64) -> Result<LocalResult<DateTime<Tz>>, ResolveError> {
        let local = naive(wall)?;
        Ok(self.zone.from_local_datetime(&local))
    }

    fn gap_side(
        self,
        local: CivilDateTime,
        before: bool,
        version: &str,
    ) -> Result<i64, ResolveError> {
        if version == CERTIFICATE_VERSION {
            // The certified offsets bracket exactly one transition in UTC.
            let offset = if before {
                CERTIFIED_OFFSETS.1
            } else {
                CERTIFIED_OFFSETS.0
            };
            return Ok(local.unix_seconds() - i64::from(offset));
        }
        find_gap_side(local.unix_seconds(), before, |probe| {
            self.local_result(probe)
        })
    }

    fn offset_at(self, second: i64) -> Result<i32, ResolveError> {
        Ok(self
            .zone
            .offset_from_utc_datetime(&naive(second)?)
            .fix()
            .local_minus_utc())
    }

    fn gap(self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        self.gap_for_version(local, IANA_TZDB_VERSION)
    }

    fn gap_for_version(
        self,
        local: CivilDateTime,
        version: &str,
    ) -> Result<LocalResolution, ResolveError> {
        find_gap(
            local,
            |before| self.gap_side(local, before, version),
            |second| self.offset_at(second),
            |instant| self.local_at(instant),
        )
    }
}

fn find_gap(
    local: CivilDateTime,
    mut side: impl FnMut(bool) -> Result<i64, ResolveError>,
    mut offset: impl FnMut(i64) -> Result<i32, ResolveError>,
    mut local_at: impl FnMut(Timestamp) -> Result<CivilDateTime, ResolveError>,
) -> Result<LocalResolution, ResolveError> {
    let wall = local.unix_seconds();
    let mut low = side(true)?;
    let mut high = side(false)?;
    let old_offset = offset(low)?;
    if low >= high || offset(high)? <= old_offset {
        return Err(ResolveError::InvalidResolution);
    }
    // Find the adjacent UTC seconds, not shifted interpretations of the wall time.
    while
    // #[gamma::skip(arith.sub_to_add, relational.gt_to_ge, literal.int_decrement, tag = "timeout", reason = "Confirmed nonterminating bracket search in the mutation campaign.")]
    high - low > 1 {
        let middle = low
            // #[gamma::skip(arith.div_to_rem, arith.sub_to_div, literal.int_decrement, literal.int_increment, tag = "timeout", reason = "Confirmed nonterminating midpoint search in the mutation campaign.")]
            + (high - low) / 2;
        if offset(middle)? == old_offset {
            // #[gamma::skip(stmt.delete_assign, tag = "timeout", reason = "Confirmed stalled lower bracket in the mutation campaign.")]
            low = middle;
        } else {
            // #[gamma::skip(stmt.delete_assign, tag = "timeout", reason = "Confirmed stalled upper bracket in the mutation campaign.")]
            high = middle;
        }
    }
    let start = local_at(Timestamp(low))?.unix_seconds() + 1;
    let end = local_at(Timestamp(high))?.unix_seconds();
    if wall < start || wall >= end {
        return Err(ResolveError::InvalidResolution);
    }
    Ok(LocalResolution::Gap {
        before: Timestamp(low),
        after: Timestamp(high),
    })
}

fn naive(second: i64) -> Result<NaiveDateTime, ResolveError> {
    DateTime::<Utc>::from_timestamp(
        second,
        // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "One nanosecond cannot change whole-second chrono-tz offset classification; returned instants discard fractions.")]
        0,
    )
    .map(|dt| dt.naive_utc())
    .ok_or(ResolveError::OutOfRange)
}

fn find_gap_side(
    wall: i64,
    before: bool,
    mut local_result: impl FnMut(i64) -> Result<LocalResult<DateTime<Tz>>, ResolveError>,
) -> Result<i64, ResolveError> {
    // Search civil readings, not UTC. Offset magnitudes bound gaps to 48 hours.
    let mut distance = 1_i64;
    loop {
        let probe = wall
            .checked_add(if before { -distance } else { distance })
            .ok_or(ResolveError::OutOfRange)?;
        match local_result(probe)? {
            LocalResult::Single(t) => return Ok(t.timestamp()),
            LocalResult::Ambiguous(first, second) => {
                return Ok(if before {
                    first.timestamp().max(second.timestamp())
                } else {
                    first.timestamp().min(second.timestamp())
                });
            }
            LocalResult::None => {}
        }
        // #[gamma::skip(cond.always_false, literal.int_decrement, literal.int_increment, literal.int_to_zero, tag = "outofmem", reason = "Recorded 512 MiB exhaustion after disabling the bounded gap probe.")]
        if distance == 172_800 {
            return Err(ResolveError::InvalidResolution);
        }
        // #[gamma::skip(stmt.delete_assign, arith.mul_to_div, literal.int_decrement, literal.int_to_zero, literal.int_to_one, tag = "resource-limit", reason = "Confirmed timeout or 512 MiB exhaustion in the gap probe campaign.")]
        distance = (distance * 2).min(
            // #[gamma::skip(literal.int_increment, tag = "outofmem", reason = "Recorded 512 MiB exhaustion when the probe cannot reach its stop value.")]
            172_800,
        );
    }
}

fn local_from_offset(second: i64, offset: i32) -> Result<CivilDateTime, ResolveError> {
    let local = second
        .checked_add(i64::from(offset))
        .ok_or(ResolveError::OutOfRange)?;
    CivilDateTime::from_unix_seconds(local).map_err(Into::into)
}

fn offset_difference(local: CivilDateTime, instant: Timestamp) -> Result<i32, ResolveError> {
    let difference = local
        .unix_seconds()
        .checked_sub(instant.0)
        .ok_or(ResolveError::OutOfRange)?;
    i32::try_from(difference).map_err(|_error| ResolveError::OutOfRange)
}

fn resolve_result(
    result: LocalResult<DateTime<Tz>>,
    gap: impl FnOnce() -> Result<LocalResolution, ResolveError>,
) -> Result<LocalResolution, ResolveError> {
    match result {
        LocalResult::Single(t) => Ok(LocalResolution::Unique(Timestamp(t.timestamp()))),
        LocalResult::Ambiguous(first, second) => {
            let first = Timestamp(first.timestamp());
            let second = Timestamp(second.timestamp());
            if first == second {
                return Err(ResolveError::InvalidResolution);
            }
            Ok(LocalResolution::Fold {
                earlier: first.min(second),
                later: first.max(second),
            })
        }
        LocalResult::None => gap(),
    }
}

impl TimeZoneResolver for ChronoResolver {
    fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
        local_from_offset(instant.0, self.offset_at(instant.0)?)
    }

    fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "Validated core civil years 1..9999 are strictly inside Chrono's representable naive datetime range.")]
        resolve_result(self.local_result(local.unix_seconds())?, || self.gap(local))
    }

    fn offset_bounds(&self) -> (i32, i32) {
        global_bounds(self.zone, IANA_TZDB_VERSION)
    }

    fn offset_bounds_between(
        &self,
        start: Timestamp,
        end: Timestamp,
    ) -> Result<(i32, i32), ResolveError> {
        certified_interval_bounds(
            start,
            end,
            IANA_TZDB_VERSION,
            self.offset_bounds(),
            |instant| self.local_at(instant),
        )
    }
}

fn global_bounds(zone: Tz, version: &str) -> (i32, i32) {
    if zone == Tz::UTC {
        (0, 0)
    } else if version == CERTIFICATE_VERSION {
        CERTIFIED_OFFSETS
    } else {
        (-86_400, 86_400)
    }
}

fn certified_interval_bounds(
    start: Timestamp,
    end: Timestamp,
    version: &str,
    wide: (i32, i32),
    mut local_at: impl FnMut(Timestamp) -> Result<CivilDateTime, ResolveError>,
) -> Result<(i32, i32), ResolveError> {
    if start > end {
        return Err(ResolveError::OutOfRange);
    }
    if version == CERTIFICATE_VERSION
        && i128::from(end.0) - i128::from(start.0) < i128::from(MIN_TRANSITION_SPACING)
    {
        let first = offset_difference(local_at(start)?, start)?;
        let last = offset_difference(local_at(end)?, end)?;
        // The certificate permits at most one offset change inside this interval.
        return Ok((first.min(last), first.max(last)));
    }
    interval_bounds(start, end, wide, local_at)
}

fn interval_bounds(
    start: Timestamp,
    end: Timestamp,
    wide: (i32, i32),
    mut local_at: impl FnMut(Timestamp) -> Result<CivilDateTime, ResolveError>,
) -> Result<(i32, i32), ResolveError> {
    if start > end {
        return Err(ResolveError::OutOfRange);
    }
    local_at(start)?;
    local_at(end)?;
    if i128::from(end.0) - i128::from(start.0) > 128 {
        return Ok(wide);
    }
    let mut bounds = (i32::MAX, i32::MIN);
    // Whole-second sampling certifies the entire short interval.
    for second in start.0..=end.0 {
        let local = local_at(Timestamp(second))?;
        let offset = offset_difference(local, Timestamp(second))?;
        bounds.0 = bounds.0.min(offset);
        bounds.1 = bounds.1.max(offset);
    }
    Ok(bounds)
}

#[cfg(test)]
mod tests {
    use super::{
        CERTIFICATE_VERSION, ChronoResolver, certified_interval_bounds, find_gap, find_gap_side,
        global_bounds, interval_bounds, local_from_offset, offset_difference, resolve_result,
    };
    use crate::core::{CivilDateTime, LocalResolution, ResolveError, Timestamp};
    use ::chrono::DateTime;
    use ::chrono::{LocalResult, TimeZone as _};
    use ::core::cell::Cell;
    use chrono_tz::Tz;
    use std::vec::Vec;

    #[test]
    fn interval_certification_samples_inclusive_short_ranges_at_the_exact_cutoff() {
        for start in [-1000, 0, 1000] {
            for span in [0, 127, 128, 129] {
                let calls = Cell::new(0);
                let result = interval_bounds(
                    Timestamp(start),
                    Timestamp(start + span),
                    (-99, 99),
                    |instant| {
                        calls.set(calls.get() + 1);
                        let offset = if instant.0 == start {
                            -2
                        } else if instant.0 == start + span {
                            3
                        } else {
                            0
                        };
                        CivilDateTime::from_unix_seconds(instant.0 + offset)
                            .map_err(|_error| ResolveError::OutOfRange)
                    },
                );
                let expected = if span > 128 {
                    (-99, 99)
                } else if span == 0 {
                    (-2, -2)
                } else {
                    (-2, 3)
                };
                assert_eq!(result, Ok(expected), "{start}, {span}");
                assert_eq!(calls.get(), if span > 128 { 2 } else { span + 3 });
            }
        }
    }

    #[test]
    fn unknown_certificate_versions_use_conservative_bounds() {
        assert_eq!(
            global_bounds(Tz::America__New_York, CERTIFICATE_VERSION),
            (-57_368, 54_822)
        );
        assert_eq!(global_bounds(Tz::UTC, "unknown"), (0, 0));
        assert_eq!(
            global_bounds(Tz::America__New_York, "unknown"),
            (-86_400, 86_400)
        );
        let local_at = |instant: Timestamp| local_from_offset(instant.0, 60);
        assert_eq!(
            certified_interval_bounds(
                Timestamp(0),
                Timestamp(129),
                "unknown",
                (-86_400, 86_400),
                local_at
            ),
            Ok((-86_400, 86_400))
        );
        assert_eq!(
            certified_interval_bounds(
                Timestamp(2),
                Timestamp(1),
                CERTIFICATE_VERSION,
                (0, 0),
                local_at
            ),
            Err(ResolveError::OutOfRange)
        );
        assert_eq!(
            certified_interval_bounds(
                Timestamp(0),
                Timestamp(1),
                CERTIFICATE_VERSION,
                (0, 60),
                |instant| if instant.0 == 1 {
                    Err(ResolveError::OutOfRange)
                } else {
                    local_at(instant)
                }
            ),
            Err(ResolveError::OutOfRange)
        );
    }

    #[test]
    fn interval_certificates_propagate_sampling_and_offset_failures() {
        let calls = Cell::new(0);
        let fail_at = Cell::new(None);
        let corrupt_at = Cell::new(None);
        let mut local_at = |instant: Timestamp| {
            let call = calls.get();
            calls.set(call + 1);
            if fail_at.get() == Some(call) {
                return Err(ResolveError::OutOfRange);
            }
            let second = if corrupt_at.get() == Some(call) {
                CivilDateTime::new(9999, 12, 31, 0, 0, 0)
                    .expect("date")
                    .unix_seconds()
            } else {
                instant.0 + 60
            };
            CivilDateTime::from_unix_seconds(second).map_err(|_error| ResolveError::OutOfRange)
        };
        for failure in 0..5 {
            calls.set(0);
            fail_at.set(Some(failure));
            assert_eq!(
                interval_bounds(Timestamp(0), Timestamp(2), (-3600, 3600), &mut local_at),
                Err(ResolveError::OutOfRange),
                "{failure}",
            );
        }
        fail_at.set(None);
        calls.set(0);
        corrupt_at.set(Some(2));
        assert_eq!(
            interval_bounds(Timestamp(0), Timestamp(2), (-3600, 3600), &mut local_at),
            Err(ResolveError::OutOfRange),
        );
        corrupt_at.set(None);
        calls.set(0);
        assert_eq!(
            interval_bounds(Timestamp(0), Timestamp(2), (-3600, 3600), &mut local_at),
            Ok((60, 60)),
        );
        assert_eq!(calls.get(), 5);
        calls.set(0);
        assert_eq!(
            interval_bounds(Timestamp(0), Timestamp(129), (-3600, 3600), &mut local_at),
            Ok((-3600, 3600)),
        );
        assert_eq!(calls.get(), 2);
        calls.set(0);
        assert_eq!(
            interval_bounds(Timestamp(2), Timestamp(0), (-3600, 3600), &mut local_at),
            Err(ResolveError::OutOfRange),
        );
        assert_eq!(calls.get(), 0);
        let start = Timestamp(0);
        let end = Timestamp(2);
        let wide = (-3600, 3600);
        let version = CERTIFICATE_VERSION;
        for endpoint in 0..2 {
            calls.set(0);
            corrupt_at.set(None);
            fail_at.set(Some(endpoint));
            assert_eq!(
                certified_interval_bounds(start, end, version, wide, &mut local_at),
                Err(ResolveError::OutOfRange)
            );
            calls.set(0);
            fail_at.set(None);
            corrupt_at.set(Some(endpoint));
            assert_eq!(
                certified_interval_bounds(start, end, version, wide, &mut local_at),
                Err(ResolveError::OutOfRange)
            );
        }
        calls.set(0);
        corrupt_at.set(None);
        assert_eq!(
            certified_interval_bounds(start, end, version, wide, &mut local_at),
            Ok((60, 60))
        );
        assert_eq!(
            certified_interval_bounds(start, Timestamp(129), "unknown", wide, &mut local_at),
            Ok(wide)
        );
        assert_eq!(
            certified_interval_bounds(end, start, version, wide, &mut local_at),
            Err(ResolveError::OutOfRange)
        );
    }

    #[test]
    fn local_result_rejects_unrepresentable_backend_seconds() {
        let zone = ChronoResolver::from_timezone(Tz::UTC);
        for second in [i64::MIN, i64::MAX] {
            assert_eq!(zone.local_result(second), Err(ResolveError::OutOfRange));
        }
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "One set of closure types covers every generic error path and transition boundary."
    )]
    fn gap_search_propagates_every_bracket_offset_and_calendar_failure() {
        let fail = Cell::new(None);
        let calls = Cell::new(0);
        let bounds = Cell::new((90, 110));
        let shift = Cell::new(3600);
        let previous_change = Cell::new(None);
        let next_change = Cell::new(None);
        let effective_offset = |second| {
            if previous_change.get().is_some_and(|at| second < at) {
                -3600
            } else if second < 100 || next_change.get().is_some_and(|at| second >= at) {
                0
            } else {
                shift.get()
            }
        };
        let checkpoint = || {
            let call = calls.get();
            calls.set(call + 1);
            if fail.get() == Some(call) {
                Err(ResolveError::OutOfRange)
            } else {
                Ok(())
            }
        };
        let mut side = |before| {
            checkpoint()?;
            Ok(if before {
                bounds.get().0
            } else {
                bounds.get().1
            })
        };
        let mut offset = |second| {
            checkpoint()?;
            Ok(effective_offset(second))
        };
        let mut local_at = |instant: Timestamp| {
            checkpoint()?;
            CivilDateTime::from_unix_seconds(instant.0 + i64::from(effective_offset(instant.0)))
                .map_err(|_error| ResolveError::OutOfRange)
        };
        let local = CivilDateTime::from_unix_seconds(1800).expect("skipped local time");
        assert_eq!(
            find_gap(local, &mut side, &mut offset, &mut local_at),
            Ok(LocalResolution::Gap {
                before: Timestamp(99),
                after: Timestamp(100),
            }),
        );
        let total = calls.get();
        for call in 0..total {
            fail.set(Some(call));
            calls.set(0);
            assert_eq!(
                find_gap(local, &mut side, &mut offset, &mut local_at),
                Err(ResolveError::OutOfRange),
                "backend call {call}",
            );
        }
        fail.set(None);
        for second in [99, 3700] {
            calls.set(0);
            assert_eq!(
                find_gap(
                    CivilDateTime::from_unix_seconds(second).expect("outside the gap"),
                    &mut side,
                    &mut offset,
                    &mut local_at,
                ),
                Err(ResolveError::InvalidResolution),
            );
        }
        shift.set(0);
        fail.set(Some(4));
        calls.set(0);
        assert_eq!(
            find_gap(local, &mut side, &mut offset, &mut local_at),
            Err(ResolveError::InvalidResolution),
        );
        fail.set(None);
        bounds.set((110, 90));
        shift.set(-3600);
        calls.set(0);
        assert_eq!(
            find_gap(
                CivilDateTime::from_unix_seconds(-1800).expect("reversed interval"),
                &mut side,
                &mut offset,
                &mut local_at,
            ),
            Err(ResolveError::InvalidResolution),
        );
        bounds.set((100, 100));
        fail.set(Some(3));
        calls.set(0);
        assert_eq!(
            find_gap(local, &mut side, &mut offset, &mut local_at),
            Err(ResolveError::InvalidResolution),
        );
        fail.set(None);
        bounds.set((90, 110));
        shift.set(3600);
        previous_change.set(Some(90));
        next_change.set(Some(111));
        bounds.set((80, 110));
        calls.set(0);
        assert_eq!(
            find_gap(local, &mut side, &mut offset, &mut local_at),
            Err(ResolveError::InvalidResolution),
        );
        bounds.set((90, 110));
        calls.set(0);
        assert_eq!(
            find_gap(local, &mut side, &mut offset, &mut local_at),
            Ok(LocalResolution::Gap {
                before: Timestamp(99),
                after: Timestamp(100),
            }),
        );
    }

    #[test]
    fn adjacent_gap_endpoints_are_probed_inclusively() {
        let wall = CivilDateTime::from_unix_seconds(100).expect("wall");
        assert_eq!(
            find_gap(
                wall,
                |before| Ok(if before { 99 } else { 100 }),
                |second| Ok(i32::from(second >= 100)),
                |instant| CivilDateTime::from_unix_seconds(instant.0 + i64::from(instant.0 >= 100))
                    .map_err(|_error| ResolveError::OutOfRange),
            ),
            Ok(LocalResolution::Gap {
                before: Timestamp(99),
                after: Timestamp(100)
            })
        );
    }

    #[test]
    fn certified_gap_bracket_matches_the_civil_search() {
        for (zone, year, month, day, hour, minute) in [
            ("America/New_York", 2024, 3, 10, 2, 0),
            ("Australia/Lord_Howe", 2024, 10, 6, 2, 29),
            ("Pacific/Apia", 2011, 12, 30, 12, 0),
        ] {
            let resolver = ChronoResolver::new(zone).expect("timezone");
            let local = CivilDateTime::new(year, month, day, hour, minute, 0).expect("gap");
            for before in [true, false] {
                let certified = resolver
                    .gap_side(local, before, CERTIFICATE_VERSION)
                    .expect("bound");
                let searched = resolver.gap_side(local, before, "unknown").expect("probe");
                let bound = if before {
                    super::CERTIFIED_OFFSETS.1
                } else {
                    super::CERTIFIED_OFFSETS.0
                };
                assert_eq!(certified, local.unix_seconds() - i64::from(bound));
                assert_ne!(certified, searched);
            }
            let expected = resolver
                .gap_for_version(local, "unknown")
                .expect("civil search");
            assert_eq!(
                resolver.gap_for_version(local, CERTIFICATE_VERSION),
                Ok(expected)
            );
        }
    }

    #[test]
    fn gap_probe_chooses_the_boundary_facing_side_of_a_fold() {
        let zone = ChronoResolver::new("America/New_York").expect("timezone");
        let local = CivilDateTime::new(2024, 11, 3, 1, 30, 0).expect("fold");
        let instant = |hour, minute, second| {
            CivilDateTime::new(2024, 11, 3, hour, minute, second)
                .expect("UTC")
                .unix_seconds()
        };
        assert_eq!(
            zone.gap_side(local, true, "unknown"),
            Ok(instant(6, 29, 59))
        );
        assert_eq!(
            zone.gap_side(local, false, "unknown"),
            Ok(instant(5, 30, 1))
        );
    }

    #[test]
    fn gap_probe_exhausts_a_broken_backend_and_checks_overflow() {
        let mut probes = Vec::new();
        let result = find_gap_side(0, false, |probe| {
            probes.push(probe);
            Ok(LocalResult::None)
        });
        assert_eq!(result, Err(ResolveError::InvalidResolution));
        assert_eq!(probes.len(), 19);
        assert_eq!(probes.last(), Some(&172_800));
        assert_eq!(
            find_gap_side(0, false, no_local_time),
            Err(ResolveError::OutOfRange)
        );
        for (wall, before) in [(i64::MAX, false), (i64::MIN, true)] {
            assert_eq!(
                find_gap_side(wall, before, no_local_time),
                Err(ResolveError::OutOfRange),
            );
        }
    }

    fn no_local_time(_probe: i64) -> Result<LocalResult<DateTime<Tz>>, ResolveError> {
        Err(ResolveError::OutOfRange)
    }

    fn no_gap() -> Result<crate::core::LocalResolution, ResolveError> {
        Err(ResolveError::OutOfRange)
    }

    #[test]
    fn invalid_gap_and_backend_fold_results_are_rejected() {
        let zone = ChronoResolver::new("America/New_York").expect("timezone");
        let local = CivilDateTime::new(2024, 3, 10, 2, 30, 0).expect("gap");
        let transition = CivilDateTime::new(2024, 3, 10, 7, 0, 0)
            .expect("UTC transition")
            .unix_seconds();
        assert_eq!(
            zone.gap(local),
            Ok(LocalResolution::Gap {
                before: Timestamp(transition - 1),
                after: Timestamp(transition),
            })
        );
        for hour in [1, 12] {
            let minute = if hour == 1 { 59 } else { 0 };
            let second = if hour == 1 { 59 } else { 0 };
            let local = CivilDateTime::new(2024, 3, 10, hour, minute, second).expect("not a gap");
            assert_eq!(zone.gap(local), Err(ResolveError::InvalidResolution));
        }
        let instant = Tz::UTC.timestamp_opt(0, 0).single().expect("epoch");
        assert_eq!(
            resolve_result(LocalResult::Ambiguous(instant, instant), no_gap),
            Err(ResolveError::InvalidResolution),
        );
        assert_eq!(
            resolve_result(LocalResult::None, no_gap),
            Err(ResolveError::OutOfRange)
        );
        assert_eq!(
            resolve_result(LocalResult::Single(instant), no_gap),
            Ok(LocalResolution::Unique(Timestamp(0)))
        );
        let second = Tz::UTC.timestamp_opt(3600, 0).single().expect("instant");
        for (first, second) in [(instant, second), (second, instant)] {
            assert_eq!(
                resolve_result(LocalResult::Ambiguous(first, second), no_gap),
                Ok(LocalResolution::Fold {
                    earlier: Timestamp(0),
                    later: Timestamp(3600),
                })
            );
        }
    }

    #[test]
    fn one_probe_callback_handles_every_backend_outcome() {
        let mode = Cell::new(0);
        let first = Tz::UTC.timestamp_opt(10, 0).single().expect("instant");
        let second = Tz::UTC.timestamp_opt(20, 0).single().expect("instant");
        let mut probe = |_| match mode.get() {
            0 => Ok(LocalResult::None),
            1 => Ok(LocalResult::Single(first)),
            2 => Ok(LocalResult::Ambiguous(first, second)),
            _ => Err(ResolveError::OutOfRange),
        };
        for (outcome, before, expected) in [
            (0, false, Err(ResolveError::InvalidResolution)),
            (1, false, Ok(10)),
            (2, true, Ok(20)),
            (2, false, Ok(10)),
            (3, false, Err(ResolveError::OutOfRange)),
        ] {
            mode.set(outcome);
            assert_eq!(find_gap_side(0, before, &mut probe), expected);
        }
        for (wall, before) in [(i64::MAX, false), (i64::MIN, true)] {
            assert_eq!(
                find_gap_side(wall, before, &mut probe),
                Err(ResolveError::OutOfRange)
            );
        }
    }

    #[test]
    fn clock_and_offset_arithmetic_checks_the_entire_input_domain() {
        let epoch = CivilDateTime::from_unix_seconds(0).expect("epoch");
        assert_eq!(local_from_offset(0, 0), Ok(epoch));
        for (second, offset) in [(i64::MAX, 1), (i64::MIN, -1)] {
            assert_eq!(
                local_from_offset(second, offset),
                Err(ResolveError::OutOfRange)
            );
        }
        for second in [i64::MIN, -i64::from(i32::MAX) - 1, i64::from(i32::MAX) + 2] {
            assert_eq!(
                offset_difference(epoch, Timestamp(second)),
                Err(ResolveError::OutOfRange)
            );
        }
    }
}
