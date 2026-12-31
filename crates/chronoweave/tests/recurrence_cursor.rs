//! Recurrence cursor ordering, timezone resolution, and work budgets.
#![cfg(feature = "rrule")]

use chronoweave::{
    core::{CivilDateTime, LocalResolution, ResolveError, TimeZoneResolver, Timestamp, Utc},
    rrule::{Error, Rule, Start, TimeDomain, WorkBudget},
};
use std::cell::Cell;

include!("common/probe_zone.rs");

#[test]
fn later_interval_certificate_errors_propagate_without_panicking_and_fuse() {
    struct Certificate(Cell<bool>);
    impl TimeZoneResolver for Certificate {
        fn offset_bounds(&self) -> (i32, i32) {
            (0, 1)
        }
        fn offset_bounds_between(
            &self,
            _: Timestamp,
            _: Timestamp,
        ) -> Result<(i32, i32), ResolveError> {
            Ok(if self.0.get() { (2, 2) } else { (0, 1) })
        }
        fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
            Utc.local_at(instant)
        }
        fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
            Utc.resolve(local)
        }
    }
    let zone = Certificate(Cell::new(false));
    let start = Start::new(
        CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("start"),
        TimeDomain::Floating,
    );
    let rule = Rule::parse("FREQ=SECONDLY;COUNT=2").expect("rule");
    let mut cursor = rule.cursor(start, &zone).expect("cursor");
    assert_eq!(
        cursor.next().expect("first").expect("value").local,
        start.local
    );
    zone.0.set(true);
    assert_eq!(
        cursor.next(),
        Some(Err(Error::TimeZone(ResolveError::InvalidResolution)))
    );
    assert_eq!(cursor.next(), None);
}

#[test]
fn malformed_generated_gaps_and_second_pass_failures_propagate_and_fuse() {
    let local = CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("start");
    let start = Start::new(local, TimeDomain::Zoned);
    let rule = Rule::parse("FREQ=SECONDLY;COUNT=2").expect("rule");
    let malformed = ProbeZone {
        bounds: (0, 0),
        reads: Cell::new(0),
        convert: |candidate, _| {
            if candidate == local {
                Utc.resolve(candidate)
            } else {
                Ok(LocalResolution::Gap {
                    before: Timestamp(local.unix_seconds()),
                    after: Timestamp(local.unix_seconds() + 2),
                })
            }
        },
    };
    let mut cursor = rule.cursor(start, &malformed).expect("cursor");
    assert_eq!(
        cursor.next().expect("first").expect("resolved").local,
        local
    );
    assert_eq!(
        cursor.next(),
        Some(Err(Error::TimeZone(ResolveError::InvalidResolution)))
    );
    assert_eq!(cursor.next(), None);

    let failing = ProbeZone {
        bounds: (0, 1),
        reads: Cell::new(0),
        convert: |_, call: usize| {
            if call == 0 {
                Ok(LocalResolution::Gap {
                    before: Timestamp(local.unix_seconds() - 1),
                    after: Timestamp(local.unix_seconds()),
                })
            } else {
                Err(ResolveError::OutOfRange)
            }
        },
    };
    let mut cursor = rule
        .cursor(start, &failing as &dyn TimeZoneResolver)
        .expect("cursor");
    assert_eq!(
        cursor.next(),
        Some(Err(Error::TimeZone(ResolveError::OutOfRange)))
    );
    assert_eq!(cursor.next(), None);
    assert_eq!(failing.reads.get(), 2);
}

#[test]
fn equality_at_a_probe_bound_still_resolves_errors_and_preserves_first_metadata() {
    let local = CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("start");
    let start = Start::new(local, TimeDomain::Zoned);
    let second = local.checked_add_seconds(1).expect("second");
    let rule = Rule::parse("FREQ=SECONDLY;COUNT=2").expect("rule");
    let failing = ProbeZone {
        bounds: (0, 1),
        reads: Cell::new(0),
        convert: |candidate, _| {
            if candidate == second {
                Err(ResolveError::OutOfRange)
            } else {
                Utc.resolve(candidate)
            }
        },
    };
    let mut cursor = rule
        .cursor(start, &failing as &dyn TimeZoneResolver)
        .expect("cursor");
    assert_eq!(
        cursor.next(),
        Some(Err(Error::TimeZone(ResolveError::OutOfRange)))
    );
    assert_eq!(cursor.next(), None);
    assert_eq!(failing.reads.get(), 2);
    let collision = ProbeZone {
        bounds: (0, 1),
        reads: Cell::new(0),
        convert: |candidate, _| {
            if candidate == second {
                Ok(LocalResolution::Unique(Timestamp(local.unix_seconds())))
            } else {
                Utc.resolve(candidate)
            }
        },
    };
    let occurrences: Vec<_> = rule
        .cursor(start, &collision)
        .expect("cursor")
        .map(|occurrence| occurrence.expect("resolved"))
        .collect();
    assert_eq!(occurrences.len(), 2);
    assert_eq!(occurrences[0].local, local);
    assert_eq!(
        occurrences[1].local,
        local.checked_add_seconds(2).expect("third")
    );
}

#[test]
fn fixed_offset_positions_resolve_only_selected_candidates_and_variable_errors_propagate() {
    let local = CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("start");
    let start = Start::new(local, TimeDomain::Zoned);
    let rule = Rule::parse("FREQ=DAILY;BYSECOND=0,1;BYSETPOS=1;COUNT=2").expect("rule");
    let fixed = ProbeZone {
        bounds: (0, 0),
        reads: Cell::new(0),
        convert: |candidate, _| Utc.resolve(candidate),
    };
    let mut cursor = rule
        .cursor(start, &fixed as &dyn TimeZoneResolver)
        .expect("cursor");
    assert_eq!(
        cursor.next().expect("first").expect("resolved").local,
        local
    );
    assert_eq!(fixed.reads.get(), 1);
    assert_eq!(
        cursor.next().expect("second").expect("resolved").local,
        local.checked_add_seconds(86400).expect("tomorrow")
    );
    assert_eq!(fixed.reads.get(), 2);
    let failing = ProbeZone {
        bounds: (0, 1),
        reads: Cell::new(0),
        convert: |candidate, call: usize| {
            if call == 2 {
                Err(ResolveError::OutOfRange)
            } else {
                Utc.resolve(candidate)
            }
        },
    };
    let mut cursor = rule
        .cursor(start, &failing as &dyn TimeZoneResolver)
        .expect("cursor");
    assert_eq!(
        cursor.next(),
        Some(Err(Error::TimeZone(ResolveError::OutOfRange)))
    );
    assert_eq!(cursor.next(), None);
}

#[test]
fn successful_periods_reset_cycle_budget_before_the_next_full_cycle() {
    let local = CivilDateTime::new(2000, 2, 29, 0, 0, 0).expect("leap day");
    let rule =
        Rule::parse("FREQ=YEARLY;INTERVAL=400;COUNT=3;BYMONTH=2;BYMONTHDAY=29").expect("rule");
    let actual: Vec<_> = rule
        .cursor(
            Start::new(local, TimeDomain::Utc),
            &Utc as &dyn TimeZoneResolver,
        )
        .expect("cursor")
        .map(|occurrence| occurrence.expect("resolved").local)
        .collect();
    assert_eq!(
        actual,
        [2000, 2400, 2800].map(|year| CivilDateTime::new(year, 2, 29, 0, 0, 0).expect("leap day"))
    );
}

#[test]
fn until_checks_each_resolved_instant_not_just_the_first_wall_candidate() {
    let local = CivilDateTime::new(1970, 1, 1, 0, 0, 0).expect("epoch");
    let rule = Rule::parse("FREQ=DAILY;BYSECOND=0,1;UNTIL=19691231T233000Z").expect("rule");
    let zone = ProbeZone {
        bounds: (0, 3600),
        reads: Cell::new(0),
        convert: |candidate: CivilDateTime, _| {
            Ok(LocalResolution::Unique(Timestamp(
                candidate.unix_seconds() - if candidate.second() == 1 { 3600 } else { 0 },
            )))
        },
    };
    let mut cursor = rule
        .cursor(
            Start::new(local, TimeDomain::Zoned),
            &zone as &dyn TimeZoneResolver,
        )
        .expect("cursor");
    let occurrence = cursor.next().expect("included").expect("resolved");
    assert_eq!(
        occurrence.local,
        local.checked_add_seconds(1).expect("second")
    );
    assert_eq!(occurrence.instant, Timestamp(-3599));
    assert_eq!(cursor.next(), None);
}

#[test]
fn rule_membership_keeps_utc_isolation_lower_bounds_and_resolver_errors() {
    struct Zone {
        rejected: CivilDateTime,
        reads: Cell<usize>,
        bounds: (i32, i32),
    }
    impl TimeZoneResolver for Zone {
        fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
            Utc.local_at(instant)
        }

        fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
            self.reads.set(self.reads.get() + 1);
            if local == self.rejected {
                Err(ResolveError::OutOfRange)
            } else {
                Utc.resolve(local)
            }
        }

        fn offset_bounds(&self) -> (i32, i32) {
            self.bounds
        }
    }
    let local = CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("start");
    let rule = Rule::parse("FREQ=DAILY;COUNT=2").expect("rule");
    let mut zone = Zone {
        rejected: local,
        reads: Cell::new(0),
        bounds: (1, -1),
    };
    assert_eq!(zone.local_at(Timestamp(local.unix_seconds())), Ok(local));
    let utc = Start::new(local, TimeDomain::Utc);
    assert_eq!(
        rule.matches(utc, local, &zone as &dyn TimeZoneResolver),
        Ok(true)
    );
    assert_eq!(zone.reads.get(), 0);
    let start = Start::new(local, TimeDomain::Zoned);
    assert_eq!(
        rule.matches(start, local, &zone as &dyn TimeZoneResolver),
        Err(Error::TimeZone(ResolveError::InvalidResolution))
    );
    zone.bounds = (0, 3600);
    assert_eq!(
        rule.matches(
            start,
            local.checked_add_seconds(-1).expect("before"),
            &zone as &dyn TimeZoneResolver
        ),
        Ok(false)
    );
    assert_eq!(zone.reads.get(), 0);
    assert_eq!(
        rule.matches(start, local, &zone as &dyn TimeZoneResolver),
        Err(Error::TimeZone(ResolveError::OutOfRange))
    );
    zone.reads.set(0);
    assert_eq!(
        rule.matches(
            start,
            local.checked_add_seconds(86400).expect("next"),
            &zone as &dyn TimeZoneResolver
        ),
        Err(Error::TimeZone(ResolveError::OutOfRange))
    );
    assert_eq!(zone.reads.get(), 2);
    let positional = Rule::parse("FREQ=DAILY;BYHOUR=0,1;BYSETPOS=-1").expect("rule");
    assert_eq!(
        positional.matches(
            start,
            local.checked_add_seconds(86400).expect("next"),
            &zone as &dyn TimeZoneResolver
        ),
        Ok(false)
    );
}

#[test]
fn unbudgeted_lookahead_reuses_the_prescan_of_the_next_period() {
    let start = Start::new(
        CivilDateTime::from_unix_seconds(0).expect("epoch"),
        TimeDomain::Zoned,
    );
    let zone = ProbeZone {
        bounds: (0, 1),
        reads: Cell::new(0),
        convert: |candidate, _| Utc.resolve(candidate),
    };
    let rule = Rule::parse("FREQ=DAILY;BYHOUR=0;BYSETPOS=1").expect("rule");
    let mut cursor = rule.cursor(start, &zone).expect("cursor");
    assert_eq!(
        cursor.next().expect("first").expect("UTC").instant,
        Timestamp(0)
    );
    zone.reads.set(0);
    assert_eq!(
        cursor.next().expect("second").expect("UTC").instant,
        Timestamp(86400)
    );
    // One prescan for each of yesterday, today and tomorrow, plus today's resolution.
    assert_eq!(zone.reads.get(), 4);
}

#[test]
fn budgeted_ordered_lookahead_charges_the_rescan_but_not_consumed_instants() {
    let local = CivilDateTime::from_unix_seconds(0).expect("epoch");
    let start = Start::new(local, TimeDomain::Zoned);
    let zone = ProbeZone {
        bounds: (0, 1),
        reads: Cell::new(0),
        convert: |candidate, _| Utc.resolve(candidate),
    };
    let rule = Rule::parse("FREQ=SECONDLY").expect("rule");
    let budget = WorkBudget::new(28);
    let mut cursor = rule
        .cursor_with_work_budget(start, &zone, &budget)
        .expect("cursor");
    for second in [0, 1] {
        assert_eq!(
            cursor.next().expect("next").expect("resolved").instant,
            Timestamp(second)
        );
    }
    // Three local reads on the first pass, five on the second, and two resolutions each.
    assert_eq!(budget.remaining(), 0);
    assert_eq!(zone.reads.get(), 4);
}
