//! RFC 5545 distinguishes explicit local values from generated gap occurrences.
#![cfg(all(feature = "rrule", feature = "jiff"))]
use chronoweave::jiff::JiffResolver;
use chronoweave::{
    core::{CivilDateTime, Timestamp},
    rrule::RecurrenceSet,
};

fn utc(day: u8, hour: u8, minute: u8) -> Timestamp {
    Timestamp(
        CivilDateTime::new(2024, 3, day, hour, minute, 0)
            .expect("date")
            .unix_seconds(),
    )
}

#[test]
fn explicit_gap_dtstart_uses_prior_offset_and_consumes_count() {
    let text = "DTSTART;TZID=America/New_York:20240310T023000\nRRULE:FREQ=DAILY;COUNT=3";
    let set: RecurrenceSet<4, 32> =
        RecurrenceSet::parse(text, Some("America/New_York")).expect("recurrence set");
    let zone = JiffResolver::new("America/New_York").expect("timezone");
    let actual: Vec<_> = set
        .cursor(&zone)
        .expect("cursor")
        .map(|t| t.expect("occurrence").instant)
        .collect();
    assert_eq!(actual, [utc(10, 7, 30), utc(11, 6, 30), utc(12, 6, 30)]);
}

#[test]
fn explicit_gap_rdate_is_included_but_generated_gap_does_not_count() {
    let text = "DTSTART;TZID=America/New_York:20240309T023000\n\
        RRULE:FREQ=DAILY;COUNT=3\n\
        RDATE;TZID=America/New_York:20240310T023000";
    let set: RecurrenceSet<4, 32> =
        RecurrenceSet::parse(text, Some("America/New_York")).expect("recurrence set");
    let zone = JiffResolver::new("America/New_York").expect("timezone");
    let actual: Vec<_> = set
        .cursor(&zone)
        .expect("cursor")
        .map(|t| t.expect("occurrence").instant)
        .collect();
    assert_eq!(
        actual,
        [
            utc(9, 7, 30),
            utc(10, 7, 30),
            utc(11, 6, 30),
            utc(12, 6, 30)
        ]
    );

    let text = format!("{text}\nEXDATE;TZID=America/New_York:20240310T023000");
    let set: RecurrenceSet<4, 32> =
        RecurrenceSet::parse(&text, Some("America/New_York")).expect("recurrence set");
    let actual: Vec<_> = set
        .cursor(&zone)
        .expect("cursor")
        .map(|t| t.expect("occurrence").instant)
        .collect();
    assert_eq!(actual, [utc(9, 7, 30), utc(11, 6, 30), utc(12, 6, 30)]);
}
