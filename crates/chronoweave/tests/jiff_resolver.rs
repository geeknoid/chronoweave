//! Backend contract and allocation tests.
#![cfg(feature = "jiff")]

use chronoweave::core::{
    CivilDateTime, FoldPolicy, GapPolicy, LocalResolution, Policies, ResolveError,
    TimeZoneResolver, Timestamp, resolve,
};
use chronoweave::jiff::JiffResolver as Resolver;
use jiff::tz;

fn civil(year: i32, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> CivilDateTime {
    CivilDateTime::new(year, month, day, hour, minute, second).expect("valid test date")
}

fn utc(year: i32, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> Timestamp {
    Timestamp(civil(year, month, day, hour, minute, second).unix_seconds())
}

fn fixture_timezone(transitions: &[(i64, u8)]) -> tz::TimeZone {
    fixture_timezone_with_offset(transitions, 3600)
}

fn fixture_timezone_with_offset(transitions: &[(i64, u8)], daylight_offset: i32) -> tz::TimeZone {
    fixture_timezone_with_offsets(transitions, 0, daylight_offset)
}

fn fixture_timezone_with_offsets(
    transitions: &[(i64, u8)],
    standard_offset: i32,
    daylight_offset: i32,
) -> tz::TimeZone {
    fn header(bytes: &mut Vec<u8>, count: u32) {
        bytes.extend_from_slice(b"TZif2");
        bytes.extend_from_slice(&[0; 15]);
        for value in [0_u32, 0, 0, count, 2, 8] {
            bytes.extend_from_slice(&value.to_be_bytes());
        }
    }

    fn offsets(bytes: &mut Vec<u8>, standard_offset: i32, daylight_offset: i32) {
        for (offset, daylight, name) in [(standard_offset, 0, 0), (daylight_offset, 1, 4)] {
            bytes.extend_from_slice(&offset.to_be_bytes());
            bytes.extend_from_slice(&[daylight, name]);
        }
        bytes.extend_from_slice(b"STD\0DST\0");
    }

    let mut bytes = Vec::new();
    header(&mut bytes, 0);
    offsets(&mut bytes, standard_offset, daylight_offset);
    header(
        &mut bytes,
        u32::try_from(transitions.len()).expect("small fixture"),
    );
    for (instant, _) in transitions {
        bytes.extend_from_slice(&instant.to_be_bytes());
    }
    bytes.extend(transitions.iter().map(|(_, offset)| *offset));
    offsets(&mut bytes, standard_offset, daylight_offset);
    bytes.extend_from_slice(b"\n\n");
    tz::TimeZone::tzif("Test/Fixture", &bytes).expect("TZif fixture")
}

#[test]
fn gap_endpoint_validation_keeps_the_exact_last_civil_second() {
    let last = utc(9999, 12, 31, 23, 59, 59);
    let local = civil(9999, 12, 31, 23, 30, 0);
    let after = jiff::Timestamp::MAX.as_second();
    let offset = i32::try_from(last.0 - after).expect("maximum offset");
    let zone = Resolver::from_timezone(fixture_timezone_with_offset(&[(after, 1)], offset));
    assert_eq!(
        zone.resolve(local),
        Ok(LocalResolution::Gap {
            before: Timestamp(after - 1),
            after: Timestamp(after)
        })
    );
}

#[test]
fn gap_validation_preserves_the_first_representable_civil_second() {
    let transition = utc(1, 1, 1, 0, 0, 0);
    let zone = Resolver::from_timezone(fixture_timezone_with_offsets(&[(transition.0, 1)], 1, 2));
    let local = civil(1, 1, 1, 0, 0, 1);
    assert_eq!(
        zone.resolve(local),
        Ok(LocalResolution::Gap {
            before: Timestamp(transition.0 - 1),
            after: transition
        })
    );
}

#[test]
fn one_second_gap_keeps_both_exact_transition_boundaries() {
    let after = utc(2024, 3, 10, 0, 0, 0);
    let zone = Resolver::from_timezone(fixture_timezone_with_offset(&[(after.0, 1)], 1));
    let local = civil(2024, 3, 10, 0, 0, 0);
    gap(&zone, local, after, 0);
    assert_eq!(
        zone.local_at(Timestamp(after.0 - 1)),
        Ok(civil(2024, 3, 9, 23, 59, 59)),
    );
    assert_eq!(zone.local_at(after), Ok(civil(2024, 3, 10, 0, 0, 1)));
}

fn gap(zone: &Resolver, local: CivilDateTime, after: Timestamp, displacement: i64) {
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
    let local = civil(2024, 4, 7, 1, 45, 9);
    assert_eq!(
        zone.resolve(local),
        Ok(LocalResolution::Fold {
            earlier: utc(2024, 4, 6, 14, 45, 9),
            later: utc(2024, 4, 6, 15, 15, 9),
        })
    );
}

#[test]
fn lord_howe_historical_changes_are_not_current_dst_rules() {
    let zone = Resolver::new("Australia/Lord_Howe").expect("known zone");
    // The permanent standard-offset change in 1981 was 30 minutes.
    // The daylight-saving change later that year jumped by a full hour.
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
    // The first transition changed a seconds-precision local mean time.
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
fn loaded_fixed_zone_and_utc_round_trip_and_range_errors() {
    let zone = Resolver::from_timezone(tz::TimeZone::UTC);
    assert_eq!(zone.offset_bounds(), (0, 0));
    for local in [civil(1, 1, 1, 0, 0, 0), civil(2024, 1, 1, 12, 1, 17)] {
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
    let beyond_jiff = civil(9999, 12, 31, 23, 59, 59);
    assert_eq!(zone.resolve(beyond_jiff), Err(ResolveError::OutOfRange));
    let measured = allocation_counter::measure(|| {
        assert_eq!(zone.resolve(beyond_jiff), Err(ResolveError::OutOfRange));
    });
    assert_eq!(measured.count_total, 0);
    let fixed = Resolver::from_timezone(tz::TimeZone::fixed(tz::Offset::MAX));
    assert_eq!(fixed.offset_bounds(), (93_599, 93_599));
    let local = civil(2024, 1, 1, 0, 0, 17);
    assert_eq!(
        fixed.resolve(local),
        Ok(LocalResolution::Unique(Timestamp(
            local.unix_seconds() - 93_599
        )))
    );
    Resolver::new("Not/A_Timezone").expect_err("unknown zone");
}

#[test]
fn nearby_changes_do_not_hide_a_gap_at_the_lower_calendar_boundary() {
    for year in [1, 2024] {
        let midnight = utc(year, 1, 1, 0, 0, 0).0;
        let mut bytes = Vec::new();
        for count in [0_u32, 2] {
            bytes.extend_from_slice(b"TZif2");
            bytes.extend_from_slice(&[0; 15]);
            for value in [0_u32, 0, 0, count, 3, 4] {
                bytes.extend_from_slice(&value.to_be_bytes());
            }
            if count != 0 {
                for instant in [midnight - 1800, midnight - 1700] {
                    bytes.extend_from_slice(&instant.to_be_bytes());
                }
                bytes.extend_from_slice(&[1, 2]);
            }
            for offset in [3600_i32, -3600, 7200] {
                bytes.extend_from_slice(&offset.to_be_bytes());
                bytes.extend_from_slice(&[0, 0]);
            }
            bytes.extend_from_slice(b"STD\0");
        }
        bytes.extend_from_slice(b"\n\n");
        let native = tz::TimeZone::tzif("Test/NearbyChanges", &bytes).expect("fixture");
        let local = civil(year, 1, 1, 0, 33, 20);
        let zone = Resolver::from_timezone(native);
        assert_eq!(
            zone.resolve(local),
            if year == 1 {
                Err(ResolveError::OutOfRange)
            } else {
                Ok(LocalResolution::Gap {
                    before: Timestamp(midnight - 1701),
                    after: Timestamp(midnight - 1700),
                })
            }
        );
    }
}

#[test]
fn consecutive_fold_and_gap_keep_the_correct_transition() {
    let midnight = utc(2024, 3, 10, 0, 0, 0).0;
    let zone = Resolver::from_timezone(fixture_timezone(&[
        (midnight - 7200, 1),
        (midnight, 0),
        (midnight + 3600, 1),
    ]));
    gap(
        &zone,
        civil(2024, 3, 10, 1, 0, 0),
        utc(2024, 3, 10, 1, 0, 0),
        0,
    );
}

#[test]
fn posix_gaps_propagate_calendar_and_backend_limits() {
    for (rule, local) in [
        ("STD0DST,M1.1.1/0,M12.5.0/0", civil(1, 1, 1, 0, 30, 0)),
        (
            "STD0DST,M12.5.4/23,M1.1.0/0",
            civil(9999, 12, 30, 23, 30, 0),
        ),
    ] {
        let zone = Resolver::from_timezone(tz::TimeZone::posix(rule).expect("POSIX timezone"));
        assert_eq!(zone.resolve(local), Err(ResolveError::OutOfRange));
    }
}

#[test]
fn interval_bounds_reject_an_unsupported_interior_after_a_fold() {
    let zone = Resolver::from_timezone(fixture_timezone(&[
        (utc(1, 1, 1, 0, 0, 0).0 - 7200, 1),
        (utc(1, 1, 1, 0, 0, 0).0 - 1800, 0),
    ]));
    let midnight = utc(1, 1, 1, 0, 0, 0);
    let start = Timestamp(midnight.0 - 2400);
    let end = Timestamp(midnight.0 + 600);
    assert_eq!(zone.local_at(start), Ok(civil(1, 1, 1, 0, 20, 0)));
    assert_eq!(zone.local_at(end), Ok(civil(1, 1, 1, 0, 10, 0)));
    assert_eq!(
        zone.offset_bounds_between(start, end),
        Err(ResolveError::OutOfRange),
    );
}

#[test]
fn bounds_enclose_historical_and_future_offsets() {
    for name in [
        "America/New_York",
        "Australia/Lord_Howe",
        "Pacific/Apia",
        "UTC",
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
fn range_bounds_include_only_offsets_used_at_inclusive_endpoints() {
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
        let after = Timestamp(transition.0 + 1);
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
                zone.offset_bounds_between(transition, after),
                Ok((new, new))
            );
        });
        assert_eq!(measured.count_total, 0, "{name}");
    }
}

#[test]
fn range_bounds_see_interior_and_recurring_future_transitions() {
    let zone = Resolver::new("America/New_York").expect("known zone");
    for year in [2024, 2050, 9998] {
        assert_eq!(
            zone.offset_bounds_between(utc(year, 1, 1, 0, 0, 0), utc(year, 12, 31, 0, 0, 0)),
            Ok((-18_000, -14_400)),
        );
        assert_eq!(
            zone.offset_bounds_between(utc(year, 7, 1, 0, 0, 0), utc(year, 7, 31, 0, 0, 0)),
            Ok((-14_400, -14_400)),
        );
    }
}

#[test]
fn range_bounds_reject_unsupported_values_without_allocating() {
    let zone = Resolver::from_timezone(tz::TimeZone::UTC);
    let valid = utc(2024, 1, 1, 0, 0, 0);
    let minimum = utc(1, 1, 1, 0, 0, 0);
    let measured = allocation_counter::measure(|| {
        for (start, end) in [
            (Timestamp(valid.0 + 1), valid),
            (Timestamp(i64::MIN), valid),
            (valid, Timestamp(i64::MAX)),
            (Timestamp(minimum.0 - 1), minimum),
            (valid, utc(9999, 12, 31, 23, 59, 59)),
        ] {
            assert_eq!(
                zone.offset_bounds_between(start, end),
                Err(ResolveError::OutOfRange)
            );
        }
        assert_eq!(zone.offset_bounds_between(minimum, minimum), Ok((0, 0)));
    });
    assert_eq!(measured.count_total, 0);
    let fixed = Resolver::from_timezone(tz::TimeZone::fixed(tz::Offset::MAX));
    let shifted_minimum = Timestamp(minimum.0 - 93_599);
    assert_eq!(
        fixed.offset_bounds_between(shifted_minimum, shifted_minimum),
        Ok((93_599, 93_599))
    );
    assert_eq!(
        fixed.offset_bounds_between(Timestamp(shifted_minimum.0 - 1), shifted_minimum),
        Err(ResolveError::OutOfRange),
    );
}
