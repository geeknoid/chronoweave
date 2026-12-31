//! Generated parser and field-skipping checks through the public modules.
#![cfg(all(feature = "cron", feature = "rrule"))]
use chronoweave::{
    core::{CivilDateTime, Policies, Timestamp, Utc},
    cron::{Dialect, Schedule},
    rrule::{RecurrenceSet, Rule},
};
use proptest::prelude::*;

fn exercise_parsers(input: &str) {
    for dialect in [
        Dialect::Vixie,
        Dialect::Quartz,
        Dialect::AwsEventBridge,
        Dialect::Cronos,
    ] {
        let _ = Schedule::parse(input, dialect);
        let _ = Schedule::parse_seeded(input, dialect, b"parser-property");
    }
    if let Ok(rule) = Rule::parse(input) {
        assert_eq!(Rule::parse(rule.to_string()).expect("canonical rule"), rule);
    }
    let _ = RecurrenceSet::<4, 32>::parse(input, Some("Custom:東京"));
    let _ = RecurrenceSet::<4, 32>::parse_folded::<4096>(input, Some("Custom:東京"));
    let _ = RecurrenceSet::<4, 32>::parse_bytes(input.as_bytes(), Some("Custom:東京"));
    #[cfg(feature = "alloc")]
    {
        use chronoweave::rrule::{AllocRecurrenceSet, SetLimits};
        let _ = AllocRecurrenceSet::parse(
            input,
            Some("Custom:東京"),
            SetLimits {
                rules: 4,
                dates: 32,
            },
        );
    }
    #[cfg(feature = "periods")]
    {
        use chronoweave::rrule::{Duration, Period, PeriodSet, TimeDomain};
        let _ = Duration::parse(input);
        let _ = Period::parse(input, TimeDomain::Utc);
        let _ = PeriodSet::<4, 32>::parse(input, Some("Custom:東京"));
    }
    #[cfg(feature = "serde")]
    {
        use chronoweave::{cron::CronSpecification, rrule::RecurrenceSpecification};
        let _ = serde_json::from_str::<CronSpecification>(input);
        let _ = serde_json::from_str::<RecurrenceSpecification>(input);
        let json = serde_json::to_string(input).expect("string");
        let _ = serde_json::from_str::<Rule>(&json);
    }
}

proptest! {
    #[test]
    fn arbitrary_unicode_parsers_do_not_panic(
        characters in prop::collection::vec(prop_oneof![Just('\r'), Just('\n'), Just('\t'), Just(' '), any::<char>()], 0..200)
    ) {
        exercise_parsers(&characters.into_iter().collect::<String>());
    }

    #[test]
    fn near_valid_properties_and_nested_folds_reach_every_parser(
        levels in 1_usize..1001,
        separator in prop_oneof![Just("\n"), Just("\r\n"), Just("\r\n "), Just("\r\n\t")],
        interval in 0_u32..8,
        hour in 0_u8..25,
    ) {
        exercise_parsers(&format!("DTSTART;TZID=\"Custom:東京\":20240101T100000{separator}RRULE:FREQ=DAILY;INTERVAL={interval};BYHOUR={hour};COUNT=3"));
        exercise_parsers(&format!("DTSTART:20240101T000000Z{}{}", "\r".repeat(levels), "\n ".repeat(levels)));
    }

    #[test]
    fn secondly_cron_skipping_agrees_with_brute_force(
        seconds in 0_i64..4_000_000_000,
        step in 1_u8..60,
    ) {
        let expression = format!("*/{step} * * * * *");
        let schedule = Schedule::parse(&expression, Dialect::Vixie).expect("generated valid cron");
        let expected = (seconds + 1..=seconds + 60)
            .find(|&s| CivilDateTime::from_unix_seconds(s).expect("date").second().is_multiple_of(step))
            .map(Timestamp);
        let actual = schedule.next_after(Timestamp(seconds), &Utc, Policies::default())
            .expect("UTC resolution");
        prop_assert_eq!(actual, expected);
    }
}
