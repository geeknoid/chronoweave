//! Allocation measurements exclude parsing and timezone database preparation.
#![cfg(all(feature = "cron", feature = "rrule"))]
#[cfg(feature = "jiff")]
use chronoweave::core::{FoldPolicy, GapPolicy};
#[cfg(feature = "jiff")]
use chronoweave::jiff::JiffResolver;
use chronoweave::{
    core::{CivilDateTime, Policies, Timestamp, Utc},
    cron::{Dialect, Schedule, Spanish},
    rrule::{RecurrenceSet, Rule, Start, TimeDomain},
};
use std::hint::black_box;
use std::{
    fmt::{self, Write},
    ops::Bound,
};

#[derive(Debug, Default)]
struct Sink(usize);
impl Write for Sink {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.0 += s.len();
        Ok(())
    }
}

#[test]
fn new_cron_and_recurrence_queries_and_formatters_do_not_allocate() {
    let schedule = Schedule::parse("0 9 13 * FRI", Dialect::Cronos).expect("schedule");
    let start = Start::new(
        CivilDateTime::new(2000, 1, 1, 0, 0, 0).expect("date"),
        TimeDomain::Utc,
    );
    let rule = Rule::parse("FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1").expect("rule");
    let instant = Timestamp(
        CivilDateTime::new(2024, 1, 1, 0, 0, 0)
            .expect("date")
            .unix_seconds(),
    );
    let set =
        RecurrenceSet::<1, 2>::parse("DTSTART:20240101T000000Z\nRRULE:FREQ=DAILY;COUNT=10", None)
            .expect("set");
    let mut sink = Sink::default();
    let allocations = allocation_counter::measure(|| {
        black_box(
            schedule
                .reverse_cursor(instant, &Utc, Policies::default())
                .take(10)
                .count(),
        );
        black_box(
            schedule
                .between(
                    (Bound::Included(instant), Bound::Unbounded),
                    10,
                    &Utc,
                    Policies::default(),
                )
                .count(),
        );
        black_box(rule.next_after(start, instant, &Utc).expect("query"));
        black_box(set.next_after(instant, &Utc).expect("query"));
        write!(
            sink,
            "{rule} {} {}",
            set.format(None).expect("formatter"),
            schedule.describe_with(&Spanish)
        )
        .expect("format");
        black_box(
            RecurrenceSet::<1, 2>::parse(
                "DTSTART:20240101T000000Z\r\nRRULE:FREQ=DAI\r\n LY;COUNT=10",
                None,
            )
            .expect("folded"),
        );
    });
    assert!(sink.0 > 0);
    assert_eq!(allocations.count_total, 0);
    assert_eq!(allocations.bytes_total, 0);
}

#[cfg(feature = "alloc")]
#[test]
fn many_utc_rules_need_no_heap_for_unexcluded_next_after_or_queue_updates() {
    use chronoweave::rrule::{AllocRecurrenceSet, Frequency, RuleBuilder, SetLimits};
    use std::iter;
    let start = Start::new(
        CivilDateTime::from_unix_seconds(0).expect("epoch"),
        TimeDomain::Utc,
    );
    let mut set = AllocRecurrenceSet::new(
        start,
        SetLimits {
            rules: 1024,
            dates: 0,
        },
    )
    .expect("set");
    for interval in (1025..=2048).rev() {
        let mut builder = RuleBuilder::new(Frequency::Secondly);
        builder
            .interval(interval)
            .expect("interval")
            .count(Some(2))
            .expect("count");
        set.add_rule(builder.build().expect("rule")).expect("add");
    }
    let mut cursor = set.cursor(&Utc).expect("cursor");
    let allocations = allocation_counter::measure(|| {
        assert_eq!(
            set.next_after(Timestamp(0), &Utc)
                .expect("query")
                .expect("value")
                .instant,
            Timestamp(1025)
        );
        for expected in iter::once(0).chain(1025..=2048) {
            assert_eq!(
                cursor.next().expect("value").expect("UTC").instant,
                Timestamp(expected)
            );
        }
        assert_eq!(cursor.next(), None);
    });
    assert_eq!(allocations.count_total, 0);
}

#[cfg(feature = "alloc")]
#[test]
fn dynamic_cursor_allocates_only_during_construction() {
    use chronoweave::rrule::{AllocRecurrenceSet, SetLimits};
    let set = AllocRecurrenceSet::parse(
        "DTSTART:20240103T000000Z\nRRULE:FREQ=DAILY;COUNT=5\n\
         RDATE:20240105T000000Z,20240101T000000Z\nEXDATE:20240102T000000Z,20240105T000000Z",
        None,
        SetLimits { rules: 1, dates: 2 },
    )
    .expect("set");
    let mut cursor = set.cursor(&Utc).expect("cursor");
    let allocations = allocation_counter::measure(|| {
        for day in [1, 3, 4, 6, 7] {
            let occurrence = cursor.next().expect("date").expect("value");
            assert_eq!(occurrence.local.day(), day);
        }
        assert_eq!(cursor.next(), None);
    });
    assert_eq!(allocations.count_total, 0);
    assert_eq!(allocations.bytes_total, 0);
}

#[cfg(feature = "periods")]
#[test]
fn period_cursor_and_formatting_do_not_allocate() {
    use chronoweave::rrule::PeriodSet;
    let set = PeriodSet::<1, 3>::parse(
        "DTSTART:20240101T000000Z\nRDATE;VALUE=PERIOD:20240102T000000Z/P1D",
        None,
    )
    .expect("set");
    let mut cursor = set.cursor(&Utc).expect("cursor");
    let mut sink = Sink::default();
    let allocations = allocation_counter::measure(|| {
        assert_eq!(
            cursor.by_ref().fold(0, |count, value| {
                black_box(value.expect("value"));
                count + 1
            }),
            2
        );
        write!(sink, "{}", set.format(None).expect("formatter")).expect("format");
    });
    assert_eq!(allocations.count_total, 0);
    assert_eq!(allocations.bytes_total, 0);
}

#[test]
fn utc_cron_next_after_does_not_allocate() {
    for expression in ["* * * * * *", "0 0 0 29 FEB *", "0 0 0 * * FRI"] {
        let schedule = Schedule::parse(expression, Dialect::Vixie).expect("cron expression");
        let mut after = Timestamp(1_704_067_200);
        let allocations = allocation_counter::measure(|| {
            for _ in 0..100 {
                after = schedule
                    .next_after(black_box(after), &Utc, Policies::default())
                    .expect("UTC resolution")
                    .expect("occurrence");
                black_box(after);
            }
        });
        assert_eq!(allocations.count_total, 0, "{expression}");
        assert_eq!(allocations.bytes_total, 0, "{expression}");
    }
}

#[test]
#[cfg(feature = "jiff")]
fn timezone_cron_does_not_allocate_across_transitions() {
    let zone = JiffResolver::new("America/New_York").expect("timezone");
    let schedule = Schedule::parse("0 */15 * * * *", Dialect::Vixie).expect("cron expression");
    let policies = Policies {
        gap: GapPolicy::ShiftForward,
        fold: FoldPolicy::Both,
    };
    for (month, day, hour) in [(3, 10, 6), (11, 3, 4)] {
        let mut after = Timestamp(
            CivilDateTime::new(2024, month, day, hour, 0, 0)
                .expect("date")
                .unix_seconds(),
        );
        let allocations = allocation_counter::measure(|| {
            for _ in 0..20 {
                after = schedule
                    .next_after(black_box(after), &zone, policies)
                    .expect("timezone resolution")
                    .expect("occurrence");
                black_box(after);
            }
        });
        assert_eq!(allocations.count_total, 0);
        assert_eq!(allocations.bytes_total, 0);
    }
}

#[test]
fn recurrence_rule_and_set_cursors_do_not_allocate() {
    let start = Start::new(
        CivilDateTime::new(2024, 1, 31, 9, 0, 0).expect("date"),
        TimeDomain::Utc,
    );
    let rule =
        Rule::parse("FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1;COUNT=100").expect("rule");
    let mut cursor = rule.cursor(start, &Utc).expect("cursor");
    let allocations = allocation_counter::measure(|| {
        for _ in 0..100 {
            black_box(cursor.next().expect("occurrence").expect("UTC"));
        }
        assert_eq!(cursor.next(), None);
    });
    assert_eq!(allocations.count_total, 0);
    assert_eq!(allocations.bytes_total, 0);

    let mut set: RecurrenceSet<4, 32> = RecurrenceSet::new(start).expect("set");
    set.add_rule(Rule::parse("FREQ=DAILY;COUNT=50").expect("rule"))
        .expect("capacity");
    set.add_rule(Rule::parse("FREQ=WEEKLY;COUNT=20").expect("rule"))
        .expect("capacity");
    set.add_rdate(start.local.checked_add_seconds(100 * 86_400).expect("date"))
        .expect("capacity");
    set.add_exdate(start.local.checked_add_seconds(2 * 86_400).expect("date"))
        .expect("capacity");
    let mut cursor = set.cursor(&Utc).expect("cursor");
    let allocations = allocation_counter::measure(|| {
        let mut previous = None;
        for occurrence in cursor.by_ref() {
            let instant = occurrence.expect("UTC").instant;
            if let Some(previous) = previous {
                assert!(instant > previous);
            }
            previous = Some(black_box(instant));
        }
        assert_eq!(cursor.next(), None);
    });
    assert_eq!(allocations.count_total, 0);
    assert_eq!(allocations.bytes_total, 0);
}

#[test]
fn zoned_formatting_validates_borrowed_labels_without_allocating() {
    let local = CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("date");
    let mut set = RecurrenceSet::<1, 2>::new(Start::new(local, TimeDomain::Zoned)).expect("set");
    set.add_rdate_value(Start::new(
        local.checked_add_seconds(86400).expect("date"),
        TimeDomain::Utc,
    ))
    .expect("mixed UTC date");
    let allocations = allocation_counter::measure(|| {
        set.format(None).expect_err("missing label");
        set.format(Some("")).expect_err("empty label");
        let mut sink = Sink::default();
        write!(
            &mut sink,
            "{}",
            set.format(Some("A:B;C")).expect("quoted label")
        )
        .expect("output");
        black_box(sink);
    });
    assert_eq!(allocations.count_total, 0);
    assert_eq!(allocations.bytes_total, 0);
}
