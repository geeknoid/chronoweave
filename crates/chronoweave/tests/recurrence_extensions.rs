//! Typed specifications, canonical interchange and bounded recurrence queries.
#![cfg(feature = "rrule")]
#[cfg(feature = "alloc")]
#[path = "support/tracking_allocator.rs"]
mod tracking_allocator;
#[cfg(feature = "chrono")]
use chronoweave::chrono::ChronoResolver;
#[cfg(feature = "alloc")]
use chronoweave::rrule::{AllocRecurrenceSet, SetLimits};
#[cfg(feature = "periods")]
use chronoweave::rrule::{Duration, PeriodSet};
use chronoweave::{
    core::{
        CivilDateTime, LocalResolution, ResolveError, TimeZoneResolver, Timestamp, Utc, Weekday,
    },
    rrule::{
        ByDay, Error, Frequency, Occurrence, RecurrenceSet, Rule, RuleBuilder, RuleField, Start,
        TimeDomain, Until, WorkBudget,
    },
};
use std::{cell::Cell, ops::Bound};

fn civil(y: i32, m: u8, d: u8, h: u8) -> CivilDateTime {
    CivilDateTime::new(y, m, d, h, 0, 0).expect("date")
}
fn utc(y: i32, m: u8, d: u8, h: u8) -> Timestamp {
    Timestamp(civil(y, m, d, h).unix_seconds())
}

#[test]
fn typed_rule_filters_preserve_signed_boundaries_and_reject_invalid_edits() {
    for (field, name, low, high, signed) in [
        (RuleField::Second, "BYSECOND", 0, 59, false),
        (RuleField::Minute, "BYMINUTE", 0, 59, false),
        (RuleField::Hour, "BYHOUR", 0, 23, false),
        (RuleField::Month, "BYMONTH", 1, 12, false),
        (RuleField::MonthDay, "BYMONTHDAY", -31, 31, true),
        (RuleField::YearDay, "BYYEARDAY", -366, 366, true),
        (RuleField::WeekNumber, "BYWEEKNO", -53, 53, true),
        (RuleField::SetPosition, "BYSETPOS", -366, 366, true),
    ] {
        let mut builder = RuleBuilder::new(Frequency::Yearly);
        assert!(builder.rule().values(field).next().is_none());
        let values = [low, high];
        builder.filter(field, &values).expect("boundary filter");
        assert_eq!(
            builder.rule().values(field).collect::<Vec<_>>(),
            values,
            "{field:?}"
        );
        if field == RuleField::SetPosition {
            builder
                .filter(RuleField::Month, &[1])
                .expect("BYSETPOS dependency");
        }
        let text = if field == RuleField::SetPosition {
            format!("FREQ=YEARLY;BYMONTH=1;{name}={low},{high}")
        } else {
            format!("FREQ=YEARLY;{name}={low},{high}")
        };
        assert_eq!(
            builder.build().expect("rule"),
            Rule::parse(&text).expect("text rule")
        );
        for invalid in [low - 1, high + 1] {
            if field == RuleField::Second && invalid == 60 {
                continue;
            }
            let old = builder;
            assert_eq!(
                builder.filter(field, &[low, invalid]).expect_err("invalid"),
                Error::InvalidRule
            );
            assert_eq!(builder, old);
        }
        if signed {
            let old = builder;
            builder
                .filter(field, &[0])
                .expect_err("zero signed position");
            assert_eq!(builder, old);
        }
        builder.clear(field);
        assert!(builder.rule().values(field).next().is_none());
        builder.filter(field, &[high]).expect("replacement");
        assert_eq!(builder.rule().values(field).collect::<Vec<_>>(), [high]);
    }
    let mut builder = RuleBuilder::new(Frequency::Secondly);
    builder
        .filter(RuleField::Second, &[60])
        .expect("leap fallback");
    assert_eq!(
        builder.rule().values(RuleField::Second).collect::<Vec<_>>(),
        [59]
    );
}

#[test]
fn typed_byday_preserves_all_weekdays_and_extreme_ordinals_and_replaces_state() {
    let weekdays = [
        Weekday::Monday,
        Weekday::Tuesday,
        Weekday::Wednesday,
        Weekday::Thursday,
        Weekday::Friday,
        Weekday::Saturday,
        Weekday::Sunday,
    ];
    let mut builder = RuleBuilder::new(Frequency::Yearly);
    let values = weekdays
        .into_iter()
        .flat_map(|weekday| {
            [-53, 0, 53].map(|n| ByDay {
                weekday,
                ordinal: (n != 0).then_some(n),
            })
        })
        .collect::<Vec<_>>();
    builder.by_day(&values).expect("ordinals");
    assert_eq!(builder.rule().by_days().collect::<Vec<_>>(), values);
    let text = "FREQ=YEARLY;BYDAY=-53MO,MO,53MO,-53TU,TU,53TU,-53WE,WE,53WE,-53TH,TH,53TH,-53FR,FR,53FR,-53SA,SA,53SA,-53SU,SU,53SU";
    assert_eq!(
        builder.build().expect("rule"),
        Rule::parse(text).expect("text")
    );
    for ordinal in [Some(-54), Some(0), Some(54)] {
        let old = builder;
        builder
            .by_day(&[ByDay {
                weekday: Weekday::Monday,
                ordinal,
            }])
            .expect_err("invalid ordinal");
        assert_eq!(builder, old);
    }
    builder
        .by_day(&[ByDay {
            weekday: Weekday::Sunday,
            ordinal: None,
        }])
        .expect("replace");
    assert_eq!(
        builder.build().expect("no ordinal flag"),
        Rule::parse("FREQ=YEARLY;BYDAY=SU").expect("rule")
    );
    builder.clear_by_day();
    assert!(builder.rule().by_days().next().is_none());
    assert_eq!(
        builder.build().expect("cleared"),
        Rule::parse("FREQ=YEARLY").expect("rule")
    );
}

#[test]
fn set_labels_folding_and_error_locations_preserve_exact_input_contracts() {
    use chronoweave::core::{ParseField, ParseLocation};
    let mut set =
        RecurrenceSet::<0, 2>::new(Start::new(civil(2024, 1, 1, 0), TimeDomain::Utc)).expect("set");
    set.add_rdate_value(Start::new(civil(2024, 1, 2, 0), TimeDomain::Zoned))
        .expect("zoned addition");
    assert_eq!(
        set.format(None).expect_err("addition requires label"),
        Error::DomainMismatch
    );
    for label in ["X", "A:B", "A;B", "A,B", "UTC"] {
        let description = set.format(Some(label)).expect("label").to_string();
        let quoted = if label.contains([':', ';', ',']) {
            format!("\"{label}\"")
        } else {
            label.to_owned()
        };
        assert_eq!(
            description,
            format!("DTSTART:20240101T000000Z\nRDATE;TZID={quoted}:20240102T000000\n")
        );
        assert_eq!(
            RecurrenceSet::<0, 2>::parse(&description, Some(label))
                .expect("roundtrip")
                .start(),
            set.start()
        );
    }
    for label in ["", "A\"B", "A\nB", "A\tB", "A\rB", "A\0B"] {
        assert_eq!(
            set.format(Some(label)).expect_err("invalid label"),
            Error::DomainMismatch
        );
    }
    for fold in ["\r\n ", "\r\n\t"] {
        let input = format!("DTSTART;TZID=X:20240101T000000\nRDATE;TZID=X:202401{fold}02T000000");
        assert_eq!(
            RecurrenceSet::<0, 2>::parse_folded::<128>(&input, Some("X"))
                .expect("folded")
                .start()
                .domain,
            TimeDomain::Zoned
        );
        assert_eq!(
            RecurrenceSet::<0, 2>::parse(&input, Some("X"))
                .expect("automatic fold")
                .cursor(&Utc)
                .expect("cursor")
                .count(),
            2
        );
        assert_eq!(
            RecurrenceSet::<0, 2>::parse_folded_bytes::<128>(input.as_bytes(), Some("X"))
                .expect("bytes")
                .cursor(&Utc)
                .expect("cursor")
                .count(),
            2
        );
        RecurrenceSet::<0, 2>::parse_folded::<128>(&input, Some("Y")).expect_err("wrong timezone");
    }
    let label = "X".repeat(17_000);
    let input = format!("DTSTART;TZID={label}:20240101T000000");
    assert_eq!(
        RecurrenceSet::<0, 0>::parse(&input, Some(&label))
            .expect("unfolded has no buffer limit")
            .start()
            .domain,
        TimeDomain::Zoned
    );
    assert_eq!(
        RecurrenceSet::<0, 0>::parse_bytes(input.as_bytes(), Some(&label))
            .expect("unfolded bytes")
            .start()
            .domain,
        TimeDomain::Zoned
    );
    for (input, field, offset) in [
        ("", ParseField::DtStart, 0),
        ("DTSTART:invalid", ParseField::DtStart, 8),
        ("DTSTART;VALUE=DATE:bad", ParseField::DtStart, 19),
        ("DTSTART:20240101T000000Z\nRDATE:bad", ParseField::Rdate, 31),
        (
            "DTSTART:20240101T000000Z\nEXDATE:bad",
            ParseField::Exdate,
            32,
        ),
        (
            "DTSTART:20240101T000000Z\nRDATE;TZID=X:20240102T000000",
            ParseField::TimeZone,
            25,
        ),
    ] {
        let error = RecurrenceSet::<0, 2>::parse(input, None).expect_err("bad input");
        assert_eq!(
            error.location(),
            Some(ParseLocation { field, offset }),
            "{input}"
        );
    }
}

#[cfg(feature = "alloc")]
#[test]
fn runtime_set_windows_limits_budgets_and_exhaustion_are_observable() {
    let start = Start::new(civil(2024, 1, 1, 0), TimeDomain::Zoned);
    let mut set = AllocRecurrenceSet::new(start, SetLimits { rules: 1, dates: 2 }).expect("set");
    set.add_rule(Rule::parse("FREQ=DAILY;COUNT=5").expect("rule"))
        .expect("add rule");
    set.add_rdate_value(Start::new(civil(2024, 1, 8, 0), TimeDomain::Zoned))
        .expect("date");
    set.add_exdate_value(Start::new(civil(2024, 1, 2, 0), TimeDomain::Zoned))
        .expect("exdate");
    let mut cursor = set.cursor(&Utc).expect("cursor");
    assert_eq!(
        format!("{cursor:?}"),
        "AllocSetCursor { last: None, done: false, .. }"
    );
    assert_eq!(set.between(.., 2, &Utc).expect("window").count(), 2);
    assert_eq!(
        set.next_after(utc(2024, 1, 3, 0), &Utc)
            .expect("next")
            .expect("date")
            .instant,
        utc(2024, 1, 4, 0)
    );
    let budget = WorkBudget::new(1);
    let mut window = set
        .between_with_work_budget(.., 2, &Utc, &budget)
        .expect("window");
    assert_eq!(window.next(), Some(Err(Error::WorkLimit)));
    assert_eq!(window.next(), None);
    for _ in 0..5 {
        cursor.next().expect("occurrence").expect("resolved");
    }
    assert_eq!(cursor.next(), None);
    assert_eq!(cursor.next(), None);
    assert_eq!(
        format!("{cursor:?}"),
        format!(
            "AllocSetCursor {{ last: Some({:?}), done: true, .. }}",
            utc(2024, 1, 8, 0)
        )
    );
    let counting = Counting(Cell::new(0));
    let set = AllocRecurrenceSet::new(start, SetLimits { rules: 0, dates: 0 }).expect("set");
    let mut cursor = set.cursor(&counting).expect("cursor");
    cursor.next().expect("start").expect("resolved");
    assert_eq!(cursor.next(), None);
    let calls = counting.0.get();
    assert_eq!(cursor.next(), None);
    assert_eq!(
        counting.0.get(),
        calls,
        "exhaustion never queries the backend again"
    );
}

#[cfg(feature = "periods")]
#[test]
fn period_durations_validate_full_calendar_arithmetic_and_exact_endpoints() {
    use chronoweave::rrule::{Duration, Period};
    let start = Start::new(
        CivilDateTime::new(9999, 12, 30, 23, 59, 59).expect("date"),
        TimeDomain::Utc,
    );
    Period::lasting(start, Duration::parse("P1DT1S").expect("duration"))
        .expect_err("calendar overflow");
    let period =
        Period::lasting(start, Duration::parse("P1D").expect("duration")).expect("last second");
    assert_eq!(
        period
            .resolve(&HistoricalFailure)
            .expect("UTC ignores backend"),
        (
            Timestamp(start.local.unix_seconds()),
            Timestamp(
                CivilDateTime::new(9999, 12, 31, 23, 59, 59)
                    .expect("calendar end")
                    .unix_seconds()
            )
        )
    );
    for text in [
        "20240101T000000Z/P1DT1S",
        "20240101T000000Z/+P1DT1S",
        "20240101T000000Z/p1dt1s",
    ] {
        let period = Period::parse(text, TimeDomain::Utc).expect("duration form");
        assert_eq!(
            period.resolve(&Utc).expect("period").1.0 - period.resolve(&Utc).expect("period").0.0,
            86401
        );
    }
    let start = Start::new(civil(2024, 1, 1, 0), TimeDomain::Date);
    let end = Start::new(civil(2024, 1, 2, 0), TimeDomain::Date);
    assert_eq!(Period::ending_at(start, end), Err(Error::DomainMismatch));
    Period::parse("20240101T000000Z/20240102T000000Z", TimeDomain::Date).expect_err("DATE period");
}

#[cfg(feature = "periods")]
#[test]
fn duration_units_ordering_and_canonical_text_preserve_nominal_and_elapsed_parts() {
    use chronoweave::rrule::Duration;
    for (text, days, seconds, canonical) in [
        ("P2W", 14, 0, "P14D"),
        ("P3D", 3, 0, "P3D"),
        ("P1DT2H3M4S", 1, 7384, "P1DT7384S"),
        ("PT1S", 0, 1, "PT1S"),
        ("+p2dt3h4m5s", 2, 11045, "P2DT11045S"),
        (
            "P4294967295DT4294967295S",
            u32::MAX,
            u32::MAX,
            "P4294967295DT4294967295S",
        ),
    ] {
        let duration = Duration::parse(text).expect("duration");
        assert_eq!((duration.days(), duration.seconds()), (days, seconds));
        assert_eq!(duration.to_string(), canonical);
    }
    for text in [
        "P1D1W",
        "P1W1D",
        "P1DT1D",
        "PT1S1S",
        "PT1HS",
        "PT-1S",
        "PT1M1H",
        "P1",
        "PT1",
        "PT",
        "P1DT",
        "P1DT1HT1S",
    ] {
        assert!(Duration::parse(text).is_err(), "{text}");
    }
}

#[test]
fn seeking_each_frequency_keeps_nonjanuary_phase_clock_precision_and_count() {
    let local = CivilDateTime::new(2019, 3, 5, 13, 17, 19).expect("start");
    let start = Start::new(local, TimeDomain::Utc);
    let after = Timestamp(
        CivilDateTime::new(2024, 8, 6, 13, 17, 19)
            .expect("boundary")
            .unix_seconds(),
    );
    for (name, unit) in [
        ("SECONDLY", 1),
        ("MINUTELY", 60),
        ("HOURLY", 3600),
        ("DAILY", 86400),
        ("WEEKLY", 604_800),
    ] {
        for interval in [1, 7] {
            let text = format!("FREQ={name};INTERVAL={interval}");
            let rule = Rule::parse(&text).expect("rule");
            let step = unit * interval;
            let expected = Timestamp(
                local.unix_seconds() + ((after.0 - local.unix_seconds()) / step + 1) * step,
            );
            assert_eq!(
                rule.next_after(start, after, &Utc)
                    .expect("seek")
                    .expect("next")
                    .instant,
                expected,
                "{text}"
            );
            let mut window = rule
                .between(start, (Bound::Excluded(after), Bound::Unbounded), 3, &Utc)
                .expect("window");
            for n in 0..3 {
                assert_eq!(
                    window.next().expect("next").expect("date").instant,
                    Timestamp(expected.0 + n * step)
                );
            }

            assert_eq!(window.next(), None);
            let ordinal = u32::try_from((expected.0 - local.unix_seconds()) / step).expect("rank");
            let counted = Rule::parse(format!("{text};COUNT={}", ordinal + 1)).expect("counted");
            assert_eq!(
                counted
                    .next_after(start, after, &Utc)
                    .expect("counted seek")
                    .expect("last")
                    .instant,
                expected
            );
            assert_eq!(
                counted
                    .next_after(start, expected, &Utc)
                    .expect("exhausted count"),
                None
            );
        }
    }
    for (name, interval, expected) in [
        ("MONTHLY", 1, (2024, 9)),
        ("MONTHLY", 7, (2025, 1)),
        ("YEARLY", 1, (2025, 3)),
        ("YEARLY", 7, (2026, 3)),
    ] {
        for count in ["", ";COUNT=100"] {
            let rule = Rule::parse(format!("FREQ={name};INTERVAL={interval}{count}"))
                .expect("unfiltered rule");
            assert_eq!(
                rule.next_after(start, after, &Utc)
                    .expect("seek")
                    .expect("value")
                    .local,
                CivilDateTime::new(expected.0, expected.1, 5, 13, 17, 19).expect("expected"),
                "{name} interval {interval}{count}"
            );
        }
        let mut text = format!(
            "FREQ={name};INTERVAL={interval};BYMONTHDAY=5;BYHOUR=13;BYMINUTE=17;BYSECOND=19"
        );
        if name == "YEARLY" {
            text.push_str(";BYMONTH=3");
        }
        let rule = Rule::parse(&text).expect("rule");
        assert_eq!(
            rule.next_after(start, after, &Utc)
                .expect("seek")
                .expect("value")
                .local,
            CivilDateTime::new(expected.0, expected.1, 5, 13, 17, 19).expect("expected"),
            "{text}"
        );
    }
}

#[test]
fn secondly_seeking_at_the_calendar_end_returns_only_the_last_supported_second() {
    let last = Start::new(
        CivilDateTime::new(9999, 12, 31, 23, 59, 58).expect("last seconds"),
        TimeDomain::Utc,
    );
    let rule = Rule::parse("FREQ=SECONDLY").expect("rule");
    assert_eq!(
        rule.next_after(last, Timestamp(last.local.unix_seconds()), &Utc)
            .expect("last second")
            .expect("next")
            .instant,
        Timestamp(last.local.unix_seconds() + 1)
    );
    assert_eq!(
        rule.next_after(last, Timestamp(last.local.unix_seconds() + 1), &Utc)
            .expect("calendar exhaustion"),
        None
    );
}

#[test]
fn counted_subminute_filters_do_not_use_unfiltered_utc_counting() {
    let start = Start::new(civil(2024, 1, 1, 0), TimeDomain::Utc);
    let rule = Rule::parse("FREQ=MINUTELY;COUNT=2;BYSECOND=30").expect("rule");
    let after = Timestamp(start.local.unix_seconds() + 70);
    assert_eq!(
        rule.next_after(start, after, &Utc)
            .expect("seek")
            .expect("last")
            .instant,
        Timestamp(start.local.unix_seconds() + 90)
    );
    assert_eq!(
        rule.next_after(start, Timestamp(after.0 + 20), &Utc)
            .expect("exhausted"),
        None
    );
}

#[test]
fn sparse_calendar_seeking_skips_centuries_without_spending_the_work_budget() {
    let start = Start::new(
        CivilDateTime::new(1800, 3, 5, 13, 17, 19).expect("start"),
        TimeDomain::Utc,
    );
    let after = utc(2035, 8, 6, 0);
    for (name, interval, expected_year, expected_month) in [
        ("MONTHLY", 1, 2035, 9),
        ("MONTHLY", 7, 2035, 11),
        ("YEARLY", 1, 2036, 3),
        ("YEARLY", 7, 2038, 3),
    ] {
        let month = if name == "YEARLY" { ";BYMONTH=3" } else { "" };
        let rule = Rule::parse(format!(
            "FREQ={name};INTERVAL={interval};BYMONTHDAY=5;BYHOUR=13;BYMINUTE=17;BYSECOND=19{month}"
        ))
        .expect("rule");
        let budget = WorkBudget::new(5000);
        let mut window = rule
            .between_with_work_budget(
                start,
                (Bound::Excluded(after), Bound::Unbounded),
                1,
                &Utc,
                &budget,
            )
            .expect("window");
        assert_eq!(
            window.next().expect("first").expect("bounded seek").local,
            CivilDateTime::new(expected_year, expected_month, 5, 13, 17, 19).expect("expected"),
            "{name} interval {interval}"
        );
        assert_eq!(window.next(), None);
    }
}

#[test]
fn folded_bytes_and_parameter_errors_preserve_domains_and_diagnostic_fields() {
    use chronoweave::core::ParseField;
    for fold in ["\r\n ", "\r\n\t"] {
        let text = format!("DTSTART;TZID=地{fold}域:20240101T000000");
        assert_eq!(
            RecurrenceSet::<0, 0>::parse_bytes(text.as_bytes(), Some("地域"))
                .expect("folded bytes")
                .start()
                .domain,
            TimeDomain::Zoned
        );
    }
    for (text, domain, label) in [
        (
            "DTSTART;X-TEST=ignored;VALUE=DATE:20240101",
            TimeDomain::Date,
            None,
        ),
        (
            "DTSTART;X-TEST=ignored;TZID=X:20240101T000000",
            TimeDomain::Zoned,
            Some("X"),
        ),
    ] {
        assert_eq!(
            RecurrenceSet::<0, 0>::parse(text, label)
                .expect("known parameter after extension")
                .start()
                .domain,
            domain
        );
    }
    for (line, field) in [
        ("DTSTART", ParseField::DtStart),
        ("DTSTART;VALUE=BOGUS:20240101T000000", ParseField::DtStart),
        ("RDATE", ParseField::Rdate),
        ("RDATE;VALUE=BOGUS:20240101T000000", ParseField::Rdate),
        ("EXDATE", ParseField::Exdate),
        ("RDATE:é", ParseField::Rdate),
        ("EXDATE:é", ParseField::Exdate),
        ("X-TEST;VALUE=BOGUS:20240101T000000", ParseField::Property),
        ("EXDATE;VALUE=BOGUS:20240101T000000", ParseField::Exdate),
    ] {
        let prefix = if field == ParseField::DtStart {
            ""
        } else {
            "DTSTART:20240101T000000Z\n"
        };
        let error = RecurrenceSet::<0, 1>::parse(format!("{prefix}{line}"), None)
            .expect_err("invalid parameter");
        assert_eq!(error.location().expect("location").field, field, "{line}");
        assert_eq!(
            error.location().expect("location").offset,
            prefix.len(),
            "{line}"
        );
    }
    assert_eq!(
        RecurrenceSet::<0, 0>::parse("DTSTART;VALUE=DA\"T\"E:20240101", None)
            .expect_err("quote inside unquoted value")
            .without_location(),
        Error::InvalidRule
    );
}

#[test]
fn rfc_physical_lines_use_the_full_byte_budget_and_preserve_character_boundaries() {
    for label in [
        "X".repeat(240),
        "é".repeat(120),
        "界".repeat(80),
        "🕰".repeat(60),
    ] {
        let set = RecurrenceSet::<0, 2>::parse(
            "DTSTART:20240101T000000Z\nRDATE;TZID=X:20240102T000000\nEXDATE;TZID=X:20240103T000000",
            Some("X"),
        )
        .expect("set");
        let plain = set.format(Some(&label)).expect("label").to_string();
        let mut expected = String::new();
        for line in plain.lines() {
            let mut remaining = line;
            let mut capacity = 75;
            while remaining.len() > capacity {
                let mut end = capacity;
                while !remaining.is_char_boundary(end) {
                    end -= 1;
                }
                expected.push_str(&remaining[..end]);
                expected.push_str("\r\n ");
                remaining = &remaining[end..];
                capacity = 74;
            }
            expected.push_str(remaining);
            expected.push_str("\r\n");
        }
        assert_eq!(
            set.format_rfc(Some(&label)).expect("RFC").to_string(),
            expected
        );
    }
    for text in [
        "FREQ=WEEKLY;INTERVAL=2;COUNT=5;BYSECOND=1,59;BYMINUTE=2,58;BYHOUR=3,23;BYMONTH=1,12;BYDAY=MO,SU;WKST=SU",
        "FREQ=YEARLY;BYSECOND=1;BYMINUTE=2;BYHOUR=3;BYMONTHDAY=-1,1;BYYEARDAY=-1,1;BYWEEKNO=-1,1;BYMONTH=1,12;BYSETPOS=-1,1;WKST=SU",
        "FREQ=DAILY;UNTIL=20240131",
    ] {
        assert_eq!(Rule::parse(text).expect("rule").to_string(), text);
    }
}

#[test]
fn work_budgets_return_errors_at_each_candidate_and_period_boundary() {
    struct VariableUtc;
    impl TimeZoneResolver for VariableUtc {
        fn offset_bounds(&self) -> (i32, i32) {
            (0, 1)
        }
        fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
            Utc.local_at(instant)
        }
        fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
            Utc.resolve(local)
        }
    }
    let start = Start::new(civil(2024, 1, 1, 0), TimeDomain::Floating);
    for text in [
        "FREQ=SECONDLY;COUNT=3",
        "FREQ=DAILY;COUNT=3;BYHOUR=0,1",
        "FREQ=MONTHLY;COUNT=3;BYMONTHDAY=1,2;BYSETPOS=1,-1",
        "FREQ=DAILY;COUNT=5;BYHOUR=0,1,2,3;BYSETPOS=1,2,4",
    ] {
        let rule = Rule::parse(text).expect("rule");
        let expected = rule
            .cursor(start, &VariableUtc)
            .expect("cursor")
            .collect::<Result<Vec<_>, _>>()
            .expect("reference");
        let mut partial = rule.cursor(start, &VariableUtc).expect("cursor");
        assert_eq!(partial.nth(1), Some(Ok(expected[1])));
        let budget = WorkBudget::new(200);
        assert!(
            partial
                .with_work_budget(&budget)
                .eq(expected[2..].iter().copied().map(Ok))
        );
        let mut errors = 0;
        for limit in 0..=150 {
            let budget = WorkBudget::new(limit);
            let mut cursor = rule
                .cursor_with_work_budget(start, &VariableUtc, &budget)
                .expect("cursor");
            let mut seen = 0;
            for result in cursor.by_ref() {
                match result {
                    Ok(value) => {
                        assert_eq!(value, expected[seen]);
                        seen += 1;
                    }
                    Err(error) => {
                        assert_eq!(error, Error::WorkLimit);
                        errors += 1;
                        break;
                    }
                }
            }
            assert_eq!(cursor.next(), None);
        }
        assert!(errors > 0);
    }
}

#[test]
fn mixed_domain_ties_are_consumed_once_alongside_filtered_rule_heads() {
    let set = RecurrenceSet::<1, 4>::parse(
        "DTSTART:20240101T000000\n\
         RRULE:FREQ=DAILY;BYDAY=MO;COUNT=2\n\
         RDATE:20240103T000000,20240108T000000\n\
         RDATE:20240103T000000Z,20240108T000000Z\n\
         EXDATE:20240103T000000Z",
        None,
    )
    .expect("set");
    let days: Vec<_> = set
        .cursor(&Utc)
        .expect("cursor")
        .map(|item| item.expect("date").local.day())
        .collect();
    assert_eq!(days, [1, 8]);
}

#[test]
fn fixed_merge_paths_agree_on_order_duplicates_and_capacity() {
    let mut set =
        RecurrenceSet::<2, 3>::new(Start::new(civil(2024, 1, 1, 0), TimeDomain::Utc)).expect("set");
    for day in [4, 2, 3, 2] {
        set.add_rdate(civil(2024, 1, day, 0)).expect("date");
    }
    assert_eq!(set.add_rdate(civil(2024, 1, 5, 0)), Err(Error::Capacity));
    for rule in [
        None,
        Some("FREQ=DAILY;COUNT=3"),
        Some("FREQ=DAILY;BYDAY=TU;COUNT=1"),
    ] {
        if let Some(rule) = rule {
            set.add_rule(Rule::parse(rule).expect("rule"))
                .expect("capacity");
        }
        let budget = WorkBudget::new(200);
        let cursor = || set.cursor(&Utc).expect("cursor");
        for stream in [cursor(), cursor().with_work_budget(&budget)] {
            let days: Vec<_> = stream.map(|item| item.expect("date").local.day()).collect();
            assert_eq!(days, [1, 2, 3, 4]);
        }
    }
    set.add_exdate_value(Start::new(civil(2024, 1, 2, 0), TimeDomain::Floating))
        .expect("floating exclusion");
    let days: Vec<_> = set
        .cursor(&Utc)
        .expect("cursor")
        .map(|item| item.expect("date").local.day())
        .collect();
    assert_eq!(days, [1, 3, 4]);
}

#[test]
fn common_strides_merge_ties_and_resume_each_count_after_attaching_a_budget() {
    let set = RecurrenceSet::<2, 3>::parse(
        "DTSTART:20240228T000000\n\
         RRULE:FREQ=DAILY;COUNT=2\n\
         RRULE:FREQ=HOURLY;INTERVAL=24;COUNT=4\n\
         RDATE:20240227T000000Z,20240229T000000Z,20240304T000000Z\n\
         EXDATE:20240301T000000Z",
        None,
    )
    .expect("set");
    let mut cursor = set.cursor(&Utc).expect("cursor");
    let day = |item: Result<Occurrence, _>| item.expect("date").local.day();
    assert_eq!(
        cursor.by_ref().map(day).take(3).collect::<Vec<_>>(),
        [27, 28, 29]
    );
    let budget = WorkBudget::new(100);
    assert_eq!(
        cursor
            .with_work_budget(&budget)
            .map(day)
            .collect::<Vec<_>>(),
        [2, 4]
    );
    assert_eq!(
        set.cursor(&Utc)
            .expect("cursor")
            .map(day)
            .collect::<Vec<_>>(),
        [27, 28, 29, 2, 4]
    );
}

#[test]
fn set_work_budgets_charge_rule_preparation_before_the_first_merged_value() {
    let input = "DTSTART:20240101T000000Z\nRRULE:FREQ=DAILY;COUNT=2";
    let set = RecurrenceSet::<1, 0>::parse(input, None).expect("set");
    let budget = WorkBudget::new(1);
    let mut cursor = set.cursor(&Utc).expect("cursor").with_work_budget(&budget);
    assert_eq!(cursor.next(), Some(Err(Error::WorkLimit)));
    assert_eq!(cursor.next(), None);
    #[cfg(feature = "alloc")]
    {
        let set =
            AllocRecurrenceSet::parse(input, None, SetLimits { rules: 1, dates: 0 }).expect("set");
        let budget = WorkBudget::new(1);
        let mut cursor = set.cursor(&Utc).expect("cursor").with_work_budget(&budget);
        assert_eq!(cursor.next(), Some(Err(Error::WorkLimit)));
        assert_eq!(cursor.next(), None);
    }
}

#[cfg(feature = "periods")]
#[test]
fn period_labels_quote_each_delimiter_and_exhaustion_updates_debug_state() {
    for label in ["A:B", "A;B", "A,B"] {
        let input = format!(
            "DTSTART;TZID=\"{label}\":20240101T000000\nRDATE;VALUE=PERIOD;TZID=\"{label}\":20240102T000000/PT1H"
        );
        let set = PeriodSet::<0, 1>::parse(&input, Some(label)).expect("periods");
        let text = set.format(Some(label)).expect("formatter").to_string();
        assert!(text.contains(&format!(
            "RDATE;VALUE=PERIOD;TZID=\"{label}\":20240102T000000/PT3600S\n"
        )));
        assert_eq!(
            PeriodSet::<0, 1>::parse(&text, Some(label)).expect("roundtrip"),
            set
        );
        let mut cursor = set.cursor(&Utc).expect("cursor");
        assert_eq!(format!("{cursor:?}"), "PeriodCursor { done: false, .. }");
        assert_eq!(
            cursor
                .by_ref()
                .collect::<Result<Vec<_>, _>>()
                .expect("values")
                .len(),
            2
        );
        assert_eq!(cursor.next(), None);
        assert_eq!(format!("{cursor:?}"), "PeriodCursor { done: true, .. }");
    }
}

#[cfg(feature = "periods")]
#[test]
fn folded_period_bytes_preserve_values_and_enforce_the_output_buffer_limit() {
    use chronoweave::rrule::Period;
    const START: &str = "DTSTART:20240101T000000Z";
    let input = format!("{START}\r\nRDATE;VALUE=PERIOD:20240102T000000Z/P\r\n\tT1H");
    let expected = PeriodSet::<0, 1>::parse(input.replace("\r\n\t", ""), None).expect("reference");
    assert_eq!(
        PeriodSet::<0, 1>::parse(&input, None).expect("tab fold"),
        expected
    );
    assert_eq!(
        PeriodSet::<0, 1>::parse(
            format!("RDATE;VALUE=PERIOD:20240102T000000Z/PT1H\n{START}"),
            None,
        )
        .expect("period before DTSTART"),
        expected
    );
    assert_eq!(
        PeriodSet::<0, 1>::parse_bytes(input.as_bytes(), None).expect("bytes"),
        expected
    );
    assert_eq!(
        PeriodSet::<0, 1>::parse_with_buffer::<128>(&input, None).expect("folded"),
        expected
    );
    assert_eq!(
        PeriodSet::<0, 0>::parse_with_buffer::<{ START.len() - 1 }>(START, None)
            .expect_err("one byte short")
            .without_location(),
        Error::Capacity
    );
    PeriodSet::<0, 0>::parse_with_buffer::<{ START.len() }>(START, None).expect("exact capacity");
    PeriodSet::<0, 1>::parse_with_buffer::<128>(
        &format!("{START}\nRDATE;VALUE=PERIOD:invalid"),
        None,
    )
    .expect_err("invalid period line");
    let mut set = PeriodSet::<0, 1>::parse(START, None).expect("set");
    let first = Period::parse("20240102T000000Z/PT1H", TimeDomain::Utc).expect("period");
    set.add_period(first).expect("first");
    assert_eq!(
        set.add_period(Period::parse("20240103T000000Z/PT1H", TimeDomain::Utc).expect("period"))
            .expect_err("full storage"),
        Error::Capacity
    );
}

#[test]
fn variable_timezone_queries_reject_certified_bounds_outside_the_global_range() {
    struct BadInterval;
    impl TimeZoneResolver for BadInterval {
        fn offset_bounds(&self) -> (i32, i32) {
            (-1, 1)
        }
        fn offset_bounds_between(
            &self,
            _: Timestamp,
            _: Timestamp,
        ) -> Result<(i32, i32), ResolveError> {
            Ok((2, 2))
        }
        fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
            Utc.local_at(instant)
        }
        fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
            Utc.resolve(local)
        }
    }
    assert_eq!(
        BadInterval.offset_bounds_in(Timestamp(1)..=Timestamp(0)),
        Err(ResolveError::OutOfRange),
        "reject a reversed range before delegating to the backend"
    );
    let rule = Rule::parse("FREQ=DAILY;COUNT=1").expect("rule");
    let mut cursor = rule
        .cursor(
            Start::new(civil(2024, 1, 1, 0), TimeDomain::Floating),
            &BadInterval,
        )
        .expect("cursor");
    assert_eq!(
        cursor.next(),
        Some(Err(Error::TimeZone(ResolveError::InvalidResolution)))
    );
    assert_eq!(cursor.next(), None);
}

#[cfg(feature = "periods")]
#[test]
fn periods_propagate_endpoint_errors_but_utc_periods_ignore_the_resolver() {
    use chronoweave::rrule::Period;
    struct BadEnd;
    impl TimeZoneResolver for BadEnd {
        fn offset_bounds(&self) -> (i32, i32) {
            (0, 0)
        }
        fn local_at(&self, _: Timestamp) -> Result<CivilDateTime, ResolveError> {
            Err(ResolveError::OutOfRange)
        }
        fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
            if local == civil(2024, 1, 1, 0) {
                Utc.resolve(local)
            } else {
                Err(ResolveError::OutOfRange)
            }
        }
    }
    for domain in [TimeDomain::Utc, TimeDomain::Floating] {
        let start = Start::new(civil(2024, 1, 1, 0), domain);
        let end = Start::new(civil(2024, 1, 2, 0), domain);
        for period in [
            Period::ending_at(start, end).expect("endpoint"),
            Period::lasting(start, Duration::new(1, 0).expect("day")).expect("duration"),
        ] {
            if domain == TimeDomain::Utc {
                assert_eq!(
                    period.resolve(&BadEnd),
                    Ok((utc(2024, 1, 1, 0), utc(2024, 1, 2, 0)))
                );
            } else {
                assert_eq!(
                    period.resolve(&BadEnd),
                    Err(Error::TimeZone(ResolveError::OutOfRange))
                );
            }
        }
    }
    let bad_start = Start::new(civil(2024, 1, 2, 0), TimeDomain::Floating);
    let period = Period::lasting(bad_start, Duration::new(0, 1).expect("second")).expect("period");
    assert_eq!(
        period.resolve(&BadEnd),
        Err(Error::TimeZone(ResolveError::OutOfRange))
    );
}

#[test]
fn rule_errors_distinguish_missing_frequency_combinations_and_bad_property_offsets() {
    use chronoweave::core::{ParseField, ParseLocation};
    for (text, field, offset) in [
        ("COUNT=1", ParseField::Frequency, 0),
        (
            "FREQ=DAILY;COUNT=1;UNTIL=20240101T000000Z",
            ParseField::Property,
            0,
        ),
        ("FREQ=WEEKLY;BYMONTHDAY=1", ParseField::Property, 0),
        ("FREQ=DAILY;BROKEN", ParseField::Property, 11),
        ("月", ParseField::Property, 0),
        ("FREQ=DAILY;月", ParseField::Property, 11),
    ] {
        let error = Rule::parse(text).expect_err("invalid rule");
        assert_eq!(
            error.location(),
            Some(ParseLocation { field, offset }),
            "{text}"
        );
    }
    let start = Start::new(civil(2024, 1, 1, 0), TimeDomain::Floating);
    let rule = Rule::parse("FREQ=DAILY;UNTIL=20240103T000000Z").expect("rule");
    assert_eq!(
        rule.between(start, .., 2, &Utc)
            .expect_err("domain mismatch"),
        Error::DomainMismatch
    );
    assert_eq!(
        rule.next_after(start, utc(2024, 1, 1, 0), &Utc),
        Err(Error::DomainMismatch)
    );
    let budget = WorkBudget::new(2);
    assert!(matches!(
        rule.between_with_work_budget(start, .., 2, &Utc, &budget),
        Err(Error::DomainMismatch)
    ));
    let mut set = RecurrenceSet::<1, 0>::new(start).expect("set");
    set.add_rule(rule).expect("rule");
    assert!(matches!(
        set.between_with_work_budget(.., 2, &Utc, &budget),
        Err(Error::DomainMismatch)
    ));
    assert_eq!(
        set.next_after(utc(2024, 1, 1, 0), &Utc),
        Err(Error::DomainMismatch)
    );
}

#[test]
fn rule_windows_match_filtered_cursors_and_preserve_count_until_and_positions() {
    let start = Start::new(civil(2020, 1, 1, 10), TimeDomain::Utc);
    for text in [
        "FREQ=DAILY;COUNT=20",
        "FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,TH;WKST=SU",
        "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1",
        "FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=29",
        "FREQ=DAILY;UNTIL=20200210T100000Z",
        "FREQ=MONTHLY;BYMONTHDAY=1,-1;BYHOUR=9,12;BYSETPOS=1,-1",
    ] {
        let rule = Rule::parse(text).expect("rule");
        let lower = utc(2020, 1, 13, 10);
        let upper = utc(2021, 1, 1, 10);
        let expected: Vec<_> = rule
            .cursor(start, &Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .map(|v| v.expect("occurrence"))
            .take_while(|v| v.instant <= upper)
            .filter(|v| v.instant >= lower)
            .take(60)
            .collect();
        let actual: Vec<_> = rule
            .between(
                start,
                (Bound::Included(lower), Bound::Included(upper)),
                60,
                &Utc as &dyn TimeZoneResolver,
            )
            .expect("window")
            .collect::<Result<_, _>>()
            .expect("stream");
        assert_eq!(actual, expected, "{text}");
        assert_eq!(
            rule.next_after(start, lower, &Utc as &dyn TimeZoneResolver)
                .expect("next"),
            rule.cursor(start, &Utc as &dyn TimeZoneResolver)
                .expect("cursor")
                .map(|v| v.expect("occurrence"))
                .find(|v| v.instant > lower),
            "{text}"
        );
        assert_eq!(
            rule.between(
                start,
                (Bound::Excluded(lower), Bound::Included(lower)),
                60,
                &Utc as &dyn TimeZoneResolver
            )
            .expect("empty")
            .next(),
            None
        );
        assert_eq!(
            rule.between(start, .., 0, &Utc as &dyn TimeZoneResolver)
                .expect("zero")
                .next(),
            None
        );
    }
}
#[test]
fn subdaily_seeking_retains_interval_phase_without_replaying_history() {
    let start = Start::new(civil(1, 1, 1, 0), TimeDomain::Floating);
    let after = utc(2024, 1, 1, 0);
    for (name, unit) in [
        ("SECONDLY", 1),
        ("MINUTELY", 60),
        ("HOURLY", 3600),
        ("DAILY", 86400),
    ] {
        let rule = Rule::parse(format!("FREQ={name};INTERVAL=7")).expect("rule");
        let zone = Counting(Cell::new(0));
        let result = rule
            .next_after(start, after, &zone as &dyn TimeZoneResolver)
            .expect("query")
            .expect("result");
        let step = unit * 7;
        let expected =
            start.local.unix_seconds() + ((after.0 - start.local.unix_seconds()) / step + 1) * step;
        assert_eq!(result.instant, Timestamp(expected), "{name}");
        assert!(zone.0.get() <= 2, "{name}: {} resolver calls", zone.0.get());
    }
}
#[derive(Debug)]
struct Counting(Cell<usize>);
impl TimeZoneResolver for Counting {
    fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
        Utc.local_at(instant)
    }
    fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        self.0.set(self.0.get() + 1);
        Utc.resolve(local)
    }
    fn offset_bounds(&self) -> (i32, i32) {
        (0, 0)
    }
}
#[test]
fn bounded_sets_preserve_inclusions_exclusions_and_independent_counts() {
    let set=RecurrenceSet::<2,4>::parse("DTSTART:20240101T000000Z\nRRULE:FREQ=DAILY;COUNT=5\nRRULE:FREQ=WEEKLY;COUNT=3\nRDATE:20240120T000000Z\nEXDATE:20240103T000000Z",None).expect("set");
    let from = utc(2024, 1, 3, 0);
    let to = utc(2024, 1, 20, 0);
    let expected: Vec<_> = set
        .cursor(&Utc as &dyn TimeZoneResolver)
        .expect("cursor")
        .map(|v| v.expect("value"))
        .filter(|v| v.instant >= from && v.instant <= to)
        .collect();
    assert_eq!(
        set.between(
            (Bound::Included(from), Bound::Included(to)),
            20,
            &Utc as &dyn TimeZoneResolver
        )
        .expect("window")
        .collect::<Result<Vec<_>, _>>()
        .expect("values"),
        expected
    );
    assert_eq!(
        set.next_after(from, &Utc as &dyn TimeZoneResolver)
            .expect("next")
            .expect("value")
            .instant,
        utc(2024, 1, 4, 0)
    );
}
#[test]
fn typed_rules_use_shared_validation_and_expose_bounded_views() {
    let mut b = RuleBuilder::new(Frequency::Monthly);
    b.interval(2)
        .expect("interval")
        .count(Some(6))
        .expect("count");
    b.filter(RuleField::Month, &[1, 3, 5, 7, 9, 11])
        .expect("months");
    b.filter(RuleField::Hour, &[9, 17]).expect("hours");
    b.filter(RuleField::SetPosition, &[-1]).expect("positions");
    b.by_day(&[
        ByDay {
            weekday: Weekday::Monday,
            ordinal: None,
        },
        ByDay {
            weekday: Weekday::Friday,
            ordinal: None,
        },
    ])
    .expect("days");
    b.week_start(Weekday::Sunday);
    assert_eq!(
        rebuild_observed_monthly_rule(&b),
        b.build().expect("valid rule")
    );
    let built = b.build().expect("built");
    let parsed=Rule::parse("FREQ=MONTHLY;INTERVAL=2;COUNT=6;BYMONTH=1,3,5,7,9,11;BYHOUR=9,17;BYSETPOS=-1;BYDAY=MO,FR;WKST=SU").expect("parse");
    let start = Start::new(civil(2024, 1, 1, 10), TimeDomain::Utc);
    assert_eq!(
        built
            .cursor(start, &Utc)
            .expect("cursor")
            .map(|value| value.expect("occurrence").local)
            .collect::<Vec<_>>(),
        [
            civil(2024, 1, 29, 17),
            civil(2024, 3, 29, 17),
            civil(2024, 5, 31, 17),
            civil(2024, 7, 29, 17),
            civil(2024, 9, 30, 17),
            civil(2024, 11, 29, 17),
        ]
    );
    assert_eq!(
        built
            .cursor(start, &Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .collect::<Result<Vec<_>, _>>()
            .expect("values"),
        parsed
            .cursor(start, &Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .collect::<Result<Vec<_>, _>>()
            .expect("values")
    );
    assert_eq!(built.to_string(), parsed.to_string());
    let mut invalid = RuleBuilder::new(Frequency::Weekly);
    invalid
        .filter(RuleField::MonthDay, &[1])
        .expect("valid field");
    assert!(matches!(invalid.build(), Err(Error::InvalidCombination)));
    let mut invalid = RuleBuilder::new(Frequency::Daily);
    invalid.interval(0).expect_err("invalid input");
    invalid.count(Some(0)).expect_err("invalid input");
    invalid
        .filter(RuleField::MonthDay, &[0])
        .expect_err("invalid input");
    invalid
        .filter(RuleField::Second, &[60])
        .expect("RFC fallback");
    assert_eq!(
        invalid.rule().values(RuleField::Second).collect::<Vec<_>>(),
        [59]
    );
    invalid
        .by_day(&[ByDay {
            weekday: Weekday::Monday,
            ordinal: Some(0),
        }])
        .expect_err("invalid input");
    invalid
        .count(Some(1))
        .expect("count")
        .until(Some("20250101T000000Z".parse::<Until>().expect("UNTIL")))
        .expect("until");
    assert!(matches!(invalid.build(), Err(Error::InvalidCombination)));
    let mut edited = RuleBuilder::from_rule(built);
    edited.clear(RuleField::SetPosition).clear_by_day();
    assert!(
        edited
            .rule()
            .values(RuleField::SetPosition)
            .next()
            .is_none()
    );
    assert!(edited.rule().by_days().next().is_none());
    edited.build().expect("edited");
}
fn rebuild_observed_monthly_rule(builder: &RuleBuilder) -> Rule {
    let view = builder.rule();
    let mut rebuilt = RuleBuilder::new(view.frequency());
    rebuilt.interval(view.interval()).expect("interval");
    rebuilt.count(view.count()).expect("count");
    rebuilt.until(view.until()).expect("until");
    rebuilt.week_start(view.week_start());
    for field in [RuleField::Month, RuleField::Hour, RuleField::SetPosition] {
        rebuilt
            .filter(field, &view.values(field).collect::<Vec<_>>())
            .expect("filter");
    }
    rebuilt
        .by_day(&view.by_days().collect::<Vec<_>>())
        .expect("weekdays");
    rebuilt.build().expect("observed configuration")
}

#[test]
fn canonical_rules_roundtrip_all_filter_and_until_domains() {
    for (text, domain) in [
        (
            "FREQ=YEARLY;COUNT=5;BYMONTH=1,12;BYYEARDAY=-1,1;BYDAY=MO,TU;BYHOUR=0,12;BYMINUTE=0,30;BYSECOND=0,59;BYSETPOS=-1;WKST=SU",
            TimeDomain::Utc,
        ),
        (
            "FREQ=YEARLY;COUNT=3;BYWEEKNO=-1,1;BYDAY=MO",
            TimeDomain::Utc,
        ),
        (
            "FREQ=MONTHLY;COUNT=3;BYDAY=-1FR,2MO,FR;BYMONTHDAY=-1,1,15",
            TimeDomain::Utc,
        ),
        ("FREQ=DAILY;UNTIL=20240103T000000Z", TimeDomain::Utc),
        ("FREQ=DAILY;UNTIL=20240103T000000", TimeDomain::Floating),
        ("FREQ=DAILY;UNTIL=20240103", TimeDomain::Date),
    ] {
        let a = Rule::parse(text).expect("rule");
        let text = a.to_string();
        let b = Rule::parse(&text).expect("roundtrip");
        let start = Start::new(civil(2024, 1, 1, 0), domain);
        assert_eq!(
            a.cursor(start, &Utc as &dyn TimeZoneResolver)
                .expect("cursor")
                .take(10)
                .collect::<Vec<_>>(),
            b.cursor(start, &Utc as &dyn TimeZoneResolver)
                .expect("cursor")
                .take(10)
                .collect::<Vec<_>>(),
            "{text}"
        );
        assert_eq!(b.to_string(), text);
    }
    assert_eq!(
        Rule::parse("FREQ=DAILY").expect("minimal").to_string(),
        "FREQ=DAILY"
    );
    assert_eq!(
        Rule::parse("FREQ=DAILY;INTERVAL=1;WKST=MO;BYSECOND=0")
            .expect("explicit")
            .to_string(),
        "FREQ=DAILY;INTERVAL=1;BYSECOND=0;WKST=MO"
    );
}
#[test]
fn canonical_sets_preserve_mixed_domains_and_quote_timezone_delimiters() {
    let label = "Custom:Office;East";
    let input = "DTSTART;TZID=\"Custom:Office;East\":20240101T100000\nRRULE:FREQ=DAILY;COUNT=3\nRDATE:20240105T100000Z\nRDATE;TZID=\"Custom:Office;East\":20240106T100000\nEXDATE:20240102T100000Z";
    let a = RecurrenceSet::<2, 4>::parse(input, Some(label)).expect("set");
    a.format(None).expect_err("invalid input");
    a.format(Some("bad\nlabel")).expect_err("invalid input");
    let text = a.format(Some(label)).expect("formatter").to_string();
    assert!(text.contains("TZID=\"Custom:Office;East\""));
    let b = RecurrenceSet::<2, 4>::parse(&text, Some(label)).expect("roundtrip");
    assert_eq!(
        a.cursor(&Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .collect::<Vec<_>>(),
        b.cursor(&Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .collect::<Vec<_>>()
    );
    let a = RecurrenceSet::<1, 1>::parse(
        "DTSTART;VALUE=DATE:20240101\nRRULE:FREQ=DAILY;COUNT=2",
        None,
    )
    .expect("date");
    let text = a.format(None).expect("format").to_string();
    let b = RecurrenceSet::<1, 1>::parse(&text, None).expect("parse");
    assert_eq!(
        a.cursor(&Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .collect::<Vec<_>>(),
        b.cursor(&Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .collect::<Vec<_>>()
    );
}
#[test]
fn recurrence_folding_and_quoted_headers_use_bounded_storage() {
    let folded = "DTSTART:20240101T000000Z\r\nRRULE:FREQ=MON\r\n THLY;COUNT=3;BYDAY=MO,TU,WE,\r\n\tTH,FR;BYSETPOS=-1\r\nRDATE:20240315T0\r\n 00000Z\r\nEXDATE:20240131T000000Z";
    let unfolded = "DTSTART:20240101T000000Z\nRRULE:FREQ=MONTHLY;COUNT=3;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1\nRDATE:20240315T000000Z\nEXDATE:20240131T000000Z";
    let a = RecurrenceSet::<1, 2>::parse(folded, None).expect("folded");
    let b = RecurrenceSet::<1, 2>::parse(unfolded, None).expect("unfolded");
    assert_eq!(
        a.cursor(&Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .collect::<Vec<_>>(),
        b.cursor(&Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .collect::<Vec<_>>()
    );
    assert!(matches!(
        RecurrenceSet::<1, 2>::parse_folded::<8>(folded, None).map_err(Error::without_location),
        Err(Error::Capacity)
    ));
    assert!(matches!(
        RecurrenceSet::<1, 2>::parse("DTSTART;TZID=\"Broken:20240101T000000", Some("Broken"))
            .map_err(Error::without_location),
        Err(Error::InvalidRule)
    ));
    for (bad, expected) in [
        (
            "DTSTART;TZID=\"A\"\"B\":20240101T000000",
            Error::InvalidRule,
        ),
        (
            "DTSTART;TZID=\"A;B\";TZID=\"A;B\":20240101T000000",
            Error::InvalidRule,
        ),
        ("DTSTART;VALUE=\"DATE;TIME\":20240101", Error::Unsupported),
    ] {
        assert_eq!(
            RecurrenceSet::<1, 2>::parse(bad, Some("A;B"))
                .expect_err("invalid header")
                .without_location(),
            expected,
            "{bad}"
        );
    }
}
#[cfg(feature = "alloc")]
#[test]
fn utc_start_does_not_turn_zoned_inclusions_or_exclusions_into_utc() {
    use chronoweave::core::FixedOffset;
    let zone = FixedOffset::new(3600).expect("offset");
    for (property, hours) in [
        ("RDATE;TZID=East:20240101T020000", &[0, 1][..]),
        ("EXDATE;TZID=East:20240101T010000", &[][..]),
    ] {
        let set = AllocRecurrenceSet::parse(
            format!("DTSTART:20240101T000000Z\n{property}"),
            Some("East"),
            SetLimits { rules: 0, dates: 1 },
        )
        .expect("set");
        let mut cursor = set.cursor(&zone).expect("cursor");
        for &hour in hours {
            let item = cursor.next().expect("date").expect("resolved");
            assert_eq!(item.instant, utc(2024, 1, 1, hour));
        }
        assert_eq!(cursor.next(), None);
    }
}

#[cfg(feature = "alloc")]
#[test]
fn dynamic_sets_share_fixed_merge_semantics_and_enforce_runtime_limits() {
    use chronoweave::rrule::{AllocRecurrenceSet, SetLimits};
    let text = "DTSTART:20240101T000000Z\nRRULE:FREQ=DAILY;COUNT=10\nRRULE:FREQ=WEEKLY;COUNT=3\nRDATE:20240120T000000Z,20240120T000000Z\nEXDATE:20240101T000000Z,20240103T000000Z";
    let fixed = RecurrenceSet::<2, 3>::parse(text, None).expect("fixed");
    let dynamic =
        AllocRecurrenceSet::parse(text, None, SetLimits { rules: 2, dates: 3 }).expect("dynamic");
    assert_eq!(
        fixed
            .cursor(&Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .collect::<Vec<_>>(),
        dynamic
            .cursor(&Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .collect::<Vec<_>>()
    );
    assert_eq!(
        dynamic.format(None).expect("format").to_string(),
        fixed.format(None).expect("format").to_string()
    );
    assert_eq!(
        dynamic
            .next_after(utc(2024, 1, 8, 0), &Utc as &dyn TimeZoneResolver)
            .expect("query"),
        fixed
            .next_after(utc(2024, 1, 8, 0), &Utc as &dyn TimeZoneResolver)
            .expect("query")
    );
    assert!(matches!(
        AllocRecurrenceSet::parse(text, None, SetLimits { rules: 1, dates: 3 })
            .map_err(Error::without_location),
        Err(Error::Capacity)
    ));
    assert!(matches!(
        AllocRecurrenceSet::parse(text, None, SetLimits { rules: 2, dates: 1 })
            .map_err(Error::without_location),
        Err(Error::Capacity)
    ));
    let empty =
        AllocRecurrenceSet::new(fixed.start(), SetLimits { rules: 0, dates: 0 }).expect("empty");
    assert_eq!(
        empty
            .cursor(&Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .count(),
        1
    );
    assert_eq!(empty.limits(), SetLimits { rules: 0, dates: 0 });
}
#[cfg(feature = "periods")]
#[test]
fn explicit_period_import_preserves_duration_endpoints_collisions_and_exclusions() {
    use chronoweave::rrule::{Duration, Period, PeriodSet};
    let input = "DTSTART:20240101T000000Z\nRDATE;VALUE=PERIOD:20240102T100000Z/PT1H,20240103T100000Z/20240103T120000Z\nEXDATE:20240102T100000Z";
    let set = PeriodSet::<1, 4>::parse(input, None).expect("period set");
    let values = set
        .cursor(&Utc as &dyn TimeZoneResolver)
        .expect("cursor")
        .collect::<Result<Vec<_>, _>>()
        .expect("values");
    assert_eq!(values.len(), 2);
    assert_eq!(values[0].end, None);
    assert_eq!(values[1].end, Some(utc(2024, 1, 3, 12)));
    let formatted = set.format(None).expect("format").to_string();
    assert!(formatted.contains("PT3600S"));
    let again = PeriodSet::<1, 4>::parse(&formatted, None).expect("roundtrip");
    assert_eq!(
        again
            .cursor(&Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .collect::<Vec<_>>(),
        set.cursor(&Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .collect::<Vec<_>>()
    );
    let period = Period::parse("20240103T100000Z/PT2H", TimeDomain::Utc).expect("duration");
    assert_eq!(period.duration().expect("duration").seconds(), 7200);
    assert_eq!(period.end(), None);
    assert_eq!(period.start().domain, TimeDomain::Utc);
    let mut collision = PeriodSet::<0, 3>::new(RecurrenceSet::new(period.start()).expect("set"));
    collision.add_period(period).expect("period");
    collision
        .add_period(Period::parse("20240103T100000Z/PT3H", TimeDomain::Utc).expect("second"))
        .expect("collision");
    assert_eq!(
        collision
            .cursor(&Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .next()
            .expect("value")
            .expect("period")
            .end,
        Some(utc(2024, 1, 3, 12))
    );
    for text in ["P1W", "P1D", "P1DT2H3M4S", "+PT1S", "PT24H"] {
        let d = Duration::parse(text).expect("duration");
        assert_eq!(Duration::parse(d.to_string()).expect("roundtrip"), d);
    }
    for text in [
        "P0D",
        "P",
        "PT",
        "-P1D",
        "P1W1D",
        "PT1S1H",
        "PT1H1H",
        "PT1é",
        "PT4294967295H",
    ] {
        assert_eq!(Duration::parse(text), Err(Error::InvalidRule), "{text}");
    }
    for (text, expected) in [
        ("20240103/20240104", Error::DomainMismatch),
        ("2024é103T100000Z/PT1H", Error::InvalidRule),
        ("20240230T100000Z/PT1H", Error::InvalidRule),
        ("20240103T100000Z/20240103T100000Z", Error::InvalidRule),
        ("20240103T100000Z/-PT1H", Error::InvalidRule),
        ("20240103T100000Z/20240104T100000", Error::DomainMismatch),
    ] {
        assert_eq!(
            Period::parse(text, TimeDomain::Utc),
            Err(expected),
            "{text}"
        );
    }
    PeriodSet::<0, 3>::parse(
        "DTSTART;VALUE=DATE:20240101\nRDATE;VALUE=PERIOD:20240103T100000Z/PT1H",
        None,
    )
    .map_err(Error::without_location)
    .expect_err("invalid input");
}
#[cfg(all(feature = "periods", feature = "chrono"))]
#[test]
fn nominal_period_days_cross_dst_without_becoming_elapsed_day_durations() {
    use chronoweave::rrule::{Duration, Period};
    let zone = ChronoResolver::new("America/New_York").expect("zone");
    for (date, hours) in [(civil(2024, 3, 9, 12), 23), (civil(2024, 11, 2, 12), 25)] {
        let start = Start::new(date, TimeDomain::Zoned);
        let nominal = Period::lasting(start, Duration::new(1, 0).expect("day"))
            .expect("period")
            .resolve(&zone as &dyn TimeZoneResolver)
            .expect("resolve");
        let elapsed = Period::lasting(start, Duration::new(0, 86400).expect("hours"))
            .expect("period")
            .resolve(&zone as &dyn TimeZoneResolver)
            .expect("resolve");
        assert_eq!(nominal.1.0 - nominal.0.0, hours * 3600);
        assert_eq!(elapsed.1.0 - elapsed.0.0, 86400);
    }
}

#[derive(Debug)]
struct HistoricalFailure;
impl TimeZoneResolver for HistoricalFailure {
    fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
        Utc.local_at(instant)
    }
    fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        if local == civil(2024, 1, 1, 0) {
            Err(ResolveError::OutOfRange)
        } else {
            Utc.resolve(local)
        }
    }
    fn offset_bounds(&self) -> (i32, i32) {
        (0, 0)
    }
}
#[test]
fn seeking_distinguishes_count_history_and_calendar_exhaustion() {
    let start = Start::new(civil(2024, 1, 1, 0), TimeDomain::Floating);
    let rule = Rule::parse("FREQ=DAILY").expect("rule");
    assert_eq!(
        rule.next_after(
            start,
            utc(2024, 1, 3, 0),
            &HistoricalFailure as &dyn TimeZoneResolver
        )
        .expect("skip history")
        .expect("value")
        .instant,
        utc(2024, 1, 4, 0)
    );
    let counted = Rule::parse("FREQ=DAILY;COUNT=5").expect("rule");
    let mut window = counted
        .between(
            start,
            (Bound::Excluded(utc(2024, 1, 3, 0)), Bound::Unbounded),
            10,
            &HistoricalFailure as &dyn TimeZoneResolver,
        )
        .expect("window");
    assert_eq!(
        window.next(),
        Some(Err(Error::TimeZone(ResolveError::OutOfRange)))
    );
    assert_eq!(window.next(), None);
    assert!(format!("{window:?}").contains("done: true"));
    assert_eq!(
        rule.next_after(start, Timestamp(i64::MAX), &Utc as &dyn TimeZoneResolver)
            .expect("calendar end"),
        None
    );
    let window = rule
        .between(start, .., 1, &Utc as &dyn TimeZoneResolver)
        .expect("unbounded");
    assert_eq!(
        window.collect::<Result<Vec<_>, _>>().expect("values")[0].instant,
        utc(2024, 1, 1, 0)
    );
    for name in ["SECONDLY", "MINUTELY", "HOURLY"] {
        let rule = Rule::parse(format!("FREQ={name};COUNT=3")).expect("rule");
        let back = Rule::parse(rule.to_string()).expect("parse formatted");
        assert_eq!(
            rule.cursor(start, &Utc as &dyn TimeZoneResolver)
                .expect("cursor")
                .collect::<Vec<_>>(),
            back.cursor(start, &Utc as &dyn TimeZoneResolver)
                .expect("cursor")
                .collect::<Vec<_>>()
        );
    }
    let set = RecurrenceSet::<0, 0>::new(start).expect("set");
    assert_eq!(
        set.between(.., 1, &Utc as &dyn TimeZoneResolver)
            .expect("window")
            .count(),
        1
    );
}
#[test]
fn typed_filter_replacements_are_atomic_and_validate_all_numeric_domains() {
    let start = Start::new(civil(2024, 1, 1, 0), TimeDomain::Utc);
    let mut b = RuleBuilder::new(Frequency::Yearly);
    for (field, values) in [
        (RuleField::Second, vec![0, 59]),
        (RuleField::Minute, vec![0, 30]),
        (RuleField::Hour, vec![9]),
        (RuleField::Month, vec![1, 2]),
        (RuleField::MonthDay, vec![1, -1]),
        (RuleField::YearDay, vec![1, -1]),
        (RuleField::WeekNumber, vec![1, -1]),
        (RuleField::SetPosition, vec![1]),
    ] {
        b.filter(field, &values).expect("filter");
        let mut expected = values;
        expected.sort_unstable();
        assert_eq!(b.rule().values(field).collect::<Vec<_>>(), expected);
    }
    b.count(None).expect("remove count");
    b.until(Some(Until::Utc(utc(2025, 1, 1, 0))))
        .expect("until");
    let built = b.build().expect("rule");
    let parsed = Rule::parse(built.to_string()).expect("parse");
    assert_eq!(
        built
            .cursor(start, &Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .collect::<Vec<_>>(),
        parsed
            .cursor(start, &Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .collect::<Vec<_>>()
    );
    let mut ordinal = RuleBuilder::new(Frequency::Monthly);
    ordinal
        .by_day(&[ByDay {
            weekday: Weekday::Friday,
            ordinal: Some(-1),
        }])
        .expect("ordinal");
    ordinal.count(Some(3)).expect("count");
    let built = ordinal.build().expect("rule");
    assert_eq!(
        built
            .cursor(start, &Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .collect::<Vec<_>>(),
        Rule::parse("FREQ=MONTHLY;BYDAY=-1FR;COUNT=3")
            .expect("parsed")
            .cursor(start, &Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .collect::<Vec<_>>()
    );
    let mut invalid = RuleBuilder::from_rule(built);
    invalid
        .filter(RuleField::Month, &[])
        .expect_err("empty filter");
    invalid.by_day(&[]).expect_err("empty weekdays");
    invalid
        .until(Some(Until::Utc(Timestamp(i64::MAX))))
        .expect_err("invalid calendar");
    invalid.until(None).expect("remove until");
    assert_eq!(invalid.rule().until(), None);
}
#[cfg(feature = "alloc")]
#[test]
fn dynamic_errors_and_zoned_interchange_match_the_fixed_set() {
    use chronoweave::rrule::{AllocRecurrenceSet, SetLimits};
    let input =
        "DTSTART;TZID=\"A:B;C\":20240101T000000\nRRULE:FREQ=DAILY;COUNT=3\nRDATE:20240105T000000Z";
    let fixed = RecurrenceSet::<1, 2>::parse(input, Some("A:B;C")).expect("fixed");
    let mut dynamic =
        AllocRecurrenceSet::parse(input, Some("A:B;C"), SetLimits { rules: 1, dates: 2 })
            .expect("dynamic");
    assert_eq!(dynamic.start(), fixed.start());
    dynamic.format(None).expect_err("missing zone");
    let text = dynamic.format(Some("A:B;C")).expect("format").to_string();
    let back =
        AllocRecurrenceSet::parse(&text, Some("A:B;C"), dynamic.limits()).expect("roundtrip");
    assert_eq!(
        dynamic
            .cursor(&Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .collect::<Vec<_>>(),
        back.cursor(&Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .collect::<Vec<_>>()
    );
    dynamic
        .add_rdate_value(Start::new(civil(2024, 2, 1, 0), TimeDomain::Date))
        .expect_err("DATE mixture");
    let mut cursor = dynamic
        .cursor(&HistoricalFailure as &dyn TimeZoneResolver)
        .expect("cursor");
    assert_eq!(
        cursor.next(),
        Some(Err(Error::TimeZone(ResolveError::OutOfRange)))
    );
    assert_eq!(cursor.next(), None);
    assert!(format!("{cursor:?}").contains("done: true"));
    let date = Start::new(civil(2024, 1, 1, 0), TimeDomain::Date);
    let mut date_set =
        AllocRecurrenceSet::new(date, SetLimits { rules: 0, dates: 1 }).expect("date set");
    date_set
        .add_exdate_value(Start::new(civil(2024, 1, 1, 1), TimeDomain::Date))
        .expect_err("DATE clock");
    assert_eq!(
        date_set.format(None).expect("date format").to_string(),
        "DTSTART;VALUE=DATE:20240101\n"
    );
}
#[cfg(feature = "periods")]
#[test]
fn period_validation_and_zoned_metadata_roundtrip_without_losing_domains() {
    use chronoweave::rrule::{Duration, Period, PeriodSet};
    let input = "DTSTART;TZID=\"A:B;C\":20240101T000000\nRDATE;VALUE=PERIOD;TZID=\"A:B;C\":20240102T100000/P1D,20240103T100000/20240103T120000";
    let mut set = PeriodSet::<0, 3>::parse(input, Some("A:B;C")).expect("zoned periods");
    let values = set
        .cursor(&Utc as &dyn TimeZoneResolver)
        .expect("cursor")
        .collect::<Result<Vec<_>, _>>()
        .expect("values");
    assert_eq!(values[1].end, Some(utc(2024, 1, 3, 10)));
    assert_eq!(values[2].end, Some(utc(2024, 1, 3, 12)));
    let text = set.format(Some("A:B;C")).expect("format").to_string();
    assert!(text.contains("VALUE=PERIOD;TZID=\"A:B;C\""));
    let back = PeriodSet::<0, 3>::parse(&text, Some("A:B;C")).expect("roundtrip");
    assert_eq!(
        back.cursor(&Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .collect::<Vec<_>>(),
        set.cursor(&Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .collect::<Vec<_>>()
    );
    set.format(None).expect_err("missing zone");
    set.set_mut()
        .add_exdate(civil(2024, 1, 2, 10))
        .expect("exclude period");
    assert_eq!(
        set.cursor(&Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .count(),
        2
    );
    assert_eq!(set.set().start().domain, TimeDomain::Zoned);
    let plain =
        "DTSTART;TZID=Zone:20240101T000000\nRDATE;VALUE=PERIOD;TZID=Zone:20240102T000000/PT1H";
    assert!(
        PeriodSet::<0, 1>::parse(plain, Some("Zone"))
            .expect("plain")
            .format(Some("Zone"))
            .expect("format")
            .to_string()
            .contains("VALUE=PERIOD;TZID=Zone:")
    );
    let duration = Duration::parse("P1DT1S").expect("duration");
    assert_eq!(duration.days(), 1);
    let start = Start::new(civil(2024, 1, 1, 0), TimeDomain::Utc);
    let end = Start::new(civil(2024, 1, 1, 1), TimeDomain::Utc);
    let period = Period::ending_at(start, end).expect("period");
    assert_eq!(period.end(), Some(end));
    assert_eq!(period.duration(), None);
    let mut duplicate = PeriodSet::<0, 1>::new(RecurrenceSet::new(start).expect("set"));
    duplicate
        .add_period(period)
        .expect("period")
        .add_period(period)
        .expect("deduplicate");
    assert_eq!(
        duplicate
            .cursor(&Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .count(),
        1
    );
    let invalid_date = Start::new(civil(2024, 1, 1, 0), TimeDomain::Date);
    Period::lasting(invalid_date, duration).expect_err("DATE duration");
    Period::ending_at(start, Start::new(end.local, TimeDomain::Floating))
        .expect_err("endpoint domain");
    Period::lasting(
        Start::new(civil(9999, 12, 31, 23), TimeDomain::Utc),
        duration,
    )
    .expect_err("calendar end");
    for bad in ["PTT1S", "PT1H1T1S", "PT4294967296S", "P1DT", "P1DT0H"] {
        if bad == "P1DT0H" {
            Duration::parse(bad).expect("zero time part with positive days");
        } else {
            Duration::parse(bad).expect_err("duration");
        }
    }
    for input in [
        "DTSTART:20240101T000000Z\nEXDATE;VALUE=PERIOD:20240102T000000Z/PT1H",
        "DTSTART;TZID=Zone:20240101T000000\nRDATE;VALUE=PERIOD;TZID=Zone:20240102T000000Z/PT1H",
    ] {
        PeriodSet::<0, 1>::parse(input, Some("Zone"))
            .map_err(Error::without_location)
            .expect_err("invalid period property");
    }
}
#[cfg(all(feature = "chrono", feature = "periods"))]
#[test]
fn shifted_gap_period_end_is_revalidated_in_utc_and_errors_fuse() {
    use chronoweave::rrule::PeriodSet;
    let zone = ChronoResolver::new("America/New_York").expect("zone");
    let set=PeriodSet::<0,1>::parse("DTSTART;TZID=America/New_York:20240310T010000\nRDATE;VALUE=PERIOD;TZID=America/New_York:20240310T023000/20240310T030000",Some("America/New_York")).expect("period");
    let mut cursor = set.cursor(&zone as &dyn TimeZoneResolver).expect("cursor");
    assert!(matches!(cursor.next(), Some(Ok(_))));
    assert_eq!(cursor.next(), Some(Err(Error::InvalidRule)));
    assert_eq!(cursor.next(), None);
    assert!(format!("{cursor:?}").contains("done: true"));
}
#[cfg(feature = "chrono")]
#[test]
fn bounded_recurrences_preserve_dst_gap_fold_and_exclusion_ordering() {
    let zone = ChronoResolver::new("America/New_York").expect("zone");
    for input in [
        "DTSTART;TZID=America/New_York:20240308T023000\nRRULE:FREQ=DAILY;COUNT=6\nEXDATE:20240311T063000Z",
        "DTSTART;TZID=America/New_York:20241101T013000\nRRULE:FREQ=DAILY;COUNT=5\nRDATE:20241103T063000Z",
        "DTSTART;TZID=America/New_York:20240301T023000\nRRULE:FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1;COUNT=3",
    ] {
        let set = RecurrenceSet::<1, 3>::parse(input, Some("America/New_York")).expect("set");
        let all = set
            .cursor(&zone as &dyn TimeZoneResolver)
            .expect("cursor")
            .collect::<Result<Vec<_>, _>>()
            .expect("values");
        let lower = all[1].instant;
        let expected: Vec<_> = all.into_iter().filter(|v| v.instant >= lower).collect();
        let actual = set
            .between(
                (Bound::Included(lower), Bound::Unbounded),
                20,
                &zone as &dyn TimeZoneResolver,
            )
            .expect("window")
            .collect::<Result<Vec<_>, _>>()
            .expect("values");
        assert_eq!(actual, expected);
    }
}

#[test]
fn weekly_seeking_preserves_phase_and_quoted_headers_reject_interior_quotes() {
    let rule = Rule::parse("FREQ=WEEKLY;INTERVAL=2;WKST=SU;BYDAY=TU,FR").expect("rule");
    let start = Start::new(civil(2024, 1, 2, 0), TimeDomain::Utc);
    let after = utc(2024, 5, 1, 0);
    let expected = rule
        .cursor(start, &Utc as &dyn TimeZoneResolver)
        .expect("cursor")
        .find(|o| o.as_ref().is_ok_and(|o| o.instant > after));
    assert_eq!(
        rule.next_after(start, after, &Utc as &dyn TimeZoneResolver)
            .expect("seek"),
        expected.transpose().expect("value")
    );
    RecurrenceSet::<0, 0>::parse("DTSTART;TZID=\"A\"\"B\":20240101T000000", Some("A"))
        .map_err(Error::without_location)
        .expect_err("interior quotes");
}

#[cfg(feature = "alloc")]
#[test]
fn dynamic_windows_match_fixed_windows_including_open_and_closed_bounds() {
    use chronoweave::rrule::{AllocRecurrenceSet, SetLimits};
    let input = "DTSTART:20240101T000000Z\nRRULE:FREQ=DAILY;COUNT=5\nEXDATE:20240103T000000Z";
    let fixed = RecurrenceSet::<1, 1>::parse(input, None).expect("fixed");
    let dynamic =
        AllocRecurrenceSet::parse(input, None, SetLimits { rules: 1, dates: 1 }).expect("dynamic");
    for (lower, upper) in [
        (Bound::Unbounded, Bound::Unbounded),
        (
            Bound::Included(utc(2024, 1, 2, 0)),
            Bound::Excluded(utc(2024, 1, 5, 0)),
        ),
        (
            Bound::Excluded(utc(2024, 1, 2, 0)),
            Bound::Included(utc(2024, 1, 5, 0)),
        ),
    ] {
        let expected = fixed
            .between((lower, upper), 20, &Utc as &dyn TimeZoneResolver)
            .expect("fixed")
            .collect::<Vec<_>>();
        let mut actual = dynamic
            .between((lower, upper), 20, &Utc as &dyn TimeZoneResolver)
            .expect("dynamic");
        assert!(format!("{actual:?}").contains("Window"));
        assert_eq!(actual.by_ref().collect::<Vec<_>>(), expected);
        assert_eq!(actual.next(), None);
    }
    assert_eq!(
        dynamic
            .next_after(utc(2024, 1, 2, 0), &Utc as &dyn TimeZoneResolver)
            .expect("dynamic"),
        fixed
            .next_after(utc(2024, 1, 2, 0), &Utc as &dyn TimeZoneResolver)
            .expect("fixed")
    );
}

#[test]
fn recurrence_formatters_propagate_partial_writer_failures() {
    use std::fmt::{self, Write as _};
    struct FailAfter(usize);
    impl fmt::Write for FailAfter {
        fn write_str(&mut self, s: &str) -> fmt::Result {
            let _ = s;
            if self.0 == 0 {
                return Err(fmt::Error);
            }
            self.0 -= 1;
            Ok(())
        }
    }
    fn check(value: impl fmt::Display) {
        let mut all = FailAfter(usize::MAX);
        write!(&mut all, "{value}").expect("complete");
        for n in 0..usize::MAX - all.0 {
            write!(&mut FailAfter(n), "{value}").expect_err("writer failure must propagate");
        }
    }
    let rule=Rule::parse("FREQ=YEARLY;INTERVAL=2;BYDAY=-1FR;BYMONTH=1,2;BYMONTHDAY=1,-1;BYHOUR=9;BYMINUTE=0;BYSECOND=0;BYSETPOS=1;UNTIL=20250101T000000Z").expect("rule");
    check(rule);
    check(Rule::parse("FREQ=WEEKLY;WKST=SU").expect("explicit week start"));
    let input = "DTSTART;TZID=\"A:B;C,D\":20240101T000000\nRRULE:FREQ=DAILY;COUNT=3\nRDATE:20240102T000000Z\nEXDATE:20240103T000000Z";
    let fixed = RecurrenceSet::<1, 1>::parse(input, Some("A:B;C,D")).expect("fixed");
    check(fixed.format(Some("A:B;C,D")).expect("formatter"));
    let date = RecurrenceSet::<0, 1>::parse(
        "DTSTART;VALUE=DATE:20240101\nEXDATE;VALUE=DATE:20240102",
        None,
    )
    .expect("date set");
    check(date.format(None).expect("date formatter"));
    #[cfg(feature = "alloc")]
    let dynamic =
        AllocRecurrenceSet::parse(input, Some("A:B;C,D"), SetLimits { rules: 1, dates: 1 })
            .expect("dynamic");
    #[cfg(feature = "alloc")]
    check(dynamic.format(Some("A:B;C,D")).expect("formatter"));
    #[cfg(feature = "periods")]
    {
        let input =
            "DTSTART;TZID=Zone:20240101T000000\nRDATE;VALUE=PERIOD;TZID=Zone:20240102T000000/PT1H";
        let set = PeriodSet::<0, 1>::parse(input, Some("Zone")).expect("periods");
        check(set.format(Some("Zone")).expect("formatter"));
        check(Duration::parse("P1DT1S").expect("duration"));
        let quoted=PeriodSet::<0,1>::parse("DTSTART;TZID=\"A:B;C,D\":20240101T000000\nRDATE;VALUE=PERIOD;TZID=\"A:B;C,D\":20240102T000000/PT1H",Some("A:B;C,D")).expect("quoted periods");
        check(quoted.format(Some("A:B;C,D")).expect("quoted formatter"));
        let utc_period = PeriodSet::<0, 1>::parse(
            "DTSTART:20240101T000000Z\nRDATE;VALUE=PERIOD:20240102T000000Z/PT1H",
            None,
        )
        .expect("UTC periods");
        check(utc_period.format(None).expect("UTC formatter"));
        Duration::parse("PT").expect_err("empty time");
        PeriodSet::<1,1>::parse("DTSTART:20240101T000000Z\nRRULE:FREQ=DAILY;COUNT=0\nRDATE;VALUE=PERIOD:20240102T000000Z/PT1H",None).map_err(Error::without_location).expect_err("invalid ordinary properties");
    }
}

#[test]
fn seeking_before_dtstart_and_impossible_residues_terminate_correctly() {
    let start = Start::new(civil(2024, 1, 2, 0), TimeDomain::Utc);
    for text in [
        "FREQ=DAILY",
        "FREQ=WEEKLY;WKST=SU",
        "FREQ=MONTHLY",
        "FREQ=YEARLY",
    ] {
        let rule = Rule::parse(text).expect("rule");
        for before in [utc(2024, 1, 1, 0), Timestamp(i64::MIN)] {
            assert_eq!(
                rule.next_after(start, before, &Utc as &dyn TimeZoneResolver)
                    .expect("seek"),
                rule.cursor(start, &Utc as &dyn TimeZoneResolver)
                    .expect("cursor")
                    .next()
                    .transpose()
                    .expect("first")
            );
        }
    }
    let rule = Rule::parse("FREQ=HOURLY;INTERVAL=2;BYHOUR=1").expect("rule");
    assert_eq!(
        rule.next_after(start, utc(2024, 1, 3, 0), &Utc as &dyn TimeZoneResolver)
            .expect("impossible"),
        None
    );
    let input = "DTSTART:20240101T000000Z\r\nRRULE:FREQ=DAI\r\n LY;COUNT=2";
    let set = RecurrenceSet::<1, 2>::parse_folded::<128>(input, None).expect("bounded folding");
    assert_eq!(
        set.cursor(&Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .collect::<Vec<_>>(),
        RecurrenceSet::<1, 2>::parse(input, None)
            .expect("default folding")
            .cursor(&Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .collect::<Vec<_>>()
    );
    RecurrenceSet::<0, 0>::parse("DTSTART;TZID=A\"B\"C:20240101T000000", Some("A"))
        .map_err(Error::without_location)
        .expect_err("unquoted interior quotes");
}

#[cfg(feature = "alloc")]
#[test]
fn dynamic_construction_and_windows_propagate_invalid_and_stateful_bounds() {
    use chronoweave::rrule::{AllocRecurrenceSet, SetLimits};
    use std::cell::Cell;
    #[derive(Debug)]
    struct Bounds {
        calls: Cell<usize>,
        fail_at: usize,
    }
    impl TimeZoneResolver for Bounds {
        fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
            Utc.local_at(instant)
        }
        fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
            Utc.resolve(local)
        }
        fn offset_bounds(&self) -> (i32, i32) {
            let call = self.calls.get();
            self.calls.set(call + 1);
            if call >= self.fail_at { (1, 0) } else { (0, 0) }
        }
    }
    let limits = SetLimits { rules: 1, dates: 0 };
    AllocRecurrenceSet::new(Start::new(civil(2024, 1, 1, 1), TimeDomain::Date), limits)
        .expect_err("DATE clock");
    let mut set = AllocRecurrenceSet::new(
        Start::new(civil(2024, 1, 1, 0), TimeDomain::Floating),
        limits,
    )
    .expect("set");
    set.add_rule(Rule::parse("FREQ=DAILY;COUNT=2").expect("rule"))
        .expect("rule");
    for fail_at in 0..2 {
        let zone = Bounds {
            calls: Cell::new(0),
            fail_at,
        };
        set.cursor(&zone as &dyn TimeZoneResolver)
            .expect_err("cursor bounds");
    }
    let zone = Bounds {
        calls: Cell::new(0),
        fail_at: 0,
    };
    let fixed = RecurrenceSet::<1, 2>::new(set.start()).expect("fixed");
    fixed
        .cursor(&zone as &dyn TimeZoneResolver)
        .expect_err("fixed bounds");
    set.between(.., 10, &zone as &dyn TimeZoneResolver)
        .expect_err("window bounds");
    set.next_after(utc(2024, 1, 2, 0), &zone as &dyn TimeZoneResolver)
        .expect_err("next bounds");
    let input = "DTSTART;TZID=Zone:20240101T000000\nRRULE:FREQ=DAILY;COUNT=2";
    let fixed = RecurrenceSet::<1, 0>::parse(input, Some("Zone")).expect("fixed");
    let dynamic = AllocRecurrenceSet::parse(input, Some("Zone"), limits).expect("dynamic");
    let mut a = fixed
        .between(.., 10, &HistoricalFailure as &dyn TimeZoneResolver)
        .expect("window");
    let mut b = dynamic
        .between(.., 10, &HistoricalFailure as &dyn TimeZoneResolver)
        .expect("window");
    assert_eq!(
        a.next(),
        Some(Err(Error::TimeZone(ResolveError::OutOfRange)))
    );
    assert_eq!(
        b.next(),
        Some(Err(Error::TimeZone(ResolveError::OutOfRange)))
    );
    assert_eq!(a.next(), None);
    assert_eq!(b.next(), None);
}

#[cfg(feature = "periods")]
#[test]
fn period_endpoint_errors_and_import_buffers_are_bounded_and_fused() {
    use chronoweave::rrule::{Duration, Period, PeriodSet};
    #[derive(Debug)]
    struct EndpointFailure;
    impl TimeZoneResolver for EndpointFailure {
        fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
            Utc.local_at(instant)
        }
        fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
            if local.hour() == 1 {
                Err(ResolveError::OutOfRange)
            } else {
                Utc.resolve(local)
            }
        }
        fn offset_bounds(&self) -> (i32, i32) {
            (0, 0)
        }
    }
    let start = Start::new(civil(2024, 1, 1, 0), TimeDomain::Zoned);
    let period = Period::ending_at(start, Start::new(civil(2024, 1, 1, 1), TimeDomain::Zoned))
        .expect("period");
    let mut set = PeriodSet::<0, 1>::new(RecurrenceSet::new(start).expect("set"));
    set.add_period(period).expect("period");
    let mut cursor = set
        .cursor(&EndpointFailure as &dyn TimeZoneResolver)
        .expect("cursor");
    assert_eq!(
        cursor.next(),
        Some(Err(Error::TimeZone(ResolveError::OutOfRange)))
    );
    assert_eq!(cursor.next(), None);
    let mut cursor = set
        .cursor(&HistoricalFailure as &dyn TimeZoneResolver)
        .expect("cursor");
    assert_eq!(
        cursor.next(),
        Some(Err(Error::TimeZone(ResolveError::OutOfRange)))
    );
    assert_eq!(cursor.next(), None);
    for bad in ["P4294967295W", "PT4294967295H", "PT1193046H30M"] {
        Duration::parse(bad).expect_err("duration overflow");
    }
    for input in [
        "DTSTART:20240101T000000Z",
        "DTSTART:20240101T000000Z\nRDATE;VALUE=PERIOD:20240102T000000Z",
    ] {
        PeriodSet::<0, 1>::parse_with_buffer::<23>(input, None)
            .map_err(Error::without_location)
            .expect_err("line capacity");
        assert_eq!(
            PeriodSet::<0, 1>::parse_with_buffer::<24>(input, None).is_ok(),
            input.len() == 24
        );
    }

    PeriodSet::<0, 1>::parse(
        "DTSTART:20240101T000000Z\nRDATE;VALUE=PERIOD:20240102T000000Z",
        None,
    )
    .map_err(Error::without_location)
    .expect_err("missing period separator");
}

#[cfg(feature = "periods")]
#[test]
fn period_errors_use_original_unfolded_byte_positions() {
    use chronoweave::core::{ParseField, ParseLocation};
    for separator in ["\n", "\r\n"] {
        for label in ["Zone", "Z\r\n \u{00f6}ne"] {
            let zone = label.replace("\r\n ", "");
            for periods in [false, true] {
                let mut input = format!("DTSTART;TZID={label}:20240101T000000{separator}");
                if periods {
                    input.push_str("RDATE;VALUE=PERIOD:20240102T000000Z/PT1H");
                    input.push_str(separator);
                }
                input.push_str("RRULE:FREQ=BAD");
                let offset = input.replace("\r\n ", "").find("BAD").expect("bad value");
                let error = PeriodSet::<1, 1>::parse(&input, Some(&zone)).expect_err("bad rule");
                assert_eq!(
                    error.location(),
                    Some(ParseLocation {
                        field: ParseField::Frequency,
                        offset
                    })
                );
            }
        }
    }
}

#[test]
fn every_window_endpoint_combination_matches_filtered_occurrences() {
    let start = Start::new(civil(2024, 1, 1, 0), TimeDomain::Utc);
    let rule = Rule::parse("FREQ=DAILY;COUNT=3").expect("rule");
    let all = rule
        .cursor(start, &Utc as &dyn TimeZoneResolver)
        .expect("cursor")
        .collect::<Result<Vec<_>, _>>()
        .expect("values");
    let bounds = [
        Bound::Unbounded,
        Bound::Included(utc(2024, 1, 1, 0)),
        Bound::Excluded(utc(2024, 1, 1, 0)),
        Bound::Included(utc(2024, 1, 2, 0)),
        Bound::Excluded(utc(2024, 1, 2, 0)),
        Bound::Included(utc(2024, 1, 3, 0)),
        Bound::Excluded(utc(2024, 1, 3, 0)),
    ];
    for lower in bounds {
        for upper in bounds {
            for limit in 0..=4 {
                let expected: Vec<_> = all
                    .iter()
                    .copied()
                    .filter(|o| match lower {
                        Bound::Included(t) => o.instant >= t,
                        Bound::Excluded(t) => o.instant > t,
                        Bound::Unbounded => true,
                    })
                    .filter(|o| match upper {
                        Bound::Included(t) => o.instant <= t,
                        Bound::Excluded(t) => o.instant < t,
                        Bound::Unbounded => true,
                    })
                    .take(limit)
                    .collect();
                let actual = rule
                    .between(start, (lower, upper), limit, &Utc as &dyn TimeZoneResolver)
                    .expect("window")
                    .collect::<Result<Vec<_>, _>>()
                    .expect("values");
                assert_eq!(actual, expected, "{lower:?} {upper:?} {limit}");
            }
        }
    }
}

#[cfg(feature = "alloc")]
#[test]
fn dynamic_date_only_windows_work_without_rule_storage() {
    use chronoweave::rrule::{AllocRecurrenceSet, SetLimits};
    let start = Start::new(civil(2024, 1, 1, 0), TimeDomain::Date);
    let mut set = AllocRecurrenceSet::new(start, SetLimits { rules: 0, dates: 1 }).expect("set");
    set.add_rdate_value(Start::new(civil(2024, 1, 2, 0), TimeDomain::Date))
        .expect("date");
    assert_eq!(
        set.between(
            (Bound::Included(utc(2024, 1, 1, 0)), Bound::Unbounded),
            10,
            &Utc as &dyn TimeZoneResolver
        )
        .expect("window")
        .count(),
        2
    );
    assert_eq!(
        set.next_after(utc(2024, 1, 2, 0), &Utc as &dyn TimeZoneResolver)
            .expect("after last"),
        None
    );
}

#[cfg(feature = "periods")]
#[test]
fn period_metadata_rechecks_preserve_backend_failures() {
    use chronoweave::rrule::{Duration, Period, PeriodSet};
    use std::cell::Cell;
    #[derive(Debug)]
    struct RepeatFailure {
        calls: Cell<usize>,
        invalid_bounds: bool,
    }
    impl TimeZoneResolver for RepeatFailure {
        fn local_at(&self, _instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
            Err(ResolveError::OutOfRange)
        }
        fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
            let n = self.calls.get();
            self.calls.set(n + 1);
            if n >= 2 {
                Err(ResolveError::OutOfRange)
            } else {
                Utc.resolve(local)
            }
        }
        fn offset_bounds(&self) -> (i32, i32) {
            if self.invalid_bounds { (1, 0) } else { (0, 0) }
        }
    }
    let start = Start::new(civil(2024, 1, 1, 0), TimeDomain::Floating);
    let period =
        Period::lasting(start, Duration::parse("PT1H").expect("duration")).expect("period");
    assert_eq!(
        period.resolve(&RepeatFailure {
            calls: Cell::new(0),
            invalid_bounds: false
        } as &dyn TimeZoneResolver),
        Err(Error::TimeZone(ResolveError::OutOfRange))
    );
    let mut set = PeriodSet::<0, 1>::new(RecurrenceSet::new(start).expect("set"));
    set.add_period(period).expect("period");
    let zone = RepeatFailure {
        calls: Cell::new(0),
        invalid_bounds: false,
    };
    let mut cursor = set.cursor(&zone as &dyn TimeZoneResolver).expect("cursor");
    assert_eq!(
        cursor.next(),
        Some(Err(Error::TimeZone(ResolveError::OutOfRange)))
    );
    assert_eq!(cursor.next(), None);
    let invalid = RepeatFailure {
        calls: Cell::new(0),
        invalid_bounds: true,
    };
    set.cursor(&invalid as &dyn TimeZoneResolver)
        .expect_err("invalid bounds");
}

#[cfg(feature = "alloc")]
#[test]
fn dynamic_queries_merge_earlier_dates_and_include_the_last_civil_second() {
    let limits = SetLimits { rules: 1, dates: 2 };
    let set = AllocRecurrenceSet::parse(
        "DTSTART:99991231T235958Z\nRRULE:FREQ=SECONDLY\n\
         RDATE:99991231T235956Z,99991231T235957Z",
        None,
        limits,
    )
    .expect("set");
    let end = CivilDateTime::new(9999, 12, 31, 23, 59, 59)
        .expect("end")
        .unix_seconds();
    for (after, expected) in [(i64::MIN, Some(end - 3)), (end - 1, Some(end)), (end, None)] {
        assert_eq!(
            set.next_after(Timestamp(after), &Utc)
                .expect("query")
                .map(|v| v.instant.0),
            expected
        );
    }
}

#[cfg(feature = "alloc")]
#[test]
fn floating_daily_windows_resolve_each_rule_head_in_the_supplied_zone() {
    use chronoweave::core::FixedOffset;
    let zone = FixedOffset::new(3600).expect("offset");
    let set = AllocRecurrenceSet::parse(
        "DTSTART:19700101T000000\nRRULE:FREQ=DAILY;COUNT=2",
        None,
        SetLimits { rules: 1, dates: 0 },
    )
    .expect("floating rule");
    assert_eq!(
        set.between(.., 3, &zone)
            .expect("window")
            .map(|value| value.expect("resolved").instant.0)
            .collect::<Vec<_>>(),
        [-3600, 82_800]
    );
}

#[cfg(feature = "alloc")]
#[test]
fn date_only_merges_preserve_the_watermark_when_attaching_a_budget() {
    let text = "DTSTART:20240102T091530Z\nRDATE:20240101T091530Z,20240103T091530Z\n\
                EXDATE:20240102T091530Z";
    let mut fixed = RecurrenceSet::<1, 2>::parse(text, None).expect("set");
    let mut dynamic =
        AllocRecurrenceSet::parse(text, None, SetLimits { rules: 1, dates: 2 }).expect("dynamic");
    let rule = Rule::parse("FREQ=DAILY;COUNT=3").expect("rule");
    assert_eq!(fixed.cursor(&Utc).expect("cursor").count(), 2);
    for with_rule in [false, true] {
        if with_rule {
            fixed.add_rule(rule).expect("rule");
            dynamic.add_rule(rule).expect("rule");
        }
        let budget = WorkBudget::new(100);
        let mut a = fixed.cursor(&Utc).expect("cursor");
        let mut b = dynamic.cursor(&Utc).expect("cursor");
        let early = a.next().expect("RDATE").expect("date");
        assert_eq!(early.local.day(), 1);
        assert_eq!(b.next(), Some(Ok(early)));
        let late = dynamic
            .next_after(early.instant, &Utc)
            .expect("query")
            .expect("RDATE");
        assert_eq!(late.local.day(), 3);
        assert_eq!(a.with_work_budget(&budget).next(), Some(Ok(late)));
        assert_eq!(b.with_work_budget(&budget).next(), Some(Ok(late)));
    }
}

#[test]
fn simple_frequencies_keep_the_anchor_clock_across_midnight() {
    let local = CivilDateTime::new(2024, 2, 28, 23, 59, 59).expect("date");
    let start = Start::new(local, TimeDomain::Utc);
    for (frequency, step) in [
        ("SECONDLY", 1),
        ("MINUTELY", 60),
        ("MINUTELY;BYHOUR=23", 23 * 3600 + 60),
        ("HOURLY", 3600),
        ("DAILY", 86_400),
    ] {
        let rule = Rule::parse(format!("FREQ={frequency};COUNT=2")).expect("rule");
        let mut cursor = rule.cursor(start, &Utc).expect("cursor");
        for delta in [0, step] {
            let next = cursor.next().expect("match").expect("date");
            assert_eq!(Some(next.local), local.checked_add_seconds(delta));
            assert_eq!(next.instant, Timestamp(local.unix_seconds() + delta));
        }
        assert_eq!(cursor.next(), None);
    }
}

#[cfg(feature = "alloc")]
#[test]
fn utc_stride_windows_and_single_results_match_calendar_iteration() {
    let text = "DTSTART:19691231T235957Z\n\
                RRULE:FREQ=SECONDLY;INTERVAL=3;COUNT=4\n\
                RRULE:FREQ=MINUTELY;INTERVAL=2;UNTIL=19700101T000357Z\n\
                RRULE:FREQ=HOURLY;INTERVAL=3;COUNT=4\n\
                RRULE:FREQ=DAILY;COUNT=5\n\
                RRULE:FREQ=WEEKLY;INTERVAL=2;WKST=SA;COUNT=3\n\
                RDATE:19691231T235955Z,19700101T000003Z\n\
                EXDATE:19691231T235957Z,19700101T000000Z,19700101T000003Z";
    let set = AllocRecurrenceSet::parse(text, None, SetLimits { rules: 5, dates: 3 }).expect("set");
    let expected = set
        .cursor(&Utc)
        .expect("cursor")
        .collect::<Result<Vec<_>, _>>()
        .expect("stream");
    assert_eq!(
        set.between(.., usize::MAX, &Utc)
            .expect("window")
            .collect::<Result<Vec<_>, _>>()
            .expect("stream"),
        expected
    );
    for after in [
        i64::MIN,
        -5,
        -4,
        -3,
        0,
        2,
        5,
        6,
        116,
        117,
        236,
        237,
        86_400,
        1_209_600,
        i64::MAX,
    ] {
        let later: Vec<_> = expected
            .iter()
            .copied()
            .filter(|v| v.instant.0 > after)
            .collect();
        let actual = set
            .between(
                (Bound::Excluded(Timestamp(after)), Bound::Unbounded),
                usize::MAX,
                &Utc,
            )
            .expect("range")
            .collect::<Result<Vec<_>, _>>()
            .expect("values");
        assert_eq!(actual, later, "{after}");
        assert_eq!(
            set.next_after(Timestamp(after), &Utc).expect("query"),
            later.first().copied()
        );
    }
    let mut large = RuleBuilder::new(Frequency::Weekly);
    large.interval(u32::MAX).expect("interval");
    let mut set =
        AllocRecurrenceSet::new(set.start(), SetLimits { rules: 2, dates: 0 }).expect("set");
    set.add_rule(large.build().expect("weekly")).expect("add");
    assert_eq!(set.next_after(Timestamp(-3), &Utc), Ok(None));
    set.add_rule(Rule::parse("FREQ=DAILY;UNTIL=20240101T000000").expect("local until"))
        .expect("add");
    assert_eq!(
        set.next_after(Timestamp(i64::MAX), &Utc),
        Err(Error::DomainMismatch)
    );
    assert_eq!(
        set.between(.., 1, &Utc).expect_err("invalid domain"),
        Error::DomainMismatch
    );
}

#[cfg(feature = "alloc")]
#[test]
fn dynamic_rule_queue_matches_fixed_streams_for_ties_exhaustion_and_budgets() {
    let text = "DTSTART:20240101T000000Z\n\
                RRULE:FREQ=SECONDLY;INTERVAL=3;COUNT=18\n\
                RRULE:FREQ=SECONDLY;INTERVAL=2;COUNT=30\n\
                RRULE:FREQ=SECONDLY;INTERVAL=2;COUNT=2\n\
                RRULE:FREQ=MINUTELY;BYSECOND=3,5;COUNT=4\n\
                RRULE:FREQ=DAILY;UNTIL=20231231T235959Z\n\
                RDATE:20231231T235959Z,20240101T000005Z,20240101T000100Z\n\
                EXDATE:20240101T000000Z,20240101T000006Z,20240101T000008Z";
    let fixed = RecurrenceSet::<5, 3>::parse(text, None).expect("fixed");
    let dynamic =
        AllocRecurrenceSet::parse(text, None, SetLimits { rules: 5, dates: 3 }).expect("dynamic");
    let expected = fixed
        .cursor(&Utc)
        .expect("cursor")
        .collect::<Result<Vec<_>, _>>()
        .expect("stream");
    let actual = dynamic
        .cursor(&Utc)
        .expect("cursor")
        .collect::<Result<Vec<_>, _>>()
        .expect("stream");
    assert_eq!(actual, expected);
    for second in -3..=70 {
        let after = Timestamp(fixed.start().local.unix_seconds() + second);
        assert_eq!(
            dynamic.next_after(after, &Utc).expect("query"),
            expected.iter().find(|o| o.instant > after).copied()
        );
    }
    for limit in [0, 12, 35, 80, 250, 400, 1000] {
        let a = WorkBudget::new(limit);
        let b = WorkBudget::new(limit);
        let mut left = fixed.cursor(&Utc).expect("cursor").with_work_budget(&a);
        let mut right = dynamic.cursor(&Utc).expect("cursor").with_work_budget(&b);
        loop {
            let value = left.next();
            assert_eq!(right.next(), value);
            assert_eq!(a.used(), b.used());
            if value.is_none() {
                break;
            }
        }
    }
}

#[cfg(feature = "alloc")]
#[test]
fn mixed_date_blocks_round_trip_without_reordering_equal_clock_readings() {
    let start = Start::new(civil(2024, 1, 1, 0), TimeDomain::Utc);
    let limits = SetLimits {
        rules: 0,
        dates: 512,
    };
    let mut set = AllocRecurrenceSet::new(start, limits).expect("set");
    let date = |i, domain| Start::new(start.local.checked_add_seconds(i).expect("date"), domain);
    for i in 0..126 {
        set.add_rdate_value(date(i * 2, TimeDomain::Utc))
            .expect("UTC");
        if i == 63 {
            for domain in [TimeDomain::Zoned, TimeDomain::Floating] {
                set.add_rdate_value(date(i * 2, domain)).expect("tie");
            }
        }
    }
    for i in [201, -1, 126, 201] {
        set.add_rdate_value(date(i, TimeDomain::Utc))
            .expect("insert");
    }
    for i in 251..=512 {
        set.add_rdate_value(date(i, TimeDomain::Utc))
            .expect("append");
    }
    let text = set.format(Some("Zone")).expect("format").to_string();
    assert!(text.contains(
        "RDATE:20240101T000206Z\nRDATE;TZID=Zone:20240101T000206\nRDATE:20240101T000206\n"
    ));
    assert_eq!(text.matches("RDATE:20240101T000321Z\n").count(), 1);
    assert_eq!(
        AllocRecurrenceSet::parse(&text, Some("Zone"), limits).expect("parse"),
        set
    );
}

#[cfg(feature = "alloc")]
#[test]
fn out_of_order_dates_reserve_only_when_the_block_is_full_and_retry_cleanly() {
    use tracking_allocator::FAIL_AFTER;
    let date = |hour| Start::new(civil(2024, 1, 1, hour), TimeDomain::Utc);
    let mut set = AllocRecurrenceSet::new(date(0), SetLimits { rules: 0, dates: 5 }).expect("set");
    for hour in [1, 3, 5] {
        set.add_rdate_value(date(hour)).expect("insert");
    }
    let fourth = date(4);
    FAIL_AFTER.set(Some(0));
    let result = set.add_rdate_value(fourth).map(|_| ());
    assert_eq!(FAIL_AFTER.replace(None), Some(0), "one slot remains");
    assert_eq!(result, Ok(()));
    let before = set.clone();
    let fifth = date(2);
    FAIL_AFTER.set(Some(0));
    let result = set.add_rdate_value(fifth).map(|_| ());
    assert_eq!(FAIL_AFTER.replace(None), None);
    assert_eq!(result, Err(Error::Capacity));
    assert_eq!(set, before);
    set.add_rdate_value(fifth).expect("retry");
    assert_eq!(set.cursor(&Utc).expect("cursor").count(), 6);
}

#[cfg(feature = "alloc")]
#[test]
fn dynamic_set_reservation_failures_return_capacity_without_partial_mutations() {
    use chronoweave::rrule::{AllocRecurrenceSet, SetLimits};
    use tracking_allocator::FAIL_AFTER;
    fn fails_after(n: usize, operation: impl FnOnce() -> Result<(), Error>) {
        FAIL_AFTER.with(|v| v.set(Some(n)));
        let result = operation();
        let remaining = FAIL_AFTER.with(|v| v.replace(None));
        assert_eq!(remaining, None, "the intended reservation must fail");
        assert_eq!(result, Err(Error::Capacity));
    }
    let start = Start::new(civil(2024, 1, 1, 0), TimeDomain::Utc);
    let rule = Rule::parse("FREQ=DAILY;COUNT=2").expect("rule");
    let mut set = AllocRecurrenceSet::new(start, SetLimits { rules: 1, dates: 1 }).expect("set");
    let mut empty = AllocRecurrenceSet::new(start, SetLimits { rules: 0, dates: 0 }).expect("set");
    assert_eq!(
        empty.add_rdate_value(start).expect_err("no dates"),
        Error::Capacity
    );
    fails_after(0, || set.add_rule(rule).map(|_| ()));
    set.add_rule(rule).expect("retry rule");
    fails_after(0, || set.add_rdate_value(start).map(|_| ()));
    fails_after(1, || set.add_rdate_value(start).map(|_| ()));
    set.add_rdate_value(start).expect("retry date");
    FAIL_AFTER.with(|v| v.set(Some(0)));
    let duplicate = set.add_rdate_value(start).map(|_| ());
    let remaining = FAIL_AFTER.with(|v| v.replace(None));
    assert_eq!(remaining, Some(0), "duplicate at capacity must not reserve");
    assert_eq!(duplicate, Ok(()));
    fails_after(0, || set.add_exdate_value(start).map(|_| ()));
    set.add_exdate_value(start).expect("retry exclusion");
    for n in 0..2 {
        fails_after(n, || set.cursor(&Utc as &dyn TimeZoneResolver).map(|_| ()));
    }
    let allocations = &tracking_allocator::ALLOCATIONS;
    allocations.set(Some(0));
    let window = set.between(.., 1, &Utc);
    let count = allocations.replace(None);
    window.expect("UTC stride window");
    assert_eq!(count, Some(1), "only the pending queue needs storage");
    assert_eq!(
        set.cursor(&Utc as &dyn TimeZoneResolver)
            .expect("retry cursor")
            .fold(0, |n, o| {
                o.expect("value");
                n + 1
            }),
        1
    );
    let mut full = AllocRecurrenceSet::new(
        start,
        SetLimits {
            rules: 0,
            dates: 129,
        },
    )
    .expect("set");
    for i in 0..128 {
        let value = Start::new(
            start.local.checked_add_seconds(i * 2).expect("date"),
            TimeDomain::Utc,
        );
        if i == 4 {
            let before = full.clone();
            fails_after(0, || full.add_rdate_value(value).map(|_| ()));
            assert_eq!(full, before);
        }
        full.add_rdate_value(value).expect("fill");
    }
    let between = Start::new(
        start.local.checked_add_seconds(33).expect("date"),
        TimeDomain::Utc,
    );
    for n in 0..2 {
        let mut retry = full.clone();
        fails_after(n, || retry.add_rdate_value(between).map(|_| ()));
        assert_eq!(retry, full);
        retry.add_rdate_value(between).expect("retry split");
        assert_eq!(retry.cursor(&Utc).expect("cursor").count(), 129);
    }
}

#[test]
fn fixed_sets_validate_date_starts_and_rule_domains_at_cursor_construction() {
    RecurrenceSet::<1, 2>::new(Start::new(civil(2024, 1, 1, 1), TimeDomain::Date))
        .expect_err("DATE clock");
    for (domain, until) in [
        (TimeDomain::Floating, "20250101T000000Z"),
        (TimeDomain::Zoned, "20250101T000000"),
        (TimeDomain::Utc, "20250101T000000"),
    ] {
        let start = Start::new(civil(2024, 1, 1, 0), domain);
        let rule = Rule::parse(format!("FREQ=DAILY;UNTIL={until}")).expect("rule");
        let mut fixed = RecurrenceSet::<1, 2>::new(start).expect("set");
        fixed.add_rule(rule).expect("defer validation");
        if domain == TimeDomain::Zoned {
            fixed.format(None).expect_err("missing label");
        }
        let error = fixed
            .cursor(&Utc as &dyn TimeZoneResolver)
            .expect_err("invalid UNTIL domain");
        #[cfg(feature = "alloc")]
        let mut dynamic =
            AllocRecurrenceSet::new(start, SetLimits { rules: 1, dates: 2 }).expect("dynamic");
        #[cfg(feature = "alloc")]
        dynamic.add_rule(rule).expect("defer validation");
        #[cfg(feature = "alloc")]
        assert_eq!(
            dynamic
                .cursor(&Utc as &dyn TimeZoneResolver)
                .expect_err("domain"),
            error
        );
        assert_eq!(
            fixed
                .between(.., 10, &Utc as &dyn TimeZoneResolver)
                .expect_err("window domain"),
            error
        );
    }
}

#[test]
fn observed_rule_views_rebuild_count_and_each_until_domain() {
    for termination in [
        "COUNT=6",
        "UNTIL=20250101",
        "UNTIL=20250101T000000",
        "UNTIL=20250101T000000Z",
    ] {
        let rule = Rule::parse(format!(
            "FREQ=MONTHLY;INTERVAL=1;{termination};BYMONTH=1,3;BYHOUR=9,17;\
             BYSETPOS=-1;BYDAY=MO,FR;WKST=SU"
        ))
        .expect("rule");
        let builder = RuleBuilder::from_rule(rule);
        assert_eq!(
            rebuild_observed_monthly_rule(&builder),
            rule,
            "{termination}"
        );
    }
}

#[test]
fn counted_windows_preserve_history_for_seekable_and_filtered_rules() {
    let start = Start::new(civil(2024, 1, 1, 0), TimeDomain::Utc);
    for (frequency, stride) in [
        ("SECONDLY", 1),
        ("MINUTELY", 60),
        ("HOURLY", 3600),
        ("DAILY", 86_400),
        ("WEEKLY", 604_800),
    ] {
        let rule = Rule::parse(format!("FREQ={frequency};COUNT=3")).expect("rule");
        let lower = Timestamp(start.local.unix_seconds() + stride);
        let upper = Timestamp(lower.0 + stride);
        let actual = rule
            .between(
                start,
                (Bound::Included(lower), Bound::Included(upper)),
                8,
                &Utc as &dyn TimeZoneResolver,
            )
            .expect("window")
            .map(|value| value.expect("occurrence").instant)
            .collect::<Vec<_>>();
        assert_eq!(actual, [lower, upper], "{frequency}");
    }
    let rule = Rule::parse("FREQ=DAILY;COUNT=3;BYDAY=MO").expect("filtered count");
    let lower = utc(2024, 1, 8, 0);
    let upper = utc(2024, 1, 15, 0);
    let actual = rule
        .between(
            start,
            (Bound::Included(lower), Bound::Included(upper)),
            8,
            &Utc as &dyn TimeZoneResolver,
        )
        .expect("filtered window")
        .map(|value| value.expect("occurrence").instant)
        .collect::<Vec<_>>();
    assert_eq!(actual, [lower, upper]);
}
