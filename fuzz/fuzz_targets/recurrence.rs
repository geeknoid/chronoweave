#![no_main]
#![forbid(unsafe_code)]

use chronoweave::{
    core::{CivilDateTime, Policies, TimeZoneResolver, Timestamp, Utc},
    cron::{Dialect, Schedule},
    jiff::JiffResolver,
    rrule::{Error, RecurrenceSet, Rule, Start, TimeDomain, WorkBudget},
};
use libfuzzer_sys::fuzz_target;
use std::{str, sync::OnceLock};

fn zones() -> &'static [JiffResolver; 3] {
    static ZONES: OnceLock<[JiffResolver; 3]> = OnceLock::new();
    ZONES.get_or_init(|| {
        ["America/New_York", "Australia/Lord_Howe", "Pacific/Apia"]
            .map(|name| JiffResolver::new(name).expect("bundled zone"))
    })
}

fn ordered(rule: &Rule, start: Start, zone: &dyn TimeZoneResolver) {
    let budget = WorkBudget::new(4096);
    let Ok(mut cursor) = rule.cursor_with_work_budget(start, zone, &budget) else {
        return;
    };
    let mut previous = None;
    for result in cursor.by_ref().take(32) {
        match result {
            Ok(value) => {
                assert!(previous.is_none_or(|last| value.instant > last));
                previous = Some(value.instant);
            }
            Err(Error::WorkLimit) => {
                assert!(cursor.next().is_none());
                return;
            }
            Err(_) => return,
        }
    }
}

fn simple_model(text: &str, rule: &Rule, start: Start) {
    let text = text.to_ascii_uppercase();
    if text.contains("BY") || text.contains("UNTIL") {
        return;
    }
    let parts = text
        .split(';')
        .filter_map(|part| part.split_once('='))
        .collect::<Vec<_>>();
    let get = |key: &str| {
        parts
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, value)| *value)
    };
    let interval = get("INTERVAL").map_or(1, |value| value.parse::<i64>().expect("valid interval"));
    let count = get("COUNT")
        .map_or(32, |value| value.parse::<usize>().expect("valid count"))
        .min(32);
    let stride = match get("FREQ") {
        Some("SECONDLY") => 1,
        Some("MINUTELY") => 60,
        Some("HOURLY") => 3600,
        Some("DAILY") => 86_400,
        Some("WEEKLY") => 604_800,
        _ => return,
    } * interval;
    let expected = (0..count)
        .map(|index| Timestamp(start.local.unix_seconds() + index as i64 * stride))
        .collect::<Vec<_>>();
    if expected
        .last()
        .is_some_and(|value| CivilDateTime::from_unix_seconds(value.0).is_err())
    {
        return;
    }
    let budget = WorkBudget::new(4096);
    let actual = rule
        .cursor_with_work_budget(start, &Utc, &budget)
        .expect("UTC cursor")
        .take(count)
        .map(|value| value.expect("simple rule").instant)
        .collect::<Vec<_>>();
    assert_eq!(actual, expected);
}

fuzz_target!(|data: &[u8]| {
    if data.len() > 4096 {
        return;
    }
    let Ok(text) = str::from_utf8(data) else {
        return;
    };
    let text = text.trim();
    let local = CivilDateTime::new(2024, 2, 28, 10, 0, 0).expect("date");
    if let Ok(rule) = Rule::parse(text) {
        let start = Start::new(local, TimeDomain::Utc);
        ordered(&rule, start, &Utc);
        simple_model(text, &rule, start);
        for (zone, dates) in zones().iter().zip([
            [(2024, 3, 10, 1, 59), (2024, 11, 3, 0, 59)],
            [(2024, 10, 6, 1, 59), (2024, 4, 7, 1, 29)],
            [(2011, 12, 29, 23, 59), (2024, 2, 28, 10, 0)],
        ]) {
            for (year, month, day, hour, minute) in dates {
                let local = CivilDateTime::new(year, month, day, hour, minute, 0).expect("date");
                ordered(&rule, Start::new(local, TimeDomain::Zoned), zone);
            }
        }
    }
    for (name, zone) in [
        (None, &Utc as &dyn TimeZoneResolver),
        (
            Some("America/New_York"),
            &zones()[0] as &dyn TimeZoneResolver,
        ),
        (
            Some("Australia/Lord_Howe"),
            &zones()[1] as &dyn TimeZoneResolver,
        ),
        (Some("Pacific/Apia"), &zones()[2] as &dyn TimeZoneResolver),
    ] {
        let Ok(set) = RecurrenceSet::<4, 32>::parse(text, name) else {
            continue;
        };
        let budget = WorkBudget::new(4096);
        if let Ok(mut cursor) = set
            .cursor(zone)
            .map(|cursor| cursor.with_work_budget(&budget))
        {
            let mut previous = None;
            for value in cursor.by_ref().take(32) {
                match value {
                    Ok(value) => {
                        assert!(previous.is_none_or(|last| value.instant > last));
                        previous = Some(value.instant);
                    }
                    Err(Error::WorkLimit) => {
                        assert!(cursor.next().is_none());
                        break;
                    }
                    Err(_) => break,
                }
            }
        }
    }
    for dialect in [
        Dialect::Vixie,
        Dialect::Quartz,
        Dialect::AwsEventBridge,
        Dialect::Cronos,
    ] {
        if let Ok(schedule) = Schedule::parse_seeded(text, dialect, b"fuzz-seed") {
            let boundary = Timestamp(local.unix_seconds());
            let mut previous = boundary;
            for value in schedule
                .cursor(boundary, &Utc, Policies::default())
                .take(16)
            {
                let value = value.expect("UTC cron");
                assert!(value > previous);
                previous = value;
            }
            let mut previous = boundary;
            for value in schedule
                .reverse_cursor(boundary, &Utc, Policies::default())
                .take(16)
            {
                let value = value.expect("UTC cron");
                assert!(value < previous);
                previous = value;
            }
        }
    }
});
