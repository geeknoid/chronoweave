#![no_main]
#![forbid(unsafe_code)]

use chronoweave::{
    cron::{CronSpecification, Dialect, Schedule},
    rrule::{
        AllocRecurrenceSet, AllocRecurrenceSpecification, Duration, Period, PeriodSet,
        PeriodSpecification, RecurrenceSet, RecurrenceSpecification, Rule, SetLimits, TimeDomain,
    },
};
use libfuzzer_sys::fuzz_target;
use std::str;

fuzz_target!(|data: &[u8]| {
    if data.len() > 16_384 {
        return;
    }
    for label in [None, Some("America/New_York"), Some("地域/時区")] {
        let _ = RecurrenceSet::<4, 32>::parse_bytes(data, label);
        let _ = RecurrenceSet::<4, 32>::parse_folded_bytes::<4096>(data, label);
        let _ = AllocRecurrenceSet::parse_bytes(
            data,
            label,
            SetLimits {
                rules: 4,
                dates: 32,
            },
        );
        let _ = PeriodSet::<4, 32>::parse_bytes(data, label);
    }
    if let Ok(text) = str::from_utf8(data) {
        let text = text.trim();
        for dialect in [
            Dialect::Vixie,
            Dialect::Quartz,
            Dialect::AwsEventBridge,
            Dialect::Cronos,
        ] {
            let _ = Schedule::parse(text, dialect);
            if let Ok(schedule) = Schedule::parse_seeded(text, dialect, b"fuzz-seed") {
                assert_eq!(
                    Schedule::parse(&schedule.to_string(), dialect).expect("canonical cron"),
                    schedule
                );
            }
        }
        if let Ok(rule) = Rule::parse(text) {
            assert_eq!(
                Rule::parse(&rule.to_string()).expect("canonical rule"),
                rule
            );
        }
        let _ = Duration::parse(text);
        for domain in [
            TimeDomain::Utc,
            TimeDomain::Floating,
            TimeDomain::Zoned,
            TimeDomain::Date,
        ] {
            let _ = Period::parse(text, domain);
        }
    }
    let _ = serde_json::from_slice::<CronSpecification>(data);
    let _ = serde_json::from_slice::<RecurrenceSpecification>(data);
    let _ = serde_json::from_slice::<AllocRecurrenceSpecification>(data);
    let _ = serde_json::from_slice::<PeriodSpecification>(data);
    let _ = serde_json::from_slice::<Duration>(data);
    let _ = serde_json::from_slice::<Period>(data);
});
