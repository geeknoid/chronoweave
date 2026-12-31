//! Synthetic transitions isolate policy behavior from timezone data.
//! Trait objects let valid and invalid cases exercise the same compiled resolver code.
use chronoweave::core::{
    CivilDateTime, FixedOffset, FoldPolicy, GapPolicy, LocalResolution, Policies, ResolveError,
    TimeZoneResolver, Timestamp, Utc, resolve,
};

#[derive(Debug)]
struct Transition {
    at: i64,
    before: i32,
    after: i32,
}

impl TimeZoneResolver for Transition {
    fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
        let offset = if instant.0 < self.at {
            self.before
        } else {
            self.after
        };
        CivilDateTime::from_unix_seconds(instant.0 + i64::from(offset))
            .map_err(|_error| ResolveError::OutOfRange)
    }

    fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        let a = local.unix_seconds() - i64::from(self.before);
        let b = local.unix_seconds() - i64::from(self.after);
        match (a < self.at, b >= self.at) {
            (true, true) => Ok(LocalResolution::Fold {
                earlier: Timestamp(a),
                later: Timestamp(b),
            }),
            (false, false) => Ok(LocalResolution::Gap {
                before: Timestamp(self.at - 1),
                after: Timestamp(self.at),
            }),
            (true, false) => Ok(LocalResolution::Unique(Timestamp(a))),
            (false, true) => Ok(LocalResolution::Unique(Timestamp(b))),
        }
    }

    fn offset_bounds(&self) -> (i32, i32) {
        (self.before.min(self.after), self.before.max(self.after))
    }
}

#[test]
fn default_interval_bounds_include_a_single_instant() {
    let positive = FixedOffset::new(86_399).expect("positive offset");
    let negative = FixedOffset::new(-86_399).expect("negative offset");
    for zone in [&Utc as &dyn TimeZoneResolver, &positive, &negative] {
        for instant in [Timestamp(-1), Timestamp(0), Timestamp(1)] {
            let offset = i32::try_from(
                zone.local_at(instant).expect("local clock").unix_seconds() - instant.0,
            )
            .expect("native offset");
            assert_eq!(
                zone.offset_bounds_between(instant, instant),
                Ok((offset, offset)),
            );
            assert_eq!(
                zone.offset_bounds_in(instant..=instant),
                Ok((offset, offset))
            );
            assert_eq!(
                zone.offset_bounds_in(Timestamp(instant.0 + 1)..=instant),
                Err(ResolveError::OutOfRange)
            );
        }
    }
}

#[cfg(any(feature = "chrono", feature = "jiff"))]
mod loaded_zones {
    use chronoweave::core::{CivilDateTime, ResolveError, TimeZoneResolver, Timestamp};

    struct NewYork;
    impl AsRef<str> for NewYork {
        fn as_ref(&self) -> &'static str {
            "America/New_York"
        }
    }

    fn compare(zone: &dyn TimeZoneResolver, named: &dyn TimeZoneResolver) {
        let transition = Timestamp(1_710_054_000);
        assert_eq!(zone.offset_bounds(), named.offset_bounds());
        assert_eq!(
            zone.offset_bounds_in(Timestamp(transition.0 - 1)..=transition),
            Ok((-18000, -14400))
        );
        assert_eq!(zone.local_at(transition), named.local_at(transition));
        assert_eq!(
            zone.local_at(Timestamp(i64::MAX)),
            Err(ResolveError::OutOfRange)
        );
        for (month, day, hour) in [(1, 1, 0), (3, 10, 2), (11, 3, 1)] {
            let date = CivilDateTime::new(2024, month, day, hour, 30, 0).expect("date");
            assert_eq!(zone.resolve(date), named.resolve(date));
        }
    }

    #[cfg(feature = "chrono")]
    #[test]
    fn chrono_conversions_preserve_the_loaded_zone() {
        use chrono_tz::America::New_York;
        use chronoweave::chrono::ChronoResolver;
        const NAMED: ChronoResolver = ChronoResolver::from_timezone(New_York);
        let converted: ChronoResolver = New_York.into();
        compare(&converted, &NAMED);
        let parsed = ChronoResolver::new(NewYork).expect("zone");
        let local = converted
            .local_at(Timestamp(1_710_054_000))
            .expect("transition");
        assert_eq!(converted.resolve(local), parsed.resolve(local));
    }

    #[cfg(feature = "jiff")]
    #[test]
    fn jiff_conversions_preserve_the_loaded_zone() {
        use chronoweave::jiff::JiffResolver;
        use jiff::tz::TimeZone;
        let zone = TimeZone::get(NewYork.as_ref()).expect("zone");
        let converted: JiffResolver = zone.clone().into();
        compare(&converted, &JiffResolver::from_timezone(zone));
        let parsed = JiffResolver::new(NewYork).expect("zone");
        let local = converted
            .local_at(Timestamp(1_710_054_000))
            .expect("transition");
        assert_eq!(converted.resolve(local), parsed.resolve(local));
    }
}

#[test]
fn gap_policies_for_half_hour_hour_and_full_day() {
    let at = CivilDateTime::new(2024, 3, 10, 2, 0, 0)
        .expect("transition")
        .unix_seconds();
    for gap in [1800, 3600, 86_400] {
        let zone = Transition {
            at,
            before: 0,
            after: gap,
        };
        let local = CivilDateTime::from_unix_seconds(at + i64::from(gap / 2)).expect("gap");
        let policies = |gap| Policies {
            gap,
            fold: FoldPolicy::Earlier,
        };
        assert_eq!(
            resolve(
                (&zone) as &dyn TimeZoneResolver,
                local,
                policies(GapPolicy::Skip)
            ),
            Ok([None, None])
        );
        assert_eq!(
            resolve(
                (&zone) as &dyn TimeZoneResolver,
                local,
                policies(GapPolicy::ClampForward)
            ),
            Ok([Some(Timestamp(at)), None])
        );
        assert_eq!(
            resolve(
                (&zone) as &dyn TimeZoneResolver,
                local,
                policies(GapPolicy::ShiftForward)
            ),
            Ok([Some(Timestamp(at + i64::from(gap / 2))), None])
        );
    }
}

#[test]
fn fold_policies_keep_both_instants_ordered() {
    let at = CivilDateTime::new(2024, 11, 3, 2, 0, 0)
        .expect("transition")
        .unix_seconds();
    let zone = Transition {
        at,
        before: 3600,
        after: 0,
    };
    let local = CivilDateTime::from_unix_seconds(at + 1800).expect("fold");
    let early = Timestamp(at - 1800);
    let late = Timestamp(at + 1800);
    for (fold, expected) in [
        (FoldPolicy::Earlier, [Some(early), None]),
        (FoldPolicy::Later, [Some(late), None]),
        (FoldPolicy::Both, [Some(early), Some(late)]),
    ] {
        assert_eq!(
            resolve(
                (&zone) as &dyn TimeZoneResolver,
                local,
                Policies {
                    gap: GapPolicy::Skip,
                    fold
                }
            ),
            Ok(expected)
        );
    }
}

#[test]
fn utc_and_fixed_offset_roundtrip() {
    let local = CivilDateTime::new(2000, 2, 29, 12, 34, 56).expect("leap day");
    for offset in [-86_399, -1800, 0, 19_800, 86_399] {
        let zone = FixedOffset::new(offset).expect("valid offset");
        let instant = Timestamp(local.unix_seconds() - i64::from(offset));
        assert_eq!(zone.resolve(local), Ok(LocalResolution::Unique(instant)));
        assert_eq!(zone.local_at(instant), Ok(local));
        assert_eq!(
            resolve(&zone as &dyn TimeZoneResolver, local, Policies::default()),
            Ok([Some(instant), None])
        );
    }
    FixedOffset::new(86_400).expect_err("positive offset too large");
    FixedOffset::new(-86_400).expect_err("negative offset too large");
    assert_eq!(Utc.local_at(Timestamp(local.unix_seconds())), Ok(local));
}

#[derive(Debug)]
struct Broken(LocalResolution);

impl TimeZoneResolver for Broken {
    fn local_at(&self, _instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
        Err(ResolveError::OutOfRange)
    }

    fn resolve(&self, _local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        Ok(self.0)
    }

    fn offset_bounds(&self) -> (i32, i32) {
        (0, 0)
    }
}

#[test]
fn invalid_backend_results_and_errors_are_not_occurrences() {
    let local = CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("valid date");
    let fold = Broken(LocalResolution::Fold {
        earlier: Timestamp(2),
        later: Timestamp(1),
    });
    assert_eq!(
        resolve((&fold) as &dyn TimeZoneResolver, local, Policies::default()),
        Err(ResolveError::InvalidResolution)
    );
    let gap = Broken(LocalResolution::Gap {
        before: Timestamp(1),
        after: Timestamp(3),
    });
    assert_eq!(
        resolve((&gap) as &dyn TimeZoneResolver, local, Policies::default()),
        Err(ResolveError::InvalidResolution)
    );
    let gap = Broken(LocalResolution::Gap {
        before: Timestamp(1),
        after: Timestamp(2),
    });
    assert_eq!(
        resolve(
            (&gap) as &dyn TimeZoneResolver,
            local,
            Policies {
                gap: GapPolicy::ShiftForward,
                fold: FoldPolicy::Earlier
            }
        ),
        Err(ResolveError::OutOfRange)
    );
}

#[test]
fn instant_overflow_offset_bounds_and_errors_are_explicit() {
    use std::hint::black_box;

    for (instant, delta, expected) in [
        (0, 0, Some(Timestamp(0))),
        (i64::MAX, 1, None),
        (i64::MIN, -1, None),
        (i64::MIN, i64::MAX, Some(Timestamp(-1))),
    ] {
        assert_eq!(
            black_box(Timestamp(instant)).checked_add(black_box(delta)),
            expected
        );
    }
    for (offset, instant) in [(1, i64::MAX), (-1, i64::MIN), (0, i64::MAX)] {
        let zone = FixedOffset::new(offset).expect("valid offset");
        assert_eq!(
            zone.local_at(Timestamp(instant)),
            Err(ResolveError::OutOfRange)
        );
        assert_eq!(zone.offset_bounds(), (offset, offset));
        assert_eq!(
            zone.offset_bounds_between(Timestamp(0), Timestamp(1)),
            Ok((offset, offset))
        );
        assert_eq!(
            zone.offset_bounds_between(Timestamp(1), Timestamp(0)),
            Err(ResolveError::OutOfRange)
        );
    }
    assert_eq!(
        ResolveError::OutOfRange.to_string(),
        "timezone value is out of range"
    );
    assert_eq!(
        ResolveError::InvalidResolution.to_string(),
        "invalid timezone resolution"
    );
}

#[derive(Debug)]
struct ScriptedGap {
    before: Timestamp,
    before_local: CivilDateTime,
    after_local: CivilDateTime,
}

impl TimeZoneResolver for ScriptedGap {
    fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
        if instant == self.before {
            Ok(self.before_local)
        } else if self.before.checked_add(1) == Some(instant) {
            Ok(self.after_local)
        } else {
            Err(ResolveError::OutOfRange)
        }
    }

    fn resolve(&self, _local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        Ok(LocalResolution::Gap {
            before: self.before,
            after: self.before.checked_add(1).ok_or(ResolveError::OutOfRange)?,
        })
    }

    fn offset_bounds(&self) -> (i32, i32) {
        (-3600, 3600)
    }
}

#[test]
fn shift_propagates_failure_converting_the_after_boundary() {
    struct FailsAfter;

    impl TimeZoneResolver for FailsAfter {
        fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
            if instant == Timestamp(-1) {
                CivilDateTime::from_unix_seconds(-1).map_err(|_error| ResolveError::OutOfRange)
            } else {
                Err(ResolveError::OutOfRange)
            }
        }

        fn resolve(&self, _local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
            Ok(LocalResolution::Gap {
                before: Timestamp(-1),
                after: Timestamp(0),
            })
        }

        fn offset_bounds(&self) -> (i32, i32) {
            (0, 3600)
        }
    }

    let local = CivilDateTime::from_unix_seconds(1800).expect("skipped local time");
    assert_eq!(
        resolve(
            &FailsAfter as &dyn TimeZoneResolver,
            local,
            Policies {
                gap: GapPolicy::ShiftForward,
                fold: FoldPolicy::Earlier,
            }
        ),
        Err(ResolveError::OutOfRange),
    );
}

#[test]
fn shift_rejects_inconsistent_wall_boundaries_and_instant_overflow() {
    let epoch = CivilDateTime::from_unix_seconds(0).expect("epoch");
    let policies = Policies {
        gap: GapPolicy::ShiftForward,
        fold: FoldPolicy::Earlier,
    };
    for (before, after, requested) in [(0, 0, 0), (0, 3600, 0), (-1, 3600, 3600)] {
        let zone = ScriptedGap {
            before: Timestamp(-1),
            before_local: epoch.checked_add_seconds(before).expect("before"),
            after_local: epoch.checked_add_seconds(after).expect("after"),
        };
        let local = epoch.checked_add_seconds(requested).expect("requested");
        for (gap, first) in [
            (GapPolicy::Skip, None),
            (GapPolicy::ClampForward, Some(Timestamp(0))),
        ] {
            assert_eq!(
                resolve(&zone, local, Policies { gap, ..policies }),
                Ok([first, None])
            );
        }
        assert_eq!(
            resolve(&zone as &dyn TimeZoneResolver, local, policies),
            Err(ResolveError::InvalidResolution),
        );
    }
    let zone = ScriptedGap {
        before: Timestamp(i64::MAX - 1),
        before_local: epoch.checked_add_seconds(-1).expect("before"),
        after_local: epoch.checked_add_seconds(3600).expect("after"),
    };
    assert_eq!(
        resolve(
            (&zone) as &dyn TimeZoneResolver,
            epoch.checked_add_seconds(1800).expect("requested"),
            policies
        ),
        Err(ResolveError::OutOfRange),
    );
}
