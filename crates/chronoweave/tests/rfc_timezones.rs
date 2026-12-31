//! Literal RFC gap, fold, and positional results for a half-hour timezone change.
#![cfg(all(feature = "rrule", any(feature = "chrono", feature = "jiff")))]
#![expect(
    clippy::unwrap_used,
    reason = "Literal valid dates and bundled timezone fixtures must construct"
)]
#[cfg(feature = "chrono")]
use chronoweave::chrono::ChronoResolver;
#[cfg(feature = "jiff")]
use chronoweave::jiff::JiffResolver;
use chronoweave::{
    core::{CivilDateTime, TimeZoneResolver, Timestamp},
    rrule::{Rule, Start, TimeDomain},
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

#[test]
fn half_hour_gaps_are_removed_before_positions_and_folds_use_the_first_instant() {
    let zones: Vec<Box<dyn TimeZoneResolver>> = vec![
        #[cfg(feature = "chrono")]
        Box::new(ChronoResolver::new("Australia/Lord_Howe").unwrap()),
        #[cfg(feature = "jiff")]
        Box::new(JiffResolver::new("Australia/Lord_Howe").unwrap()),
    ];
    for zone in zones {
        for (rule, start, dates) in [
            (
                "FREQ=DAILY;COUNT=3",
                "20241005T021500",
                ["20241004T154500", "20241006T151500", "20241007T151500"],
            ),
            (
                "FREQ=DAILY;BYHOUR=2;BYMINUTE=15,45;BYSETPOS=1;COUNT=3",
                "20241005T021500",
                ["20241004T154500", "20241005T154500", "20241006T151500"],
            ),
            (
                "FREQ=DAILY;COUNT=3",
                "20240406T014500",
                ["20240405T144500", "20240406T144500", "20240407T151500"],
            ),
        ] {
            let rule = Rule::parse(rule).unwrap();
            let start = Start::new(civil(start), TimeDomain::Zoned);
            let values: Vec<_> = rule
                .cursor(start, &*zone)
                .unwrap()
                .map(|v| v.unwrap())
                .collect();
            let expected = dates.map(|text| Timestamp(civil(text).unix_seconds()));
            assert_eq!(
                values.iter().map(|v| v.instant).collect::<Vec<_>>(),
                expected
            );
            assert_eq!(
                rule.next_after(start, expected[0], &*zone).unwrap(),
                Some(values[1])
            );
            let between: Vec<_> = rule
                .between(start, expected[0]..=expected[2], 8, &*zone)
                .unwrap()
                .map(|v| v.unwrap())
                .collect();
            assert_eq!(between, values);
        }
        let rule = Rule::parse("FREQ=DAILY;UNTIL=20240406T150000Z").unwrap();
        let start = Start::new(civil("20240406T014500"), TimeDomain::Zoned);
        let values: Vec<_> = rule
            .cursor(start, &*zone)
            .unwrap()
            .map(|v| v.unwrap().instant)
            .collect();
        assert_eq!(
            values,
            ["20240405T144500", "20240406T144500"]
                .map(|text| Timestamp(civil(text).unix_seconds()))
        );
    }
}
