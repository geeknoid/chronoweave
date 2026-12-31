//! Independently expected RFC grammar and expansion-table cases.
#![cfg(feature = "rrule")]
#![expect(
    clippy::unwrap_used,
    reason = "Fixed reference dates and successful fixture parsing must be valid"
)]

use chronoweave::{
    core::{CivilDateTime, Utc},
    rrule::{ErrorKind, RecurrenceSet, Rule, Start, TimeDomain},
};

fn civil(text: &str) -> CivilDateTime {
    CivilDateTime::new(
        text[..4].parse().unwrap(),
        text[4..6].parse().unwrap(),
        text[6..8].parse().unwrap(),
        text[9..11].parse().unwrap(),
        text[11..13].parse().unwrap(),
        text[13..].parse().unwrap(),
    )
    .unwrap()
}

const EXPANSION_CASES: &[(&str, &str, &str, &str)] = &[
    (
        "SECONDLY",
        "BYMONTH=2",
        "20240201T000000",
        "20240201T000001",
    ),
    (
        "MINUTELY",
        "BYMONTH=2",
        "20240201T000000",
        "20240201T000100",
    ),
    ("HOURLY", "BYMONTH=2", "20240201T000000", "20240201T010000"),
    ("DAILY", "BYMONTH=2", "20240201T000000", "20240202T000000"),
    ("WEEKLY", "BYMONTH=2", "20240205T000000", "20240212T000000"),
    ("MONTHLY", "BYMONTH=2", "20240201T000000", "20250201T000000"),
    ("YEARLY", "BYMONTH=2", "20240201T000000", "20250201T000000"),
    ("YEARLY", "BYWEEKNO=1", "20240101T000000", "20240102T000000"),
    (
        "SECONDLY",
        "BYYEARDAY=2",
        "20240102T000000",
        "20240102T000001",
    ),
    (
        "MINUTELY",
        "BYYEARDAY=2",
        "20240102T000000",
        "20240102T000100",
    ),
    (
        "HOURLY",
        "BYYEARDAY=2",
        "20240102T000000",
        "20240102T010000",
    ),
    (
        "YEARLY",
        "BYYEARDAY=2",
        "20240102T000000",
        "20250102T000000",
    ),
    (
        "SECONDLY",
        "BYMONTHDAY=2",
        "20240102T000000",
        "20240102T000001",
    ),
    (
        "MINUTELY",
        "BYMONTHDAY=2",
        "20240102T000000",
        "20240102T000100",
    ),
    (
        "HOURLY",
        "BYMONTHDAY=2",
        "20240102T000000",
        "20240102T010000",
    ),
    (
        "DAILY",
        "BYMONTHDAY=2",
        "20240102T000000",
        "20240202T000000",
    ),
    (
        "MONTHLY",
        "BYMONTHDAY=2",
        "20240102T000000",
        "20240202T000000",
    ),
    (
        "YEARLY",
        "BYMONTHDAY=2",
        "20240102T000000",
        "20240202T000000",
    ),
    ("SECONDLY", "BYDAY=TU", "20240102T000000", "20240102T000001"),
    ("MINUTELY", "BYDAY=TU", "20240102T000000", "20240102T000100"),
    ("HOURLY", "BYDAY=TU", "20240102T000000", "20240102T010000"),
    ("DAILY", "BYDAY=TU", "20240102T000000", "20240109T000000"),
    ("WEEKLY", "BYDAY=TU", "20240102T000000", "20240109T000000"),
    ("MONTHLY", "BYDAY=TU", "20240102T000000", "20240109T000000"),
    ("YEARLY", "BYDAY=TU", "20240102T000000", "20240109T000000"),
    ("SECONDLY", "BYHOUR=1", "20240101T010000", "20240101T010001"),
    ("MINUTELY", "BYHOUR=1", "20240101T010000", "20240101T010100"),
    ("HOURLY", "BYHOUR=1", "20240101T010000", "20240102T010000"),
    ("DAILY", "BYHOUR=1", "20240101T010000", "20240102T010000"),
    ("WEEKLY", "BYHOUR=1", "20240101T010000", "20240108T010000"),
    ("MONTHLY", "BYHOUR=1", "20240101T010000", "20240201T010000"),
    ("YEARLY", "BYHOUR=1", "20240101T010000", "20250101T010000"),
    (
        "SECONDLY",
        "BYMINUTE=2",
        "20240101T000200",
        "20240101T000201",
    ),
    (
        "MINUTELY",
        "BYMINUTE=2",
        "20240101T000200",
        "20240101T010200",
    ),
    ("HOURLY", "BYMINUTE=2", "20240101T000200", "20240101T010200"),
    ("DAILY", "BYMINUTE=2", "20240101T000200", "20240102T000200"),
    ("WEEKLY", "BYMINUTE=2", "20240101T000200", "20240108T000200"),
    (
        "MONTHLY",
        "BYMINUTE=2",
        "20240101T000200",
        "20240201T000200",
    ),
    ("YEARLY", "BYMINUTE=2", "20240101T000200", "20250101T000200"),
    (
        "SECONDLY",
        "BYSECOND=2",
        "20240101T000002",
        "20240101T000102",
    ),
    (
        "MINUTELY",
        "BYSECOND=2",
        "20240101T000002",
        "20240101T000102",
    ),
    ("HOURLY", "BYSECOND=2", "20240101T000002", "20240101T010002"),
    ("DAILY", "BYSECOND=2", "20240101T000002", "20240102T000002"),
    ("WEEKLY", "BYSECOND=2", "20240101T000002", "20240108T000002"),
    (
        "MONTHLY",
        "BYSECOND=2",
        "20240101T000002",
        "20240201T000002",
    ),
    ("YEARLY", "BYSECOND=2", "20240101T000002", "20250101T000002"),
    (
        "SECONDLY",
        "BYSECOND=0,1;BYSETPOS=-1",
        "20240101T000000",
        "20240101T000001",
    ),
    (
        "MINUTELY",
        "BYSECOND=0,1;BYSETPOS=-1",
        "20240101T000001",
        "20240101T000101",
    ),
    (
        "HOURLY",
        "BYSECOND=0,1;BYSETPOS=-1",
        "20240101T000001",
        "20240101T010001",
    ),
    (
        "DAILY",
        "BYSECOND=0,1;BYSETPOS=-1",
        "20240101T000001",
        "20240102T000001",
    ),
    (
        "WEEKLY",
        "BYSECOND=0,1;BYSETPOS=-1",
        "20240101T000001",
        "20240108T000001",
    ),
    (
        "MONTHLY",
        "BYSECOND=0,1;BYSETPOS=-1",
        "20240101T000001",
        "20240201T000001",
    ),
    (
        "YEARLY",
        "BYSECOND=0,1;BYSETPOS=-1",
        "20240101T000001",
        "20250101T000001",
    ),
    (
        "MONTHLY",
        "BYMONTHDAY=2;BYDAY=TU",
        "20240102T000000",
        "20240402T000000",
    ),
    (
        "YEARLY",
        "BYMONTHDAY=2;BYDAY=TU",
        "20240102T000000",
        "20240402T000000",
    ),
    (
        "YEARLY",
        "BYWEEKNO=1;BYDAY=TU",
        "20240102T000000",
        "20241231T000000",
    ),
    (
        "YEARLY",
        "BYMONTH=2;BYDAY=1TU",
        "20240206T000000",
        "20250204T000000",
    ),
    (
        "YEARLY",
        "BYYEARDAY=1,60;BYDAY=MO,TH",
        "20240101T000000",
        "20240229T000000",
    ),
    ("YEARLY", "BYDAY=1TU", "20240102T000000", "20250107T000000"),
];

#[test]
fn every_applicable_expansion_table_cell_has_independent_dates() {
    let start = Start::new(civil("20240101T000000"), TimeDomain::Utc);
    for &(frequency, selector, first, second) in EXPANSION_CASES {
        let text = format!("FREQ={frequency};{selector};COUNT=2");
        let rule = Rule::parse(&text).unwrap();
        let actual: Vec<_> = rule
            .cursor(start, &Utc)
            .unwrap()
            .map(|item| item.unwrap().local)
            .collect();
        assert_eq!(actual, [civil(first), civil(second)], "{text}");
    }
    for frequency in [
        "SECONDLY", "MINUTELY", "HOURLY", "DAILY", "WEEKLY", "MONTHLY",
    ] {
        assert_eq!(
            Rule::parse(format!("FREQ={frequency};BYWEEKNO=1"))
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidCombination
        );
    }
    for frequency in ["DAILY", "WEEKLY", "MONTHLY"] {
        assert_eq!(
            Rule::parse(format!("FREQ={frequency};BYYEARDAY=1"))
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidCombination
        );
    }
    assert_eq!(
        Rule::parse("FREQ=WEEKLY;BYMONTHDAY=1").unwrap_err().kind(),
        ErrorKind::InvalidCombination
    );
}

#[test]
fn legacy_date_clock_filters_are_ignored_and_datetime_literals_are_case_insensitive() {
    let start = Start::new(civil("20240101T000000"), TimeDomain::Date);
    for selector in [
        "BYHOUR=9",
        "BYMINUTE=30",
        "BYSECOND=60",
        "BYHOUR=9;BYMINUTE=30;BYSECOND=59",
    ] {
        let rule = Rule::parse(format!("FREQ=DAILY;COUNT=2;{selector}")).unwrap();
        let actual: Vec<_> = rule
            .cursor(start, &Utc)
            .unwrap()
            .map(|v| v.unwrap().local)
            .collect();
        assert_eq!(actual, [civil("20240101T000000"), civil("20240102T000000")]);
    }
    let input = "dtstart:20240101t000000z\nrrule:count=2;freq=daily;until=20240102t000000z";
    assert_eq!(
        RecurrenceSet::<1, 2>::parse(input, None)
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidCombination
    );
    let input = "dtstart:20240101t000000z\nrrule:until=20240102t000000z;freq=daily";
    let set = RecurrenceSet::<1, 2>::parse(input, None).unwrap();
    let actual: Vec<_> = set
        .cursor(&Utc)
        .unwrap()
        .map(|v| v.unwrap().local)
        .collect();
    assert_eq!(actual, [civil("20240101T000000"), civil("20240102T000000")]);
}

#[test]
fn unrecognized_parameters_are_ignored_only_after_validating_their_grammar() {
    let input = "DTSTART;X-LABEL=\"旅程: a,b;c\";OTHER=a,\"b,c\":20240101T000000Z\n\
        RRULE;X-NOTE=\"a;b:c\":FREQ=DAILY;COUNT=2\n\
        RDATE;OTHER=one,two:20240103T000000Z\nEXDATE;X-CANCEL=yes:20240102T000000Z";
    let set = RecurrenceSet::<1, 2>::parse(input, None).unwrap();
    let actual: Vec<_> = set
        .cursor(&Utc)
        .unwrap()
        .map(|v| v.unwrap().local)
        .collect();
    assert_eq!(actual, [civil("20240101T000000"), civil("20240103T000000")]);
    for parameter in [
        "=x",
        "BAD_KEY=x",
        "X=a\"b\"",
        "X=\"a\"b",
        "X=a\u{1b}",
        "X=\"unclosed",
    ] {
        let text = format!("DTSTART;{parameter}:20240101T000000Z");
        assert_eq!(
            RecurrenceSet::<0, 0>::parse(&text, None)
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidRule,
            "{parameter}"
        );
    }
}

#[test]
fn every_dtstart_domain_checks_each_until_domain_and_preserves_query_phase() {
    use chronoweave::core::{FixedOffset, Timestamp};
    let zone = FixedOffset::new(3600).unwrap();
    for domain in [
        TimeDomain::Date,
        TimeDomain::Floating,
        TimeDomain::Utc,
        TimeDomain::Zoned,
    ] {
        let start = Start::new(civil("20240101T000000"), domain);
        for (until, permitted) in [
            ("20240102", domain == TimeDomain::Date),
            ("20240102T000000", domain == TimeDomain::Floating),
            (
                "20240102T000000Z",
                matches!(domain, TimeDomain::Utc | TimeDomain::Zoned),
            ),
        ] {
            let rule = Rule::parse(format!("FREQ=DAILY;UNTIL={until}")).unwrap();
            if !permitted {
                assert_eq!(
                    rule.cursor(start, &zone).unwrap_err().kind(),
                    ErrorKind::DomainMismatch
                );
                continue;
            }
            let values: Vec<_> = rule
                .cursor(start, &zone)
                .unwrap()
                .map(|v| v.unwrap())
                .collect();
            assert_eq!(
                values.iter().map(|v| v.local).collect::<Vec<_>>(),
                [civil("20240101T000000"), civil("20240102T000000")]
            );
            let first = values[0].instant;
            let last = values[1].instant;
            let between: Vec<_> = rule
                .between(start, first..=last, 8, &zone)
                .unwrap()
                .map(|v| v.unwrap())
                .collect();
            assert_eq!(between, values);
            assert_eq!(
                rule.next_after(start, first, &zone).unwrap(),
                Some(values[1])
            );
            assert_eq!(rule.next_after(start, last, &zone).unwrap(), None);
            let count = Rule::parse("FREQ=DAILY;COUNT=2").unwrap();
            assert_eq!(
                count
                    .next_after(start, Timestamp(first.0 - 1), &zone)
                    .unwrap(),
                Some(values[0])
            );
            assert_eq!(
                count.next_after(start, first, &zone).unwrap(),
                Some(values[1])
            );
            assert_eq!(count.next_after(start, last, &zone).unwrap(), None);
        }
    }
}

#[test]
fn storage_forms_and_content_line_roundtrips_preserve_an_independent_excluded_union() {
    let input = "DTSTART:20240101T000000Z\nRRULE:FREQ=DAILY;COUNT=3\n\
            RDATE:20240102T000000Z,20240104T000000Z\nEXDATE:20240101T000000Z,20240102T000000Z";
    let expected = [civil("20240103T000000"), civil("20240104T000000")];
    let fixed = RecurrenceSet::<1, 4>::parse(input, None).unwrap();
    assert_eq!(
        fixed
            .cursor(&Utc)
            .unwrap()
            .map(|v| v.unwrap().local)
            .collect::<Vec<_>>(),
        expected
    );
    for text in [
        fixed.format(None).unwrap().to_string(),
        fixed.format_rfc(None).unwrap().to_string(),
    ] {
        let back = RecurrenceSet::<1, 4>::parse(&text, None).unwrap();
        assert_eq!(
            back.cursor(&Utc)
                .unwrap()
                .map(|v| v.unwrap().local)
                .collect::<Vec<_>>(),
            expected
        );
        assert_eq!(back.start().local, civil("20240101T000000"));
    }
    #[cfg(feature = "alloc")]
    {
        use chronoweave::rrule::{AllocRecurrenceSet, SetLimits};
        let limits = SetLimits { rules: 1, dates: 4 };
        let dynamic = AllocRecurrenceSet::parse(input, None, limits).unwrap();
        for text in [
            dynamic.format(None).unwrap().to_string(),
            dynamic.format_rfc(None).unwrap().to_string(),
        ] {
            let back = AllocRecurrenceSet::parse(&text, None, limits).unwrap();
            assert_eq!(
                back.cursor(&Utc)
                    .unwrap()
                    .map(|v| v.unwrap().local)
                    .collect::<Vec<_>>(),
                expected
            );
            assert_eq!(back.start().local, civil("20240101T000000"));
        }
    }
    #[cfg(feature = "periods")]
    {
        use chronoweave::{
            core::Timestamp,
            rrule::{Duration, Period, PeriodSet},
        };
        let input = format!("{input}\nRDATE;VALUE=PERIOD:20240104T000000Z/PT1H");
        let periods = PeriodSet::<1, 4>::parse(&input, None).unwrap();
        let endpoint = Timestamp(civil("20240104T010000").unix_seconds());
        for text in [
            periods.format(None).unwrap().to_string(),
            periods.format_rfc(None).unwrap().to_string(),
        ] {
            let back = PeriodSet::<1, 4>::parse(&text, None).unwrap();
            let values: Vec<_> = back.cursor(&Utc).unwrap().map(|v| v.unwrap()).collect();
            assert_eq!(
                values
                    .iter()
                    .map(|v| v.occurrence.local)
                    .collect::<Vec<_>>(),
                expected
            );
            assert_eq!(
                values.iter().map(|v| v.end).collect::<Vec<_>>(),
                [None, Some(endpoint)]
            );
        }
        assert_eq!(
            Duration::parse("p1dt1h").unwrap(),
            Duration::parse("P1DT1H").unwrap()
        );
        assert_eq!(
            Period::parse("20240104t000000z/pt1h", TimeDomain::Utc).unwrap(),
            Period::parse("20240104T000000Z/PT1H", TimeDomain::Utc).unwrap()
        );
    }
}
