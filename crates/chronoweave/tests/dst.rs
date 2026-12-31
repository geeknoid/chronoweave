//! End-to-end cron ordering across real timezone transitions.
#![cfg(all(feature = "cron", feature = "jiff", feature = "chrono"))]
use chronoweave::chrono::ChronoResolver;
use chronoweave::jiff::JiffResolver;
use chronoweave::{
    core::{CivilDateTime, FoldPolicy, GapPolicy, Policies, TimeZoneResolver, Timestamp},
    cron::{Dialect, Schedule},
};

fn utc(year: i32, month: u8, day: u8, hour: u8, minute: u8) -> Timestamp {
    Timestamp(
        CivilDateTime::new(year, month, day, hour, minute, 0)
            .expect("UTC date")
            .unix_seconds(),
    )
}

fn next<T: TimeZoneResolver>(
    schedule: &Schedule,
    zone: &T,
    after: Timestamp,
    policies: Policies,
) -> Timestamp {
    schedule
        .next_after(after, zone, policies)
        .expect("resolution")
        .expect("occurrence")
}

fn folds<T: TimeZoneResolver>(zone: &T) {
    let schedule = Schedule::parse("0 */15 * * * *", Dialect::Vixie).expect("quarter-hour cron");
    let mut after = utc(2024, 11, 3, 4, 59);
    let policies = Policies {
        gap: GapPolicy::Skip,
        fold: FoldPolicy::Both,
    };
    for minute in 0..=8 {
        let expected = Timestamp(utc(2024, 11, 3, 5, 0).0 + minute * 900);
        after = next(&schedule, zone, after, policies);
        assert_eq!(after, expected);
    }
    let after = utc(2024, 11, 3, 5, 45);
    assert_eq!(
        next(&schedule, zone, after, Policies::default()),
        utc(2024, 11, 3, 7, 0)
    );
    let policies = Policies {
        gap: GapPolicy::Skip,
        fold: FoldPolicy::Later,
    };
    assert_eq!(
        next(&schedule, zone, utc(2024, 11, 3, 4, 59), policies),
        utc(2024, 11, 3, 6, 0)
    );
}

fn gaps<T: TimeZoneResolver>(zone: &T) {
    let schedule = Schedule::parse("0 30 2 * * *", Dialect::Vixie).expect("02:30 daily");
    for (gap, expected) in [
        (GapPolicy::Skip, utc(2024, 3, 11, 6, 30)),
        (GapPolicy::ClampForward, utc(2024, 3, 10, 7, 0)),
        (GapPolicy::ShiftForward, utc(2024, 3, 10, 7, 30)),
    ] {
        let policies = Policies {
            gap,
            fold: FoldPolicy::Earlier,
        };
        assert_eq!(
            next(&schedule, zone, utc(2024, 3, 10, 5, 0), policies),
            expected
        );
    }
    let policies = Policies {
        gap: GapPolicy::ShiftForward,
        fold: FoldPolicy::Both,
    };
    assert_eq!(
        next(&schedule, zone, utc(2024, 3, 10, 7, 10), policies),
        utc(2024, 3, 10, 7, 30)
    );

    let schedule =
        Schedule::parse("0 0,15,30,45 2,3 * * *", Dialect::Vixie).expect("gap collisions");
    let policies = Policies {
        gap: GapPolicy::ClampForward,
        fold: FoldPolicy::Both,
    };
    let mut after = utc(2024, 3, 10, 6, 59);
    for minute in [0, 15, 30, 45] {
        after = next(&schedule, zone, after, policies);
        assert_eq!(after, utc(2024, 3, 10, 7, minute));
    }
}

#[test]
fn new_york_ordering_and_gap_collisions() {
    let jiff = JiffResolver::new("America/New_York").expect("timezone");
    let chrono = ChronoResolver::new("America/New_York").expect("timezone");
    folds(&jiff);
    folds(&chrono);
    gaps(&jiff);
    gaps(&chrono);
}

#[test]
fn half_hour_and_full_day_shifts_preserve_pending_occurrences() {
    let schedule = Schedule::parse("0 15 2 * * *", Dialect::Vixie).expect("02:15 daily");
    let policies = Policies {
        gap: GapPolicy::ShiftForward,
        fold: FoldPolicy::Both,
    };
    let after = utc(2024, 10, 5, 15, 35);
    let expected = utc(2024, 10, 5, 15, 45);
    let jiff = JiffResolver::new("Australia/Lord_Howe").expect("timezone");
    let chrono = ChronoResolver::new("Australia/Lord_Howe").expect("timezone");
    assert_eq!(next(&schedule, &jiff, after, policies), expected);
    assert_eq!(next(&schedule, &chrono, after, policies), expected);

    let schedule = Schedule::parse("0 0 12 * * *", Dialect::Vixie).expect("noon daily");
    let after = utc(2011, 12, 30, 10, 0);
    let expected = utc(2011, 12, 30, 22, 0);
    let jiff = JiffResolver::new("Pacific/Apia").expect("timezone");
    let chrono = ChronoResolver::new("Pacific/Apia").expect("timezone");
    assert_eq!(next(&schedule, &jiff, after, policies), expected);
    assert_eq!(next(&schedule, &chrono, after, policies), expected);
    assert_eq!(
        next(&schedule, &jiff, expected, policies),
        utc(2011, 12, 31, 22, 0)
    );
    assert_eq!(
        next(&schedule, &chrono, expected, policies),
        utc(2011, 12, 31, 22, 0)
    );
}
