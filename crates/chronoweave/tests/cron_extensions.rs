//! Competitive cron capabilities and backwards-compatible dialect behavior.
#![cfg(feature = "cron")]
#[cfg(feature = "chrono")]
use chronoweave::chrono::ChronoResolver;
#[cfg(any(feature = "chrono", feature = "jiff"))]
use chronoweave::core::FoldPolicy;
#[cfg(feature = "jiff")]
use chronoweave::jiff::JiffResolver;
use chronoweave::{
    core::{
        CivilDateTime, FixedOffset, GapPolicy, LocalResolution, Policies, ResolveError,
        TimeZoneResolver, Timestamp, Utc,
    },
    cron::{
        CronField, Dialect, English, FieldValue, Label, Language, ParseError, Schedule,
        ScheduleBuilder, Spanish,
    },
};
#[cfg(any(feature = "jiff", feature = "chrono"))]
use std::cell::Cell;
use std::{num::NonZeroU16, ops::Bound};

fn at(year: i32, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> Timestamp {
    Timestamp(
        CivilDateTime::new(year, month, day, hour, minute, second)
            .expect("date")
            .unix_seconds(),
    )
}

#[test]
fn hashed_fields_match_independently_computed_fnv_vectors() {
    let schedule = Schedule::parse_seeded("H H H H H H", Dialect::Cronos, b"stable-job")
        .expect("hashed schedule");
    let builder = ScheduleBuilder::from_schedule(schedule.clone());
    for (field, expected) in [
        (CronField::Second, 40),
        (CronField::Minute, 11),
        (CronField::Hour, 6),
        (CronField::DayOfMonth, 22),
        (CronField::Month, 9),
        (CronField::DayOfWeek, 6),
    ] {
        assert_eq!(builder.view(field).values().collect::<Vec<_>>(), [expected]);
    }
    assert_eq!(
        schedule
            .next_after(at(2024, 1, 1, 0, 0, 0), &Utc, Policies::default())
            .expect("query"),
        Some(at(2029, 9, 22, 6, 11, 40))
    );
}

#[cfg(any(feature = "jiff", feature = "chrono"))]
fn native_timezone_queries(zone: &dyn TimeZoneResolver) {
    struct Counting<'a> {
        zone: &'a dyn TimeZoneResolver,
        calls: Cell<usize>,
    }
    impl TimeZoneResolver for Counting<'_> {
        fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
            self.zone.local_at(instant)
        }
        fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
            self.calls.set(self.calls.get() + 1);
            self.zone.resolve(local)
        }
        fn offset_bounds(&self) -> (i32, i32) {
            self.zone.offset_bounds()
        }
        fn offset_bounds_between(
            &self,
            start: Timestamp,
            end: Timestamp,
        ) -> Result<(i32, i32), ResolveError> {
            self.zone.offset_bounds_between(start, end)
        }
    }
    let counted = Counting {
        zone,
        calls: Cell::new(0),
    };
    let boundary = at(2024, 7, 1, 12, 0, 0);
    let dense = Schedule::parse("* * * * * *", Dialect::Vixie).expect("schedule");
    let policies = Policies {
        gap: GapPolicy::ShiftForward,
        fold: FoldPolicy::Both,
    };
    for step in 0..10 {
        assert_eq!(
            dense
                .next_after(Timestamp(boundary.0 + step), &counted, policies)
                .expect("forward"),
            Some(Timestamp(boundary.0 + step + 1))
        );
        assert_eq!(
            dense
                .previous_before(Timestamp(boundary.0 - step), &counted, policies)
                .expect("reverse"),
            Some(Timestamp(boundary.0 - step - 1))
        );
    }
    assert!(
        counted.calls.get() <= 40,
        "dense cron calls: {}",
        counted.calls.get()
    );
    #[cfg(feature = "rrule")]
    dense_rule_work(&counted, &counted.calls, boundary);
    let fold = Schedule::parse("30 1 * * *", Dialect::Vixie).expect("fold schedule");
    assert_eq!(
        fold.reverse_cursor(at(2024, 11, 4, 0, 0, 0), zone, policies)
            .take(3)
            .collect::<Result<Vec<_>, _>>()
            .expect("fold"),
        [
            at(2024, 11, 3, 6, 30, 0),
            at(2024, 11, 3, 5, 30, 0),
            at(2024, 11, 2, 5, 30, 0)
        ]
    );
    let gap = Schedule::parse("30 2 * * *", Dialect::Vixie).expect("gap schedule");
    assert_eq!(
        gap.reverse_cursor(at(2024, 3, 12, 0, 0, 0), zone, policies)
            .take(3)
            .collect::<Result<Vec<_>, _>>()
            .expect("gap"),
        [
            at(2024, 3, 11, 6, 30, 0),
            at(2024, 3, 10, 7, 30, 0),
            at(2024, 3, 9, 7, 30, 0)
        ]
    );
}

#[cfg(all(feature = "rrule", any(feature = "jiff", feature = "chrono")))]
fn dense_rule_work(zone: &dyn TimeZoneResolver, calls: &Cell<usize>, boundary: Timestamp) {
    use chronoweave::rrule::{Rule, Start, TimeDomain};
    calls.set(0);
    let rule = Rule::parse("FREQ=SECONDLY;COUNT=100").expect("rule");
    let start = Start::new(
        CivilDateTime::new(2024, 7, 1, 8, 0, 0).expect("date"),
        TimeDomain::Zoned,
    );
    let actual = rule
        .cursor(start, zone)
        .expect("cursor")
        .take(100)
        .map(|value| value.expect("occurrence").instant)
        .collect::<Vec<_>>();
    assert_eq!(
        actual,
        (0..100)
            .map(|step| Timestamp(boundary.0 + step))
            .collect::<Vec<_>>()
    );
    assert!(calls.get() <= 200, "dense RRULE calls: {}", calls.get());
}

#[cfg(feature = "jiff")]
#[test]
fn jiff_reverse_dst_literals_and_dense_query_work_are_exact() {
    native_timezone_queries(&JiffResolver::new("America/New_York").expect("zone"));
}

#[cfg(feature = "chrono")]
#[test]
fn chrono_reverse_dst_literals_and_dense_query_work_are_exact() {
    native_timezone_queries(&ChronoResolver::new("America/New_York").expect("zone"));
}
fn local(y: i32, m: u8, d: u8, h: u8, min: u8) -> CivilDateTime {
    CivilDateTime::new(y, m, d, h, min, 0).expect("date")
}

#[test]
fn reverse_calendar_and_clock_carries_keep_the_last_second_of_each_field() {
    for (text, boundary, expected) in [
        (
            "59 59 23 31 12 *",
            (2025, 1, 1, 0, 0, 0),
            (2024, 12, 31, 23, 59, 59),
        ),
        (
            "59 59 23 * * *",
            (2024, 1, 2, 0, 0, 0),
            (2024, 1, 1, 23, 59, 59),
        ),
        (
            "59 59 0,23 * * *",
            (2024, 1, 2, 23, 0, 0),
            (2024, 1, 2, 0, 59, 59),
        ),
        (
            "59 0,59 0 * * *",
            (2024, 1, 2, 0, 59, 0),
            (2024, 1, 2, 0, 0, 59),
        ),
        (
            "59 59 23 1 * *",
            (2024, 1, 3, 0, 0, 0),
            (2024, 1, 1, 23, 59, 59),
        ),
        (
            "59 59 23 31 * *",
            (2024, 3, 1, 0, 0, 0),
            (2024, 1, 31, 23, 59, 59),
        ),
    ] {
        let schedule = Schedule::parse(text, Dialect::Vixie).expect("schedule");
        let (year, month, day, hour, minute, second) = boundary;
        let boundary =
            CivilDateTime::new(year, month, day, hour, minute, second).expect("boundary");
        let (year, month, day, hour, minute, second) = expected;
        let expected =
            CivilDateTime::new(year, month, day, hour, minute, second).expect("expected");
        assert_eq!(
            schedule.previous_matching(boundary),
            Some(expected),
            "{text}"
        );
        assert_eq!(
            schedule
                .previous_before(
                    Timestamp(boundary.unix_seconds()),
                    &Utc,
                    Policies::default()
                )
                .expect("query"),
            Some(Timestamp(expected.unix_seconds())),
            "{text}"
        );
    }
    let dense = Schedule::parse("* * * * * *", Dialect::Vixie).expect("schedule");
    let first = at(1, 1, 1, 0, 0, 0);
    assert_eq!(
        dense
            .previous_before(first, &Utc, Policies::default())
            .expect("minimum"),
        None
    );
    assert_eq!(
        dense
            .previous_at_or_before(first, &Utc, Policies::default())
            .expect("inclusive minimum"),
        Some(first)
    );
    let boundary = at(2024, 1, 1, 0, 0, 0);
    assert_eq!(
        dense
            .previous_at_or_before(boundary, &Utc, Policies::default())
            .expect("inclusive"),
        Some(boundary)
    );
    let mut reverse = dense.between(
        (Bound::Included(boundary), Bound::Included(boundary)),
        2,
        &Utc,
        Policies::default(),
    );
    assert_eq!(reverse.next(), Some(Ok(boundary)));
    assert_eq!(reverse.next(), None);
}

#[test]
fn cron_hashes_names_ranges_and_year_wildcards_preserve_canonical_behavior() {
    assert_eq!(
        ParseError::InputTooLong.to_string(),
        "cron expression exceeds 65536 bytes"
    );
    for text in [
        "h h h h h h",
        "0,h/3 0,h/5 0,h/7 h(1-28)/3 h(1-12)/2 h(0-6)/2",
    ] {
        let lower = Schedule::parse_seeded(text, Dialect::Cronos, b"job").expect("lowercase hash");
        let upper = Schedule::parse_seeded(text.to_ascii_uppercase(), Dialect::Cronos, b"job")
            .expect("uppercase hash");
        assert_eq!(lower, upper);
        assert_eq!(
            Schedule::parse(text, Dialect::Cronos)
                .expect_err("seed required")
                .without_location(),
            ParseError::MissingSeed
        );
        for dialect in [Dialect::Vixie, Dialect::Quartz] {
            assert_eq!(
                Schedule::parse_seeded(text, dialect, b"job")
                    .expect_err("hash dialect")
                    .without_location(),
                ParseError::Unsupported
            );
        }
    }
    for text in ["0 0 0 * * * h", "0 0 0 * * * 2024,h"] {
        assert_eq!(
            Schedule::parse_seeded(text, Dialect::Cronos, b"job")
                .expect_err("no hashed years")
                .without_location(),
            ParseError::Unsupported
        );
    }
}

#[test]
fn hash_validation_preserves_field_locations_and_inclusive_range_bounds() {
    use chronoweave::core::{ParseField, ParseLocation};
    let fields = [
        ParseField::CronSecond,
        ParseField::CronMinute,
        ParseField::CronHour,
        ParseField::CronDayOfMonth,
        ParseField::CronMonth,
        ParseField::CronDayOfWeek,
        ParseField::CronYear,
    ];
    for (index, field) in fields.into_iter().enumerate() {
        for hash in ["H", "h", "1,H(1-2)", "1,h(1-2)"] {
            let mut parts = ["0", "0", "0", "1", "1", "1", "2024"];
            parts[index] = hash;
            let text = parts.join(" ");
            let offset = parts[..index].iter().map(|part| part.len() + 1).sum();
            for dialect in [Dialect::Vixie, Dialect::Quartz] {
                let error =
                    Schedule::parse_seeded(&text, dialect, b"job").expect_err("unsupported hash");
                assert_eq!(error.without_location(), ParseError::Unsupported);
                assert_eq!(error.location(), Some(ParseLocation { field, offset }));
            }
            if index == 6 {
                let error = Schedule::parse_seeded(&text, Dialect::Cronos, b"job")
                    .expect_err("unsupported year hash");
                assert_eq!(error.without_location(), ParseError::Unsupported);
                assert_eq!(error.location(), Some(ParseLocation { field, offset }));
            }
        }
    }
    for (text, expected) in [
        ("H(x-2) * * * *", ParseError::Syntax),
        ("H(1-x) * * * *", ParseError::Syntax),
        ("H(1-2)/x * * * *", ParseError::Syntax),
        ("H1-2 * * * *", ParseError::Syntax),
        ("H(0-60) * * * *", ParseError::OutOfRange),
        ("0 0 * H(0-1) *", ParseError::OutOfRange),
        ("60-0 0 * * *", ParseError::OutOfRange),
        ("0 0 0 * * * 2024-2023", ParseError::OutOfRange),
    ] {
        assert_eq!(
            Schedule::parse_seeded(text, Dialect::Cronos, b"job")
                .expect_err("invalid range")
                .without_location(),
            expected
        );
    }
    for text in ["H(2-2) * * * *", "H(2-3)/2 * * * *", "0 0 * H(1-12)/12 *"] {
        Schedule::parse_seeded(text, Dialect::Cronos, b"job").expect("inclusive width");
    }
    assert_eq!(
        Schedule::parse("0 0 0 * * 1-7", Dialect::Cronos)
            .expect("Sunday endpoint")
            .to_string(),
        "0 0 0 * * 0,1,2,3,4,5,6"
    );
}

#[test]
fn cron_names_ranges_and_year_wildcards_preserve_canonical_behavior() {
    for text in ["0 0 0 * 0-1 ?", "0 0 0 * 1-0 ?", "0 0 0 * 1-13 ?"] {
        assert_eq!(
            Schedule::parse(text, Dialect::Quartz)
                .expect_err("range bounds")
                .without_location(),
            ParseError::OutOfRange
        );
    }
    for (text, dialect, expected) in [
        (
            "0 0 0 * JAN,FEB,MAR,APR,MAY,JUN,JUL,AUG,SEP,OCT,NOV,DEC ?",
            Dialect::Quartz,
            "0 0 0 * 1,2,3,4,5,6,7,8,9,10,11,12 ?",
        ),
        (
            "0 0 0 ? * SUN,MON,TUE,WED,THU,FRI,SAT",
            Dialect::Quartz,
            "0 0 0 ? * 1,2,3,4,5,6,7",
        ),
        ("0 0 0 * * 6-2/2", Dialect::Cronos, "0 0 0 * * 1,6"),
        ("0 0 0 * * 7-2", Dialect::Cronos, "0 0 0 * * 0,1,2"),
        ("0 0 0 * * 0-7", Dialect::Cronos, "0 0 0 * * 0,1,2,3,4,5,6"),
        ("0 0 0 1 1 * */9999", Dialect::Vixie, "0 0 0 1 1 * */9999"),
        ("0 0 0 1 1 * */2", Dialect::Vixie, "0 0 0 1 1 * */2"),
        (
            "0 0 0 1 1 * */2,2",
            Dialect::Vixie,
            "0 0 0 1 1 * */9999,1-3,5,7",
        ),
        (
            "0 0 ? * MON */9999",
            Dialect::AwsEventBridge,
            "0 0 ? * 2 */9999",
        ),
        ("0 0 ? * MON */2", Dialect::AwsEventBridge, "0 0 ? * 2 */2"),
        (
            "0 0 ? * MON */2,1971-2198",
            Dialect::AwsEventBridge,
            "0 0 ? * 2 */9999,1970-2198",
        ),
        (
            "0 0 0 1 1 * */3,2-9998",
            Dialect::Vixie,
            "0 0 0 1 1 * */9999,1-9998",
        ),
    ] {
        let schedule = Schedule::parse(text, dialect).expect(text);
        if text.ends_with("*/2,2") {
            let actual = schedule.to_string();
            assert!(actual.starts_with(expected), "{actual}");
            assert_eq!(
                Schedule::parse(&actual, dialect).expect("roundtrip"),
                schedule
            );
        } else {
            assert_eq!(schedule.to_string(), expected, "{text}");
        }
    }
    for dialect in [Dialect::Vixie, Dialect::Cronos] {
        for (start, end, step, expected) in [
            (7, 2, 1, vec![0, 1, 2]),
            (6, 2, 2, vec![1, 6]),
            (0, 7, 1, vec![0, 1, 2, 3, 4, 5, 6]),
        ] {
            let mut builder = ScheduleBuilder::new(dialect);
            let result = builder.field(
                CronField::DayOfWeek,
                &[FieldValue::Range {
                    start,
                    end,
                    step: NonZeroU16::new(step).expect("step"),
                }],
            );
            if dialect == Dialect::Vixie && start > end {
                assert!(result.is_err());
            } else {
                result.expect("wrap");
                assert_eq!(
                    builder
                        .view(CronField::DayOfWeek)
                        .values()
                        .collect::<Vec<_>>(),
                    expected
                );
            }
        }
    }
}

#[test]
fn localized_descriptions_preserve_labels_names_and_complete_conditions() {
    for (label, english, spanish) in [
        (Label::Match, "Match", "Coincidir"),
        (Label::Seconds, "seconds", "segundos"),
        (Label::Minutes, "minutes", "minutos"),
        (Label::Hours, "hours", "horas"),
        (Label::Months, "months", "meses"),
        (Label::Years, "years", "años"),
        (Label::Days, "day rules", "reglas de días"),
        (Label::Any, "any", "cualquiera"),
        (Label::Or, "or", "o"),
        (Label::And, "and", "y"),
        (Label::LastDay, "last day of month", "último día del mes"),
        (
            Label::Nearest,
            "nearest weekday to day",
            "día hábil más cercano al día",
        ),
        (
            Label::LastBusinessDay,
            "last business day of month",
            "último día hábil del mes",
        ),
        (Label::Last, "last", "último"),
        (Label::Occurrence, "occurrence", "ocurrencia"),
        (Label::Of, "of", "de"),
        (
            Label::Startup,
            "Run at startup; no timed occurrences",
            "Ejecutar al iniciar; sin ocurrencias programadas",
        ),
    ] {
        assert_eq!(English.text(label), english);
        assert_eq!(Spanish.text(label), spanish);
    }
}

#[test]
fn typed_numeric_fields_enforce_bounds_wraps_steps_and_atomic_replacement() {
    for dialect in [
        Dialect::Vixie,
        Dialect::Quartz,
        Dialect::AwsEventBridge,
        Dialect::Cronos,
    ] {
        for (field, min, max) in [
            (
                CronField::Second,
                0,
                if dialect == Dialect::AwsEventBridge {
                    0
                } else {
                    59
                },
            ),
            (CronField::Minute, 0, 59),
            (CronField::Hour, 0, 23),
            (CronField::DayOfMonth, 1, 31),
            (CronField::Month, 1, 12),
            (
                CronField::DayOfWeek,
                u16::from(!matches!(dialect, Dialect::Vixie | Dialect::Cronos)),
                7,
            ),
            (
                CronField::Year,
                if dialect == Dialect::AwsEventBridge {
                    1970
                } else {
                    1
                },
                if dialect == Dialect::AwsEventBridge {
                    2199
                } else {
                    9999
                },
            ),
        ] {
            let mut builder = ScheduleBuilder::new(dialect);
            check_numeric_ranges(&mut builder, dialect, field, min, max);
            check_invalid_numeric_edits(&mut builder, field, min, max);
        }
    }
}

fn check_numeric_ranges(
    builder: &mut ScheduleBuilder,
    dialect: Dialect,
    field: CronField,
    min: u16,
    max: u16,
) {
    for value in [min, max] {
        builder
            .field(field, &[FieldValue::Value(value)])
            .expect("boundary");
        let expected = if field == CronField::DayOfWeek && value == 7 && min == 0 {
            0
        } else {
            value
        };
        assert_eq!(
            builder.view(field).values().collect::<Vec<_>>(),
            [expected],
            "{dialect:?}, {field:?}"
        );
        assert!(!builder.view(field).is_wildcard());
    }
    for (start, end) in [(min, max), (max, min), (min, min), (max, max)] {
        for step in [1, 2, 5, u16::MAX] {
            let term = FieldValue::Range {
                start,
                end,
                step: NonZeroU16::new(step).expect("step"),
            };
            let old = builder.clone();
            let result = builder.field(field, &[term]);
            let wrap = matches!(dialect, Dialect::Quartz | Dialect::Cronos)
                && matches!(
                    field,
                    CronField::Second
                        | CronField::Minute
                        | CronField::Hour
                        | CronField::Month
                        | CronField::DayOfWeek
                );
            if start > end && !wrap {
                assert_eq!(result.expect_err("no wrap"), ParseError::OutOfRange);
                assert_eq!(*builder, old);
                continue;
            }
            result.expect("range");
            let (start, end, bound) = if field == CronField::DayOfWeek && dialect == Dialect::Cronos
            {
                if start == 0 && end == 7 {
                    (0, 6, 6)
                } else {
                    (start % 7, end % 7, 6)
                }
            } else {
                (start, end, max)
            };
            let mut expected = Vec::new();
            let mut value = start;
            let mut distance = 0_u32;
            let width = u32::from(bound - min + 1);
            let span = (u32::from(end) + width - u32::from(start)) % width;
            while distance <= span {
                expected.push(if field == CronField::DayOfWeek && min == 0 {
                    value % 7
                } else {
                    value
                });
                distance += u32::from(step);
                value = min
                    + u16::try_from((u32::from(start - min) + distance) % width).expect("field");
            }
            expected.sort_unstable();
            expected.dedup();
            assert_eq!(
                builder.view(field).values().collect::<Vec<_>>(),
                expected,
                "{dialect:?}, {field:?}, {term:?}"
            );
        }
    }
}

fn check_invalid_numeric_edits(
    builder: &mut ScheduleBuilder,
    field: CronField,
    min: u16,
    max: u16,
) {
    for term in [
        FieldValue::Value(max + 1),
        FieldValue::Range {
            start: max + 1,
            end: min,
            step: NonZeroU16::MIN,
        },
        FieldValue::Range {
            start: min,
            end: max + 1,
            step: NonZeroU16::MIN,
        },
    ] {
        let old = builder.clone();
        builder.field(field, &[term]).expect_err("upper bound");
        assert_eq!(*builder, old);
    }
    if min != 0 {
        for term in [
            FieldValue::Value(min - 1),
            FieldValue::Range {
                start: min - 1,
                end: min,
                step: NonZeroU16::MIN,
            },
            FieldValue::Range {
                start: min,
                end: min - 1,
                step: NonZeroU16::MIN,
            },
        ] {
            let old = builder.clone();
            builder.field(field, &[term]).expect_err("lower bound");
            assert_eq!(*builder, old);
        }
    }
}

#[test]
fn typed_day_modifiers_retain_extremes_and_do_not_leak_into_other_fields() {
    let fields = [
        CronField::Second,
        CronField::Minute,
        CronField::Hour,
        CronField::DayOfMonth,
        CronField::Month,
        CronField::DayOfWeek,
        CronField::Year,
    ];
    for dialect in [
        Dialect::Vixie,
        Dialect::Quartz,
        Dialect::AwsEventBridge,
        Dialect::Cronos,
    ] {
        let shift = u8::from(matches!(dialect, Dialect::Quartz | Dialect::AwsEventBridge));
        let dom = [
            FieldValue::LastDay(0),
            FieldValue::LastDay(30),
            FieldValue::NearestWeekday(1),
            FieldValue::NearestWeekday(31),
            FieldValue::LastWeekday,
        ];
        let dow = [
            FieldValue::LastInWeek(shift),
            FieldValue::LastInWeek(6 + shift),
            FieldValue::NthWeekday {
                weekday: shift,
                nth: 1,
            },
            FieldValue::NthWeekday {
                weekday: 6 + shift,
                nth: 5,
            },
        ];
        for (field, modifiers) in [
            (CronField::DayOfMonth, &dom[..]),
            (CronField::DayOfWeek, &dow[..]),
        ] {
            let mut builder = ScheduleBuilder::new(dialect);
            builder.field(field, modifiers).expect("modifiers");
            assert_eq!(
                builder.view(field).modifiers().collect::<Vec<_>>(),
                modifiers
            );
            assert!(builder.view(field).values().next().is_none());
            for other in fields {
                if other != field && other != CronField::DayOfWeek {
                    assert!(
                        builder.view(other).modifiers().next().is_none(),
                        "{other:?}"
                    );
                }
            }
            builder
                .field(field, &[FieldValue::Value(u16::from(shift.max(1)))])
                .expect("replace");
            assert!(builder.view(field).modifiers().next().is_none());
            for modifier in modifiers {
                for other in fields {
                    if other != field {
                        let old = builder.clone();
                        assert_eq!(
                            builder.field(other, &[*modifier]).expect_err("misplaced"),
                            ParseError::OutOfRange
                        );
                        assert_eq!(builder, old);
                    }
                }
            }
        }
        check_invalid_day_modifiers(dialect, shift);
        check_unspecified_fields(dialect, &fields);
    }
}

#[test]
fn typed_precision_wildcard_years_and_day_validation_match_parsed_schedules() {
    for (dialect, expected) in [
        (Dialect::Vixie, "0 * * * * *"),
        (Dialect::Cronos, "0 * * * * *"),
        (Dialect::Quartz, "0 * * * * ?"),
        (Dialect::AwsEventBridge, "* * * * ? *"),
    ] {
        let mut builder = ScheduleBuilder::new(dialect);
        builder
            .field(CronField::Year, &[FieldValue::Value(2024)])
            .expect("explicit");
        builder
            .field(CronField::Year, &[FieldValue::Any])
            .expect("wildcard");
        assert!(builder.view(CronField::Year).is_wildcard());
        let actual = builder.build().expect("built");
        assert_eq!(actual.to_string(), expected);
        assert_eq!(actual, Schedule::parse(expected, dialect).expect("parsed"));
        let mut builder = ScheduleBuilder::new(dialect);
        builder
            .field(CronField::Second, &[FieldValue::Value(0)])
            .expect("seconds");
        assert_eq!(
            builder.build().expect("built"),
            Schedule::parse(expected, dialect).expect("parsed")
        );
        let mut builder = ScheduleBuilder::new(dialect);
        builder
            .field(CronField::DayOfMonth, &[FieldValue::Unspecified])
            .expect("edit");
        assert_eq!(
            builder.build().expect_err("invalid day combination"),
            ParseError::DayRule
        );
    }
    for (text, expected) in [
        (
            "0 0 * * MON",
            "Match seconds (0) minutes (0) hours (0); months (any); years (any); day rules: (any) and (Monday)",
        ),
        (
            "0 0 1 * *",
            "Match seconds (0) minutes (0) hours (0); months (any); years (any); day rules: (1) and (any)",
        ),
        (
            "0 0 1,L * *",
            "Match seconds (0) minutes (0) hours (0); months (any); years (any); day rules: (1 or last day of month) and (any)",
        ),
    ] {
        let schedule = Schedule::parse(text, Dialect::Vixie).expect("schedule");
        assert_eq!(schedule.describe_with(&English).to_string(), expected);
    }
}

fn check_invalid_day_modifiers(dialect: Dialect, shift: u8) {
    for (field, invalid) in [
        (CronField::DayOfMonth, FieldValue::LastDay(31)),
        (CronField::DayOfMonth, FieldValue::NearestWeekday(0)),
        (CronField::DayOfMonth, FieldValue::NearestWeekday(32)),
        (CronField::DayOfWeek, FieldValue::LastInWeek(8)),
        (
            CronField::DayOfWeek,
            FieldValue::NthWeekday { weekday: 8, nth: 1 },
        ),
        (
            CronField::DayOfWeek,
            FieldValue::NthWeekday { weekday: 1, nth: 0 },
        ),
        (
            CronField::DayOfWeek,
            FieldValue::NthWeekday { weekday: 1, nth: 6 },
        ),
    ] {
        let mut builder = ScheduleBuilder::new(dialect);
        let old = builder.clone();
        assert_eq!(
            builder
                .field(field, &[invalid])
                .expect_err("invalid modifier"),
            ParseError::OutOfRange
        );
        assert_eq!(builder, old);
    }
    if shift == 1 {
        for invalid in [
            FieldValue::LastInWeek(0),
            FieldValue::NthWeekday { weekday: 0, nth: 1 },
        ] {
            ScheduleBuilder::new(dialect)
                .field(CronField::DayOfWeek, &[invalid])
                .expect_err("invalid weekday");
        }
    }
}

fn check_unspecified_fields(dialect: Dialect, fields: &[CronField]) {
    for &field in fields {
        let mut builder = ScheduleBuilder::new(dialect);
        let result = builder.field(field, &[FieldValue::Unspecified]);
        if matches!(field, CronField::DayOfMonth | CronField::DayOfWeek) {
            result.expect("day field");
            assert_eq!(
                builder.view(field).modifiers().collect::<Vec<_>>(),
                [FieldValue::Unspecified]
            );
            builder
                .field(field, &[FieldValue::Value(1)])
                .expect("replace unspecified");
            assert!(builder.view(field).modifiers().next().is_none());
        } else {
            result.expect_err("only day fields can be unspecified");
        }
        builder
            .field(field, &[FieldValue::Unspecified, FieldValue::Value(1)])
            .expect_err("unspecified must be the whole field");
    }
}
#[test]
fn localized_names_and_rendered_conditions_are_exact() {
    for (index, english, spanish) in [
        (1, "January", "enero"),
        (2, "February", "febrero"),
        (3, "March", "marzo"),
        (4, "April", "abril"),
        (5, "May", "mayo"),
        (6, "June", "junio"),
        (7, "July", "julio"),
        (8, "August", "agosto"),
        (9, "September", "septiembre"),
        (10, "October", "octubre"),
        (11, "November", "noviembre"),
        (12, "December", "diciembre"),
        (0, "?", "?"),
        (13, "?", "?"),
        (255, "?", "?"),
    ] {
        assert_eq!(English.month(index), english);
        assert_eq!(Spanish.month(index), spanish);
    }
    for (index, english, spanish) in [
        (0, "Sunday", "domingo"),
        (1, "Monday", "lunes"),
        (2, "Tuesday", "martes"),
        (3, "Wednesday", "miércoles"),
        (4, "Thursday", "jueves"),
        (5, "Friday", "viernes"),
        (6, "Saturday", "sábado"),
        (7, "?", "?"),
        (255, "?", "?"),
    ] {
        assert_eq!(English.weekday(index), english);
        assert_eq!(Spanish.weekday(index), spanish);
    }
    for (text, dialect, expected) in [
        (
            "@reboot",
            Dialect::Vixie,
            "Run at startup; no timed occurrences",
        ),
        (
            "* * * * * *",
            Dialect::Vixie,
            "Match seconds (any) minutes (any) hours (any); months (any); years (any); day rules: (any) and (any)",
        ),
        (
            "0,59 0,59 0,23 1,31 1,12 0,6 1,9999",
            Dialect::Vixie,
            "Match seconds (0,59) minutes (0,59) hours (0,23); months (January,December); years (1,9999); day rules: (1,31) or (Sunday or Saturday)",
        ),
        (
            "0 0 0 L,L-30,LW,1W,31W * ?",
            Dialect::Quartz,
            "Match seconds (0) minutes (0) hours (0); months (any); years (any); day rules: last day of month or last day of month - 30 or last business day of month or nearest weekday to day 1 or nearest weekday to day 31",
        ),
        (
            "0 0 0 ? * 1,7,1L,7L,1#1,7#5",
            Dialect::Quartz,
            "Match seconds (0) minutes (0) hours (0); months (any); years (any); day rules: Sunday or last Sunday or occurrence 1 of Sunday or Saturday or last Saturday or occurrence 5 of Saturday",
        ),
        (
            "0 0 ? * * *",
            Dialect::AwsEventBridge,
            "Match seconds (0) minutes (0) hours (0); months (any); years (1970-2199); day rules: any",
        ),
    ] {
        let schedule = Schedule::parse(text, dialect).expect(text);
        assert_eq!(
            schedule.describe_with(&English).to_string(),
            expected,
            "{text}"
        );
    }
}

#[test]
fn reverse_queries_reject_invalid_bounds_and_offsets_before_returning_an_occurrence() {
    struct BadZone {
        bounds: (i32, i32),
    }
    impl TimeZoneResolver for BadZone {
        fn offset_bounds(&self) -> (i32, i32) {
            self.bounds
        }
        fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
            Utc.local_at(instant)
        }
        fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
            Ok(LocalResolution::Unique(Timestamp(local.unix_seconds() + 1)))
        }
    }
    let schedule = Schedule::parse("* * * * * *", Dialect::Vixie).expect("schedule");
    for bounds in [(1, 0), (0, 1)] {
        let zone = BadZone { bounds };
        assert_eq!(
            schedule.previous_before(at(2024, 1, 1, 0, 0, 0), &zone, Policies::default()),
            Err(ResolveError::InvalidResolution)
        );
        let mut cursor =
            schedule.reverse_cursor(at(2024, 1, 1, 0, 0, 0), &zone, Policies::default());
        assert_eq!(cursor.next(), Some(Err(ResolveError::InvalidResolution)));
        assert_eq!(cursor.next(), None);
    }
    let reboot = Schedule::parse("@reboot", Dialect::Vixie).expect("reboot");
    assert_eq!(
        reboot.previous_before(
            Timestamp(0),
            &BadZone { bounds: (1, 0) },
            Policies::default()
        ),
        Ok(None)
    );
}

#[test]
fn every_cron_field_reports_its_category_and_original_byte_position() {
    use chronoweave::core::{ParseField, ParseLocation};
    use chronoweave::cron::ParseErrorKind;
    for (text, field, offset) in [
        ("60 0 0 1 1 ? 2024", ParseField::CronSecond, 0),
        ("0 60 0 1 1 ? 2024", ParseField::CronMinute, 2),
        ("0 0 24 1 1 ? 2024", ParseField::CronHour, 4),
        ("0 0 0 32 1 ? 2024", ParseField::CronDayOfMonth, 6),
        ("0 0 0 1 13 ? 2024", ParseField::CronMonth, 8),
        ("0 0 0 1 1 8 2024", ParseField::CronDayOfWeek, 10),
        ("0 0 0 1 1 ? 10000", ParseField::CronYear, 12),
    ] {
        let error = Schedule::parse(text, Dialect::Quartz).expect_err("bad field");
        assert_eq!(error.kind(), ParseErrorKind::OutOfRange, "{text}");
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
        assert_ne!(error, error.without_location());
    }
    for (text, kind, offset) in [
        ("  @unknown  ", ParseErrorKind::Macro, 2),
        ("* *", ParseErrorKind::FieldCount, 3),
        ("0 0 * * 月", ParseErrorKind::Syntax, 8),
    ] {
        let error = Schedule::parse(text, Dialect::Vixie).expect_err("bad expression");
        assert_eq!(error.kind(), kind);
        assert_eq!(
            error.location(),
            Some(ParseLocation {
                field: ParseField::Expression,
                offset,
            })
        );
    }
    for (text, dialect, offset) in [
        ("0 0 0 1 1 MON", Dialect::Quartz, 10),
        ("0 0 0 ? * ?", Dialect::Quartz, 10),
        ("0 0 ? * MON", Dialect::Vixie, 8),
    ] {
        let error = Schedule::parse(text, dialect).expect_err("invalid day combination");
        assert_eq!(error.without_location(), ParseError::DayRule);
        assert_eq!(
            error.location(),
            Some(ParseLocation {
                field: ParseField::CronDayOfWeek,
                offset
            })
        );
    }
}

#[test]
fn startup_builders_reject_field_edits_and_year_views_retain_wildcard_terms() {
    for dialect in [
        Dialect::Vixie,
        Dialect::Quartz,
        Dialect::AwsEventBridge,
        Dialect::Cronos,
    ] {
        let mut startup = ScheduleBuilder::startup(dialect);
        let error = startup
            .field(CronField::Minute, &[FieldValue::Value(15)])
            .expect_err("startup has no fields");
        assert_eq!(error, ParseError::Unsupported);
        assert_eq!(error.to_string(), "unsupported cron dialect extension");
        assert!(startup.build().expect("unchanged startup").is_reboot());
    }
    for years in ["*/2", "*/2,2025"] {
        let schedule = Schedule::parse(format!("0 0 ? * MON {years}"), Dialect::AwsEventBridge)
            .expect("AWS year wildcard");
        assert_eq!(
            Schedule::parse(schedule.to_string(), Dialect::AwsEventBridge)
                .expect("canonical AWS years"),
            schedule
        );
    }
    for (text, wildcard) in [
        ("*/2", true),
        ("*,2024", true),
        ("*/3,2024", true),
        ("2024-2030/2", false),
    ] {
        let schedule =
            Schedule::parse(format!("0 0 0 1 1 ? {text}"), Dialect::Quartz).expect("year field");
        assert_eq!(
            Schedule::parse(schedule.to_string(), Dialect::Quartz).expect("canonical years"),
            schedule
        );
        assert_eq!(
            ScheduleBuilder::from_schedule(schedule)
                .view(CronField::Year)
                .is_wildcard(),
            wildcard
        );
    }
    let mut builder = ScheduleBuilder::new(Dialect::Vixie);
    builder
        .field(
            CronField::Year,
            &[FieldValue::Every(NonZeroU16::new(2).expect("step"))],
        )
        .expect("stepped years");
    assert!(builder.view(CronField::Year).is_wildcard());
}

#[test]
fn reverse_equals_reversed_bounded_forward_streams() {
    for (text, dialect) in [
        ("0 9 * * MON-FRI", Dialect::Vixie),
        ("0 0 0 L * ?", Dialect::Quartz),
        ("0 0 0 29 FEB ?", Dialect::Quartz),
        ("0 0 13 * FRI", Dialect::Cronos),
        ("0 9 ? * MON 2024", Dialect::AwsEventBridge),
    ] {
        let schedule = Schedule::parse(text, dialect).expect("schedule");
        for offset in [0, 19_800, -14_400] {
            let zone = FixedOffset::new(offset).expect("offset");
            let from = at(2023, 1, 1, 0, 0, 0);
            let to = at(2025, 1, 1, 0, 0, 0);
            let expected: Vec<_> = schedule
                .between(
                    (Bound::Included(from), Bound::Excluded(to)),
                    2000,
                    &zone as &dyn TimeZoneResolver,
                    Policies::default(),
                )
                .collect::<Result<_, _>>()
                .expect("forward");
            let actual: Vec<_> = schedule
                .reverse_cursor(to, &zone as &dyn TimeZoneResolver, Policies::default())
                .take_while(|v| v.as_ref().is_ok_and(|t| *t >= from))
                .collect::<Result<_, _>>()
                .expect("reverse");
            assert_eq!(
                actual,
                expected.into_iter().rev().collect::<Vec<_>>(),
                "{text} offset {offset}"
            );
        }
    }
}
#[test]
fn reverse_boundaries_sparse_years_and_fusion() {
    let s = Schedule::parse("0 0 0 29 FEB * 2000,2400", Dialect::Vixie).expect("schedule");
    let t = at(2400, 2, 29, 0, 0, 0);
    assert_eq!(
        s.previous_at_or_before(t, &Utc as &dyn TimeZoneResolver, Policies::default())
            .expect("query"),
        Some(t)
    );
    assert_eq!(
        s.previous_before(t, &Utc as &dyn TimeZoneResolver, Policies::default())
            .expect("query"),
        Some(at(2000, 2, 29, 0, 0, 0))
    );
    let values: Vec<_> = s
        .reverse_cursor_inclusive(t, &Utc as &dyn TimeZoneResolver, Policies::default())
        .collect::<Result<_, _>>()
        .expect("cursor");
    assert_eq!(values, [t, at(2000, 2, 29, 0, 0, 0)]);
    let all = Schedule::parse("* * * * * *", Dialect::Vixie).expect("schedule");
    let first = at(1, 1, 1, 0, 0, 0);
    assert_eq!(
        all.previous_before(first, &Utc as &dyn TimeZoneResolver, Policies::default())
            .expect("query"),
        None
    );
    assert_eq!(
        all.previous_before(
            Timestamp(i64::MIN),
            &Utc as &dyn TimeZoneResolver,
            Policies::default()
        )
        .expect("query"),
        None
    );
    assert_eq!(
        all.previous_at_or_before(
            Timestamp(i64::MAX),
            &Utc as &dyn TimeZoneResolver,
            Policies::default()
        )
        .expect("query"),
        Some(at(9999, 12, 31, 23, 59, 59))
    );
    let impossible = Schedule::parse("0 0 30 FEB *", Dialect::Vixie).expect("schedule");
    assert_eq!(impossible.previous_matching(local(2024, 1, 1, 0, 0)), None);
    let mut cursor = all.reverse_cursor(
        at(2024, 1, 1, 0, 0, 0),
        &Broken as &dyn TimeZoneResolver,
        Policies::default(),
    );
    assert_eq!(cursor.next(), Some(Err(ResolveError::OutOfRange)));
    assert_eq!(cursor.next(), None);
    assert_eq!(cursor.next(), None);
}

#[test]
fn nonleap_february_discards_out_of_month_days_before_jumping_to_the_next_year() {
    let schedule = Schedule::parse("0 0 0 29 FEB *", Dialect::Vixie).expect("leap schedule");
    assert_eq!(
        schedule.next_matching(local(2023, 2, 28, 0, 0)),
        Some(local(2024, 2, 29, 0, 0))
    );
    assert_eq!(
        schedule.previous_matching(local(2023, 2, 28, 0, 0)),
        Some(local(2020, 2, 29, 0, 0))
    );
}

#[test]
fn reverse_hour_carries_do_not_reuse_the_initial_second_limit() {
    let schedule = Schedule::parse("40 12 1-3 * * *", Dialect::Vixie).expect("schedule");
    let before = CivilDateTime::new(2024, 1, 2, 3, 12, 5).expect("boundary");
    let expected = CivilDateTime::new(2024, 1, 2, 2, 12, 40).expect("previous hour");
    assert_eq!(schedule.previous_matching(before), Some(expected));
    assert_eq!(
        schedule
            .previous_before(Timestamp(before.unix_seconds()), &Utc, Policies::default())
            .expect("query"),
        Some(Timestamp(expected.unix_seconds()))
    );
}

#[test]
fn impossible_schedules_still_reject_invalid_timezone_bounds_in_both_directions() {
    struct BadBounds;
    impl TimeZoneResolver for BadBounds {
        fn offset_bounds(&self) -> (i32, i32) {
            (1, 0)
        }
        fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
            Utc.local_at(instant)
        }
        fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
            Utc.resolve(local)
        }
    }
    let schedule = Schedule::parse("0 0 30 FEB *", Dialect::Vixie).expect("impossible");
    assert_eq!(
        schedule.next_after(Timestamp(0), &BadBounds, Policies::default()),
        Err(ResolveError::InvalidResolution)
    );
    assert_eq!(
        schedule.previous_before(Timestamp(0), &BadBounds, Policies::default()),
        Err(ResolveError::InvalidResolution)
    );
}

#[test]
fn reverse_shifted_gaps_keep_the_lookback_before_a_half_hour_transition() {
    struct HalfHourGap(Timestamp);
    impl TimeZoneResolver for HalfHourGap {
        fn offset_bounds(&self) -> (i32, i32) {
            (0, 1800)
        }
        fn offset_bounds_between(
            &self,
            start: Timestamp,
            end: Timestamp,
        ) -> Result<(i32, i32), ResolveError> {
            Ok(if end < self.0 {
                (0, 0)
            } else if start >= self.0 {
                (1800, 1800)
            } else {
                (0, 1800)
            })
        }
        fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
            Utc.local_at(Timestamp(
                instant.0 + if instant >= self.0 { 1800 } else { 0 },
            ))
        }
        fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
            let wall = Timestamp(local.unix_seconds());
            Ok(if wall >= self.0 && wall.0 < self.0.0 + 1800 {
                LocalResolution::Gap {
                    before: Timestamp(self.0.0 - 1),
                    after: self.0,
                }
            } else {
                LocalResolution::Unique(Timestamp(
                    wall.0 - if wall.0 >= self.0.0 + 1800 { 1800 } else { 0 },
                ))
            })
        }
    }
    let transition = at(2024, 1, 2, 2, 0, 0);
    let zone = HalfHourGap(transition);
    let before = at(2024, 1, 2, 2, 25, 0);
    let schedule = Schedule::parse("0 20,40 2 * * *", Dialect::Vixie).expect("schedule");
    for (gap, minute) in [
        (GapPolicy::Skip, 10),
        (GapPolicy::ClampForward, 10),
        (GapPolicy::ShiftForward, 20),
    ] {
        assert_eq!(
            schedule
                .previous_before(
                    before,
                    &zone,
                    Policies {
                        gap,
                        ..Policies::default()
                    }
                )
                .expect("reverse"),
            Some(at(2024, 1, 2, 2, minute, 0)),
            "{gap:?}"
        );
    }
}
#[derive(Debug)]
struct Broken;
impl TimeZoneResolver for Broken {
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
fn bounded_cron_endpoints_limits_empty_windows_and_errors() {
    let s = Schedule::parse("* * * * * *", Dialect::Vixie).expect("schedule");
    let t = at(2024, 1, 1, 0, 0, 0);
    for (lower, upper, expected) in [
        (
            Bound::Included(t),
            Bound::Included(Timestamp(t.0 + 2)),
            vec![t, Timestamp(t.0 + 1), Timestamp(t.0 + 2)],
        ),
        (
            Bound::Excluded(t),
            Bound::Excluded(Timestamp(t.0 + 2)),
            vec![Timestamp(t.0 + 1)],
        ),
        (Bound::Included(t), Bound::Included(t), vec![t]),
        (Bound::Excluded(t), Bound::Included(t), vec![]),
        (
            Bound::Included(Timestamp(t.0 + 1)),
            Bound::Included(t),
            vec![],
        ),
    ] {
        assert_eq!(
            s.between(
                (lower, upper),
                10,
                &Utc as &dyn TimeZoneResolver,
                Policies::default()
            )
            .collect::<Result<Vec<_>, _>>()
            .expect("window"),
            expected
        );
    }
    assert_eq!(
        s.between(
            (Bound::Included(t), Bound::Unbounded),
            2,
            &Utc as &dyn TimeZoneResolver,
            Policies::default()
        )
        .count(),
        2
    );
    assert_eq!(
        s.between(.., 0, &Broken as &dyn TimeZoneResolver, Policies::default())
            .next(),
        None
    );
    let mut w = s.between(
        (Bound::Included(t), Bound::Unbounded),
        5,
        &Broken as &dyn TimeZoneResolver,
        Policies::default(),
    );
    assert_eq!(w.next(), Some(Err(ResolveError::OutOfRange)));
    assert_eq!(w.next(), None);
}
#[test]
fn conjunction_and_wrapping_are_explicit() {
    let cronos = Schedule::parse("0 0 13 * FRI", Dialect::Cronos).expect("cronos");
    let vixie = Schedule::parse("0 0 13 * FRI", Dialect::Vixie).expect("vixie");
    for (date, intersection) in [
        (local(2024, 9, 13, 0, 0), true),
        (local(2024, 9, 6, 0, 0), false),
        (local(2024, 8, 13, 0, 0), false),
    ] {
        assert_eq!(cronos.matches(date), intersection);
        assert!(vixie.matches(date));
    }
    assert_eq!(
        Schedule::parse("0 0 ? * FRI", Dialect::Cronos).map_err(ParseError::without_location),
        Err(ParseError::DayRule)
    );
    for (wrapped, list, dialect) in [
        (
            "0 0 23-1/2 ? DEC-FEB FRI-MON",
            "0 0 23,1 ? DEC,JAN,FEB FRI,SAT,SUN,MON",
            Dialect::Quartz,
        ),
        (
            "0 23-1 * DEC-FEB FRI-MON/2",
            "0 23,0,1 * DEC,JAN,FEB FRI,SUN",
            Dialect::Cronos,
        ),
        ("58-2/2 0 0 * * *", "0,2,58 0 0 * * *", Dialect::Cronos),
    ] {
        let a = Schedule::parse(wrapped, dialect).expect("wrap");
        let b = Schedule::parse(list, dialect).expect("list");
        assert_eq!(a, b);
        assert_eq!(
            Schedule::parse(a.to_string(), dialect).expect("roundtrip"),
            a
        );
    }
    for d in [Dialect::Vixie, Dialect::AwsEventBridge] {
        let text = if d == Dialect::Vixie {
            "0 23-1 * * *"
        } else {
            "0 23-1 ? * * 2024"
        };
        assert_eq!(
            Schedule::parse(text, d).map_err(ParseError::without_location),
            Err(ParseError::OutOfRange)
        );
    }
    assert_eq!(
        Schedule::parse("0 0 31-1 * *", Dialect::Cronos).map_err(ParseError::without_location),
        Err(ParseError::OutOfRange)
    );
}
#[test]
fn hashes_are_repeatable_bounded_and_compiled_only_once() {
    let text = "H H H H H";
    let a = Schedule::parse_seeded(text, Dialect::Cronos, b"invoice").expect("hashes");
    assert_eq!(
        a,
        Schedule::parse_seeded(text, Dialect::Cronos, b"invoice").expect("repeat")
    );
    assert_ne!(
        a,
        Schedule::parse_seeded(text, Dialect::Cronos, b"other").expect("different seed")
    );
    let values: Vec<u16> = a
        .to_string()
        .split_whitespace()
        .map(|n| n.parse().expect("numeric"))
        .collect();
    assert!(
        values[0] < 60
            && values[1] < 24
            && (1..=28).contains(&values[2])
            && (1..=12).contains(&values[3])
            && values[4] < 7
    );
    let stepped =
        Schedule::parse_seeded("H(10-29)/5 * * * *", Dialect::Cronos, b"invoice").expect("step");
    let minute: Vec<u8> = stepped
        .to_string()
        .split_whitespace()
        .next()
        .expect("minute")
        .split(',')
        .map(|n| n.parse().expect("number"))
        .collect();
    assert_eq!(minute.len(), 4);
    assert!((10..=14).contains(&minute[0]));
    assert!(minute.windows(2).all(|v| v[1] - v[0] == 5));
    assert_eq!(
        Schedule::parse(text, Dialect::Cronos).map_err(ParseError::without_location),
        Err(ParseError::MissingSeed)
    );
    assert_eq!(
        Schedule::parse_seeded(text, Dialect::Vixie, b"x").map_err(ParseError::without_location),
        Err(ParseError::Unsupported)
    );
    for (bad, expected) in [
        ("H/0 * * * *", ParseError::OutOfRange),
        ("H(20-10) * * * *", ParseError::OutOfRange),
        ("H/61 * * * *", ParseError::OutOfRange),
        ("H()/2 * * * *", ParseError::Syntax),
        ("H(0-59)/2/3 * * * *", ParseError::Syntax),
    ] {
        assert_eq!(
            Schedule::parse_seeded(bad, Dialect::Cronos, b"x")
                .expect_err("invalid hash")
                .without_location(),
            expected,
            "{bad}"
        );
    }
    for d in [
        Dialect::Vixie,
        Dialect::Quartz,
        Dialect::AwsEventBridge,
        Dialect::Cronos,
    ] {
        assert_eq!(
            Schedule::parse_seeded("@daily", d, b"x").expect("macro"),
            Schedule::parse("@daily", d).expect("macro")
        );
    }
}
#[test]
fn typed_cron_builders_preserve_masks_modifiers_and_validation() {
    let mut b = ScheduleBuilder::new(Dialect::Cronos);
    b.field(CronField::Minute, &[FieldValue::Value(0)])
        .expect("minute");
    b.field(CronField::Hour, &[FieldValue::Value(9)])
        .expect("hour");
    b.field(CronField::DayOfMonth, &[FieldValue::Value(13)])
        .expect("day");
    b.field(CronField::DayOfWeek, &[FieldValue::Value(5)])
        .expect("weekday");
    assert_eq!(b.view(CronField::Hour).values().collect::<Vec<_>>(), [9]);
    assert!(b.view(CronField::Month).is_wildcard());
    assert_eq!(
        b.clone().build().expect("typed"),
        Schedule::parse("0 9 13 * FRI", Dialect::Cronos).expect("parsed")
    );
    b.field(CronField::Hour, &[FieldValue::Value(24)])
        .expect_err("invalid input");
    assert_eq!(b.view(CronField::Hour).values().collect::<Vec<_>>(), [9]);
    let mut q = ScheduleBuilder::new(Dialect::Quartz);
    q.field(
        CronField::DayOfMonth,
        &[
            FieldValue::LastDay(2),
            FieldValue::LastWeekday,
            FieldValue::NearestWeekday(15),
        ],
    )
    .expect("modifiers");
    assert!(
        q.view(CronField::DayOfMonth)
            .modifiers()
            .any(|v| v == FieldValue::NearestWeekday(15))
    );
    assert_eq!(
        q.build().expect("typed"),
        Schedule::parse("0 * * L-2,LW,15W * ?", Dialect::Quartz).expect("parsed")
    );
    let mut q = ScheduleBuilder::new(Dialect::Quartz);
    q.field(CronField::DayOfMonth, &[FieldValue::Unspecified])
        .expect("unspecified");
    q.field(
        CronField::DayOfWeek,
        &[
            FieldValue::LastInWeek(6),
            FieldValue::NthWeekday { weekday: 2, nth: 3 },
        ],
    )
    .expect("week");
    assert_eq!(q.view(CronField::DayOfWeek).modifiers().count(), 2);
    assert_eq!(
        q.build().expect("typed"),
        Schedule::parse("0 * * ? * 6L,2#3", Dialect::Quartz).expect("parsed")
    );
    let mut w = ScheduleBuilder::new(Dialect::Cronos);
    w.field(
        CronField::Hour,
        &[FieldValue::Range {
            start: 23,
            end: 1,
            step: NonZeroU16::new(2).expect("step"),
        }],
    )
    .expect("wrap");
    assert_eq!(
        w.view(CronField::Hour).values().collect::<Vec<_>>(),
        [1, 23]
    );
    let mut aws = ScheduleBuilder::new(Dialect::AwsEventBridge);
    aws.field(CronField::Second, &[FieldValue::Any])
        .expect_err("invalid input");
    assert_eq!(
        aws.build().expect("aws"),
        Schedule::parse("* * * * ? *", Dialect::AwsEventBridge).expect("parsed")
    );
}
#[test]
fn descriptions_use_semantic_language_providers_and_keep_english_default() {
    let s = Schedule::parse("0 9 13 * FRI", Dialect::Cronos).expect("schedule");
    assert_eq!(
        s.describe_with(&English as &dyn Language).to_string(),
        "Match seconds (0) minutes (0) hours (9); months (any); years (any); day rules: (13) and (Friday)"
    );
    assert_eq!(
        s.describe_with(&Spanish as &dyn Language).to_string(),
        "Coincidir segundos (0) minutos (0) horas (9); meses (cualquiera); años (cualquiera); reglas de días: (13) y (viernes)"
    );
    assert!(s.describe().to_string().contains("Require both day rules"));
    let v = Schedule::parse("0 9 13 * FRI", Dialect::Vixie).expect("vixie");
    assert!(
        v.describe_with(&Spanish as &dyn Language)
            .to_string()
            .contains("(13) o (viernes)")
    );
    let q = Schedule::parse("0 0 0 L-2,LW,15W JAN ?", Dialect::Quartz).expect("quartz");
    let description = q.describe_with(&Spanish as &dyn Language).to_string();
    assert!(description.contains("enero"));
    assert!(description.contains("último día del mes - 2"));
    assert!(description.contains("último día hábil del mes"));
    assert!(description.contains("día hábil más cercano al día 15"));
    assert_eq!(Spanish.text(Label::And), "y");
    assert_eq!(
        Schedule::parse("@reboot", Dialect::Vixie)
            .expect("reboot")
            .describe_with(&Spanish as &dyn Language)
            .to_string(),
        "Ejecutar al iniciar; sin ocurrencias programadas"
    );
}
#[cfg(feature = "chrono")]
#[test]
fn reverse_dst_policies_match_forward_instants_and_deduplicate_collisions() {
    let zone = ChronoResolver::new("America/New_York").expect("zone");
    for (text, from, to) in [
        (
            "0 */15 * * * *",
            at(2024, 11, 3, 4, 59, 0),
            at(2024, 11, 3, 7, 1, 0),
        ),
        (
            "0 0,15,30,45 2,3 * * *",
            at(2024, 3, 10, 5, 0, 0),
            at(2024, 3, 10, 9, 0, 0),
        ),
    ] {
        let s = Schedule::parse(text, Dialect::Vixie).expect("schedule");
        for gap in [
            GapPolicy::Skip,
            GapPolicy::ClampForward,
            GapPolicy::ShiftForward,
        ] {
            for fold in [FoldPolicy::Earlier, FoldPolicy::Later, FoldPolicy::Both] {
                let policies = Policies { gap, fold };
                let forward: Vec<_> = s
                    .between(
                        (Bound::Included(from), Bound::Excluded(to)),
                        100,
                        &zone as &dyn TimeZoneResolver,
                        policies,
                    )
                    .collect::<Result<_, _>>()
                    .expect("forward");
                let reverse: Vec<_> = s
                    .reverse_cursor(to, &zone as &dyn TimeZoneResolver, policies)
                    .take_while(|v| v.as_ref().is_ok_and(|t| *t >= from))
                    .collect::<Result<_, _>>()
                    .expect("reverse");
                assert_eq!(
                    reverse,
                    forward.into_iter().rev().collect::<Vec<_>>(),
                    "{text} {policies:?}"
                );
                assert!(reverse.windows(2).all(|v| v[0] > v[1]));
            }
        }
    }
}

#[test]
fn typed_field_editing_covers_precision_years_and_wildcard_provenance() {
    let step = NonZeroU16::new(2).expect("step");
    let mut b = ScheduleBuilder::new(Dialect::Vixie);
    b.field(CronField::Second, &[FieldValue::Value(45)])
        .expect("seconds");
    b.field(CronField::Minute, &[FieldValue::Every(step)])
        .expect("minutes");
    b.field(CronField::Hour, &[FieldValue::Value(13)])
        .expect("hour");
    b.field(CronField::Month, &[FieldValue::Value(2)])
        .expect("month");
    b.field(
        CronField::Year,
        &[FieldValue::Value(2024), FieldValue::Value(2028)],
    )
    .expect("years");
    assert_eq!(
        b.view(CronField::Year).values().collect::<Vec<_>>(),
        [2024, 2028]
    );
    assert!(!b.view(CronField::Year).is_wildcard());
    assert!(b.view(CronField::Minute).is_wildcard());
    assert_eq!(
        b.build().expect("build"),
        Schedule::parse("45 */2 13 * FEB * 2024,2028", Dialect::Vixie).expect("parse")
    );
    let mut b = ScheduleBuilder::new(Dialect::Vixie);
    b.field(CronField::Year, &[FieldValue::Any, FieldValue::Value(2024)])
        .expect("year list");
    let parsed = Schedule::parse("0 * * * * * *,2024", Dialect::Vixie).expect("parse");
    assert_eq!(b.build().expect("build"), parsed);
    let mut b = ScheduleBuilder::from_schedule(parsed);
    b.field(CronField::Year, &[FieldValue::Any])
        .expect("wildcard years");
    assert!(b.view(CronField::Year).is_wildcard());
    assert_eq!(b.view(CronField::Year).values().count(), 9999);
    let startup = ScheduleBuilder::startup(Dialect::Cronos)
        .build()
        .expect("startup");
    assert!(startup.is_reboot());
    assert_eq!(startup.previous_matching(local(2024, 1, 1, 0, 0)), None);
    assert_eq!(
        startup
            .previous_before(
                at(2024, 1, 1, 0, 0, 0),
                &Broken as &dyn TimeZoneResolver,
                Policies::default()
            )
            .expect("reboot"),
        None
    );
    let mut b = ScheduleBuilder::new(Dialect::Quartz);
    b.field(CronField::DayOfMonth, &[FieldValue::Unspecified])
        .expect("day");
    assert_eq!(
        b.view(CronField::DayOfMonth)
            .modifiers()
            .collect::<Vec<_>>(),
        [FieldValue::Unspecified]
    );
    b.field(CronField::DayOfWeek, &[FieldValue::Value(7)])
        .expect("week");
    assert_eq!(
        b.view(CronField::DayOfWeek).values().collect::<Vec<_>>(),
        [7]
    );
    for (field, values) in [
        (CronField::Month, vec![]),
        (CronField::Month, vec![FieldValue::Value(0)]),
        (
            CronField::Year,
            vec![FieldValue::Range {
                start: 2025,
                end: 2024,
                step,
            }],
        ),
        (CronField::Hour, vec![FieldValue::LastDay(0)]),
        (
            CronField::DayOfMonth,
            vec![FieldValue::Unspecified, FieldValue::Value(1)],
        ),
    ] {
        b.field(field, &values).expect_err("invalid field");
    }
    let mut aws = ScheduleBuilder::new(Dialect::AwsEventBridge);
    aws.field(CronField::Second, &[FieldValue::Value(0)])
        .expect("zero seconds");
    aws.field(CronField::Year, &[FieldValue::Value(2024)])
        .expect("year");
    assert_eq!(
        aws.build().expect("build"),
        Schedule::parse("* * * * ? 2024", Dialect::AwsEventBridge).expect("parse")
    );
}

#[derive(Debug)]
struct Bounded {
    bounds: (i32, i32),
    offset: i64,
}
impl TimeZoneResolver for Bounded {
    fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
        Utc.local_at(instant)
    }
    fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        Ok(LocalResolution::Unique(Timestamp(
            local.unix_seconds() - self.offset,
        )))
    }
    fn offset_bounds(&self) -> (i32, i32) {
        self.bounds
    }
    fn offset_bounds_between(
        &self,
        _start: Timestamp,
        _end: Timestamp,
    ) -> Result<(i32, i32), ResolveError> {
        Err(ResolveError::OutOfRange)
    }
}
#[test]
fn reverse_search_falls_back_when_a_valid_resolver_has_no_interval_certificate() {
    let every_second = Schedule::parse("* * * * * *", Dialect::Vixie).expect("schedule");
    let before = at(2024, 1, 2, 0, 0, 0);
    assert_eq!(
        every_second.previous_before(
            before,
            &Bounded {
                bounds: (-3600, 3600),
                offset: 0,
            } as &dyn TimeZoneResolver,
            Policies::default(),
        ),
        Ok(Some(Timestamp(before.0 - 1)))
    );
}

#[test]
fn reverse_clock_carries_and_resolver_boundaries_are_exact() {
    let s = Schedule::parse("45 0 13 * * *", Dialect::Vixie).expect("schedule");
    assert_eq!(
        s.previous_before(
            at(2024, 1, 2, 13, 0, 45),
            &Utc as &dyn TimeZoneResolver,
            Policies::default()
        )
        .expect("previous"),
        Some(at(2024, 1, 1, 13, 0, 45))
    );
    let s = Schedule::parse("45 0,30 12,13 * * *", Dialect::Vixie).expect("schedule");
    assert_eq!(
        s.previous_before(
            at(2024, 1, 2, 13, 30, 45),
            &Utc as &dyn TimeZoneResolver,
            Policies::default()
        )
        .expect("previous"),
        Some(at(2024, 1, 2, 13, 0, 45))
    );
    assert_eq!(
        s.previous_before(
            at(2024, 1, 2, 13, 0, 45),
            &Utc as &dyn TimeZoneResolver,
            Policies::default()
        )
        .expect("previous"),
        Some(at(2024, 1, 2, 12, 30, 45))
    );
    let aws = Schedule::parse("0 0 ? JAN MON *", Dialect::AwsEventBridge).expect("aws");
    assert!(
        aws.previous_before(
            at(9999, 12, 31, 0, 0, 0),
            &Utc as &dyn TimeZoneResolver,
            Policies::default()
        )
        .expect("sparse year")
        .expect("result")
        .0 < at(2200, 1, 1, 0, 0, 0).0
    );
    let day = Schedule::parse("0 0 0 * * *", Dialect::Vixie).expect("schedule");
    assert_eq!(
        day.previous_before(
            at(1, 1, 1, 0, 0, 0),
            &Bounded {
                bounds: (-3600, 3600),
                offset: 0
            } as &dyn TimeZoneResolver,
            Policies::default()
        )
        .expect("minimum"),
        None
    );
    for zone in [
        Bounded {
            bounds: (1, 0),
            offset: 0,
        },
        Bounded {
            bounds: (0, 3600),
            offset: 7200,
        },
    ] {
        assert_eq!(
            day.previous_before(
                at(2024, 1, 1, 0, 0, 0),
                &zone as &dyn TimeZoneResolver,
                Policies::default()
            ),
            Err(ResolveError::InvalidResolution)
        );
    }
    let mut reverse = day.reverse_cursor(
        at(2024, 1, 1, 0, 0, 0),
        &Broken as &dyn TimeZoneResolver,
        Policies::default(),
    );
    assert_eq!(reverse.next(), Some(Err(ResolveError::OutOfRange)));
    assert!(format!("{reverse:?}").contains("done: true"));
    let mut window = day.between(.., 1, &Utc as &dyn TimeZoneResolver, Policies::default());
    assert_eq!(window.next(), Some(Ok(at(1, 1, 1, 0, 0, 0))));
    assert!(format!("{window:?}").contains("remaining: 0"));
    let missing = Schedule::parse("H * * * *", Dialect::Cronos)
        .map_err(ParseError::without_location)
        .expect_err("seed");
    assert!(missing.to_string().contains("seed"));
    let unsupported = Schedule::parse_seeded("0 0 0 * * * H", Dialect::Cronos, b"x")
        .map_err(ParseError::without_location)
        .expect_err("year hash");
    assert!(unsupported.to_string().contains("dialect"));
}

#[test]
fn localized_descriptions_preserve_all_modifiers_and_explicit_years() {
    let month =
        Schedule::parse("0 0 0 1,L,L-2,LW,15W JAN,FEB ?", Dialect::Quartz).expect("month rules");
    let week = Schedule::parse("0 0 0 ? DEC MON,5L,2#3 2024", Dialect::Quartz).expect("week rules");
    for language in [&English as &dyn Language, &Spanish as &dyn Language] {
        let text = month.describe_with(language).to_string();
        assert!(text.contains("15"));
        assert!(text.contains(" - 2"));
        let text = week.describe_with(language).to_string();
        assert!(text.contains("2024"));
        assert!(text.contains('3'));
        assert_ne!(format!("{:?}", week.describe_with(language)), "");
        let startup = Schedule::parse("@reboot", Dialect::Vixie).expect("startup");
        assert_ne!(startup.describe_with(language).to_string(), "");
        let any = Schedule::parse("0 0 * * *", Dialect::Vixie).expect("any");
        assert!(
            any.describe_with(language)
                .to_string()
                .contains(language.text(Label::Any))
        );
        let aws = Schedule::parse("0 9 ? * MON *", Dialect::AwsEventBridge).expect("aws");
        assert!(
            aws.describe_with(language)
                .to_string()
                .contains("1970-2199")
        );
    }
}

#[test]
fn typed_day_aliases_and_unspecified_fields_are_rebuildable() {
    let mut b = ScheduleBuilder::new(Dialect::Cronos);
    b.field(
        CronField::DayOfWeek,
        &[FieldValue::Range {
            start: 0,
            end: 7,
            step: NonZeroU16::new(1).expect("step"),
        }],
    )
    .expect("all weekdays");
    assert_eq!(
        b.build().expect("build"),
        Schedule::parse("* * * * 0-7", Dialect::Cronos).expect("parse")
    );
    let parsed = Schedule::parse("0 * * 1,15 * ?", Dialect::Quartz).expect("parse");
    let mut b = ScheduleBuilder::from_schedule(parsed.clone());
    for field in [CronField::Second, CronField::DayOfMonth] {
        let values: Vec<_> = b.view(field).values().map(FieldValue::Value).collect();
        b.field(field, &values).expect("rebuild");
    }
    b.field(CronField::DayOfWeek, &[FieldValue::Unspecified])
        .expect("unspecified");
    assert_eq!(b.build().expect("rebuilt"), parsed);
}

#[test]
fn localized_formatters_propagate_partial_writer_failures() {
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
    for text in [
        "0 0 0 1,L,L-2,LW,15W JAN,FEB ?",
        "0 0 0 ? DEC MON,5L,2#3 2024",
        "0 9 * * *",
    ] {
        let dialect = if text == "0 9 * * *" {
            Dialect::Vixie
        } else {
            Dialect::Quartz
        };
        let s = Schedule::parse(text, dialect).expect("schedule");
        check(s.describe_with(&English as &dyn Language));
        check(s.describe_with(&Spanish as &dyn Language));
    }
}

#[test]
fn reverse_calendar_floor_exhausts_missing_months_and_clock_values() {
    let floor = CivilDateTime::new(1, 1, 1, 0, 0, 0).expect("calendar floor");
    for text in ["0 0 1 * * *", "0 0 0 1 FEB *"] {
        let s = Schedule::parse(text, Dialect::Cronos).expect("schedule");
        assert_eq!(s.previous_matching(floor), None);
        assert_eq!(
            s.previous_at_or_before(
                Timestamp(floor.unix_seconds()),
                &Utc as &dyn TimeZoneResolver,
                Policies::default()
            )
            .expect("floor"),
            None
        );
    }
}

#[test]
fn unbounded_tuple_windows_start_at_the_supported_calendar_floor() {
    let schedule = Schedule::parse("* * * * * *", Dialect::Vixie).expect("schedule");
    let first = at(1, 1, 1, 0, 0, 0);
    let next = Timestamp(first.0 + 1);
    let values = schedule
        .between(
            (Bound::Unbounded, Bound::Included(next)),
            2,
            &Utc as &dyn TimeZoneResolver,
            Policies::default(),
        )
        .collect::<Result<Vec<_>, _>>()
        .expect("unbounded window");
    assert_eq!(values, [first, next]);
}

#[test]
fn parser_input_limit_is_checked_before_field_scanning() {
    use chronoweave::core::ParseField;
    use chronoweave::cron::ParseErrorKind;
    let at_limit = " ".repeat(65_536);
    assert_eq!(
        Schedule::parse(&at_limit, Dialect::Vixie)
            .expect_err("empty fields")
            .kind(),
        ParseErrorKind::FieldCount
    );
    let beyond_limit = at_limit + " ";
    let error = Schedule::parse(&beyond_limit, Dialect::Vixie).expect_err("input limit");
    assert_eq!(error.kind(), ParseErrorKind::InputTooLong);
    let location = error.location().expect("limit position");
    assert_eq!(location.field, ParseField::Expression);
    assert_eq!(location.offset, 65_536);
}
