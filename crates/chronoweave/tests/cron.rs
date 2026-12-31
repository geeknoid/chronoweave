//! Dialect, calendar, and timezone recurrence contract tests.
//! Trait objects exercise interchangeable resolvers through the same cursor type.
#![cfg(feature = "cron")]
use std::{cell::Cell, error, fmt};

use chronoweave::core::{
    CivilDateTime, FixedOffset, FoldPolicy, GapPolicy, LocalResolution, Policies, ResolveError,
    TimeZoneResolver, Timestamp, Utc, Weekday, resolve,
};
use chronoweave::cron::{Dialect, ParseError, Schedule};

fn civil(year: i32, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> CivilDateTime {
    CivilDateTime::new(year, month, day, hour, minute, second).expect("valid test date")
}

fn cron(text: &str, dialect: Dialect) -> Schedule {
    Schedule::parse(text, dialect).expect("valid test expression")
}

#[derive(Debug, Default)]
struct CountingUtc {
    locals: Cell<usize>,
    resolutions: Cell<usize>,
    bounds: Cell<usize>,
}

impl TimeZoneResolver for CountingUtc {
    fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
        self.locals.set(self.locals.get() + 1);
        Utc.local_at(instant)
    }

    fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        self.resolutions.set(self.resolutions.get() + 1);
        Utc.resolve(local)
    }

    fn offset_bounds(&self) -> (i32, i32) {
        self.bounds.set(self.bounds.get() + 1);
        Utc.offset_bounds()
    }
}

#[test]
fn exhausted_cron_cursors_do_not_query_the_resolver_again() {
    let zone = CountingUtc::default();
    let schedule = cron("0 0 30 FEB *", Dialect::Vixie);
    let after = Timestamp(civil(9999, 2, 1, 0, 0, 0).unix_seconds());
    let mut cursor = schedule.cursor(after, &zone, Policies::default());
    assert_eq!(cursor.next(), None);
    let calls = zone.bounds.get();
    assert!(calls > 0);
    for _ in 0..3 {
        assert_eq!(cursor.next(), None);
    }
    assert_eq!(zone.bounds.get(), calls);
}

#[test]
fn reboot_queries_do_not_access_timezone_backends_or_validate_their_bounds() {
    for dialect in [Dialect::Vixie, Dialect::Quartz, Dialect::AwsEventBridge] {
        let schedule = cron("@reboot", dialect);
        let zone = CountingUtc::default();
        assert_eq!(
            schedule.next_after(Timestamp(0), &zone, Policies::default()),
            Ok(None),
        );
        assert_eq!(zone.bounds.get(), 0);
        assert_eq!(
            schedule.next_after(Timestamp(0), &InvalidBounds(1, 0), Policies::default()),
            Ok(None),
        );
    }
}

#[test]
fn shifted_half_hour_gaps_do_not_end_the_search_before_an_earlier_unique_time() {
    let at = civil(2024, 3, 10, 2, 0, 0).unix_seconds();
    let zone = Transition {
        instant: at,
        before: 0,
        after: 1800,
        padding: 0,
    };
    let schedule = cron("15,30 2 * * *", Dialect::Vixie);
    assert_eq!(
        schedule.next_after(
            Timestamp(at - 1),
            &zone,
            Policies {
                gap: GapPolicy::ShiftForward,
                fold: FoldPolicy::Earlier,
            },
        ),
        Ok(Some(Timestamp(at))),
    );
}

#[test]
fn utc_dense_and_sparse_cursors_use_one_resolution_without_speculative_conversion() {
    let after = Timestamp(civil(2024, 2, 28, 23, 59, 59).unix_seconds());
    for text in ["* * * * * *", "0 0 29 FEB *"] {
        let zone = CountingUtc::default();
        let schedule = cron(text, Dialect::Vixie);
        let mut cursor = schedule.cursor(after, &zone, Policies::default());
        for index in 0..3 {
            let expected = if text.starts_with('*') {
                Timestamp(after.0 + i64::from(index) + 1)
            } else {
                Timestamp(civil(2024 + index * 4, 2, 29, 0, 0, 0).unix_seconds())
            };
            assert_eq!(cursor.next(), Some(Ok(expected)));
        }
        assert_eq!(zone.resolutions.get(), 3, "one resolution per occurrence");
        assert_eq!(zone.locals.get(), 0, "UTC needs no speculative conversion");
    }
}

#[test]
fn canonical_formatting_preserves_wildcards_and_stepped_day_syntax() {
    for (text, dialect, expected) in [
        ("* * * * *", Dialect::Vixie, "* * * * *"),
        ("* * * * * *", Dialect::Vixie, "* * * * * *"),
        ("* * * ? * *", Dialect::Quartz, "* * * ? * *"),
        ("0 0 */31 * *", Dialect::Vixie, "0 0 */31 * *"),
        ("0 0 * * */7", Dialect::Vixie, "0 0 * * */7"),
        ("0 0 * * ? *", Dialect::AwsEventBridge, "0 0 * * ? *"),
        ("59 23 31 DEC SAT", Dialect::Vixie, "59 23 31 12 6"),
        (
            "59 59 23 31 DEC ? 2024,9998-9999",
            Dialect::Quartz,
            "59 59 23 31 12 ? 2024,9998-9999",
        ),
        (
            "0 0 0 1 JAN ? 1,2,63,64,9998,9999",
            Dialect::Quartz,
            "0 0 0 1 1 ? 1-2,63-64,9998-9999",
        ),
        (
            "0 0 0 L,L-30,31W * ?",
            Dialect::Quartz,
            "0 0 0 L,L-30,31W * ?",
        ),
        ("0 0 0 ? * SATL,SAT#5", Dialect::Quartz, "0 0 0 ? * 7L,7#5"),
    ] {
        let schedule = cron(text, dialect);
        assert_eq!(schedule.to_string(), expected);
        assert_eq!(cron(expected, dialect), schedule);
    }
}

#[test]
fn ordinary_day_fields_do_not_acquire_special_modifiers() {
    for day in 1..=31 {
        let local = civil(2024, 5, day, 0, 0, 0);
        let monday = local.date().weekday() == Weekday::Monday;
        for (text, expected) in [
            ("0 0 * * MON", monday),
            ("0 0 13 * *", day == 13),
            ("0 0 13 * MON", day == 13 || monday),
        ] {
            assert_eq!(
                cron(text, Dialect::Vixie).matches(local),
                expected,
                "{text}: {day}"
            );
        }
    }
}

#[test]
fn modifier_letters_are_case_insensitive_at_numeric_weekday_limits() {
    assert!(cron("0 0 0 1w * ?", Dialect::Quartz).matches(civil(2024, 5, 1, 0, 0, 0)));
    assert!(cron("0 0 0 l-2 * ?", Dialect::Quartz).matches(civil(2024, 5, 29, 0, 0, 0)));
    for text in ["0 0 * * 7l", "0 0 * * 0L", "0 0 * * SUNL"] {
        assert!(cron(text, Dialect::Vixie).matches(civil(2024, 6, 30, 0, 0, 0)));
    }
    for text in ["0 0 0 ? * 7l", "0 0 0 ? * 7#5"] {
        assert!(cron(text, Dialect::Quartz).matches(civil(2024, 6, 29, 0, 0, 0)));
    }
}

#[test]
fn malformed_fields_keep_syntax_and_day_rule_errors_distinct() {
    for (text, dialect, expected) in [
        ("1x * * * *", Dialect::Vixie, ParseError::Syntax),
        ("*/x * * * *", Dialect::Vixie, ParseError::Syntax),
        ("*/ * * * *", Dialect::Vixie, ParseError::Syntax),
        ("0-foo * * * *", Dialect::Vixie, ParseError::Syntax),
        ("x 0 0 * * *", Dialect::Vixie, ParseError::Syntax),
        ("0 0 x * * *", Dialect::Vixie, ParseError::Syntax),
        ("0 0 0 xW * ?", Dialect::Quartz, ParseError::Syntax),
        ("0 0 0 L- * ?", Dialect::Quartz, ParseError::Syntax),
        ("0 0 * * ?", Dialect::Vixie, ParseError::DayRule),
    ] {
        assert_eq!(
            Schedule::parse(text, dialect).map_err(ParseError::without_location),
            Err(expected),
            "{text}"
        );
    }
}

#[test]
fn implicit_year_queries_reach_both_calendar_endpoints() {
    assert_eq!(
        cron("0 0 * * *", Dialect::Vixie).next_matching(civil(1, 1, 1, 0, 0, 1)),
        Some(civil(1, 1, 2, 0, 0, 0)),
    );
    assert_eq!(
        cron("59 59 23 31 DEC *", Dialect::Vixie).next_matching(civil(9999, 12, 31, 23, 59, 58)),
        Some(civil(9999, 12, 31, 23, 59, 59)),
    );
    assert_eq!(
        cron("0 0 30 DEC *", Dialect::Vixie).next_matching(civil(9999, 12, 31, 0, 0, 0)),
        None,
    );
}

#[test]
fn last_weekday_excludes_the_previous_week_and_includes_six_days_before_month_end() {
    let schedule = cron("0 0 0 ? * FRIL 2024", Dialect::Quartz);
    for (month, expected, previous) in [(5, 31, 24), (10, 25, 18)] {
        let last = civil(2024, month, expected, 0, 0, 0);
        assert!(schedule.matches(last));
        assert!(!schedule.matches(civil(2024, month, previous, 0, 0, 0)));
        assert_eq!(
            schedule.next_matching(civil(2024, month, 1, 0, 0, 0)),
            Some(last),
        );
    }
}

#[test]
fn field_forms_names_ranges_and_steps() {
    let schedule = cron(
        "5-25/10 2/20 8-10 1,15 JAN-MAR MON-FRI 2024-2028/2",
        Dialect::Vixie,
    );
    assert!(schedule.matches(civil(2024, 1, 2, 8, 22, 15)));
    assert!(!schedule.matches(civil(2025, 1, 2, 8, 22, 15)));
    assert!(!schedule.matches(civil(2024, 4, 2, 8, 22, 15)));
    assert!(!schedule.matches(civil(2024, 1, 2, 8, 23, 15)));
    assert_eq!(
        schedule.next_matching(civil(2024, 1, 2, 8, 22, 16)),
        Some(civil(2024, 1, 2, 8, 22, 25))
    );
    assert_eq!(
        schedule.next_matching(civil(2024, 1, 2, 10, 42, 26)),
        Some(civil(2024, 1, 3, 8, 2, 5))
    );
}

#[test]
fn vixie_or_depends_on_syntax_not_equivalent_bitsets() {
    let restricted = cron("0 0 1 * MON", Dialect::Vixie);
    assert!(!restricted.matches(civil(2024, 1, 2, 0, 0, 0)));
    assert!(restricted.matches(civil(2024, 1, 8, 0, 0, 0)));
    assert!(restricted.matches(civil(2024, 2, 1, 0, 0, 0)));
    let wildcard = cron("0 0 * * MON", Dialect::Vixie);
    let full_list = cron("0 0 1-31 * MON", Dialect::Vixie);
    assert!(!wildcard.matches(civil(2024, 1, 2, 0, 0, 0)));
    assert!(full_list.matches(civil(2024, 1, 2, 0, 0, 0)));
    let step = cron("0 0 */2 * MON", Dialect::Vixie);
    assert!(!step.matches(civil(2024, 1, 8, 0, 0, 0)));
    assert!(step.matches(civil(2024, 1, 15, 0, 0, 0)));
    let union = cron("0 0 2,*/3 * MON", Dialect::Vixie);
    assert!(union.matches(civil(2024, 1, 22, 0, 0, 0)));
    assert!(!union.matches(civil(2024, 1, 23, 0, 0, 0)));
}

#[test]
fn dialect_field_count_day_rules_and_sunday_numbering() {
    for dialect in [Dialect::Quartz, Dialect::AwsEventBridge] {
        for text in ["0 0 * * * *", "0 0 ? * ? *"] {
            assert_eq!(
                Schedule::parse(text, dialect).map_err(ParseError::without_location),
                Err(ParseError::DayRule)
            );
        }
    }
    assert_eq!(
        Schedule::parse("0 0 ? * MON", Dialect::Vixie).map_err(ParseError::without_location),
        Err(ParseError::DayRule)
    );
    let sunday = civil(2024, 1, 7, 0, 0, 0);
    for text in ["0 0 * * 0", "0 0 * * 7", "0 0 * * sun"] {
        assert!(cron(text, Dialect::Vixie).matches(sunday));
    }
    assert!(cron("0 0 0 ? * 1", Dialect::Quartz).matches(sunday));
    assert!(!cron("0 0 0 ? * 2", Dialect::Quartz).matches(sunday));
    let aws = cron("0 0 ? * SUN 2024", Dialect::AwsEventBridge);
    assert!(aws.matches(sunday));
    assert!(!aws.matches(civil(2024, 1, 7, 0, 0, 1)));
    assert_eq!(
        Schedule::parse("0 0 0 * *", Dialect::Quartz).map_err(ParseError::without_location),
        Err(ParseError::FieldCount)
    );
    assert_eq!(
        Schedule::parse("0 0 0 ? * SUN 2024", Dialect::AwsEventBridge)
            .map_err(ParseError::without_location),
        Err(ParseError::FieldCount)
    );
}

#[test]
fn last_day_offset_and_last_weekday() {
    let last = cron("0 0 0 L * ?", Dialect::Quartz);
    assert!(last.matches(civil(2100, 2, 28, 0, 0, 0)));
    assert!(last.matches(civil(2000, 2, 29, 0, 0, 0)));
    let offset = cron("0 0 0 L-2 * ?", Dialect::Quartz);
    assert!(offset.matches(civil(2024, 2, 27, 0, 0, 0)));
    assert!(!offset.matches(civil(2024, 2, 28, 0, 0, 0)));
    let last_weekday = cron("0 0 0 LW * ?", Dialect::Quartz);
    assert!(last_weekday.matches(civil(2024, 3, 29, 0, 0, 0)));
    assert!(last_weekday.matches(civil(2024, 8, 30, 0, 0, 0)));
    assert!(last_weekday.matches(civil(2024, 1, 31, 0, 0, 0)));
}

#[test]
fn nearest_weekday_never_crosses_month() {
    let first = cron("0 0 0 1W * ?", Dialect::Quartz);
    assert_eq!(
        first.next_matching(civil(2024, 6, 1, 0, 0, 0)),
        Some(civil(2024, 6, 3, 0, 0, 0))
    );
    let last = cron("0 0 0 31W * ?", Dialect::Quartz);
    assert!(last.matches(civil(2024, 3, 29, 0, 0, 0)));
    assert!(!last.matches(civil(2024, 4, 30, 0, 0, 0)));
    let sunday_first = cron("0 0 0 1W JUN ?", Dialect::Quartz);
    assert_eq!(
        sunday_first.next_matching(civil(2025, 6, 1, 0, 0, 0)),
        Some(civil(2025, 6, 2, 0, 0, 0))
    );
}

#[test]
fn last_and_fifth_weekday_can_be_absent() {
    let last = cron("0 0 0 ? FEB MONL", Dialect::Quartz);
    assert_eq!(
        last.next_matching(civil(2024, 2, 1, 0, 0, 0)),
        Some(civil(2024, 2, 26, 0, 0, 0))
    );
    let fifth = cron("0 0 0 ? FEB MON#5", Dialect::Quartz);
    assert_eq!(
        fifth.next_matching(civil(2024, 2, 1, 0, 0, 0)),
        Some(civil(2044, 2, 29, 0, 0, 0))
    );
    let bounded = cron("0 0 0 ? FEB MON#5 2024", Dialect::Quartz);
    assert_eq!(bounded.next_matching(civil(2024, 1, 1, 0, 0, 0)), None);
}

#[test]
fn impossible_days_and_calendar_proof_not_five_year_cutoff() {
    assert_eq!(
        cron("0 0 30 FEB *", Dialect::Vixie).next_matching(civil(2024, 1, 1, 0, 0, 0)),
        None
    );
    assert_eq!(
        cron("0 0 0 30 FEB ? 1-9999", Dialect::Quartz).next_matching(civil(1, 1, 1, 0, 0, 0)),
        None
    );
    let leap = cron("0 0 29 FEB *", Dialect::Vixie);
    assert_eq!(
        leap.next_matching(civil(2096, 3, 1, 0, 0, 0)),
        Some(civil(2104, 2, 29, 0, 0, 0))
    );
    let distant = cron("0 0 0 1 JAN ? 9000", Dialect::Quartz);
    assert_eq!(
        distant.next_matching(civil(2024, 1, 1, 0, 0, 0)),
        Some(civil(9000, 1, 1, 0, 0, 0))
    );
}

#[test]
fn bounds_and_inclusive_civil_exclusive_utc() {
    let schedule = cron("* * * * * *", Dialect::Vixie);
    let end = civil(9999, 12, 31, 23, 59, 59);
    assert_eq!(schedule.next_matching(end), Some(end));
    assert_eq!(
        schedule.next_after(
            Timestamp(end.unix_seconds()),
            (&Utc) as &dyn TimeZoneResolver,
            Policies::default()
        ),
        Ok(None)
    );
    let start = civil(1, 1, 1, 0, 0, 0);
    assert_eq!(
        schedule.next_after(
            Timestamp(i64::MIN),
            (&Utc) as &dyn TimeZoneResolver,
            Policies::default()
        ),
        Ok(Some(Timestamp(start.unix_seconds())))
    );
    assert_eq!(
        schedule.next_after(
            Timestamp(i64::MAX),
            (&Utc) as &dyn TimeZoneResolver,
            Policies::default()
        ),
        Ok(None)
    );
    let zone = FixedOffset::new(-3600).expect("valid fixed offset");
    assert_eq!(
        schedule.next_after(
            Timestamp(end.unix_seconds() + 3599),
            (&zone) as &dyn TimeZoneResolver,
            Policies::default()
        ),
        Ok(Some(Timestamp(end.unix_seconds() + 3600)))
    );
    assert_eq!(
        schedule.next_after(
            Timestamp(end.unix_seconds() + 3600),
            (&zone) as &dyn TimeZoneResolver,
            Policies::default()
        ),
        Ok(None)
    );
    assert_eq!(
        Schedule::parse("0 0 0 1 JAN ? 0", Dialect::Quartz).map_err(ParseError::without_location),
        Err(ParseError::OutOfRange)
    );
    assert_eq!(
        Schedule::parse("0 0 0 1 JAN ? 10000", Dialect::Quartz)
            .map_err(ParseError::without_location),
        Err(ParseError::OutOfRange)
    );
}

#[test]
fn macros_and_reboot() {
    for dialect in [Dialect::Vixie, Dialect::Quartz, Dialect::AwsEventBridge] {
        for (name, expected) in [
            ("@hourly", civil(2024, 1, 2, 13, 0, 0)),
            ("@daily", civil(2024, 1, 3, 0, 0, 0)),
            ("@midnight", civil(2024, 1, 3, 0, 0, 0)),
            ("@weekly", civil(2024, 1, 7, 0, 0, 0)),
            ("@monthly", civil(2024, 2, 1, 0, 0, 0)),
            ("@yearly", civil(2025, 1, 1, 0, 0, 0)),
            ("@annually", civil(2025, 1, 1, 0, 0, 0)),
        ] {
            let schedule = cron(name, dialect);
            assert_eq!(
                schedule.next_matching(civil(2024, 1, 2, 12, 34, 56)),
                Some(expected)
            );
            assert_eq!(cron(&schedule.to_string(), dialect), schedule);
        }
        let reboot = cron("@reboot", dialect);
        assert!(reboot.is_reboot());
        assert!(!reboot.matches(civil(2024, 1, 1, 0, 0, 0)));
        assert_eq!(reboot.next_matching(civil(2024, 1, 1, 0, 0, 0)), None);
        assert_eq!(
            reboot
                .cursor(
                    Timestamp(0),
                    (&Utc) as &dyn TimeZoneResolver,
                    Policies::default()
                )
                .next(),
            None
        );
        assert_eq!(reboot.to_string(), "@reboot");
    }
    assert_eq!(
        Schedule::parse("@never", Dialect::Vixie).map_err(ParseError::without_location),
        Err(ParseError::Macro)
    );
}

#[test]
fn malformed_and_unicode_input_is_rejected_without_panics() {
    for (text, expected) in [
        ("", ParseError::FieldCount),
        ("* * * *", ParseError::FieldCount),
        ("* * * * * * * *", ParseError::FieldCount),
        ("0,,1 * * * *", ParseError::Syntax),
        ("0, * * * *", ParseError::Syntax),
        ("*/0 * * * *", ParseError::OutOfRange),
        ("60 * * * *", ParseError::OutOfRange),
        ("-1 * * * *", ParseError::Syntax),
        ("5-2 * * * *", ParseError::OutOfRange),
        ("0/2/3 * * * *", ParseError::Syntax),
        ("0 * * FOOBAR *", ParseError::Syntax),
        ("0 * * * MONDAY", ParseError::Syntax),
        ("0 0 L-31 * *", ParseError::OutOfRange),
        ("0 0 L--1 * *", ParseError::Syntax),
        ("0 0 0W * *", ParseError::OutOfRange),
        ("0 0 32W * *", ParseError::OutOfRange),
        ("0 0 1W/2 * *", ParseError::Syntax),
        ("0 0 LW-2 * *", ParseError::Syntax),
        ("0 0 * * MON#0", ParseError::OutOfRange),
        ("0 0 * * MON#6", ParseError::OutOfRange),
        ("0 0 * * MON#2#3", ParseError::Syntax),
        ("0 0 * * L", ParseError::Syntax),
        ("0 0 * * MONL/2", ParseError::Syntax),
        ("0 0 ?,1 * *", ParseError::Syntax),
        ("é * * * *", ParseError::Syntax),
        ("0 0 🦀 * *", ParseError::Syntax),
        ("0 0 L-é * *", ParseError::Syntax),
        ("0 0 * * 日#2", ParseError::Syntax),
        ("0 0 * * *\u{2003}", ParseError::Syntax),
        ("18446744073709551616 * * * *", ParseError::OutOfRange),
    ] {
        assert_eq!(
            Schedule::parse(text, Dialect::Vixie)
                .expect_err("invalid cron")
                .without_location(),
            expected,
            "{text}"
        );
    }
}

#[test]
fn normalized_formatting_roundtrips_semantics_and_structure() {
    for (text, dialect) in [
        ("*/7 0-23/3 1-31 * 0-7", Dialect::Vixie),
        ("0 0 2,*/3 * MON", Dialect::Vixie),
        ("0 0 1 * */2", Dialect::Vixie),
        (
            "0 0 0 L,L-2,LW,1W,31W JAN-MAR ? 2024,2028-2040/4",
            Dialect::Quartz,
        ),
        ("0 0 0 ? * SUNL,MON#2,FRI#5", Dialect::Quartz),
        ("0 0 0 ? * */2", Dialect::Quartz),
        ("15 4 ? JAN SUN#2 2024-2030/2", Dialect::AwsEventBridge),
        ("0 0 0 1 JAN ? *", Dialect::Quartz),
        ("0 0 0 1 JAN ? 1-9999", Dialect::Quartz),
    ] {
        let schedule = cron(text, dialect);
        let formatted = schedule.to_string();
        assert_eq!(cron(&formatted, dialect), schedule, "{text} -> {formatted}");
        assert_eq!(cron(&formatted, dialect).to_string(), formatted);
    }
}

#[derive(Debug)]
struct Transition {
    instant: i64,
    before: i32,
    after: i32,
    padding: i32,
}

impl TimeZoneResolver for Transition {
    fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
        let offset = if instant.0 < self.instant {
            self.before
        } else {
            self.after
        };
        CivilDateTime::from_unix_seconds(instant.0 + i64::from(offset))
            .map_err(|_error| ResolveError::OutOfRange)
    }

    fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        let wall = local.unix_seconds();
        let before = self.instant + i64::from(self.before);
        let after = self.instant + i64::from(self.after);
        if before < after && (before..after).contains(&wall) {
            Ok(LocalResolution::Gap {
                before: Timestamp(self.instant - 1),
                after: Timestamp(self.instant),
            })
        } else if after < before && (after..before).contains(&wall) {
            Ok(LocalResolution::Fold {
                earlier: Timestamp(wall - i64::from(self.before)),
                later: Timestamp(wall - i64::from(self.after)),
            })
        } else {
            let offset = if wall < before.min(after) {
                self.before
            } else {
                self.after
            };
            Ok(LocalResolution::Unique(Timestamp(wall - i64::from(offset))))
        }
    }

    fn offset_bounds(&self) -> (i32, i32) {
        (
            self.before.min(self.after) - self.padding,
            self.before.max(self.after) + self.padding,
        )
    }

    fn offset_bounds_between(
        &self,
        start: Timestamp,
        end: Timestamp,
    ) -> Result<(i32, i32), ResolveError> {
        if start > end {
            return Err(ResolveError::OutOfRange);
        }
        if end.0 < self.instant {
            Ok((self.before, self.before))
        } else if start.0 >= self.instant {
            Ok((self.after, self.after))
        } else {
            Ok((self.before.min(self.after), self.before.max(self.after)))
        }
    }
}

#[test]
fn folds_both_are_utc_ordered_even_after_first_occurrence() {
    let base = civil(2024, 10, 27, 0, 0, 0).unix_seconds();
    let zone = Transition {
        instant: base + 7200,
        before: 3600,
        after: 0,
        padding: 0,
    };
    let schedule = cron("0,30 2 * * *", Dialect::Vixie);
    let policies = Policies {
        gap: GapPolicy::Skip,
        fold: FoldPolicy::Both,
    };
    let actual: Vec<_> = schedule
        .cursor(
            Timestamp(base + 3599),
            (&zone) as &dyn TimeZoneResolver,
            policies,
        )
        .take(4)
        .collect();
    assert_eq!(
        actual,
        vec![
            Ok(Timestamp(base + 3600)),
            Ok(Timestamp(base + 5400)),
            Ok(Timestamp(base + 7200)),
            Ok(Timestamp(base + 9000)),
        ]
    );
    assert_eq!(
        schedule.next_after(
            Timestamp(base + 6000),
            (&zone) as &dyn TimeZoneResolver,
            policies
        ),
        Ok(Some(Timestamp(base + 7200)))
    );
    assert_eq!(
        schedule.next_after(
            Timestamp(base + 3599),
            (&zone) as &dyn TimeZoneResolver,
            Policies {
                fold: FoldPolicy::Later,
                ..policies
            }
        ),
        Ok(Some(Timestamp(base + 7200)))
    );
    assert_eq!(
        schedule.next_after(
            Timestamp(base + 5400),
            (&zone) as &dyn TimeZoneResolver,
            Policies {
                fold: FoldPolicy::Earlier,
                ..policies
            }
        ),
        Ok(Some(Timestamp(base + 93_600)))
    );
}

#[test]
fn shifted_gap_reordering_and_clamp_deduplication() {
    let base = civil(2024, 3, 31, 0, 0, 0).unix_seconds();
    let zone = Transition {
        instant: base + 7200,
        before: 0,
        after: 3600,
        padding: 0,
    };
    let schedule = cron("15,45 2,3 * * *", Dialect::Vixie);
    let shift = Policies {
        gap: GapPolicy::ShiftForward,
        fold: FoldPolicy::Both,
    };
    let actual: Vec<_> = schedule
        .cursor(
            Timestamp(base + 7199),
            (&zone) as &dyn TimeZoneResolver,
            shift,
        )
        .take(3)
        .collect();
    assert_eq!(
        actual,
        vec![
            Ok(Timestamp(base + 8100)),
            Ok(Timestamp(base + 9900)),
            Ok(Timestamp(base + 90_900)),
        ]
    );
    let reorder = cron("45 2 * * *", Dialect::Vixie);
    assert_eq!(
        reorder.next_after(
            Timestamp(base + 9000),
            (&zone) as &dyn TimeZoneResolver,
            shift
        ),
        Ok(Some(Timestamp(base + 9900)))
    );
    let mixed = cron("15,45 2,3 * * *", Dialect::Vixie);
    let clamp = Policies {
        gap: GapPolicy::ClampForward,
        ..shift
    };
    let actual: Vec<_> = mixed
        .cursor(
            Timestamp(base + 7199),
            (&zone) as &dyn TimeZoneResolver,
            clamp,
        )
        .take(3)
        .collect();
    assert_eq!(
        actual,
        vec![
            Ok(Timestamp(base + 7200)),
            Ok(Timestamp(base + 8100)),
            Ok(Timestamp(base + 9900)),
        ]
    );
    let skip = Policies {
        gap: GapPolicy::Skip,
        ..shift
    };
    assert_eq!(
        reorder.next_after(
            Timestamp(base + 7199),
            (&zone) as &dyn TimeZoneResolver,
            skip
        ),
        Ok(Some(Timestamp(base + 92_700)))
    );
}

#[test]
fn negative_offsets_large_gaps_and_conservative_bounds() {
    let base = civil(2024, 3, 31, 0, 0, 0).unix_seconds();
    let zone = Transition {
        instant: base,
        before: -43_200,
        after: 43_200,
        padding: 10_000,
    };
    let schedule = cron("@hourly", Dialect::Vixie);
    let policies = Policies {
        gap: GapPolicy::ShiftForward,
        fold: FoldPolicy::Both,
    };
    assert_eq!(
        schedule.next_after(
            Timestamp(base + 1),
            (&zone) as &dyn TimeZoneResolver,
            policies
        ),
        Ok(Some(Timestamp(base + 3600)))
    );
    let narrow = Transition { padding: 0, ..zone };
    assert_eq!(
        schedule.next_after(
            Timestamp(base + 1),
            (&zone) as &dyn TimeZoneResolver,
            policies
        ),
        schedule.next_after(
            Timestamp(base + 1),
            (&narrow) as &dyn TimeZoneResolver,
            policies
        )
    );
}

#[derive(Debug)]
struct Failing;

impl TimeZoneResolver for Failing {
    fn local_at(&self, _: Timestamp) -> Result<CivilDateTime, ResolveError> {
        Err(ResolveError::OutOfRange)
    }
    fn resolve(&self, _: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        Err(ResolveError::OutOfRange)
    }
    fn offset_bounds(&self) -> (i32, i32) {
        (0, 0)
    }
}

#[test]
fn errors_are_not_exhaustion_and_cursor_is_fused() {
    let schedule = cron("@daily", Dialect::Vixie);
    assert_eq!(
        schedule.next_after(
            Timestamp(0),
            (&Failing) as &dyn TimeZoneResolver,
            Policies::default()
        ),
        Err(ResolveError::OutOfRange)
    );
    let mut cursor = schedule.cursor(
        Timestamp(0),
        (&Failing) as &dyn TimeZoneResolver,
        Policies::default(),
    );
    assert_eq!(cursor.next(), Some(Err(ResolveError::OutOfRange)));
    assert_eq!(cursor.next(), None);
    assert_eq!(cursor.next(), None);
    let bounded = cron("0 0 0 1 JAN ? 2024", Dialect::Quartz);
    let mut cursor = bounded.cursor(
        Timestamp(civil(2024, 1, 1, 0, 0, 0).unix_seconds()),
        (&Utc) as &dyn TimeZoneResolver,
        Policies::default(),
    );
    assert_eq!(cursor.next(), None);
    assert_eq!(cursor.next(), None);
}

#[test]
fn civil_search_agrees_with_second_by_second_oracle() {
    let start = civil(2024, 1, 1, 23, 58, 50);
    for text in [
        "*/13 * * * * *",
        "7,23,59 0,59 0,23 * * MON",
        "3 */5 * 2 * *",
    ] {
        let schedule = cron(text, Dialect::Vixie);
        for delta in [0, 1, 10, 60, 100, 1000] {
            let floor = start
                .checked_add_seconds(delta)
                .expect("within date bounds");
            let expected = (0..600_000)
                .filter_map(|seconds| floor.checked_add_seconds(seconds))
                .find(|local| schedule.matches(*local));
            assert_eq!(schedule.next_matching(floor), expected, "{text}, {floor}");
        }
    }
}

#[test]
fn zoned_search_agrees_with_sorted_local_resolution_oracle() {
    let base = civil(2024, 3, 31, 0, 0, 0).unix_seconds();
    let schedule = cron("*/17 * 0-5 * * *", Dialect::Vixie);
    for (before, after) in [(0, 3600), (3600, 0), (-3600, 0), (0, -3600)] {
        let zone = Transition {
            instant: base + 7200,
            before,
            after,
            padding: 900,
        };
        for gap in [
            GapPolicy::Skip,
            GapPolicy::ClampForward,
            GapPolicy::ShiftForward,
        ] {
            for fold in [FoldPolicy::Earlier, FoldPolicy::Later, FoldPolicy::Both] {
                let policies = Policies { gap, fold };
                let mut oracle: Vec<_> = (0..21_600)
                    .map(|second| {
                        CivilDateTime::from_unix_seconds(base + second)
                            .expect("valid oracle wall time")
                    })
                    .filter(|local| schedule.matches(*local))
                    .flat_map(|local| {
                        resolve((&zone) as &dyn TimeZoneResolver, local, policies)
                            .expect("valid oracle resolution")
                            .into_iter()
                            .flatten()
                    })
                    .collect();
                oracle.sort_unstable();
                oracle.dedup();
                for delta in [6000, 7200, 8100, 10_800] {
                    let instant = Timestamp(base + delta);
                    let expected: Vec<_> = oracle
                        .iter()
                        .copied()
                        .filter(|value| *value > instant)
                        .take(8)
                        .map(Ok)
                        .collect();
                    let actual: Vec<_> = schedule
                        .cursor(instant, (&zone) as &dyn TimeZoneResolver, policies)
                        .take(8)
                        .collect();
                    assert_eq!(
                        actual, expected,
                        "{before} -> {after}, {policies:?}, {delta}"
                    );
                }
            }
        }
    }
}

#[derive(Debug)]
struct InvalidBounds(i32, i32);

impl TimeZoneResolver for InvalidBounds {
    fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
        Utc.local_at(instant)
    }
    fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        Utc.resolve(local)
    }
    fn offset_bounds(&self) -> (i32, i32) {
        (self.0, self.1)
    }
}

#[test]
fn invalid_offset_contract_is_an_error() {
    let schedule = cron("* * * * * *", Dialect::Vixie);
    for zone in [
        InvalidBounds(1, 0),
        InvalidBounds(1, 1),
        InvalidBounds(-1, -1),
    ] {
        assert_eq!(
            schedule.next_after(
                Timestamp(0),
                (&zone) as &dyn TimeZoneResolver,
                Policies::default()
            ),
            Err(ResolveError::InvalidResolution)
        );
    }
}

#[test]
fn aws_vendor_year_range_applies_to_wildcards_and_explicit_years() {
    for year in ["1969", "2200", "1969-1970", "2199-2200"] {
        assert_eq!(
            Schedule::parse(format!("0 0 * * ? {year}"), Dialect::AwsEventBridge)
                .map_err(ParseError::without_location),
            Err(ParseError::OutOfRange)
        );
    }
    let schedule = cron("0 0 * * ? *", Dialect::AwsEventBridge);
    assert_eq!(
        schedule.next_matching(civil(1, 1, 1, 0, 0, 0)),
        Some(civil(1970, 1, 1, 0, 0, 0))
    );
    assert!(!schedule.matches(civil(1969, 1, 1, 0, 0, 0)));
    assert!(schedule.matches(civil(2199, 12, 31, 0, 0, 0)));
    assert_eq!(schedule.next_matching(civil(2200, 1, 1, 0, 0, 0)), None);
    assert_eq!(
        cron(&schedule.to_string(), Dialect::AwsEventBridge),
        schedule
    );
    assert!(cron("0 0 0 1 JAN ? 9999", Dialect::Quartz).matches(civil(9999, 1, 1, 0, 0, 0)));
}

#[test]
fn descriptions_state_day_logic_modifiers_and_year_limits() {
    let restricted = cron("0 9 1 * MON", Dialect::Vixie).describe().to_string();
    assert!(restricted.contains("Match seconds 0, minutes 0, and hours 9 in local time."));
    assert!(restricted.contains("Use either day rule: (day 1 of the month) or (Monday)."));
    let wildcard = cron("0 9 */2 * MON", Dialect::Vixie).describe().to_string();
    assert!(wildcard.contains("Require both day rules:"));
    let modifiers = cron("0 0 0 L,L-2,LW,1W * ?", Dialect::Quartz)
        .describe()
        .to_string();
    assert!(modifiers.contains("the last day of the month"));
    assert!(modifiers.contains("2 days before the last day of the month"));
    assert!(
        modifiers.contains("the nearest Monday-to-Friday day to existing day 1 in the same month")
    );
    let nth = cron("0 0 0 ? * MONL,FRI#5", Dialect::Quartz)
        .describe()
        .to_string();
    assert!(nth.contains("the last Monday of the month"));
    assert!(nth.contains("the fifth Friday of the month"));
    let aws = cron("@daily", Dialect::AwsEventBridge)
        .describe()
        .to_string();
    assert!(aws.contains("in years 1970 through 2199"));
    assert_eq!(
        cron("@reboot", Dialect::Vixie).describe().to_string(),
        "Run at startup. This schedule has no timed occurrences."
    );
}

#[derive(Debug, Default)]
struct CountingZone {
    calls: Cell<usize>,
    interval: Cell<Option<(Timestamp, Timestamp)>>,
}

impl TimeZoneResolver for CountingZone {
    fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
        Utc.local_at(instant)
    }
    fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        self.calls.set(self.calls.get() + 1);
        Utc.resolve(local)
    }
    fn offset_bounds(&self) -> (i32, i32) {
        (-86_400, 86_400)
    }
    fn offset_bounds_between(
        &self,
        start: Timestamp,
        end: Timestamp,
    ) -> Result<(i32, i32), ResolveError> {
        self.interval.set(Some((start, end)));
        Ok((0, 0))
    }
}

#[test]
fn interval_bounds_keep_dense_cursor_resolution_cost_constant() {
    let schedule = cron("* * * * * *", Dialect::Vixie);
    for gap in [
        GapPolicy::Skip,
        GapPolicy::ClampForward,
        GapPolicy::ShiftForward,
    ] {
        let zone = CountingZone::default();
        let actual: Vec<_> = schedule
            .cursor(
                Timestamp(0),
                (&zone) as &dyn TimeZoneResolver,
                Policies {
                    gap,
                    fold: FoldPolicy::Both,
                },
            )
            .take(10)
            .collect();
        assert_eq!(
            actual,
            (1..=10)
                .map(|second| Ok(Timestamp(second)))
                .collect::<Vec<_>>()
        );
        assert!(zone.calls.get() <= 20, "two resolutions per occurrence");
        let lookback = if gap == GapPolicy::ShiftForward {
            9 - 172_800
        } else {
            9
        };
        assert_eq!(
            zone.interval.get(),
            Some((Timestamp(lookback), Timestamp(10)))
        );
    }
}

#[test]
fn month_day_mask_skipping_agrees_with_daily_modifier_oracle() {
    for year in [2024, 2100] {
        let floor = civil(year, 2, 1, 0, 0, 0);
        for dom in ["1,17,31", "L-30", "L-2", "LW", "1W,15W,31W"] {
            let schedule = cron(&format!("0 0 0 {dom} FEB,MAR ?"), Dialect::Quartz);
            let expected = (0..370)
                .filter_map(|days| floor.checked_add_seconds(days * 86_400))
                .find(|local| schedule.matches(*local));
            assert_eq!(schedule.next_matching(floor), expected, "{year}, {dom}");
        }
    }
    let restricted_full_dow = cron("0 0 31 FEB 0-7", Dialect::Vixie);
    let floor = civil(2024, 2, 1, 0, 0, 0);
    assert_eq!(restricted_full_dow.next_matching(floor), Some(floor));
}

#[test]
fn descriptions_enumerate_fields_and_coalesce_years() {
    let schedule = cron(
        "1,3 2,4 5,7 1,15 JAN,MAR MON 2024-2026,2028,9999",
        Dialect::Vixie,
    );
    assert_eq!(schedule.dialect(), Dialect::Vixie);
    assert_eq!(
        schedule.describe().to_string(),
        "Match seconds 1, 3, minutes 2, 4, and hours 5, 7 in local time. \
         Use months January, March in years 2024 through 2026 or 2028 or 9999. \
         Use either day rule: (day 1 of the month or day 15 of the month) or (Monday). \
         Apply the selected timezone policies to skipped or repeated local times."
    );
    let unrestricted = cron("* * * * * *", Dialect::Vixie);
    assert_eq!(
        unrestricted.describe().to_string(),
        "Match any second, any minute, and any hour in local time. \
         Use any month in years 1 through 9999. \
         Require both day rules: (any day of the month) and (any day of the week). \
         Apply the selected timezone policies to skipped or repeated local times."
    );
    assert!(
        cron("0 0 0 ? * SUN,MONL,FRI#2 2024", Dialect::Quartz)
            .describe()
            .to_string()
            .contains("Use this day rule: Sunday or the last Monday of the month or the second Friday of the month.")
    );
}

#[test]
fn descriptions_cover_field_edges_and_all_day_modifier_forms() {
    for (source, dialect, expected) in [
        (
            "59 59 23 1,31,L,L-30,LW,1W,31W JAN,DEC ? 1,2,9998,9999",
            Dialect::Quartz,
            "Match seconds 59, minutes 59, and hours 23 in local time. \
             Use months January, December in years 1 through 2 or 9998 through 9999. \
             Use this day rule: day 1 of the month or day 31 of the month or \
             the last day of the month or 30 days before the last day of the month or \
             the last Monday-to-Friday day of the month or \
             the nearest Monday-to-Friday day to existing day 1 in the same month or \
             the nearest Monday-to-Friday day to existing day 31 in the same month. \
             Apply the selected timezone policies to skipped or repeated local times.",
        ),
        (
            "0 0 0 ? DEC MON#1,TUE#3,WED#4,SAT#5 9999",
            Dialect::Quartz,
            "Match seconds 0, minutes 0, and hours 0 in local time. \
             Use months December in years 9999. \
             Use this day rule: the first Monday of the month or \
             the third Tuesday of the month or the fourth Wednesday of the month or \
             the fifth Saturday of the month. \
             Apply the selected timezone policies to skipped or repeated local times.",
        ),
        (
            "0 0 1 * */2",
            Dialect::Vixie,
            "Match seconds 0, minutes 0, and hours 0 in local time. \
             Use any month in years 1 through 9999. \
             Require both day rules: (day 1 of the month) and \
             (Sunday or Tuesday or Thursday or Saturday). \
             Apply the selected timezone policies to skipped or repeated local times.",
        ),
    ] {
        assert_eq!(cron(source, dialect).describe().to_string(), expected);
    }
    assert_eq!(
        cron("* * * * * *", Dialect::Vixie).to_string(),
        "* * * * * *"
    );
}

#[test]
fn implicit_year_descriptions_keep_default_bounds_in_one_fragment() {
    use fmt::Write as _;

    #[derive(Default)]
    struct CountingWriter {
        text: String,
        writes: usize,
    }

    impl fmt::Write for CountingWriter {
        fn write_str(&mut self, s: &str) -> fmt::Result {
            self.writes += 1;
            self.text.push_str(s);
            Ok(())
        }
    }

    for (implicit, explicit, dialect) in [
        ("* * * * * *", "* * * * * * 1-9999", Dialect::Vixie),
        (
            "* * * * ? *",
            "* * * * ? 1970-2199",
            Dialect::AwsEventBridge,
        ),
    ] {
        let mut default_bounds = CountingWriter::default();
        let mut explicit_bounds = CountingWriter::default();
        write!(default_bounds, "{}", cron(implicit, dialect).describe()).expect("description");
        write!(explicit_bounds, "{}", cron(explicit, dialect).describe()).expect("description");
        assert_eq!(default_bounds.text, explicit_bounds.text);
        assert!(default_bounds.writes < explicit_bounds.writes);
    }
}

#[test]
fn parse_errors_explain_rejected_expressions() {
    for (text, error, message) in [
        ("*", ParseError::FieldCount, "invalid cron field count"),
        ("bad * * * *", ParseError::Syntax, "invalid cron syntax"),
        (
            "60 * * * *",
            ParseError::OutOfRange,
            "cron field value is out of range",
        ),
        (
            "0 0 ? * *",
            ParseError::DayRule,
            "invalid cron day-field combination",
        ),
        ("@never", ParseError::Macro, "unknown cron macro"),
    ] {
        let actual = Schedule::parse(text, Dialect::Vixie)
            .map_err(ParseError::without_location)
            .expect_err("invalid expression");
        assert_eq!(actual, error);
        assert_eq!(actual.to_string(), message);
        let source: &dyn error::Error = &actual;
        assert!(source.source().is_none());
    }
    for (text, dialect) in [
        ("0 0 * * 8L", Dialect::Vixie),
        ("0 0 * * 8#2", Dialect::Vixie),
        ("0 0 0 ? * 0L", Dialect::Quartz),
    ] {
        assert_eq!(
            Schedule::parse(text, dialect).map_err(ParseError::without_location),
            Err(ParseError::OutOfRange)
        );
    }
}

#[derive(Debug)]
struct IntervalBounds {
    interval: Result<(i32, i32), ResolveError>,
}

impl TimeZoneResolver for IntervalBounds {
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
        self.interval
    }
}

#[test]
fn invalid_interval_bounds_are_rejected_and_unavailable_bounds_fall_back() {
    let schedule = cron("* * * * * *", Dialect::Vixie);
    for bounds in [(1, -1), (-2, 1), (-1, 2)] {
        let zone = IntervalBounds {
            interval: Ok(bounds),
        };
        assert_eq!(
            schedule.next_after(
                Timestamp(0),
                (&zone) as &dyn TimeZoneResolver,
                Policies::default()
            ),
            Err(ResolveError::InvalidResolution)
        );
    }
    let zone = IntervalBounds {
        interval: Err(ResolveError::OutOfRange),
    };
    assert_eq!(
        schedule.next_after(
            Timestamp(0),
            (&zone) as &dyn TimeZoneResolver,
            Policies::default()
        ),
        Ok(Some(Timestamp(1)))
    );
    let mut cursor = schedule.cursor(
        Timestamp(0),
        (&zone) as &dyn TimeZoneResolver,
        Policies::default(),
    );
    let before = format!("{cursor:?}");
    assert!(before.starts_with("Cursor { schedule: Schedule"));
    assert!(before.contains("after: Timestamp(0)"));
    assert!(before.contains("policies: Policies"));
    assert!(before.contains("finished: false"));
    assert_eq!(cursor.next(), Some(Ok(Timestamp(1))));
    assert!(format!("{cursor:?}").contains("after: Timestamp(1)"));
}

#[test]
fn final_civil_second_exhausts_without_a_fixed_offset_fast_path() {
    let end = civil(9999, 12, 31, 23, 59, 59);
    let schedule = cron("* * * * * *", Dialect::Vixie);
    let zone = IntervalBounds {
        interval: Err(ResolveError::OutOfRange),
    };
    assert_eq!(
        schedule.next_after(
            Timestamp(end.unix_seconds() - 1),
            (&zone) as &dyn TimeZoneResolver,
            Policies::default()
        ),
        Ok(Some(Timestamp(end.unix_seconds())))
    );
    assert_eq!(
        schedule.next_after(
            Timestamp(end.unix_seconds()),
            (&zone) as &dyn TimeZoneResolver,
            Policies::default()
        ),
        Ok(None)
    );
}

#[test]
fn nearest_weekday_search_skips_months_without_the_target_day() {
    let schedule = cron("0 0 0 31W * ?", Dialect::Quartz);
    assert_eq!(
        schedule.next_matching(civil(2024, 4, 1, 0, 0, 0)),
        Some(civil(2024, 5, 31, 0, 0, 0))
    );
}

#[derive(Debug)]
struct BoundedWriter {
    remaining: usize,
}

impl fmt::Write for BoundedWriter {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.remaining = self.remaining.checked_sub(s.len()).ok_or(fmt::Error)?;
        Ok(())
    }
}

#[test]
fn day_wildcards_and_unspecified_months_preserve_their_distinct_logic() {
    let unrestricted = cron("0 0 0 ? * *", Dialect::Quartz);
    for day in 1..=31 {
        let local = civil(2024, 1, day, 0, 0, 0);
        assert!(unrestricted.matches(local));
        assert_eq!(unrestricted.next_matching(local), Some(local));
    }
    let conjunction = cron("0 0 1 * */2", Dialect::Vixie);
    assert!(!conjunction.matches(civil(2024, 1, 2, 0, 0, 0)));
    assert!(!conjunction.matches(civil(2024, 1, 1, 0, 0, 0)));
    assert!(conjunction.matches(civil(2024, 2, 1, 0, 0, 0)));
}

#[test]
fn formatters_forward_a_single_failed_write_even_if_later_writes_succeed() {
    use fmt::Write as _;

    struct FailOnce {
        calls: usize,
        fail_at: Option<usize>,
    }
    impl fmt::Write for FailOnce {
        fn write_str(&mut self, _: &str) -> fmt::Result {
            let call = self.calls;
            self.calls += 1;
            if self.fail_at == Some(call) {
                Err(fmt::Error)
            } else {
                Ok(())
            }
        }
    }

    for (text, dialect) in [
        ("@reboot", Dialect::Vixie),
        ("* * * * * *", Dialect::Vixie),
        ("*/2 */3 */4 */5 */2 */2", Dialect::Vixie),
        (
            "1,3 2,4 5,7 1,15 JAN,MAR MON 2024-2026,2028",
            Dialect::Vixie,
        ),
        ("0 0 0 L,L-2,LW,1W * ? 2024", Dialect::Quartz),
        ("0 0 0 ? * SUN,MONL,FRI#2", Dialect::Quartz),
    ] {
        let schedule = cron(text, dialect);
        let description = schedule.describe();
        for value in [&schedule as &dyn fmt::Display, &description] {
            let mut writer = FailOnce {
                calls: 0,
                fail_at: None,
            };
            write!(writer, "{value}").expect("successful writes");
            for fail_at in 0..writer.calls {
                let mut failing = FailOnce {
                    calls: 0,
                    fail_at: Some(fail_at),
                };
                assert_eq!(
                    write!(failing, "{value}"),
                    Err(fmt::Error),
                    "{text}/{fail_at}"
                );
            }
        }
    }
}

#[test]
fn formatters_propagate_output_failures_at_every_prefix() {
    use fmt::Write as _;

    for (text, dialect) in [
        ("@reboot", Dialect::Vixie),
        ("* * * * * *", Dialect::Vixie),
        (
            "1,3 2,4 5,7 1,15 JAN,MAR MON 2024-2026,2028",
            Dialect::Vixie,
        ),
        ("0 0 0 L,L-2,LW,1W * ? 2024", Dialect::Quartz),
        ("0 0 0 ? * SUN,MONL,FRI#2", Dialect::Quartz),
        ("0 0 */2 * */2", Dialect::Vixie),
        ("0 0 * * ? *", Dialect::AwsEventBridge),
    ] {
        let schedule = cron(text, dialect);
        let description = schedule.describe();
        for value in [&schedule as &dyn fmt::Display, &description] {
            let length = value.to_string().len();
            for remaining in 0..length {
                let mut writer = BoundedWriter { remaining };
                assert_eq!(write!(writer, "{value}"), Err(fmt::Error));
            }

            let mut writer = BoundedWriter { remaining: length };
            assert_eq!(write!(writer, "{value}"), Ok(()));
            assert_eq!(writer.remaining, 0);
        }
    }
}

#[test]
fn civil_search_exhausts_at_year_and_day_boundaries() {
    let end = civil(9999, 12, 31, 23, 59, 59);
    assert_eq!(cron("0 0 1 JAN *", Dialect::Vixie).next_matching(end), None);
    assert_eq!(cron("0 * * * * *", Dialect::Vixie).next_matching(end), None);
}

#[derive(Debug)]
struct FailedSpeculation;

impl TimeZoneResolver for FailedSpeculation {
    fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
        Utc.local_at(instant)
    }

    fn resolve(&self, _: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        Err(ResolveError::InvalidResolution)
    }

    fn offset_bounds(&self) -> (i32, i32) {
        (-1, 1)
    }
}

#[test]
fn speculative_failures_fall_back_to_exact_search() {
    let zone = IntervalBounds {
        interval: Ok((0, 0)),
    };
    let schedule = cron("* * * * * *", Dialect::Vixie);
    assert_eq!(
        schedule.next_after(
            Timestamp(i64::MIN),
            (&zone) as &dyn TimeZoneResolver,
            Policies::default()
        ),
        Ok(Some(Timestamp(civil(1, 1, 1, 0, 0, 0).unix_seconds())))
    );
    let bounded = cron("0 0 0 1 JAN ? 2024", Dialect::Quartz);
    assert_eq!(
        bounded.next_after(
            Timestamp(civil(2025, 1, 1, 0, 0, 0).unix_seconds()),
            (&zone) as &dyn TimeZoneResolver,
            Policies::default()
        ),
        Ok(None)
    );
    assert_eq!(
        schedule.next_after(
            Timestamp(0),
            (&FailedSpeculation) as &dyn TimeZoneResolver,
            Policies::default()
        ),
        Err(ResolveError::InvalidResolution)
    );
}

#[test]
fn civil_membership_rejects_each_independent_field_mismatch() {
    let schedule = Schedule::parse("7 13 19 17 MAR * 2024", Dialect::Vixie).expect("schedule");
    let matching = CivilDateTime::new(2024, 3, 17, 19, 13, 7).expect("match");
    assert!(schedule.matches(matching));
    for (year, month, day, hour, minute, second) in [
        (2025, 3, 17, 19, 13, 7),
        (2024, 4, 17, 19, 13, 7),
        (2024, 3, 18, 19, 13, 7),
        (2024, 3, 17, 20, 13, 7),
        (2024, 3, 17, 19, 14, 7),
        (2024, 3, 17, 19, 13, 8),
    ] {
        let local = CivilDateTime::new(year, month, day, hour, minute, second).expect("date");
        assert!(!schedule.matches(local), "{local}");
    }
    let monday = Schedule::parse("7 13 19 * MAR MON 2024", Dialect::Vixie).expect("schedule");
    assert!(!monday.matches(matching));
    assert!(monday.matches(matching.checked_add_seconds(86400).expect("Monday")));
}

#[test]
fn speculative_resolution_is_not_cached_across_resolver_calls() {
    use chronoweave::core::{LocalResolution, ResolveError, TimeZoneResolver};
    struct ChangingZone(Cell<usize>);
    impl TimeZoneResolver for ChangingZone {
        fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
            Utc.local_at(Timestamp(instant.0 + 3600))
        }

        fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
            let calls = self.0.get();
            self.0.set(calls + 1);
            let offset = if calls == 0 { 3600 } else { -3600 };
            Ok(LocalResolution::Unique(Timestamp(
                local.unix_seconds() - offset,
            )))
        }

        fn offset_bounds(&self) -> (i32, i32) {
            (-3600, 3600)
        }
    }
    let schedule = Schedule::parse("0 2 * * *", Dialect::Vixie).expect("schedule");
    let zone = ChangingZone(Cell::new(0));
    assert_eq!(
        schedule.next_after(Timestamp(0), &zone, Policies::default()),
        Ok(Some(Timestamp(10800))),
    );
    assert_eq!(zone.0.get(), 2);
}

#[test]
fn explicit_year_search_includes_midnight_at_the_calendar_minimum() {
    let schedule = Schedule::parse("0 0 0 1 1 ? 1", Dialect::Quartz).expect("schedule");
    let midnight = CivilDateTime::new(1, 1, 1, 0, 0, 0).expect("first midnight");
    for seconds in [3600, 86_400] {
        let start = midnight.checked_add_seconds(seconds).expect("later time");
        assert_eq!(schedule.previous_matching(start), Some(midnight));
    }
}

#[test]
fn only_exact_utc_certificates_bypass_resolution_in_both_directions() {
    struct Zone {
        bounds: (i32, i32),
        calls: Cell<usize>,
    }
    impl TimeZoneResolver for Zone {
        fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
            Utc.local_at(instant)
        }
        fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
            self.calls.set(self.calls.get() + 1);
            Utc.resolve(local)
        }
        fn offset_bounds(&self) -> (i32, i32) {
            self.bounds
        }
        fn guarantees_utc(&self) -> bool {
            true
        }
    }
    assert!(Utc.guarantees_utc());
    assert!(FixedOffset::new(0).expect("UTC").guarantees_utc());
    assert!(!FixedOffset::new(1).expect("offset").guarantees_utc());
    let schedule = Schedule::parse("* * * * * *", Dialect::Vixie).expect("schedule");
    for bounds in [(0, 0), (-1, 1)] {
        let zone = Zone {
            bounds,
            calls: Cell::new(0),
        };
        assert_eq!(
            schedule.next_after(Timestamp(0), &zone, Policies::default()),
            Ok(Some(Timestamp(1)))
        );
        assert_eq!(
            schedule.previous_before(Timestamp(0), &zone, Policies::default()),
            Ok(Some(Timestamp(-1)))
        );
        assert_eq!(zone.calls.get() == 0, bounds == (0, 0));
    }
}
