//! Compare set union, deduplication, and exclusion with an independent engine.
#![cfg(feature = "rrule")]
use chronoweave::{
    core::{CivilDateTime, Utc},
    rrule::{RecurrenceSet, Rule, Start, TimeDomain},
};
use rrule::RRuleSet;
use std::str::FromStr as _;

#[test]
fn coarse_interval_clock_expansion_matches_the_independent_reference() {
    let start = Start::new(
        CivilDateTime::new(2024, 1, 1, 10, 0, 0).expect("date"),
        TimeDomain::Utc,
    );
    for frequency in ["DAILY", "WEEKLY", "MONTHLY", "YEARLY"] {
        for interval in 2..=5 {
            let text = format!(
                "FREQ={frequency};INTERVAL={interval};BYHOUR=9;BYMINUTE=15,45;BYSECOND=10,20;COUNT=24"
            );
            let rule = Rule::parse(&text).expect("rule");
            let reference = RRuleSet::from_str(&format!("DTSTART:20240101T100000Z\nRRULE:{text}"))
                .expect("reference");
            let expected = (&reference)
                .into_iter()
                .take(24)
                .map(|value| value.timestamp())
                .collect::<Vec<_>>();
            let actual = rule
                .cursor(start, &Utc)
                .expect("cursor")
                .map(|value| value.expect("occurrence").instant.0)
                .collect::<Vec<_>>();
            assert_eq!(actual.len(), 24, "{text}");
            assert_eq!(actual, expected, "{text}");
        }
    }
}

#[test]
fn lazy_recurrence_set_matches_reference_including_excluded_dtstart() {
    let text = "DTSTART:20240101T090000Z\n\
        RRULE:FREQ=DAILY;COUNT=5\n\
        RRULE:FREQ=WEEKLY;BYDAY=MO,WE;COUNT=4\n\
        RDATE:20231231T090000Z,20240103T090000Z,20240110T090000Z\n\
        EXDATE:20240101T090000Z,20240103T090000Z";
    let set: RecurrenceSet<4, 32> = RecurrenceSet::parse(text, None).expect("recurrence set");
    let reference = RRuleSet::from_str(text).expect("reference");
    let mut expected: Vec<_> = (&reference).into_iter().map(|t| t.timestamp()).collect();
    // The reference emits a duplicate RDATE here. RFC sets contain unique instants.
    expected.dedup();
    let actual: Vec<_> = set
        .cursor(&Utc)
        .expect("cursor")
        .map(|t| t.expect("UTC").instant.0)
        .collect();
    assert_eq!(actual, expected);
    assert_eq!(actual.len(), 6);
    assert!(actual.windows(2).all(|pair| pair[0] < pair[1]));
}

#[test]
fn week_number_expansion_matches_calendar_year_interval_boundaries() {
    let expression = "FREQ=YEARLY;INTERVAL=2;BYWEEKNO=1;BYDAY=MO;COUNT=24";
    let start = Start::new(
        CivilDateTime::new(2024, 1, 1, 9, 0, 0).expect("date"),
        TimeDomain::Utc,
    );
    let rule = Rule::parse(expression).expect("rule");
    let reference = RRuleSet::from_str(&format!("DTSTART:20240101T090000Z\nRRULE:{expression}"))
        .expect("reference");
    let expected: Vec<_> = (&reference)
        .into_iter()
        .take(24)
        .map(|t| t.timestamp())
        .collect();
    let actual: Vec<_> = rule
        .cursor(start, &Utc)
        .expect("cursor")
        .map(|t| t.expect("UTC").instant.0)
        .collect();
    assert_eq!(actual, expected);
}
