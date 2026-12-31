use super::{
    Engine, Grid, HOUR, MINUTE, Rule, SECOND, Start, TimeDomain, date_matches, next_time_floor,
    nth, period_days, time_residue_possible, week_start,
};
use crate::core::{
    CivilDate, CivilDateTime, LocalResolution, ResolveError, TimeZoneResolver, Timestamp, Utc,
};
use ::core::{array, cell::Cell};
use std::{format, thread_local, vec::Vec};

#[test]
fn seek_aligns_complete_calendar_periods_without_replaying_earlier_periods() {
    let start = Start::new(
        CivilDateTime::new(2019, 3, 5, 13, 17, 19).expect("start"),
        TimeDomain::Utc,
    );
    let after = Timestamp(
        CivilDateTime::new(2035, 8, 6, 13, 17, 19)
            .expect("boundary")
            .unix_seconds(),
    );
    for (name, interval, year, month) in [
        ("MONTHLY", 1, 2035, 8),
        ("MONTHLY", 7, 2035, 7),
        ("YEARLY", 1, 2035, 1),
        ("YEARLY", 7, 2033, 1),
    ] {
        let rule = Rule::parse(format!("FREQ={name};INTERVAL={interval}")).expect("rule");
        let mut cursor = rule.cursor(start, &Utc).expect("cursor");
        cursor.seek(after);
        assert_eq!(
            cursor.engine.period,
            Some(CivilDateTime::new(year, month, 1, 0, 0, 0).expect("period")),
            "{name}/{interval}"
        );
    }
}

#[test]
fn seek_aligns_submonthly_periods_to_their_frequency_not_individual_seconds() {
    let start = Start::new(
        CivilDateTime::new(2019, 3, 5, 13, 17, 19).expect("start"),
        TimeDomain::Utc,
    );
    let after = Timestamp(
        CivilDateTime::new(2019, 3, 18, 0, 0, 1)
            .expect("boundary")
            .unix_seconds(),
    );
    for (name, second) in [
        ("SECONDLY", 2),
        ("MINUTELY", 0),
        ("HOURLY", 0),
        ("DAILY", 0),
        ("WEEKLY", 0),
    ] {
        let rule = Rule::parse(format!("FREQ={name}")).expect("rule");
        let mut cursor = rule.cursor(start, &Utc).expect("cursor");
        cursor.seek(after);
        assert_eq!(
            cursor.engine.period,
            Some(CivilDateTime::new(2019, 3, 18, 0, 0, second).expect("period")),
            "{name}"
        );
    }
}

#[test]
fn seek_preserves_strict_cursor_order_when_the_boundary_is_already_a_match() {
    let start = Start::new(
        CivilDateTime::new(2024, 1, 1, 13, 17, 19).expect("start"),
        TimeDomain::Utc,
    );
    let after = Timestamp(start.local.unix_seconds());
    for name in ["MINUTELY", "HOURLY", "DAILY", "WEEKLY", "MONTHLY", "YEARLY"] {
        let rule = Rule::parse(format!("FREQ={name}")).expect("rule");
        let mut cursor = rule.cursor(start, &Utc).expect("cursor");
        cursor.seek(after);
        assert!(
            cursor.next().expect("next").expect("value").instant > after,
            "{name}"
        );
    }
}

#[test]
fn seek_respects_the_last_second_and_saturates_an_oversized_counted_rank() {
    let start = Start::new(
        CivilDateTime::from_unix_seconds(0).expect("epoch"),
        TimeDomain::Utc,
    );
    let rule = Rule::parse("FREQ=SECONDLY").expect("rule");
    let mut cursor = rule.cursor(start, &Utc).expect("cursor");
    cursor.seek(Timestamp(super::MAX_CIVIL - 1));
    assert_eq!(
        cursor.next().expect("last").expect("UTC").instant,
        Timestamp(super::MAX_CIVIL)
    );
    let counted = Rule::parse("FREQ=SECONDLY;COUNT=4294967295").expect("rule");
    let mut cursor = counted.cursor(start, &Utc).expect("cursor");
    cursor.seek(Timestamp(i64::from(u32::MAX)));
    assert_eq!(cursor.next(), None);

    let hourly = Rule::parse("FREQ=HOURLY").expect("rule");
    let mut cursor = hourly
        .cursor(Start::new(start.local, TimeDomain::Zoned), &Utc)
        .expect("cursor");
    cursor.seek(Timestamp(0));
    assert_eq!(
        cursor.next().expect("later").expect("UTC").instant,
        Timestamp(3600)
    );
}

#[test]
fn seek_past_the_supported_calendar_discards_the_period_without_replaying_it() {
    let start = Start::new(
        CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("start"),
        TimeDomain::Utc,
    );
    let rule = Rule::parse("FREQ=SECONDLY").expect("rule");
    let mut cursor = rule.cursor(start, &Utc).expect("cursor");
    cursor.seek(Timestamp(i64::MAX));
    assert!(cursor.engine.period.is_none());
    assert_eq!(cursor.next(), None);
}

#[test]
fn excluded_earliest_instants_stop_the_local_stream_before_resolution() {
    use ::core::ops::Bound;
    let start = Start::new(
        CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("start"),
        TimeDomain::Floating,
    );
    let rule = Rule::parse("FREQ=DAILY").expect("rule");
    let mut engine = Engine::new(&rule, start, &Utc, (0, 1));
    engine.upper = Bound::Excluded(Timestamp(start.local.unix_seconds() - 1));
    assert_eq!(engine.next_local().expect("excluded boundary"), None);
}

include!("../../tests/common/probe_zone.rs");

thread_local! {
    static GRID_READS: Cell<usize> = const { Cell::new(0) };
    static DATE_QUERIES: Cell<usize> = const { Cell::new(0) };
    static ORDINAL_READS: Cell<usize> = const { Cell::new(0) };
}

pub(super) fn record_grid_read() {
    GRID_READS.set(GRID_READS.get() + 1);
}

pub(super) fn record_date_query() {
    DATE_QUERIES.set(DATE_QUERIES.get() + 1);
}

pub(super) fn record_ordinal_read() {
    ORDINAL_READS.set(ORDINAL_READS.get() + 1);
}

#[test]
fn consumed_variable_offset_candidates_do_not_accumulate_rescan_work() {
    let local = CivilDateTime::new(1969, 1, 1, 0, 0, 0).expect("start");
    let zone = ProbeZone {
        bounds: (2, 3),
        reads: Cell::new(0),
        convert: |candidate: CivilDateTime, _| {
            Ok(LocalResolution::Unique(Timestamp(
                candidate.unix_seconds() - 2,
            )))
        },
    };
    let rule = Rule::parse("FREQ=SECONDLY;COUNT=8").expect("rule");
    let mut cursor = rule
        .cursor(
            Start::new(local, TimeDomain::Zoned),
            &zone as &dyn TimeZoneResolver,
        )
        .expect("cursor");
    for index in 0..8 {
        GRID_READS.set(0);
        let occurrence = cursor.next().expect("occurrence").expect("resolved");
        assert_eq!(
            occurrence.local,
            local.checked_add_seconds(index).expect("tick")
        );
        assert!(
            GRID_READS.get() <= if index == 0 { 3 } else { 5 },
            "tick {index}: {} grid reads",
            GRID_READS.get()
        );
    }
    assert_eq!(cursor.next(), None);
}

#[test]
fn exhausted_cursors_and_engines_do_no_further_calendar_or_candidate_work() {
    use super::Until;
    let local = CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("start");
    let rule = Rule::parse("FREQ=DAILY;UNTIL=20231231T235959Z").expect("rule");
    let zone = ProbeZone {
        bounds: (0, 1),
        reads: Cell::new(0),
        convert: |candidate, _| Utc.resolve(candidate),
    };
    for domain in [TimeDomain::Utc, TimeDomain::Zoned] {
        let mut cursor = rule
            .cursor(Start::new(local, domain), &zone as &dyn TimeZoneResolver)
            .expect("cursor");
        DATE_QUERIES.set(0);
        assert_eq!(cursor.next(), None);
        let work = DATE_QUERIES.get();
        assert!(work > 0);
        for _ in 0..3 {
            assert_eq!(cursor.next(), None);
            assert_eq!(DATE_QUERIES.get(), work);
        }
    }
    for until in [
        Until::Local(local.checked_add_seconds(-1).expect("before")),
        Until::Date(local.date().checked_add_days(-1).expect("yesterday")),
    ] {
        let mut rule = Rule::parse("FREQ=DAILY").expect("rule");
        rule.until = Some(until);
        let mut engine = Engine::new(
            &rule,
            Start::new(local, TimeDomain::Floating),
            &Utc as &dyn TimeZoneResolver,
            (0, 0),
        );
        assert_eq!(engine.next_local().expect("exhausted"), None);
        let work = engine.candidate_reads.get();
        assert_eq!(engine.next_local().expect("fused"), None);
        assert_eq!(engine.candidate_reads.get(), work);
    }
    let end = CivilDateTime::new(9999, 12, 31, 0, 0, 0).expect("last day");
    let rule = Rule::parse("FREQ=DAILY;BYHOUR=0;BYSETPOS=2").expect("rule");
    let mut engine = Engine::new(
        &rule,
        Start::new(end, TimeDomain::Utc),
        &Utc as &dyn TimeZoneResolver,
        (0, 0),
    );
    assert_eq!(engine.next_local().expect("impossible position"), None);
    assert_eq!(engine.candidate_reads.get(), 0);
}

#[test]
fn date_positions_ignore_clocks_for_owned_and_borrowed_rules() {
    let local = CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("midnight");
    let start = Start::new(local, TimeDomain::Date);
    let rule = Rule::parse("FREQ=MONTHLY;BYDAY=MO;BYHOUR=9,17;BYSETPOS=1;COUNT=2")
        .expect("legacy DATE rule");
    let mut set = crate::rrule::RecurrenceSet::<1, 0>::new(start).expect("set");
    set.add_rule(rule).expect("capacity");
    let zone: &dyn TimeZoneResolver = &Utc;
    let expected = [
        local,
        CivilDateTime::new(2024, 2, 5, 0, 0, 0).expect("midnight"),
    ];
    let owned = rule.cursor(start, zone).expect("rule");
    let borrowed = set.cursor(zone).expect("set");
    assert!(owned.map(|item| item.expect("date").local).eq(expected));
    assert!(borrowed.map(|item| item.expect("date").local).eq(expected));
}

#[test]
fn variable_offset_set_positions_count_valid_candidates_once() {
    use crate::core::{LocalResolution, ResolveError, Timestamp};
    struct Zone {
        reads: Cell<usize>,
    }
    impl TimeZoneResolver for Zone {
        fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
            Utc.local_at(instant)
        }

        fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
            self.reads.set(self.reads.get() + 1);
            if local.hour() == 1 {
                Ok(LocalResolution::Gap {
                    before: Timestamp(local.unix_seconds() - 1),
                    after: Timestamp(local.unix_seconds()),
                })
            } else {
                Utc.resolve(local)
            }
        }

        fn offset_bounds(&self) -> (i32, i32) {
            (0, 3600)
        }
    }
    let period = CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("period");
    let start = Start::new(period, TimeDomain::Zoned);
    for selector in ["", ";BYSETPOS=-1", ";BYSETPOS=2"] {
        let rule = Rule::parse(format!("FREQ=DAILY;BYHOUR=0,1,2{selector}")).expect("rule");
        let zone = Zone {
            reads: Cell::new(0),
        };
        let mut engine = Engine::new(
            &rule,
            start,
            &zone as &dyn TimeZoneResolver,
            zone.offset_bounds(),
        );
        engine.prepare(period).expect("prepare");
        assert_eq!(engine.total, 3);
        assert_eq!(engine.valid_total, if selector.is_empty() { 3 } else { 2 });
        assert_eq!(zone.reads.get(), if selector.is_empty() { 0 } else { 3 });
        assert_eq!(
            engine.candidate_reads.get(),
            if selector.is_empty() { 0 } else { 3 }
        );
        assert!(engine.ready);
        assert_eq!(engine.rank, 0);
        assert_eq!(engine.valid_rank, 0);
        if !selector.is_empty() {
            assert_eq!(
                engine.next_local().expect("last valid occurrence"),
                Some(CivilDateTime::new(2024, 1, 1, 2, 0, 0).expect("clock"))
            );
        }
    }
}

#[test]
fn set_positions_resume_by_valid_rank_after_a_gap_and_propagate_rescan_errors() {
    let local = CivilDateTime::from_unix_seconds(0).expect("epoch");
    let start = Start::new(local, TimeDomain::Zoned);
    let rule = Rule::parse("FREQ=DAILY;BYHOUR=0,1,2,3;BYSETPOS=2,3").expect("rule");
    let zone = ProbeZone {
        bounds: (0, 3600),
        reads: Cell::new(0),
        convert: |candidate: CivilDateTime, _| {
            if candidate.hour() == 1 {
                Ok(LocalResolution::Gap {
                    before: Timestamp(3599),
                    after: Timestamp(3600),
                })
            } else {
                Utc.resolve(candidate)
            }
        },
    };
    let budget = super::WorkBudget::new(100);
    let mut cursor = rule.cursor(start, &zone).expect("cursor");
    assert_eq!(
        cursor.engine.next_local(),
        Ok(local.checked_add_seconds(7200))
    );
    cursor.set_work_budget(&budget);
    assert_eq!(
        cursor.engine.next_local(),
        Ok(local.checked_add_seconds(10800))
    );

    let failing = ProbeZone {
        bounds: (0, 1),
        reads: Cell::new(0),
        convert: |candidate, call| {
            if call == 4 {
                Err(ResolveError::OutOfRange)
            } else {
                Utc.resolve(candidate)
            }
        },
    };
    let mut cursor = rule
        .cursor_with_work_budget(start, &failing, &budget)
        .expect("cursor");
    assert_eq!(
        cursor.engine.next_local(),
        Err(crate::rrule::Error::TimeZone(ResolveError::OutOfRange))
    );
}

#[test]
fn gap_free_position_jumps_depend_on_the_budget_and_offset_certificate() {
    let local = CivilDateTime::from_unix_seconds(0).expect("epoch");
    let start = Start::new(local, TimeDomain::Zoned);
    let rule = Rule::parse("FREQ=DAILY;BYHOUR=0,1,2;BYSETPOS=-1").expect("rule");
    for (bounds, budgeted, reads) in [((0, 0), true, 0), ((0, 1), false, 3), ((0, 1), true, 6)] {
        let zone = ProbeZone {
            bounds,
            reads: Cell::new(0),
            convert: |candidate, _| Utc.resolve(candidate),
        };
        let budget = super::WorkBudget::new(100);
        let mut cursor = rule.cursor(start, &zone).expect("cursor");
        if budgeted {
            cursor.set_work_budget(&budget);
        }
        assert_eq!(
            cursor.engine.next_local(),
            Ok(local.checked_add_seconds(7200))
        );
        assert_eq!(zone.reads.get(), reads);
    }
}

#[test]
fn simple_periods_keep_the_clock_phase_and_reset_only_on_a_match() {
    let local = CivilDateTime::new(2024, 1, 1, 0, 12, 34).expect("start");
    let start = Start::new(local, TimeDomain::Utc);
    for text in ["FREQ=DAILY", "FREQ=HOURLY;BYHOUR=2", "FREQ=MINUTELY"] {
        let rule = Rule::parse(text).expect("rule");
        let mut engine = Engine::new(&rule, start, &Utc, (0, 0));
        engine.elapsed = 7;
        let expected = if text.contains("BYHOUR") {
            local.checked_add_seconds(7200)
        } else {
            Some(local)
        };
        assert_eq!(engine.next_local(), Ok(expected));
        assert_eq!(engine.prepared_periods, 0);
        assert_eq!((engine.total, engine.elapsed), (1, 1));
        let budget = super::WorkBudget::new(0);
        engine.budget = Some(&budget);
        assert_eq!(engine.next_local(), Err(crate::rrule::Error::WorkLimit));
    }
    let rule = Rule::parse("FREQ=HOURLY;BYHOUR=2").expect("rule");
    let mut engine = Engine::new(&rule, start, &Utc, (0, 0));
    engine.elapsed = engine.cycle;
    assert_eq!(engine.next_local(), Ok(None));
}

#[test]
fn signed_month_days_agree_with_daily_scans_across_word_and_year_boundaries() {
    for year in [1900, 2000, 2023, 2024] {
        let local = CivilDateTime::new(year, 1, 1, 0, 0, 0).expect("start");
        let start = Start::new(local, TimeDomain::Utc);
        for filters in [
            "",
            ";BYMONTH=2,3,6,12",
            ";BYDAY=TU,SA",
            ";BYMONTH=2,12;BYDAY=MO",
            ";BYHOUR=1,2",
            ";BYDAY=1MO",
            ";BYYEARDAY=1,31",
            ";BYWEEKNO=1",
        ] {
            let rule = Rule::parse(format!(
                "FREQ=YEARLY;BYMONTHDAY=1,5,28,29,31,-1,-2,-31{filters}"
            ))
            .expect("rule");
            let mut fast = Engine::new(&rule, start, &Utc as &dyn TimeZoneResolver, (0, 0));
            let mut scan = fast.copy();
            let budget = super::WorkBudget::new(367);
            scan.budget = Some(&budget);
            DATE_QUERIES.set(0);
            fast.prepare(local).expect("month masks");
            if filters.is_empty() {
                assert_eq!(DATE_QUERIES.get(), 0);
                GRID_READS.set(0);
                assert_eq!(fast.candidate(0), Some(local));
                assert_eq!(GRID_READS.get(), 0);
            }
            scan.prepare(local).expect("daily scan");
            assert_eq!(
                budget.used(),
                if year == 2000 || year == 2024 {
                    367
                } else {
                    366
                }
            );
            assert_eq!(fast.dates, scan.dates, "{year}{filters}");
            assert_eq!(fast.total, scan.total, "{year}{filters}");
        }
    }
}

#[test]
fn weekday_masks_clip_partial_weeks_but_not_full_calendar_endpoints() {
    for (year, month, day, week_start, count, scans) in [
        (1, 1, 1, "SU", 6, 6),
        (1, 1, 1, "MO", 7, 0),
        (9999, 12, 31, "MO", 5, 5),
        (9999, 12, 31, "SA", 7, 0),
        (9999, 12, 31, "SU", 6, 6),
    ] {
        let local = CivilDateTime::new(year, month, day, 0, 0, 0).expect("edge");
        let rule = Rule::parse(format!(
            "FREQ=WEEKLY;WKST={week_start};BYDAY=MO,TU,WE,TH,FR,SA,SU"
        ))
        .expect("rule");
        let mut engine = Engine::new(&rule, Start::new(local, TimeDomain::Utc), &Utc, (0, 0));
        DATE_QUERIES.set(0);
        engine
            .prepare(engine.period.expect("period"))
            .expect("prepare");
        assert_eq!(engine.total, count);
        assert_eq!(DATE_QUERIES.get(), scans);
    }
}

#[test]
fn weekly_positions_probe_each_selected_date_for_gaps() {
    let local = CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("Monday");
    let rule = Rule::parse("FREQ=WEEKLY;BYDAY=MO,WE,FR;BYSETPOS=2").expect("rule");
    let zone = ProbeZone {
        bounds: (0, 3600),
        reads: Cell::new(0),
        convert: |candidate: CivilDateTime, _| {
            if candidate.day() == 3 {
                Ok(LocalResolution::Gap {
                    before: Timestamp(candidate.unix_seconds() - 1),
                    after: Timestamp(candidate.unix_seconds()),
                })
            } else {
                Utc.resolve(candidate)
            }
        },
    };
    let mut engine = Engine::new(
        &rule,
        Start::new(local, TimeDomain::Zoned),
        &zone,
        zone.bounds,
    );
    assert_eq!(
        engine.next_local(),
        Ok(local.checked_add_seconds(4 * 86400))
    );
    assert_eq!(engine.valid_total, 2);
    let filtered = Rule::parse("FREQ=WEEKLY;BYDAY=WE;BYMONTH=1").expect("rule");
    let mut engine = Engine::new(&filtered, Start::new(local, TimeDomain::Utc), &Utc, (0, 0));
    assert_eq!(
        engine.next_local(),
        Ok(local.checked_add_seconds(2 * 86400))
    );
}

#[test]
fn ordinary_weekdays_skip_unmatched_dates_before_calendar_and_ordinal_work() {
    let period = CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("period");
    let rule = Rule::parse("FREQ=YEARLY;BYDAY=MO").expect("rule");
    let expected: Vec<_> = (0..366)
        .filter_map(|offset| {
            let date = period.date().checked_add_days(offset).expect("date");
            (date.weekday() == crate::core::Weekday::Monday).then_some(clock(date, 0))
        })
        .collect();
    let zone: &dyn TimeZoneResolver = &Utc;
    let mut engine = Engine::new(&rule, Start::new(period, TimeDomain::Utc), zone, (0, 0));
    DATE_QUERIES.set(0);
    ORDINAL_READS.set(0);
    engine.prepare(period).expect("prepare");
    assert_eq!(DATE_QUERIES.get(), 0);
    assert_eq!(ORDINAL_READS.get(), 0);
    let actual: Vec<_> = (0..engine.total)
        .map(|rank| engine.candidate(rank).expect("candidate"))
        .collect();
    assert_eq!(actual, expected);
    let budget = super::WorkBudget::new(367);
    engine.budget = Some(&budget);
    engine.prepare(period).expect("budgeted prepare");
    assert_eq!(DATE_QUERIES.get(), expected.len());
    assert_eq!(engine.total as usize, expected.len());
    let tuesday = period.date().checked_add_days(1).expect("Tuesday");
    assert!(!date_matches(&rule, period.date(), period, tuesday));
    assert_eq!(ORDINAL_READS.get(), 0);

    let first = CivilDateTime::new(1, 1, 1, 0, 0, 0).expect("calendar start");
    let weekly = Rule::parse("FREQ=WEEKLY;WKST=SU").expect("rule");
    let mut engine = Engine::new(&weekly, Start::new(first, TimeDomain::Utc), zone, (0, 0));
    let period = engine.period.expect("initial week");
    engine.prepare(period).expect("bounded week");
    assert!(engine.first_day < first.date().unix_days());
    for rank in 0..engine.total {
        assert!(engine.candidate(rank).expect("candidate") >= first);
    }

    let midmonth = CivilDateTime::new(2024, 1, 15, 9, 0, 0).expect("start");
    let monthly = Rule::parse("FREQ=MONTHLY;BYMONTHDAY=1,31;BYHOUR=9").expect("rule");
    let mut engine = Engine::new(
        &monthly,
        Start::new(midmonth, TimeDomain::Utc),
        zone,
        (0, 0),
    );
    engine
        .prepare(engine.period.expect("initial month"))
        .expect("complete month");
    assert!(engine.candidate(0).expect("first monthly candidate") < midmonth);
    assert_eq!(
        engine.next_local().expect("lower bound"),
        Some(CivilDateTime::new(2024, 1, 31, 9, 0, 0).expect("last monthly candidate"))
    );
}

fn clock(date: CivilDate, seconds: u32) -> CivilDateTime {
    CivilDateTime::from_date(
        date,
        u8::try_from(seconds / 3600).expect("hour"),
        u8::try_from(seconds / 60 % 60).expect("minute"),
        u8::try_from(seconds % 60).expect("second"),
    )
    .expect("valid clock")
}

#[test]
fn initial_periods_and_cycle_limits_follow_calendar_and_interval_models() {
    let local = CivilDateTime::new(2024, 3, 17, 13, 29, 47).expect("Sunday");
    for (frequency, expected, units) in [
        ("YEARLY", (1, 1, 0, 0, 0), 400_i64),
        ("MONTHLY", (3, 1, 0, 0, 0), 4800),
        ("WEEKLY", (3, 11, 0, 0, 0), 20_871),
        ("DAILY", (3, 17, 0, 0, 0), 146_097),
        ("HOURLY", (3, 17, 13, 0, 0), 3_506_328),
        ("MINUTELY", (3, 17, 13, 29, 0), 210_379_680),
        ("SECONDLY", (3, 17, 13, 29, 47), 12_622_780_800),
    ] {
        for interval in [1, 2, 7, 400] {
            let rule = Rule::parse(format!("FREQ={frequency};INTERVAL={interval}")).expect("rule");
            let engine = Engine::new(
                &rule,
                Start::new(local, TimeDomain::Utc),
                &Utc as &dyn TimeZoneResolver,
                (0, 0),
            );
            let (month, day, hour, minute, second) = expected;
            assert_eq!(
                engine.period,
                Some(CivilDateTime::new(2024, month, day, hour, minute, second).expect("period")),
                "{frequency}/{interval}"
            );
            let common = (1..=i64::from(interval))
                .rfind(|divisor| units % divisor == 0 && i64::from(interval) % divisor == 0)
                .expect("common divisor");
            assert_eq!(engine.cycle, units / common);
        }
    }
    for (weekday, name) in ["MO", "TU", "WE", "TH", "FR", "SA", "SU"]
        .into_iter()
        .enumerate()
    {
        let rule = Rule::parse(format!("FREQ=WEEKLY;WKST={name}")).expect("rule");
        let engine = Engine::new(
            &rule,
            Start::new(local, TimeDomain::Utc),
            &Utc as &dyn TimeZoneResolver,
            (0, 0),
        );
        let back = 6 - i64::try_from(weekday).expect("weekday");
        assert_eq!(
            engine.period,
            Some(clock(
                local.date().checked_add_days(-back).expect("week"),
                0
            ))
        );
    }
}

#[test]
fn subdaily_set_positions_reject_only_unreachable_period_ranks() {
    let local = CivilDateTime::new(2024, 3, 17, 13, 29, 47).expect("start");
    for (frequency, selectors, size) in [
        ("SECONDLY", "", 1),
        ("SECONDLY", ";BYMINUTE=0,29;BYSECOND=0,47", 1),
        ("MINUTELY", "", 1),
        ("MINUTELY", ";BYSECOND=0,1,59", 3),
        ("MINUTELY", ";BYMINUTE=0,29;BYSECOND=0,1,59", 3),
        ("HOURLY", "", 1),
        ("HOURLY", ";BYMINUTE=0,59", 2),
        ("HOURLY", ";BYSECOND=0,59", 2),
        ("HOURLY", ";BYMINUTE=0,59;BYSECOND=0,59", 4),
        ("HOURLY", ";BYMINUTE=0;BYSECOND=0", 1),
    ] {
        for position in [-366_i32, -5, -4, -3, -2, -1, 1, 2, 3, 4, 5, 366] {
            let text = format!("FREQ={frequency};BYHOUR=13{selectors};BYSETPOS={position}");
            let rule = Rule::parse(&text).expect("rule");
            let engine = Engine::new(
                &rule,
                Start::new(local, TimeDomain::Utc),
                &Utc as &dyn TimeZoneResolver,
                (0, 0),
            );
            assert_eq!(engine.period.is_some(), position.abs() <= size, "{text}");
        }
        let rule = Rule::parse(
            "FREQ=HOURLY;BYMINUTE=0,1,2,3,4,5,6;BYSECOND=0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32,33,34,35,36,37,38,39,40,41,42,43,44,45,46,47,48,49,50,51,52,53,54,55,56,57,58,59;BYSETPOS=366",
        )
        .expect("dense rule");
        let engine = Engine::new(
            &rule,
            Start::new(local, TimeDomain::Utc),
            &Utc as &dyn TimeZoneResolver,
            (0, 0),
        );
        assert!(engine.period.is_some());
    }
}

#[test]
fn advancing_nonempty_periods_preserves_interval_phase_and_resets_search_state() {
    let start = CivilDateTime::new(2024, 2, 17, 13, 29, 47).expect("start");
    for frequency in [
        "YEARLY", "MONTHLY", "WEEKLY", "DAILY", "HOURLY", "MINUTELY", "SECONDLY",
    ] {
        let rule = Rule::parse(format!("FREQ={frequency};INTERVAL=2")).expect("rule");
        let mut engine = Engine::new(
            &rule,
            Start::new(start, TimeDomain::Utc),
            &Utc as &dyn TimeZoneResolver,
            (0, 0),
        );
        let period = engine.period.expect("initial period");
        engine.prepare(period).expect("prepare");
        assert!(engine.total > 0);
        DATE_QUERIES.set(0);
        GRID_READS.set(0);
        engine.advance(period);
        assert_eq!(DATE_QUERIES.get(), 0, "{frequency}: no empty-period scan");
        assert_eq!(GRID_READS.get(), 0, "{frequency}: no clock rescan");
        let expected = match frequency {
            "YEARLY" => CivilDateTime::new(2026, 1, 1, 0, 0, 0).ok(),
            "MONTHLY" => CivilDateTime::new(2024, 4, 1, 0, 0, 0).ok(),
            _ => period.checked_add_seconds(
                2 * match frequency {
                    "WEEKLY" => 604_800,
                    "DAILY" => 86400,
                    "HOURLY" => 3600,
                    "MINUTELY" => 60,
                    _ => 1,
                },
            ),
        };
        assert_eq!(engine.period, expected, "{frequency}");
        assert_eq!(engine.elapsed, 1);
        assert!(!engine.ready);
        engine.elapsed = engine.cycle;
        engine.advance(engine.period.expect("second period"));
        assert_eq!(engine.period, None, "{frequency}: cycle exhausted");
    }
}

#[test]
fn empty_period_jumps_follow_the_first_reachable_tick_after_the_clock_floor() {
    for year in [1969, 2024] {
        for (frequency, unit) in [("SECONDLY", 1), ("MINUTELY", 60), ("HOURLY", 3600)] {
            for hour in [13, 17, 23] {
                for interval in [1, 7, 11] {
                    for selectors in [";BYHOUR=0", ";BYMONTH=4"] {
                        let start = CivilDateTime::new(year, 2, 17, hour, 29, 47).expect("start");
                        let text = format!("FREQ={frequency};INTERVAL={interval}{selectors}");
                        let rule = Rule::parse(&text).expect("rule");
                        let mut engine = Engine::new(
                            &rule,
                            Start::new(start, TimeDomain::Utc),
                            &Utc as &dyn TimeZoneResolver,
                            (0, 0),
                        );
                        let period = engine.period.expect("period");
                        engine.prepare(period).expect("prepare");
                        assert_eq!(engine.total, 0);
                        let midnight =
                            clock(period.date().checked_add_days(1).expect("next day"), 0);
                        let delta = i64::from(interval) * unit;
                        let ticks = (1..=86400)
                            .find(|ticks| {
                                period.unix_seconds() + delta * ticks >= midnight.unix_seconds()
                            })
                            .expect("reachable midnight");
                        DATE_QUERIES.set(0);
                        GRID_READS.set(0);
                        engine.advance(period);
                        assert_eq!(
                            engine.period,
                            period.checked_add_seconds(delta * ticks),
                            "{text}/{start}"
                        );
                        assert_eq!(engine.elapsed, ticks, "{text}/{start}");
                        assert_eq!(DATE_QUERIES.get(), 1);
                        if selectors == ";BYMONTH=4" {
                            assert_eq!(GRID_READS.get(), 0);
                        }
                    }
                }
            }
        }
    }
    let start = CivilDateTime::new(2024, 2, 17, 13, 29, 47).expect("start");
    for frequency in ["DAILY", "WEEKLY"] {
        let rule = Rule::parse(format!("FREQ={frequency};BYMONTH=4")).expect("rule");
        let mut engine = Engine::new(
            &rule,
            Start::new(start, TimeDomain::Utc),
            &Utc as &dyn TimeZoneResolver,
            (0, 0),
        );
        let period = engine.period.expect("period");
        engine.prepare(period).expect("prepare");
        assert_eq!(engine.total, 0);
        DATE_QUERIES.set(0);
        engine.advance(period);
        assert_eq!(DATE_QUERIES.get(), 0, "{frequency}: no subdaily pruning");
    }
}

fn allowed(rule: &Rule, seconds: u32, unit: u32) -> bool {
    (!rule.has(HOUR) || rule.hour & (1 << (seconds / 3600)) != 0)
        && (unit > 60 || !rule.has(MINUTE) || rule.minute & (1 << (seconds / 60 % 60)) != 0)
        && (unit > 1 || !rule.has(SECOND) || rule.second & (1 << (seconds % 60)) != 0)
}

fn select_date(dates: &[CivilDate], ordinal: i32) -> Option<CivilDate> {
    let rank = if ordinal.is_positive() {
        usize::try_from(ordinal - 1).ok()
    } else {
        dates
            .len()
            .checked_sub(usize::try_from(ordinal.unsigned_abs()).expect("small ordinal"))
    };
    rank.and_then(|rank| dates.get(rank).copied())
}

#[test]
fn year_day_selectors_reject_dates_from_adjacent_yearly_periods() {
    let period = CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("period");
    let rule = Rule::parse("FREQ=YEARLY;BYYEARDAY=1,-1").expect("rule");
    for year in [2023, 2024, 2025] {
        for (month, day) in [(1, 1), (6, 15), (12, 31)] {
            let date = CivilDate::new(year, month, day).expect("date");
            let expected = year == 2024 && [(1, 1), (12, 31)].contains(&(month, day));
            assert_eq!(
                date_matches(&rule, period.date(), period, date),
                expected,
                "{date}"
            );
        }
    }
}

#[test]
fn ordinal_weekdays_match_independently_sorted_month_and_year_dates() {
    for year in [1900, 2000, 2024, 2100] {
        for frequency in ["MONTHLY", "YEARLY"] {
            let period =
                CivilDateTime::new(year, if frequency == "MONTHLY" { 2 } else { 1 }, 1, 0, 0, 0)
                    .expect("period");
            let last = if frequency == "MONTHLY" {
                CivilDate::new(year, 3, 1).expect("next month").unix_days()
            } else {
                CivilDate::new(year + 1, 1, 1)
                    .expect("next year")
                    .unix_days()
            };
            let dates: Vec<_> = (period.date().unix_days()..last)
                .map(|day| CivilDate::from_unix_days(day).expect("date"))
                .collect();
            for months in ["", ";BYMONTH=1,2"] {
                for (weekday, name) in ["MO", "TU", "WE", "TH", "FR", "SA", "SU"]
                    .into_iter()
                    .enumerate()
                {
                    let eligible: Vec<_> = dates
                        .iter()
                        .copied()
                        .filter(|date| {
                            date.weekday() as usize == weekday
                                && (months.is_empty() || date.month() <= 2)
                        })
                        .collect();
                    for ordinal in [1, 5, 53, -1, -5, -53] {
                        let text = format!("FREQ={frequency}{months};BYDAY={ordinal}{name}");
                        let rule = Rule::parse(&text).expect("rule");
                        let selected: Vec<_> = if frequency == "MONTHLY" || !months.is_empty() {
                            (1..=12)
                                .filter_map(|month| {
                                    let dates: Vec<_> = eligible
                                        .iter()
                                        .copied()
                                        .filter(|date| date.month() == month)
                                        .collect();
                                    select_date(&dates, ordinal)
                                })
                                .collect()
                        } else {
                            select_date(&eligible, ordinal).into_iter().collect()
                        };
                        for date in &dates {
                            assert_eq!(
                                date_matches(&rule, period.date(), period, *date),
                                selected.contains(date),
                                "{text}/{date}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn week_and_period_boundaries_agree_with_january_four_and_calendar_endpoints() {
    for (year, reference, shift) in [
        (0, 400, -146_097),
        (10_000, 9600, 146_097),
        (10_001, 9601, 146_097),
    ] {
        let jan4 = CivilDate::new(reference, 1, 4).expect("reference January four");
        for wkst in 0..7 {
            let expected =
                jan4.unix_days() + shift - (i64::from(jan4.weekday() as u8) - wkst).rem_euclid(7);
            assert_eq!(week_start(year, wkst), expected, "{year}/{wkst}");
        }
    }
    for year in [1, 4, 100, 400, 1900, 2000, 2024, 2100, 9999] {
        let jan4 = CivilDate::new(year, 1, 4).expect("January four");
        for (weekday, name) in ["MO", "TU", "WE", "TH", "FR", "SA", "SU"]
            .into_iter()
            .enumerate()
        {
            let wkst = i64::try_from(weekday).expect("weekday");
            let expected =
                jan4.unix_days() - (i64::from(jan4.weekday() as u8) - wkst).rem_euclid(7);
            assert_eq!(week_start(year, wkst), expected, "{year}/{name}");
            let rule = Rule::parse(format!("FREQ=WEEKLY;WKST={name}")).expect("rule");
            for day in 1..=7 {
                let period = CivilDateTime::new(year, 1, day, 17, 23, 59).expect("date");
                let first = period.date().unix_days()
                    - (i64::from(period.date().weekday() as u8) - wkst).rem_euclid(7);
                assert_eq!(period_days(&rule, period), (first, first + 7));
            }
        }
        let rule = Rule::parse("FREQ=YEARLY").expect("rule");
        let first = CivilDateTime::new(year, 1, 1, 0, 0, 0).expect("year start");
        let end = CivilDate::new(year, 12, 31).expect("year end").unix_days() + 1;
        assert_eq!(period_days(&rule, first), (first.date().unix_days(), end));
        let monthly = Rule::parse("FREQ=MONTHLY").expect("rule");
        let daily = Rule::parse("FREQ=DAILY").expect("rule");
        for month in 1..=12 {
            let first = CivilDateTime::new(year, month, 1, 0, 0, 0).expect("month start");
            let end = (1..=31)
                .filter_map(|day| CivilDate::new(year, month, day).ok())
                .next_back()
                .expect("month end")
                .unix_days()
                + 1;
            assert_eq!(
                period_days(&monthly, first),
                (first.date().unix_days(), end)
            );
            assert_eq!(
                period_days(&daily, first),
                (first.date().unix_days(), first.date().unix_days() + 1)
            );
        }
    }
}

#[test]
fn bit_ranks_and_cartesian_clock_ranks_agree_with_sorted_values() {
    let empty = Grid {
        hours: 0,
        minutes: 1,
        seconds: 1,
    };
    assert_eq!(empty.at(CivilDate::new(2024, 1, 1).expect("date"), 1), None);
    let all = array::from_fn::<_, 64, _>(|i| u8::try_from(i).expect("bit"));
    for values in [
        &[][..],
        &[0, 1, 31, 32, 59, 63][..],
        &[0][..],
        &[63][..],
        &all[..24],
        &all[..60],
        &all[..],
    ] {
        let mask = values.iter().fold(0_u64, |mask, value| mask | (1 << value));
        for rank in 0..=u32::try_from(values.len()).expect("small set") + 1 {
            assert_eq!(
                nth(mask, rank),
                values.get(usize::try_from(rank).expect("rank")).copied()
            );
        }
        assert_eq!(nth(mask, u32::MAX), None);
    }
    let date = CivilDate::new(2024, 2, 29).expect("date");
    let hours = [0_u8, 9, 23];
    let minutes = [0_u8, 2, 47];
    let seconds = [1_u8, 7, 59];
    let mask = |values: &[u8]| values.iter().fold(0_u64, |mask, value| mask | (1 << value));
    let grid = Grid {
        hours: mask(&hours),
        minutes: mask(&minutes),
        seconds: mask(&seconds),
    };
    let expected: Vec<_> = hours
        .into_iter()
        .flat_map(|hour| {
            minutes.into_iter().flat_map(move |minute| {
                seconds.into_iter().map(move |second| {
                    CivilDateTime::from_date(date, hour, minute, second).expect("clock")
                })
            })
        })
        .collect();
    assert_eq!(usize::try_from(grid.len()).expect("length"), expected.len());
    for rank in 0..=grid.len() + 1 {
        assert_eq!(
            grid.at(date, rank),
            expected.get(usize::try_from(rank).expect("rank")).copied()
        );
    }
    for empty in [
        Grid { hours: 0, ..grid },
        Grid { minutes: 0, ..grid },
        Grid { seconds: 0, ..grid },
    ] {
        assert_eq!(empty.len(), 0);
        assert_eq!(empty.at(date, 0), None);
    }
}

#[test]
fn binary_clock_successors_agree_with_a_complete_daily_clock_scan() {
    let date = CivilDate::new(2024, 1, 1).expect("date");
    for (frequency, unit) in [("SECONDLY", 1), ("MINUTELY", 60), ("HOURLY", 3600)] {
        for selectors in [
            "",
            ";BYHOUR=0,1,13,23",
            ";BYMINUTE=0,2,29,59",
            ";BYSECOND=0,2,17,59",
            ";BYHOUR=0,13,23;BYMINUTE=0,29,59;BYSECOND=0,17,59",
            ";BYHOUR=1,14;BYMINUTE=17;BYSECOND=23",
        ] {
            let text = format!("FREQ={frequency}{selectors}");
            let rule = Rule::parse(&text).expect("rule");
            let expected: Vec<_> = (0..86400)
                .filter(|second| allowed(&rule, *second, unit))
                .collect();
            for current in [0, 1, 7199, 43200 + 34 * 60 + 56, 86398, 86399] {
                let period = clock(date, current);
                let next = expected
                    .iter()
                    .copied()
                    .find(|second| *second > current)
                    .map(|second| date.unix_days() * 86400 + i64::from(second));
                GRID_READS.set(0);
                assert_eq!(next_time_floor(&rule, period), next, "{text}/{period}");
                assert!(
                    GRID_READS.get() <= 18,
                    "{text}/{period}: {}",
                    GRID_READS.get()
                );
            }
        }
    }
}

#[test]
fn residue_grids_enumerate_exactly_the_filtering_clock_fields() {
    let date = CivilDate::new(2024, 1, 1).expect("date");
    for (frequency, unit) in [("SECONDLY", 1), ("MINUTELY", 60), ("HOURLY", 3600)] {
        for filters in [
            "",
            ";BYHOUR=1,23",
            ";BYMINUTE=1,59",
            ";BYSECOND=1,59",
            ";BYHOUR=1;BYMINUTE=1;BYSECOND=1",
        ] {
            let rule = Rule::parse(format!("FREQ={frequency};INTERVAL=3{filters}")).expect("rule");
            let grid = super::residue_grid(&rule);
            let actual = super::bits(grid.hours).flat_map(|h| {
                super::bits(grid.minutes).flat_map(move |m| {
                    super::bits(grid.seconds)
                        .map(move |s| u32::from(h) * 3600 + u32::from(m) * 60 + u32::from(s))
                })
            });
            let expected = (0..86400).filter(|s| s % unit == 0 && allowed(&rule, *s, unit));
            assert!(actual.eq(expected), "{frequency}{filters}");
            for second in [0, 1, 60, 3600, 3661, 86399] {
                assert_eq!(
                    super::anchor_matches(&rule, clock(date, second)),
                    allowed(&rule, second, unit)
                );
            }
        }
    }
}

#[test]
fn interval_residue_pruning_agrees_with_following_every_reachable_clock_tick() {
    let date = CivilDate::new(1969, 12, 31).expect("pre-epoch date");
    // Coarse periods expand clock fields independently of the interval's clock residue.
    for frequency in ["DAILY", "WEEKLY", "MONTHLY", "YEARLY"] {
        for interval in 2..=5 {
            for current in [0, 10 * 3600 + 34 * 60 + 56, 86399] {
                let rule = Rule::parse(format!(
                    "FREQ={frequency};INTERVAL={interval};BYHOUR=9,17;BYMINUTE=2;BYSECOND=3"
                ))
                .expect("rule");
                assert!(time_residue_possible(&rule, clock(date, current)));
            }
        }
    }
    for (frequency, unit) in [("SECONDLY", 1_u32), ("MINUTELY", 60), ("HOURLY", 3600)] {
        for interval in [1_u32, 2, 7, 60, 61, 1440, 86400, u32::MAX] {
            for selectors in [
                "",
                ";BYHOUR=1;BYMINUTE=2;BYSECOND=3",
                ";BYHOUR=0,13;BYMINUTE=0,29;BYSECOND=0,17",
                ";BYMINUTE=1;BYSECOND=1",
            ] {
                let text = format!("FREQ={frequency};INTERVAL={interval}{selectors}");
                let rule = Rule::parse(&text).expect("rule");
                for current in [0, 1, 3600 + 2 * 60 + 3, 86399] {
                    let start = clock(date, current);
                    let initial = u64::from(current / unit * unit);
                    let mut tick = initial;
                    let delta = u64::from(interval) * u64::from(unit);
                    let expected = loop {
                        if allowed(&rule, u32::try_from(tick).expect("daily tick"), unit) {
                            break true;
                        }
                        tick = (tick + delta) % 86400;
                        if tick == initial {
                            break false;
                        }
                    };
                    assert_eq!(
                        time_residue_possible(&rule, start),
                        expected,
                        "{text}/{start}"
                    );
                }
            }
        }
    }
}

#[test]
fn variable_offset_positions_skip_empty_clock_grids() {
    use crate::rrule::WorkBudget;
    let local = CivilDateTime::new(2024, 1, 1, 0, 15, 30).expect("start");
    let zone = ProbeZone {
        bounds: (-60, 60),
        reads: Cell::new(0),
        convert: |candidate, _| Utc.resolve(candidate),
    };
    let rule = Rule::parse("FREQ=HOURLY;BYHOUR=2;BYSETPOS=-1;COUNT=2").expect("rule");
    let start = Start::new(local, TimeDomain::Zoned);
    let zone = &zone as &dyn TimeZoneResolver;
    let budget = WorkBudget::new(1000);
    for mut cursor in [
        rule.cursor(start, zone).expect("cursor"),
        rule.cursor_with_work_budget(start, zone, &budget)
            .expect("cursor"),
    ] {
        for hour in [2, 26] {
            let next = cursor.next().expect("match").expect("occurrence");
            assert_eq!(Some(next.local), local.checked_add_seconds(hour * 3600));
        }
        assert_eq!(cursor.next(), None);
    }
}

#[test]
fn daily_strides_reject_an_unmatched_anchor_without_visiting_clock_ranks() {
    let start = CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("date");
    for selectors in ["BYSECOND=1", "BYMINUTE=1"] {
        let rule = Rule::parse(format!("FREQ=SECONDLY;INTERVAL=86400;{selectors}")).expect("rule");
        GRID_READS.set(0);
        assert!(!time_residue_possible(&rule, start));
        assert_eq!(GRID_READS.get(), 0, "{selectors}");
    }
}

#[test]
fn multiword_date_and_clock_candidates_agree_with_sorted_calendar_values() {
    let date = CivilDate::new(2024, 1, 1).expect("date");
    let start = Start::new(clock(date, 0), TimeDomain::Utc);
    let rule = Rule::parse("FREQ=YEARLY").expect("rule");
    let zone: &dyn TimeZoneResolver = &Utc;
    let mut engine = Engine::new(&rule, start, zone, (0, 0));
    engine.first_day = date.unix_days();
    engine.grid = Grid {
        hours: 1 << 23,
        minutes: 1 << 47,
        seconds: 1 | (1 << 59),
    };
    let offsets = [0_u32, 63, 64, 129, 255, 365];
    for offset in offsets {
        engine.dates[usize::try_from(offset / 64).expect("word")] |= 1 << (offset % 64);
    }
    let expected: Vec<_> = offsets
        .into_iter()
        .flat_map(|offset| {
            let date = date.checked_add_days(i64::from(offset)).expect("date");
            [0, 59]
                .into_iter()
                .map(move |second| CivilDateTime::from_date(date, 23, 47, second).expect("clock"))
        })
        .collect();
    for rank in 0..=u32::try_from(expected.len()).expect("small grid") + 1 {
        assert_eq!(
            engine.candidate(rank),
            expected.get(usize::try_from(rank).expect("rank")).copied(),
            "{rank}"
        );
    }
    engine.grid.seconds = 0;
    assert_eq!(engine.candidate(0), None);
}
