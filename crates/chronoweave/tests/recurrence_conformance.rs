//! Regression cases and independently specified RFC recurrence results.
#![cfg(feature = "rrule")]
#![cfg_attr(
    any(feature = "alloc", feature = "cron", feature = "periods"),
    expect(
        clippy::semicolon_if_nothing_returned,
        reason = "Feature-gated unit-valued blocks put their semicolon outside the block."
    )
)]

use chronoweave::{
    core::{CivilDateTime, Utc},
    rrule::{Error, ErrorKind, RecurrenceSet, Rule, Start, TimeDomain},
};
use std::{error, fmt, str};

#[test]
fn parsing_accepts_owned_and_borrowed_wrappers() {
    struct Text(String);
    impl AsRef<str> for Text {
        fn as_ref(&self) -> &str {
            &self.0
        }
    }
    impl AsRef<[u8]> for Text {
        fn as_ref(&self) -> &[u8] {
            self.0.as_bytes()
        }
    }
    let text = Text("DTSTART:20240101T090000Z".into());
    let expected = RecurrenceSet::<0, 0>::parse(text.0.clone(), None).expect("owned");
    for parsed in [
        RecurrenceSet::parse_bytes(&text, None),
        RecurrenceSet::parse_folded::<24>(&text, None),
        RecurrenceSet::parse_folded_bytes::<24>(&text, None),
    ] {
        assert_eq!(parsed.expect("wrapper"), expected);
    }
    #[cfg(feature = "alloc")]
    {
        use chronoweave::rrule::{AllocRecurrenceSet, SetLimits};
        let limits = SetLimits { rules: 0, dates: 0 };
        let set = AllocRecurrenceSet::parse(&text, None, limits).expect("text");
        assert_eq!(set.start(), expected.start());
        assert_eq!(
            AllocRecurrenceSet::parse_bytes(&text, None, limits),
            Ok(set)
        )
    };
    #[cfg(feature = "periods")]
    {
        use chronoweave::rrule::{Duration, Period, PeriodSet};
        for parsed in [
            PeriodSet::parse(&text, None),
            PeriodSet::parse_bytes(&text, None),
            PeriodSet::parse_with_buffer::<24>(&text, None),
        ] {
            assert_eq!(parsed.expect("period set").set(), &expected);
        }
        let period =
            Period::parse(Text("20240101T090000Z/PT1H".into()), TimeDomain::Utc).expect("period");
        assert_eq!(period.start(), expected.start());
        assert_eq!(
            period.duration(),
            Some(Duration::parse(Text("PT1H".into())).expect("duration"))
        )
    };
    assert_eq!(RecurrenceSet::parse(text, None), Ok(expected));
    assert_eq!(
        Rule::parse(Text("FREQ=DAILY".into())),
        Rule::parse("FREQ=DAILY")
    );
    #[cfg(feature = "cron")]
    {
        use chronoweave::cron::{Dialect, Schedule};
        assert_eq!(
            Schedule::parse(Text("0 9 * * *".into()), Dialect::Vixie),
            Schedule::parse("0 9 * * *", Dialect::Vixie)
        );
        assert_eq!(
            Schedule::parse_seeded(
                Text("H * * * *".into()),
                Dialect::Cronos,
                Text("job".into())
            ),
            Schedule::parse_seeded("H * * * *", Dialect::Cronos, b"job")
        );
    }
}

fn civil(year: i32, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> CivilDateTime {
    CivilDateTime::new(year, month, day, hour, minute, second).expect("fixture date")
}

fn invalid_rule<T: fmt::Debug>(result: Result<T, Error>) {
    assert_eq!(
        result.expect_err("invalid rule").kind(),
        ErrorKind::InvalidRule
    );
}

#[test]
fn every_rrule_property_reports_the_bad_value_field_and_byte_position() {
    use chronoweave::{
        core::{ParseField, ParseLocation},
        rrule::ErrorKind,
    };
    for (property, value, field, offset) in [
        ("FREQ", "BOGUS", ParseField::Frequency, 5),
        ("INTERVAL", "0", ParseField::Interval, 21),
        ("COUNT", "0", ParseField::Count, 18),
        ("UNTIL", "20240230T000000Z", ParseField::Until, 18),
        ("BYSECOND", "61", ParseField::BySecond, 21),
        ("BYMINUTE", "60", ParseField::ByMinute, 21),
        ("BYHOUR", "24", ParseField::ByHour, 19),
        ("BYDAY", "0MO", ParseField::ByDay, 18),
        ("BYMONTHDAY", "32", ParseField::ByMonthDay, 23),
        ("BYYEARDAY", "367", ParseField::ByYearDay, 22),
        ("BYWEEKNO", "54", ParseField::ByWeekNumber, 21),
        ("BYMONTH", "13", ParseField::ByMonth, 20),
        ("BYSETPOS", "0", ParseField::BySetPosition, 21),
        ("WKST", "XX", ParseField::WeekStart, 17),
    ] {
        let prefix = if property == "FREQ" {
            ""
        } else {
            "FREQ=YEARLY;"
        };
        let text = format!("{prefix}{property}={value}");
        let error = Rule::parse(&text).expect_err("bad property");
        assert_eq!(error.kind(), ErrorKind::InvalidRule, "{text}");
        assert_eq!(
            error.location(),
            Some(ParseLocation { field, offset }),
            "{text}"
        );
        assert!(
            error
                .to_string()
                .contains(&format!("in {property} at byte {offset}"))
        );
        assert_ne!(error, error.without_location());
    }
}

#[test]
fn content_line_positions_include_headers_and_previous_lines() {
    use chronoweave::{
        core::{ParseField, ParseLocation, ResolveError},
        rrule::ErrorKind,
    };
    for (text, field, offset, kind) in [
        (
            "DTSTART:bad",
            ParseField::DtStart,
            8,
            ErrorKind::InvalidRule,
        ),
        (
            "DTSTART:20240101T090000Z\nRDATE:bad",
            ParseField::Rdate,
            31,
            ErrorKind::InvalidRule,
        ),
        (
            "DTSTART:20240101T090000Z\nEXDATE:bad",
            ParseField::Exdate,
            32,
            ErrorKind::InvalidRule,
        ),
        (
            "DTSTART:20240101T090000Z\nRRULE:FREQ=BOGUS",
            ParseField::Frequency,
            36,
            ErrorKind::InvalidRule,
        ),
        (
            "UNKNOWN:1\nDTSTART:20240101T090000Z",
            ParseField::Property,
            0,
            ErrorKind::Unsupported,
        ),
    ] {
        let error = RecurrenceSet::<1, 1>::parse(text, None).expect_err("bad content");
        assert_eq!(error.kind(), kind, "{text}");
        assert_eq!(
            error.location(),
            Some(ParseLocation { field, offset }),
            "{text}"
        );
        assert!(
            error
                .to_string()
                .contains(&format!("in {field} at byte {offset}"))
        );
    }
    let error = RecurrenceSet::<0, 0>::parse("DTSTART;TZID=Other:20240101T090000", Some("Zone"))
        .expect_err("mismatched label");
    assert_eq!(error.kind(), ErrorKind::DomainMismatch);
    assert!(error.to_string().ends_with("in TZID at byte 0"));
    assert_eq!(
        error.location(),
        Some(ParseLocation {
            field: ParseField::TimeZone,
            offset: 0
        })
    );
    let error = RecurrenceSet::<0, 0>::parse_bytes(b"D\xff", None).expect_err("invalid UTF-8");
    assert_eq!(
        error.location(),
        Some(ParseLocation {
            field: ParseField::Property,
            offset: 1
        })
    );
    for error in [
        RecurrenceSet::<0, 0>::parse_bytes(b"DTSTART:\r\n \xff", None)
            .expect_err("invalid UTF-8 after unfolding"),
        RecurrenceSet::<0, 0>::parse_folded_bytes::<128>(b"DTSTART:\r\n \xff", None)
            .expect_err("invalid UTF-8 in caller-sized unfolding"),
    ] {
        assert_eq!(
            error.location(),
            Some(ParseLocation {
                field: ParseField::Property,
                offset: 8
            })
        );
    }
    let context = Error::At {
        kind: ErrorKind::TimeZone(ResolveError::OutOfRange),
        field: ParseField::TimeZone,
        offset: 3,
    };
    let cause = error::Error::source(&context).expect("cause");
    assert_eq!(cause.to_string(), "timezone value is out of range");
    assert_eq!(
        context.without_location(),
        Error::TimeZone(ResolveError::OutOfRange)
    );
    assert_eq!(
        context.to_string(),
        "timezone resolution failed: timezone value is out of range in TZID at byte 3"
    );
}

#[test]
fn work_budgets_stop_count_replay_and_dense_positional_expansion() {
    use chronoweave::{
        core::{LocalResolution, ResolveError, TimeZoneResolver, Timestamp},
        rrule::{Frequency, RuleBuilder, RuleField, WorkBudget},
    };
    use std::cell::Cell;
    struct VariableZone(Cell<usize>);
    impl TimeZoneResolver for VariableZone {
        fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
            Utc.local_at(instant)
        }
        fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
            self.0.set(self.0.get() + 1);
            Utc.resolve(local)
        }
        fn offset_bounds(&self) -> (i32, i32) {
            (-1, 1)
        }
    }
    let start = Start::new(civil(2024, 1, 1, 0, 0, 0), TimeDomain::Floating);
    let lower = Timestamp(civil(2025, 1, 1, 0, 0, 0).unix_seconds());
    let rule = Rule::parse("FREQ=DAILY;COUNT=1000000").expect("long COUNT");
    let budget = WorkBudget::new(100);
    assert_eq!(budget.remaining(), 100);
    let mut window = rule
        .between_with_work_budget(start, lower.., 1, &Utc, &budget)
        .expect("limited replay");
    assert_eq!(window.next(), Some(Err(Error::WorkLimit)));
    assert_eq!(budget.used(), 100);
    assert_eq!(budget.remaining(), 0);
    assert!(window.next().is_none());
    let zero = WorkBudget::new(0);
    let mut cursor = rule
        .cursor_with_work_budget(start, &Utc, &zero)
        .expect("zero budget");
    assert_eq!(cursor.next(), Some(Err(Error::WorkLimit)));
    assert!(cursor.next().is_none());
    assert_eq!(zero.used(), 0);
    assert_eq!(
        Error::WorkLimit.to_string(),
        "recurrence query work limit exhausted"
    );

    let zone = VariableZone(Cell::new(0));
    let mut builder = RuleBuilder::new(Frequency::Yearly);
    builder
        .filter(RuleField::Hour, &(0..24).collect::<Vec<_>>())
        .expect("hours")
        .filter(RuleField::Minute, &(0..60).collect::<Vec<_>>())
        .expect("minutes")
        .filter(RuleField::Second, &(0..60).collect::<Vec<_>>())
        .expect("seconds")
        .filter(RuleField::SetPosition, &[-1])
        .expect("position");
    let dense = builder.build().expect("dense rule");
    let budget = WorkBudget::new(1_000);
    let mut cursor = dense
        .cursor_with_work_budget(start, &zone, &budget)
        .expect("dense cursor");
    assert_eq!(cursor.next(), Some(Err(Error::WorkLimit)));
    assert_eq!(budget.used(), 1_000);
    assert!(zone.0.get() <= 317);
    assert!(cursor.next().is_none());
}

#[test]
fn set_streams_share_their_budget_and_discard_partial_results_on_exhaustion() {
    use chronoweave::core::Timestamp;
    use chronoweave::rrule::WorkBudget;
    let text = "DTSTART:20240101T000000Z\nRDATE:20240102T000000Z,20240103T000000Z\n\
                EXDATE:20240102T000000Z";
    let set = RecurrenceSet::<0, 2>::parse(text, None).expect("set");
    let budget = WorkBudget::new(1);
    let mut cursor = set.cursor(&Utc).expect("cursor").with_work_budget(&budget);
    assert_eq!(cursor.next(), Some(Err(Error::WorkLimit)));
    assert!(cursor.next().is_none());
    assert_eq!(budget.used(), 1);
    let budget = WorkBudget::new(1);
    let mut window = set
        .between_with_work_budget(Timestamp(0).., 1, &Utc, &budget)
        .expect("bounded set");
    assert_eq!(window.next(), Some(Err(Error::WorkLimit)));
    assert!(window.next().is_none());
    let budget = WorkBudget::new(32);
    let actual = set
        .cursor(&Utc)
        .expect("cursor")
        .with_work_budget(&budget)
        .collect::<Result<Vec<_>, _>>()
        .expect("budget covers exclusions");
    assert_eq!(
        actual.iter().map(|value| value.local).collect::<Vec<_>>(),
        [civil(2024, 1, 1, 0, 0, 0), civil(2024, 1, 3, 0, 0, 0)]
    );
    assert!(budget.used() > 0 && budget.remaining() > 0);
    assert_eq!(budget.used() + budget.remaining(), 32);
    #[cfg(feature = "alloc")]
    {
        use chronoweave::rrule::{AllocRecurrenceSet, SetLimits};
        let set = AllocRecurrenceSet::parse(text, None, SetLimits { rules: 0, dates: 2 })
            .expect("runtime set");
        let budget = WorkBudget::new(1);
        let mut cursor = set.cursor(&Utc).expect("cursor").with_work_budget(&budget);
        assert_eq!(cursor.next(), Some(Err(Error::WorkLimit)));
        assert!(cursor.next().is_none());
        let budget = WorkBudget::new(1);
        let mut window = set
            .between_with_work_budget(Timestamp(0).., 1, &Utc, &budget)
            .expect("runtime window");
        assert_eq!(window.next(), Some(Err(Error::WorkLimit)));
        assert!(window.next().is_none());
    }
}

#[test]
fn query_endpoints_stop_impossible_rules_and_simple_utc_counts_skip_history() {
    use chronoweave::{core::Timestamp, rrule::WorkBudget};
    let start = Start::new(civil(2024, 1, 1, 9, 11, 13), TimeDomain::Utc);
    let lower = Timestamp(civil(2024, 1, 1, 0, 0, 0).unix_seconds());
    let upper = Timestamp(civil(2024, 1, 3, 0, 0, 0).unix_seconds());
    let impossible = Rule::parse("FREQ=DAILY;BYMONTH=2;BYMONTHDAY=30").expect("rule");
    let budget = WorkBudget::new(20);
    let mut window = impossible
        .between_with_work_budget(start, lower..upper, 1, &Utc, &budget)
        .expect("finite window");
    assert!(window.next().is_none());
    assert!(budget.used() <= 6);
    let lower = Timestamp(civil(2025, 1, 1, 0, 0, 0).unix_seconds());
    let upper = Timestamp(civil(2025, 1, 10, 0, 0, 0).unix_seconds());
    for (frequency, expected) in [
        ("SECONDLY", civil(2025, 1, 1, 0, 0, 0)),
        ("MINUTELY", civil(2025, 1, 1, 0, 0, 13)),
        ("HOURLY", civil(2025, 1, 1, 0, 11, 13)),
        ("DAILY", civil(2025, 1, 1, 9, 11, 13)),
        ("WEEKLY", civil(2025, 1, 6, 9, 11, 13)),
    ] {
        let rule = Rule::parse(format!("FREQ={frequency};COUNT=100000000")).expect("COUNT");
        let budget = WorkBudget::new(12);
        let mut window = rule
            .between_with_work_budget(start, lower..=upper, 1, &Utc, &budget)
            .expect("direct seek");
        assert_eq!(
            window
                .next()
                .transpose()
                .expect("occurrence")
                .expect("first")
                .local,
            expected,
            "{frequency}"
        );
        assert!(budget.used() <= if frequency == "WEEKLY" { 10 } else { 4 });
        assert!(window.next().is_none());
    }
}

#[test]
fn interval_certificates_outside_global_bounds_are_errors_not_occurrences() {
    use chronoweave::core::{LocalResolution, ResolveError, TimeZoneResolver, Timestamp};
    struct IntervalZone(Result<(i32, i32), ResolveError>);
    impl TimeZoneResolver for IntervalZone {
        fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
            Utc.local_at(instant)
        }
        fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
            Utc.resolve(local)
        }
        fn offset_bounds(&self) -> (i32, i32) {
            (-1, 1)
        }
        fn offset_bounds_between(
            &self,
            _: Timestamp,
            _: Timestamp,
        ) -> Result<(i32, i32), ResolveError> {
            self.0
        }
    }
    let start = Start::new(civil(2024, 1, 1, 0, 0, 0), TimeDomain::Zoned);
    let rule = Rule::parse("FREQ=SECONDLY;COUNT=2").expect("rule");
    for bounds in [(-2, 1), (-1, 2), (1, -1)] {
        let zone = IntervalZone(Ok(bounds));
        let mut cursor = rule.cursor(start, &zone).expect("valid global bounds");
        assert_eq!(
            cursor.next(),
            Some(Err(Error::TimeZone(ResolveError::InvalidResolution)))
        );
        assert!(cursor.next().is_none());
        #[cfg(feature = "cron")]
        {
            use chronoweave::{
                core::{GapPolicy, Policies},
                cron::{Dialect, Schedule},
            };
            let schedule = Schedule::parse("* * * * * *", Dialect::Vixie).expect("schedule");
            assert_eq!(
                schedule.previous_before(
                    Timestamp(start.local.unix_seconds()),
                    &zone,
                    Policies {
                        gap: GapPolicy::ShiftForward,
                        ..Policies::default()
                    },
                ),
                Err(ResolveError::InvalidResolution)
            );
        }
    }
    for certificate in [Ok((0, 0)), Err(ResolveError::OutOfRange)] {
        let zone = IntervalZone(certificate);
        let mut cursor = rule.cursor(start, &zone).expect("valid global bounds");
        for offset in [0, 1] {
            let occurrence = cursor
                .next()
                .expect("fallback occurrence")
                .expect("conservative bounds");
            assert_eq!(
                occurrence.instant,
                Timestamp(start.local.unix_seconds() + offset)
            );
        }
        assert!(cursor.next().is_none());
    }
    #[cfg(feature = "cron")]
    {
        use chronoweave::{
            core::Policies,
            cron::{Dialect, Schedule},
        };
        let schedule = Schedule::parse("* * * * * *", Dialect::Vixie).expect("schedule");
        let before = Timestamp(start.local.unix_seconds());
        let zone = IntervalZone(Err(ResolveError::OutOfRange));
        assert_eq!(
            schedule.previous_before(before, &zone as &dyn TimeZoneResolver, Policies::default()),
            Ok(Some(Timestamp(before.0 - 1)))
        );
    }
}
#[test]
fn distant_empty_windows_seek_and_bound_every_rule_stream() {
    use chronoweave::{core::Timestamp, rrule::WorkBudget};
    let rule = Rule::parse("FREQ=DAILY;BYMONTH=12").expect("December only");
    let start = Start::new(civil(2000, 1, 1, 0, 0, 0), TimeDomain::Utc);
    let lower = Timestamp(civil(2024, 3, 1, 0, 0, 0).unix_seconds());
    let range = lower..Timestamp(lower.0 + 86_400);
    let budget = WorkBudget::new(32);
    assert!(
        rule.between_with_work_budget(start, range.clone(), 1, &Utc, &budget)
            .expect("limited distant window")
            .next()
            .is_none()
    );
    let text = "DTSTART:20000101T000000Z\nRRULE:FREQ=DAILY;BYMONTH=12";
    let set = RecurrenceSet::<1, 0>::parse(text, None).expect("set");
    let budget = WorkBudget::new(32);
    assert!(
        set.between_with_work_budget(range.clone(), 1, &Utc, &budget)
            .expect("limited distant set window")
            .next()
            .is_none()
    );
    #[cfg(feature = "alloc")]
    {
        use chronoweave::rrule::{AllocRecurrenceSet, SetLimits};
        let set = AllocRecurrenceSet::parse(text, None, SetLimits { rules: 1, dates: 0 })
            .expect("runtime set");
        let budget = WorkBudget::new(32);
        assert!(
            set.between_with_work_budget(range, 1, &Utc, &budget)
                .expect("limited distant runtime window")
                .next()
                .is_none()
        );
    }
}

#[test]
fn coarse_intervals_expand_hours_independently_of_the_start_hour() {
    let start = Start::new(civil(2024, 1, 1, 10, 0, 0), TimeDomain::Utc);
    for (frequency, interval, dates) in [
        ("DAILY", 2, [(2024, 1, 3), (2024, 1, 5), (2024, 1, 7)]),
        ("DAILY", 3, [(2024, 1, 4), (2024, 1, 7), (2024, 1, 10)]),
        ("DAILY", 4, [(2024, 1, 5), (2024, 1, 9), (2024, 1, 13)]),
        ("WEEKLY", 2, [(2024, 1, 15), (2024, 1, 29), (2024, 2, 12)]),
        ("WEEKLY", 3, [(2024, 1, 22), (2024, 2, 12), (2024, 3, 4)]),
        ("WEEKLY", 4, [(2024, 1, 29), (2024, 2, 26), (2024, 3, 25)]),
        ("MONTHLY", 2, [(2024, 3, 1), (2024, 5, 1), (2024, 7, 1)]),
        ("MONTHLY", 3, [(2024, 4, 1), (2024, 7, 1), (2024, 10, 1)]),
        ("MONTHLY", 4, [(2024, 5, 1), (2024, 9, 1), (2025, 1, 1)]),
        ("YEARLY", 2, [(2026, 1, 1), (2028, 1, 1), (2030, 1, 1)]),
        ("YEARLY", 3, [(2027, 1, 1), (2030, 1, 1), (2033, 1, 1)]),
        ("YEARLY", 4, [(2028, 1, 1), (2032, 1, 1), (2036, 1, 1)]),
    ] {
        let rule = Rule::parse(format!(
            "FREQ={frequency};INTERVAL={interval};BYHOUR=9;COUNT=3"
        ))
        .expect("rule");
        let actual = rule
            .cursor(start, &Utc)
            .expect("cursor")
            .map(|value| value.expect("occurrence").local)
            .collect::<Vec<_>>();
        let expected = dates.map(|(year, month, day)| civil(year, month, day, 9, 0, 0));
        assert_eq!(actual, expected, "{frequency} interval {interval}");
    }
}

#[test]
fn nested_folds_are_unfolded_once_and_rejected_without_recursion() {
    let input = "\r".repeat(1_000) + &"\n ".repeat(1_000);
    for result in [
        RecurrenceSet::<1, 1>::parse(&input, None),
        RecurrenceSet::<1, 1>::parse_folded::<16384>(&input, None),
        RecurrenceSet::<1, 1>::parse_bytes(input.as_bytes(), None),
        RecurrenceSet::<1, 1>::parse_folded_bytes::<16384>(input.as_bytes(), None),
    ] {
        assert_eq!(
            result
                .expect_err("single unfolding rejects residual folds")
                .kind(),
            ErrorKind::Unsupported
        );
    }
    #[cfg(feature = "alloc")]
    {
        use chronoweave::rrule::{AllocRecurrenceSet, SetLimits};
        let limits = SetLimits { rules: 1, dates: 1 };
        for result in [
            AllocRecurrenceSet::parse(&input, None, limits),
            AllocRecurrenceSet::parse_bytes(input.as_bytes(), None, limits),
        ] {
            assert_eq!(
                result.expect_err("single unfolding").kind(),
                ErrorKind::Unsupported
            );
        }
    };
    #[cfg(feature = "periods")]
    {
        use chronoweave::rrule::PeriodSet;
        for result in [
            PeriodSet::<1, 1>::parse(&input, None),
            PeriodSet::<1, 1>::parse_bytes(input.as_bytes(), None),
        ] {
            assert_eq!(
                result.expect_err("single unfolding").kind(),
                ErrorKind::Unsupported
            );
        }
    };
    #[cfg(feature = "serde")]
    {
        use chronoweave::rrule::RecurrenceSpecification;
        let json = serde_json::json!({
            "properties": input,
            "tzid": null,
            "policies": {"gap": "skip", "fold": "earlier"}
        });
        serde_json::from_value::<RecurrenceSpecification<1, 1>>(json).expect_err("nested folds");
    }
}

#[test]
fn unicode_labels_survive_quoting_and_folds_within_utf8_characters() {
    let label = "地域/時区:一;二,三";
    let text = format!(
        "DTSTART;TZID=\"{label}\":20240101T090000\n\
         RDATE;TZID=\"{label}\":20240102T090000"
    );
    let set = RecurrenceSet::<0, 1>::parse(&text, Some(label)).expect("Unicode label");
    let formatted = set.format(Some(label)).expect("format").to_string();
    assert_eq!(
        RecurrenceSet::<0, 1>::parse(&formatted, Some(label)).expect("restore"),
        set
    );
    let split = text.find('地').expect("Unicode label") + 1;
    let mut folded = text.as_bytes()[..split].to_vec();
    folded.extend_from_slice(b"\r\n ");
    folded.extend_from_slice(&text.as_bytes()[split..]);
    str::from_utf8(&folded).expect_err("fold splits a UTF-8 code point");
    assert_eq!(
        RecurrenceSet::<0, 1>::parse_bytes(&folded, Some(label)).expect("unfold UTF-8"),
        set
    );
    assert_eq!(
        RecurrenceSet::<0, 1>::parse_folded_bytes::<16384>(&folded, Some(label))
            .expect("explicit byte buffer"),
        set
    );
    assert_eq!(
        RecurrenceSet::<0, 1>::parse_bytes(b"\xff", None)
            .map_err(Error::without_location)
            .err(),
        Some(Error::InvalidRule)
    );
    assert_eq!(
        RecurrenceSet::<0, 1>::parse_folded_bytes::<2>(text.as_bytes(), Some(label))
            .map_err(Error::without_location)
            .err(),
        Some(Error::Capacity)
    );
    #[cfg(feature = "alloc")]
    {
        use chronoweave::rrule::{AllocRecurrenceSet, SetLimits};
        let dynamic =
            AllocRecurrenceSet::parse_bytes(&folded, Some(label), SetLimits { rules: 0, dates: 1 })
                .expect("dynamic Unicode set");
        assert_eq!(
            dynamic.format(Some(label)).expect("format").to_string(),
            formatted
        )
    };
    #[cfg(feature = "periods")]
    {
        use chronoweave::rrule::PeriodSet;
        let text = format!(
            "DTSTART;TZID=\"{label}\":20240101T090000\n\
             RDATE;VALUE=PERIOD;TZID=\"{label}\":20240102T090000/PT1H"
        );
        let periods =
            PeriodSet::<0, 1>::parse_bytes(text.as_bytes(), Some(label)).expect("Unicode periods");
        let formatted = periods.format(Some(label)).expect("format").to_string();
        assert_eq!(
            PeriodSet::<0, 1>::parse(&formatted, Some(label)).expect("restore"),
            periods
        );
    }
}

#[test]
fn timezone_labels_reject_every_ascii_control_character() {
    let set = RecurrenceSet::<0, 0>::new(Start::new(civil(2024, 1, 1, 9, 0, 0), TimeDomain::Zoned))
        .expect("set");
    for byte in (0_u8..=31).chain([127]) {
        let label = format!("Zone{}Name", char::from(byte));
        assert_eq!(set.format(Some(&label)).err(), Some(Error::DomainMismatch));
        let input = format!("DTSTART;TZID=\"{label}\":20240101T090000");
        assert_eq!(
            RecurrenceSet::<0, 0>::parse(&input, Some(&label))
                .expect_err("control label")
                .kind(),
            ErrorKind::DomainMismatch
        );
        #[cfg(all(feature = "cron", feature = "serde"))]
        {
            use chronoweave::core::Policies;
            use chronoweave::cron::{CronSpecification, Dialect, ParseError, Schedule};
            let schedule = Schedule::parse("@daily", Dialect::Vixie).expect("schedule");
            assert_eq!(
                CronSpecification::new(schedule, Some(label), Policies::default()).err(),
                Some(ParseError::Syntax)
            );
        }
    }
}

#[cfg(feature = "jiff")]
#[test]
fn minimum_instant_boundary_does_not_overflow_zoned_rule_pruning() {
    use chronoweave::core::Timestamp;
    use chronoweave::jiff::JiffResolver;
    let zone = JiffResolver::new("America/New_York").expect("timezone");
    let start = Start::new(civil(2024, 1, 1, 9, 0, 0), TimeDomain::Zoned);
    let rule = Rule::parse("FREQ=DAILY").expect("rule");
    let first = rule
        .next_after(start, Timestamp(i64::MIN), &zone)
        .expect("bounded query")
        .expect("first occurrence");
    assert_eq!(first.local, start.local);
    assert_eq!(
        first.instant,
        Timestamp(civil(2024, 1, 1, 14, 0, 0).unix_seconds())
    );
}

#[test]
fn leap_second_fallback_is_shared_by_filters_dates_boundaries_and_periods() {
    use chronoweave::rrule::{Frequency, RuleBuilder, RuleField};
    let rule =
        Rule::parse("FREQ=MINUTELY;BYSECOND=59,60;UNTIL=20240101T000160Z").expect("fallback");
    assert_eq!(
        rule.to_string(),
        "FREQ=MINUTELY;UNTIL=20240101T000159Z;BYSECOND=59"
    );
    let start = Start::new(civil(2024, 1, 1, 0, 0, 59), TimeDomain::Utc);
    let actual = rule
        .cursor(start, &Utc)
        .expect("cursor")
        .map(|value| value.expect("occurrence").local)
        .collect::<Vec<_>>();
    assert_eq!(actual, [start.local, civil(2024, 1, 1, 0, 1, 59)]);
    let mut builder = RuleBuilder::new(Frequency::Minutely);
    builder
        .filter(RuleField::Second, &[59, 60])
        .expect("fallback");
    assert_eq!(
        builder.rule().values(RuleField::Second).collect::<Vec<_>>(),
        [59]
    );
    assert_eq!(
        builder.build().expect("build").to_string(),
        "FREQ=MINUTELY;BYSECOND=59"
    );
    let set = RecurrenceSet::<0, 2>::parse(
        "DTSTART:20240101T000060Z\nRDATE:20240101T000059Z,20240101T000060Z\n\
         RDATE:20240101T000160Z\nEXDATE:20240101T000060Z",
        None,
    )
    .expect("explicit fallback and duplicates");
    let actual = set
        .cursor(&Utc)
        .expect("cursor")
        .map(|value| value.expect("occurrence").local)
        .collect::<Vec<_>>();
    assert_eq!(actual, [civil(2024, 1, 1, 0, 1, 59)]);
    invalid_rule(Rule::parse("FREQ=DAILY;BYSECOND=61"));
    invalid_rule(RecurrenceSet::<0, 0>::parse(
        "DTSTART:20240101T000061Z",
        None,
    ));
    #[cfg(feature = "periods")]
    {
        use chronoweave::rrule::Period;
        let period = Period::parse("20240101T000060Z/20240101T000160Z", TimeDomain::Utc)
            .expect("period fallback");
        assert_eq!(period.start().local, start.local);
        assert_eq!(
            period.end().expect("end").local,
            civil(2024, 1, 1, 0, 1, 59)
        );
        assert_eq!(
            Period::parse("20240101T000059Z/20240101T000060Z", TimeDomain::Utc).err(),
            Some(Error::InvalidRule)
        );
    }
}

#[test]
fn cleared_filters_have_the_same_equality_and_hash_as_absent_filters() {
    use chronoweave::core::Weekday;
    use chronoweave::rrule::{ByDay, Frequency, RuleBuilder, RuleField};
    use std::hash::{DefaultHasher, Hash, Hasher};
    let absent: Rule = "FREQ=YEARLY".parse().expect("FromStr");
    let hash = |rule: Rule| {
        let mut hasher = DefaultHasher::new();
        rule.hash(&mut hasher);
        hasher.finish()
    };
    for field in [
        RuleField::Second,
        RuleField::Minute,
        RuleField::Hour,
        RuleField::Month,
        RuleField::MonthDay,
        RuleField::YearDay,
        RuleField::WeekNumber,
        RuleField::SetPosition,
    ] {
        let mut builder = RuleBuilder::new(Frequency::Yearly);
        builder.filter(field, &[1]).expect("filter").clear(field);
        let cleared = builder.build().expect("valid cleared rule");
        assert_eq!(cleared, absent);
        assert_eq!(hash(cleared), hash(absent));
    }
    let mut builder = RuleBuilder::new(Frequency::Yearly);
    builder
        .by_day(&[ByDay {
            weekday: Weekday::Monday,
            ordinal: Some(-1),
        }])
        .expect("ordinal")
        .clear_by_day();
    assert_eq!(builder.build().expect("cleared weekdays"), absent);
}

#[test]
fn rfc_output_folds_unicode_without_allocations_and_propagates_writer_failures() {
    use fmt::{self, Write};
    struct Buffer {
        bytes: [u8; 4096],
        used: usize,
        limit: usize,
    }
    impl Write for Buffer {
        fn write_str(&mut self, s: &str) -> fmt::Result {
            let end = self.used + s.len();
            if end > self.limit {
                return Err(fmt::Error);
            }
            self.bytes[self.used..end].copy_from_slice(s.as_bytes());
            self.used = end;
            Ok(())
        }
    }
    let label = "地域/".repeat(30) + "a:b;c,d";
    let text = format!(
        "DTSTART;TZID=\"{label}\":20240101T090000\n\
        RRULE:FREQ=YEARLY;BYMONTH=1,2,3,4,5,6,7,8,9,10,11,12;\
        BYMONTHDAY=1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28"
    );
    let set = RecurrenceSet::<1, 0>::parse(&text, Some(&label)).expect("set");
    let content = set.format_rfc(Some(&label)).expect("RFC output");
    let mut buffer = Buffer {
        bytes: [0; 4096],
        used: 0,
        limit: 4096,
    };
    let allocations = allocation_counter::measure(|| {
        write!(&mut buffer, "{content}").expect("fixed output buffer");
    });
    assert_eq!(allocations.count_total, 0);
    let output = str::from_utf8(&buffer.bytes[..buffer.used]).expect("UTF-8");
    assert!(output.ends_with("\r\n"));
    assert!(output.contains("\r\n "));
    for line in output.split("\r\n") {
        assert!(line.len() <= 75);
        assert!(!line.contains(['\r', '\n']));
    }
    assert_eq!(
        RecurrenceSet::parse(output, Some(&label)).expect("unfold output"),
        set
    );
    for limit in 0..buffer.used {
        let mut failing = Buffer {
            bytes: [0; 4096],
            used: 0,
            limit,
        };
        assert!(write!(&mut failing, "{content}").is_err(), "limit {limit}");
        assert!(failing.used <= limit);
    }
    #[cfg(feature = "alloc")]
    {
        use chronoweave::rrule::{AllocRecurrenceSet, SetLimits};
        let dynamic =
            AllocRecurrenceSet::parse(&text, Some(&label), SetLimits { rules: 1, dates: 0 })
                .expect("runtime set");
        assert_eq!(
            dynamic.format_rfc(Some(&label)).expect("RFC").to_string(),
            output
        )
    };
    #[cfg(feature = "periods")]
    {
        use chronoweave::rrule::PeriodSet;
        let periods = PeriodSet::<1, 0>::new(set);
        assert_eq!(
            periods.format_rfc(Some(&label)).expect("RFC").to_string(),
            output
        );
    }
}

#[cfg(feature = "periods")]
#[test]
fn replacing_a_period_sets_inclusions_is_reported_before_formatting_or_iteration() {
    use chronoweave::rrule::PeriodSet;
    let mut set = PeriodSet::<0, 1>::parse(
        "DTSTART;TZID=Zone:20240101T090000\n\
         RDATE;VALUE=PERIOD;TZID=Zone:20240102T090000/PT1H",
        Some("Zone"),
    )
    .expect("period set");
    *set.set_mut() = RecurrenceSet::new(Start::new(civil(2024, 1, 1, 9, 0, 0), TimeDomain::Utc))
        .expect("replacement");
    assert_eq!(set.format(None).err(), Some(Error::DomainMismatch));
    assert_eq!(set.format(Some("Zone")).err(), Some(Error::DomainMismatch));
    assert_eq!(set.cursor(&Utc).err(), Some(Error::DomainMismatch));
}

#[test]
fn byte_parsers_preserve_valid_folded_values_and_reject_invalid_unfolded_utf8() {
    use chronoweave::core::Timestamp;
    use chronoweave::rrule::Occurrence;
    let expected = Occurrence {
        local: civil(2024, 1, 1, 0, 0, 0),
        instant: Timestamp(1_704_067_200),
    };
    for bytes in [
        &b"DTSTART:20240101T000000Z"[..],
        &b"DTSTART:\r\n 20240101T000000Z"[..],
    ] {
        let fixed = RecurrenceSet::<0, 0>::parse_bytes(bytes, None).expect("byte input");
        let mut cursor = fixed.cursor(&Utc).expect("fixed cursor");
        assert_eq!(cursor.next(), Some(Ok(expected)));
        assert!(cursor.next().is_none());
    }
    for input in [
        "DÉSTART:20240101T000000Z",
        "DTSTART;VALUE=DÁTÉ:20240101T000000Z",
    ] {
        assert_eq!(
            RecurrenceSet::<0, 0>::parse(input, None)
                .expect_err("non-ASCII token")
                .kind(),
            ErrorKind::InvalidRule
        );
    }
    let bytes = b"DTSTART:\r\n \xff";
    let error = RecurrenceSet::<0, 0>::parse_bytes(bytes, None).expect_err("malformed UTF-8");
    assert_eq!(error.location().expect("UTF-8 position").offset, 8);
}

#[cfg(feature = "alloc")]
#[test]
fn runtime_byte_parsers_preserve_folds_and_report_unfolded_utf8_errors() {
    use chronoweave::core::Timestamp;
    use chronoweave::rrule::{AllocRecurrenceSet, Occurrence, SetLimits};
    let expected = Occurrence {
        local: civil(2024, 1, 1, 0, 0, 0),
        instant: Timestamp(1_704_067_200),
    };
    for bytes in [
        &b"DTSTART:20240101T000000Z"[..],
        &b"DTSTART:\r\n 20240101T000000Z"[..],
    ] {
        let set = AllocRecurrenceSet::parse_bytes(bytes, None, SetLimits { rules: 0, dates: 0 })
            .expect("runtime byte input");
        let mut cursor = set.cursor(&Utc).expect("runtime cursor");
        assert_eq!(cursor.next(), Some(Ok(expected)));
        assert!(cursor.next().is_none());
    }
    let error = AllocRecurrenceSet::parse_bytes(
        b"DTSTART:\r\n \xff",
        None,
        SetLimits { rules: 0, dates: 0 },
    )
    .expect_err("malformed runtime UTF-8");
    assert_eq!(error.kind(), ErrorKind::InvalidRule);
    assert_eq!(error.location().expect("UTF-8 position").offset, 8);
}
