use super::{Dialect, Schedule};
use crate::core::{CivilDateTime, Policies, Timestamp, Utc};
use ::core::cell::Cell;
use std::thread_local;

thread_local! {
    static CALENDAR_VISITS: Cell<usize> = const { Cell::new(0) };
    static CIVIL_QUERIES: Cell<usize> = const { Cell::new(0) };
    static DAY_REBUILDS: Cell<usize> = const { Cell::new(0) };
    static CALENDAR_LIMIT: Cell<usize> = const { Cell::new(usize::MAX) };
}

pub(super) fn record_civil_query() {
    CIVIL_QUERIES.with(|queries| queries.set(queries.get() + 1));
}

pub(super) fn record_calendar_visit() {
    CALENDAR_VISITS.with(|visits| {
        visits.set(visits.get() + 1);
        assert!(
            visits.get() <= CALENDAR_LIMIT.get(),
            "calendar search stopped advancing"
        );
    });
}

pub(super) fn record_day_rebuild() {
    DAY_REBUILDS.set(DAY_REBUILDS.get() + 1);
}

#[test]
fn clock_successors_never_rewind_inside_the_current_hour() {
    let floor = CivilDateTime::new(2024, 1, 1, 13, 47, 0).expect("floor");
    for (text, expected) in [
        ("7 0 13 * * *", None),
        (
            "7 0 13,14 * * *",
            CivilDateTime::new(2024, 1, 1, 14, 0, 7).ok(),
        ),
    ] {
        let schedule = Schedule::parse(text, Dialect::Vixie).expect("schedule");
        assert_eq!(schedule.clock_at_or_after(floor), expected, "{text}");
    }
}

#[test]
fn month_day_search_rebuilds_only_dates_that_actually_change() {
    let schedule = Schedule::parse("0 14 15 * *", Dialect::Vixie).expect("schedule");
    for (hour, month, rebuilds) in [(13, 1, 0), (15, 2, 1)] {
        let local = CivilDateTime::new(2024, 1, 15, hour, 0, 0).expect("start");
        DAY_REBUILDS.set(0);
        super::super::days::tests::reset_day_queries();
        assert_eq!(
            schedule.next_matching(local),
            Some(CivilDateTime::new(2024, month, 15, 14, 0, 0).expect("next")),
        );
        assert_eq!(DAY_REBUILDS.get(), rebuilds);
        assert_eq!(super::super::days::tests::day_queries(), 1);
    }
}

#[test]
fn speculative_bounds_preserve_policies_strict_order_and_inclusive_offsets() {
    use crate::core::{FoldPolicy, LocalResolution, ResolveError, TimeZoneResolver};

    struct Zone {
        local: CivilDateTime,
        earlier: Timestamp,
        later: Timestamp,
    }
    impl TimeZoneResolver for Zone {
        fn local_at(&self, _: Timestamp) -> Result<CivilDateTime, ResolveError> {
            Ok(self.local.checked_add_seconds(-1).expect("previous second"))
        }

        fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
            assert_eq!(local, self.local);
            Ok(LocalResolution::Fold {
                earlier: self.earlier,
                later: self.later,
            })
        }

        fn offset_bounds(&self) -> (i32, i32) {
            (0, 3600)
        }
    }
    let schedule = Schedule::parse("* * * * * *", Dialect::Vixie).expect("schedule");
    for year in [1969, 2024] {
        let local = CivilDateTime::new(year, 1, 1, 1, 0, 0).expect("local");
        let zone = Zone {
            local,
            earlier: Timestamp(local.unix_seconds() - 3600),
            later: Timestamp(local.unix_seconds()),
        };
        let before = Timestamp(zone.earlier.0 - 1);
        for (fold, expected) in [
            (FoldPolicy::Earlier, zone.earlier),
            (FoldPolicy::Later, zone.later),
            (FoldPolicy::Both, zone.earlier),
        ] {
            let policies = Policies {
                fold,
                ..Policies::default()
            };
            assert_eq!(
                schedule.speculative_upper(before, &zone, policies, zone.offset_bounds()),
                Some(expected),
            );
        }
        let both = Policies {
            fold: FoldPolicy::Both,
            ..Policies::default()
        };
        assert_eq!(
            schedule.speculative_upper(zone.earlier, &zone, both, zone.offset_bounds()),
            Some(zone.later),
        );
        assert_eq!(
            schedule.speculative_upper(zone.later, &zone, both, zone.offset_bounds()),
            None,
        );
        assert_eq!(
            schedule.speculative_upper(before, &zone, both, (1, 3599)),
            None,
        );
        assert_eq!(
            schedule.speculative_upper(before, &zone, both, (0, 3599)),
            Some(zone.later),
        );
        assert_eq!(
            schedule.speculative_upper(before, &zone, both, (1, 3600)),
            Some(zone.earlier),
        );
    }
}

#[test]
fn civil_queries_use_direct_matches_field_jumps_and_a_bounded_calendar_cycle() {
    let start = CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("start");
    for (text, expected, budget) in [
        ("* * * * * *", Some(start), 0),
        (
            "0 0 29 FEB *",
            CivilDateTime::new(2024, 2, 29, 0, 0, 0).ok(),
            1,
        ),
        ("0 0 30 FEB *", None, 802),
    ] {
        let schedule = Schedule::parse(text, Dialect::Vixie).expect("schedule");
        CALENDAR_VISITS.with(|visits| visits.set(0));
        CALENDAR_LIMIT.set(900);
        assert_eq!(schedule.next_matching(start), expected, "{text}");
        CALENDAR_LIMIT.set(usize::MAX);
        CALENDAR_VISITS.with(|visits| {
            assert!(
                budget == 0 || visits.get() > 0,
                "{text}: inactive visit counter"
            );
            assert!(visits.get() <= budget, "{text}: {} visits", visits.get());
        });
    }
}

#[test]
fn sparse_weekdays_and_december_rollover_jump_to_the_first_eligible_date() {
    let december = CivilDateTime::new(2023, 12, 26, 0, 0, 0).expect("Tuesday");
    let january = CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("Monday");
    for text in ["0 0 1 * *", "0 0 * * MON"] {
        let schedule = Schedule::parse(text, Dialect::Vixie).expect("schedule");
        CALENDAR_VISITS.set(0);
        assert_eq!(schedule.next_matching(december), Some(january));
        assert_eq!(CALENDAR_VISITS.get(), 2, "{text}");
    }
    let impossible = Schedule::parse("0 0 30 FEB *", Dialect::Vixie).expect("schedule");
    CALENDAR_LIMIT.set(805);
    assert_eq!(impossible.next_matching(december), None);
    CALENDAR_LIMIT.set(usize::MAX);
}

#[test]
fn fixed_offset_queries_stop_after_the_first_successful_calendar_search() {
    use crate::core::{FixedOffset, TimeZoneResolver};
    let start = CivilDateTime::new(2024, 2, 28, 23, 59, 59).expect("start");
    let expected = CivilDateTime::new(2024, 2, 29, 0, 0, 0).expect("next date");
    let offset = FixedOffset::new(1).expect("offset");
    for text in ["* * * * * *", "0 0 29 FEB *"] {
        let schedule = Schedule::parse(text, Dialect::Vixie).expect("schedule");
        for (zone, shift) in [(&Utc as &dyn TimeZoneResolver, 0), (&offset, 1)] {
            CIVIL_QUERIES.set(0);
            assert_eq!(
                schedule.next_after(
                    Timestamp(start.unix_seconds() - shift),
                    zone,
                    Policies::default(),
                ),
                Ok(Some(Timestamp(expected.unix_seconds() - shift))),
            );
            assert_eq!(CIVIL_QUERIES.get(), 1, "{text}");
        }
    }
}
