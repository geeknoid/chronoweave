//! Backend contract and allocation tests.
#![cfg(feature = "chrono")]

use chronoweave::chrono::ChronoResolver as Resolver;
use chronoweave::core::{
    CivilDateTime, FoldPolicy, GapPolicy, LocalResolution, Policies, ResolveError,
    TimeZoneResolver, Timestamp, resolve,
};

fn civil(year: i32, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> CivilDateTime {
    CivilDateTime::new(year, month, day, hour, minute, second).expect("valid test date")
}

fn utc(year: i32, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> Timestamp {
    Timestamp(civil(year, month, day, hour, minute, second).unix_seconds())
}

fn gap(zone: &impl TimeZoneResolver, local: CivilDateTime, after: Timestamp, displacement: i64) {
    assert_eq!(
        zone.resolve(local),
        Ok(LocalResolution::Gap {
            before: Timestamp(after.0 - 1),
            after,
        })
    );
    assert_eq!(
        resolve(
            zone,
            local,
            Policies {
                gap: GapPolicy::ClampForward,
                fold: FoldPolicy::Earlier
            }
        ),
        Ok([Some(after), None])
    );
    assert_eq!(
        resolve(
            zone,
            local,
            Policies {
                gap: GapPolicy::ShiftForward,
                fold: FoldPolicy::Earlier
            }
        ),
        Ok([Some(Timestamp(after.0 + displacement)), None])
    );
    assert_eq!(resolve(zone, local, Policies::default()), Ok([None, None]));
}

#[test]
fn new_york_gap_exact_boundaries_and_policies() {
    let zone = Resolver::new("America/New_York").expect("known zone");
    let after = utc(2024, 3, 10, 7, 0, 0);
    for (minute, second) in [(0, 0), (30, 17), (59, 59)] {
        gap(
            &zone,
            civil(2024, 3, 10, 2, minute, second),
            after,
            i64::from(minute) * 60 + i64::from(second),
        );
    }
    assert_eq!(
        zone.local_at(Timestamp(after.0 - 1)),
        Ok(civil(2024, 3, 10, 1, 59, 59))
    );
    assert_eq!(zone.local_at(after), Ok(civil(2024, 3, 10, 3, 0, 0)));
    assert_eq!(
        zone.resolve(civil(2024, 3, 10, 3, 0, 0)),
        Ok(LocalResolution::Unique(after))
    );
}

#[test]
fn new_york_fold_order_and_policies() {
    let zone = Resolver::new("America/New_York").expect("known zone");
    let local = civil(2024, 11, 3, 1, 30, 17);
    let earlier = utc(2024, 11, 3, 5, 30, 17);
    let later = utc(2024, 11, 3, 6, 30, 17);
    assert_eq!(
        zone.resolve(local),
        Ok(LocalResolution::Fold { earlier, later })
    );
    for (fold, expected) in [
        (FoldPolicy::Earlier, [Some(earlier), None]),
        (FoldPolicy::Later, [Some(later), None]),
        (FoldPolicy::Both, [Some(earlier), Some(later)]),
    ] {
        assert_eq!(
            resolve(
                &zone,
                local,
                Policies {
                    gap: GapPolicy::Skip,
                    fold
                }
            ),
            Ok(expected)
        );
    }
    assert_eq!(zone.local_at(earlier), Ok(local));
    assert_eq!(zone.local_at(later), Ok(local));
}

#[test]
fn lord_howe_half_hour_gap_and_fold() {
    let zone = Resolver::new("Australia/Lord_Howe").expect("known zone");
    gap(
        &zone,
        civil(2024, 10, 6, 2, 15, 7),
        utc(2024, 10, 5, 15, 30, 0),
        907,
    );
    assert_eq!(
        zone.resolve(civil(2024, 4, 7, 1, 45, 9)),
        Ok(LocalResolution::Fold {
            earlier: utc(2024, 4, 6, 14, 45, 9),
            later: utc(2024, 4, 6, 15, 15, 9),
        })
    );
}

#[test]
fn lord_howe_historical_changes_are_not_current_dst_rules() {
    let zone = Resolver::new("Australia/Lord_Howe").expect("known zone");
    gap(
        &zone,
        civil(1981, 3, 1, 0, 15, 1),
        Timestamp(352_216_800),
        901,
    );
    let after = Timestamp(372_785_400);
    let start = zone
        .local_at(after)
        .expect("supported")
        .checked_add_seconds(-3600)
        .expect("supported");
    gap(
        &zone,
        start.checked_add_seconds(1801).expect("supported"),
        after,
        1801,
    );
    let transition = Timestamp(-2_364_114_980);
    let old = zone
        .local_at(Timestamp(transition.0 - 1))
        .expect("supported")
        .unix_seconds()
        - (transition.0 - 1);
    assert_eq!(old, 38_180);
}

#[test]
fn apia_full_day_gap_and_seconds_precision_history() {
    let zone = Resolver::new("Pacific/Apia").expect("known zone");
    let after = utc(2011, 12, 30, 10, 0, 0);
    for (hour, minute, second) in [(0, 0, 0), (12, 15, 17), (23, 59, 59)] {
        gap(
            &zone,
            civil(2011, 12, 30, hour, minute, second),
            after,
            i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second),
        );
    }
    assert_eq!(
        zone.local_at(Timestamp(after.0 - 1)),
        Ok(civil(2011, 12, 29, 23, 59, 59))
    );
    assert_eq!(zone.local_at(after), Ok(civil(2011, 12, 31, 0, 0, 0)));
    let local = civil(1900, 1, 1, 12, 0, 17);
    assert_eq!(
        zone.resolve(local),
        Ok(LocalResolution::Unique(Timestamp(
            local.unix_seconds() + 41_216
        )))
    );
}

#[test]
fn loaded_utc_round_trip_and_range_errors() {
    let zone = Resolver::from_timezone(chrono_tz::UTC);
    assert_eq!(zone.offset_bounds(), (0, 0));
    for local in [
        civil(1, 1, 1, 0, 0, 0),
        civil(2024, 1, 1, 12, 1, 17),
        civil(9999, 12, 31, 23, 59, 59),
    ] {
        let t = Timestamp(local.unix_seconds());
        assert_eq!(zone.resolve(local), Ok(LocalResolution::Unique(t)));
        assert_eq!(zone.local_at(t), Ok(local));
    }
    for t in [
        Timestamp(i64::MIN),
        Timestamp(i64::MAX),
        Timestamp(253_402_300_800),
    ] {
        assert_eq!(zone.local_at(t), Err(ResolveError::OutOfRange));
    }
    Resolver::new("Not/A_Timezone").expect_err("unknown zone");
}

#[test]
fn bounds_enclose_historical_and_future_offsets() {
    for name in [
        "America/New_York",
        "Australia/Lord_Howe",
        "Pacific/Apia",
        "UTC",
        "Etc/GMT-14",
    ] {
        let zone = Resolver::new(name).expect("known zone");
        let (min, max) = zone.offset_bounds();
        for year in [1, 1800, 1900, 1950, 2024, 2050, 9998] {
            for month in [1, 7] {
                let instant = utc(year, month, 15, 12, 0, 0);
                let offset = zone.local_at(instant).expect("supported").unix_seconds() - instant.0;
                assert!(
                    (i64::from(min)..=i64::from(max)).contains(&offset),
                    "{name}: {offset}"
                );
            }
        }
    }
}

#[test]
fn conversion_and_gap_policy_paths_allocate_nothing() {
    for (name, local) in [
        ("America/New_York", civil(2024, 3, 10, 2, 30, 17)),
        ("America/New_York", civil(2024, 11, 3, 1, 30, 17)),
        ("Australia/Lord_Howe", civil(2024, 10, 6, 2, 15, 17)),
        ("Pacific/Apia", civil(2011, 12, 30, 12, 15, 17)),
        ("UTC", civil(2024, 1, 1, 0, 0, 17)),
    ] {
        let zone = Resolver::new(name).expect("known zone");
        let measured = allocation_counter::measure(|| {
            zone.resolve(local).expect("supported");
            zone.local_at(utc(2024, 1, 1, 0, 0, 17)).expect("supported");
            for policy in [GapPolicy::ClampForward, GapPolicy::ShiftForward] {
                resolve(
                    &zone,
                    local,
                    Policies {
                        gap: policy,
                        fold: FoldPolicy::Both,
                    },
                )
                .expect("valid policy resolution");
            }
            assert_eq!(
                zone.local_at(Timestamp(i64::MAX)),
                Err(ResolveError::OutOfRange)
            );
        });
        assert_eq!(measured.count_total, 0, "{name}");
    }
}

#[test]
fn range_bounds_remain_conservative_across_interior_transitions() {
    let zone = Resolver::new("America/New_York").expect("known zone");
    let start = utc(2024, 1, 1, 0, 0, 0);
    let end = utc(2024, 12, 31, 0, 0, 0);
    let measured = allocation_counter::measure(|| {
        let bounds = zone
            .offset_bounds_between(start, end)
            .expect("supported interval");
        assert_eq!(bounds, zone.offset_bounds());
        for instant in [start, utc(2024, 7, 1, 0, 0, 0), end] {
            let offset = zone.local_at(instant).expect("supported").unix_seconds() - instant.0;
            assert!((i64::from(bounds.0)..=i64::from(bounds.1)).contains(&offset));
        }
    });
    assert_eq!(measured.count_total, 0);
}

#[test]
fn range_bounds_validate_order_backend_range_and_local_calendar() {
    let zone = Resolver::from_timezone(chrono_tz::UTC);
    let valid = utc(2024, 1, 1, 0, 0, 0);
    let minimum = utc(1, 1, 1, 0, 0, 0);
    let maximum = utc(9999, 12, 31, 23, 59, 59);
    let measured = allocation_counter::measure(|| {
        for (start, end) in [
            (Timestamp(valid.0 + 1), valid),
            (Timestamp(i64::MIN), valid),
            (valid, Timestamp(i64::MAX)),
            (Timestamp(minimum.0 - 1), minimum),
            (maximum, Timestamp(maximum.0 + 1)),
        ] {
            assert_eq!(
                zone.offset_bounds_between(start, end),
                Err(ResolveError::OutOfRange)
            );
        }
        assert_eq!(zone.offset_bounds_between(minimum, maximum), Ok((0, 0)));
    });
    assert_eq!(measured.count_total, 0);
    let fixed = Resolver::new("Etc/GMT-14").expect("known zone");
    let shifted_minimum = Timestamp(minimum.0 - 50_400);
    assert_eq!(
        fixed.offset_bounds_between(shifted_minimum, shifted_minimum),
        Ok((50_400, 50_400))
    );
    assert_eq!(
        fixed.offset_bounds_between(Timestamp(shifted_minimum.0 - 1), shifted_minimum),
        Err(ResolveError::OutOfRange),
    );
}

#[test]
fn short_range_bounds_are_exact_through_the_scan_limit() {
    let zone = Resolver::new("America/New_York").expect("known zone");
    let start = utc(2024, 7, 1, 0, 0, 0);
    let measured = allocation_counter::measure(|| {
        for length in [0, 1, 127, 128, 129, 172_800, 601_199] {
            assert_eq!(
                zone.offset_bounds_between(start, Timestamp(start.0 + length)),
                Ok((-14_400, -14_400)),
            );
        }
        assert_eq!(
            zone.offset_bounds_between(start, Timestamp(start.0 + 601_200)),
            Ok(zone.offset_bounds()),
        );
    });
    assert_eq!(measured.count_total, 0);
}

#[test]
fn short_range_bounds_cover_interior_changes_and_inclusive_endpoints() {
    for (name, transition, old, new) in [
        (
            "America/New_York",
            utc(2024, 3, 10, 7, 0, 0),
            -18_000,
            -14_400,
        ),
        (
            "America/New_York",
            utc(2024, 11, 3, 6, 0, 0),
            -14_400,
            -18_000,
        ),
        (
            "Australia/Lord_Howe",
            utc(2024, 10, 5, 15, 30, 0),
            37_800,
            39_600,
        ),
        ("Pacific/Apia", utc(2011, 12, 30, 10, 0, 0), -36_000, 50_400),
        (
            "Australia/Lord_Howe",
            Timestamp(-2_364_114_980),
            38_180,
            36_000,
        ),
    ] {
        let zone = Resolver::new(name).expect("known zone");
        let before = Timestamp(transition.0 - 1);
        let measured = allocation_counter::measure(|| {
            assert_eq!(zone.offset_bounds_between(before, before), Ok((old, old)));
            assert_eq!(
                zone.offset_bounds_between(before, transition),
                Ok((old.min(new), old.max(new)))
            );
            assert_eq!(
                zone.offset_bounds_between(transition, transition),
                Ok((new, new))
            );
            assert_eq!(
                zone.offset_bounds_between(transition, Timestamp(transition.0 + 64)),
                Ok((new, new)),
            );
            assert_eq!(
                zone.offset_bounds_between(
                    Timestamp(transition.0 - 64),
                    Timestamp(transition.0 + 64)
                ),
                Ok((old.min(new), old.max(new))),
            );
        });
        assert_eq!(measured.count_total, 0, "{name}");
    }
}
