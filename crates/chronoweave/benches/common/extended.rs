use super::{Calls, Config, Counting, civil, quoted, rule_row};
use chronoweave::{
    chrono::ChronoResolver,
    core::{LocalResolution, Policies, TimeZoneResolver, Timestamp, Utc},
    cron::{Dialect, Schedule},
    jiff::JiffResolver,
    rrule::{Rule, Start, TimeDomain},
};
#[cfg(feature = "periods")]
use std::fmt::Write as _;
use std::{cell::LazyCell, hint::black_box};

fn query_row<'a>(
    config: &mut Config<'a>,
    phase: &str,
    name: &str,
    input: &str,
    zone: &'a dyn TimeZoneResolver,
    mut operation: impl FnMut(&dyn TimeZoneResolver) -> usize + 'a,
) -> String {
    let calls = Calls::default();
    let counting = Counting {
        inner: zone,
        calls: &calls,
    };
    let results = operation(&counting);
    let timing = config.measure(phase, move || {
        black_box(operation(zone));
    });
    format!(
        "{{\"name\":{},\"input\":{},\"results\":{results},\"callbacks\":{},\"timing\":{timing}}}",
        quoted(name),
        quoted(input),
        calls.json()
    )
}

pub(super) fn matrix(config: &mut Config<'_>, rows: &mut Vec<String>) {
    named_rules(config, rows);
    queries(config, rows);
    #[cfg(feature = "alloc")]
    explicit_lists(config, rows);
    #[cfg(feature = "periods")]
    periods(config, rows);
}

fn named_rules(config: &mut Config<'_>, rows: &mut Vec<String>) {
    let chrono = config.keep(ChronoResolver::new("America/New_York").unwrap());
    let jiff = config.keep(JiffResolver::new("America/New_York").unwrap());
    for (week, local) in [
        ("ordinary", civil(2024, 1, 8, 0, 0, 0)),
        ("spring", civil(2024, 3, 10, 1, 59, 0)),
        ("autumn", civil(2024, 11, 3, 0, 59, 0)),
    ] {
        let start = Start::new(local, TimeDomain::Zoned);
        for expression in [
            "FREQ=MINUTELY;COUNT=100",
            "FREQ=SECONDLY;INTERVAL=15;COUNT=100",
            "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYHOUR=9,17;BYSETPOS=-1;COUNT=24",
        ] {
            let expected = LazyCell::new(|| {
                Rule::parse(expression)
                    .unwrap()
                    .cursor(start, chrono)
                    .unwrap()
                    .map(|item| item.unwrap().instant.0)
                    .collect::<Vec<_>>()
            });
            for (backend, zone) in [
                ("chrono", chrono as &dyn TimeZoneResolver),
                ("jiff", jiff as &dyn TimeZoneResolver),
            ] {
                if !config.row(super::NAMED) {
                    continue;
                }
                rows.push(rule_row(
                    config,
                    &format!("extended/rrule/{week}/{backend}/{expression}"),
                    expression,
                    start,
                    zone,
                    &expected,
                    0,
                ));
            }
        }
        let rule = Rule::parse("FREQ=DAILY;COUNT=10000").unwrap();
        let target = local.checked_add_seconds(9998 * 86400).unwrap();
        let LocalResolution::Unique(expected) = chrono.resolve(target).unwrap() else {
            panic!("long-count fixture endpoint must be unambiguous");
        };
        for (backend, zone) in [
            ("chrono", chrono as &dyn TimeZoneResolver),
            ("jiff", jiff as &dyn TimeZoneResolver),
        ] {
            if !config.row(super::COUNT) {
                continue;
            }
            rows.push(query_row(
                config,
                "query",
                &format!("extended/count/{week}/{backend}"),
                "FREQ=DAILY;COUNT=10000",
                zone,
                move |zone| {
                    let result = rule
                        .next_after(start, Timestamp(expected.0 - 1), zone)
                        .unwrap();
                    assert_eq!(result.unwrap().instant, expected);
                    1
                },
            ));
        }
    }
}

fn queries(config: &mut Config<'_>, rows: &mut Vec<String>) {
    let before = Timestamp(civil(2024, 1, 2, 0, 0, 0).unix_seconds());
    for (expression, expected) in [
        ("* * * * *", Some(civil(2024, 1, 1, 23, 59, 0))),
        ("0 0 29 2 *", Some(civil(2020, 2, 29, 0, 0, 0))),
        ("0 0 30 2 *", None),
    ] {
        if !config.row(super::PREVIOUS) {
            continue;
        }
        let schedule = config.keep(Schedule::parse(expression, Dialect::Vixie).unwrap());
        rows.push(query_row(
            config,
            "previous_before",
            "extended/previous_before",
            expression,
            &Utc,
            move |zone| {
                let result = schedule
                    .previous_before(before, zone, Policies::default())
                    .unwrap();
                assert_eq!(
                    result,
                    expected.map(|local| Timestamp(local.unix_seconds()))
                );
                usize::from(result.is_some())
            },
        ));
        rows.push(query_row(
            config,
            "previous_matching",
            "extended/previous_matching",
            expression,
            &Utc,
            move |_| {
                let result = schedule.previous_matching(civil(2024, 1, 1, 23, 59, 59));
                assert_eq!(result, expected);
                usize::from(result.is_some())
            },
        ));
        rows.push(query_row(
            config,
            "cron_parse",
            "extended/cron_parse",
            expression,
            &Utc,
            move |_| {
                black_box(Schedule::parse(black_box(expression), Dialect::Vixie).unwrap());
                1
            },
        ));
    }
    if !config.row(super::WEEKLY) {
        return;
    }
    let start = Start::new(civil(2000, 1, 3, 9, 0, 0), TimeDomain::Utc);
    let rule = Rule::parse("FREQ=WEEKLY").unwrap();
    let lower = Timestamp(civil(2024, 1, 2, 0, 0, 0).unix_seconds());
    let upper = Timestamp(civil(2024, 1, 3, 0, 0, 0).unix_seconds());
    rows.push(query_row(
        config,
        "between",
        "extended/between",
        "FREQ=WEEKLY",
        &Utc,
        move |zone| {
            let count = rule.between(start, lower..upper, 8, zone).unwrap().count();
            assert_eq!(count, 0);
            count
        },
    ));
    let member = civil(2024, 1, 1, 9, 0, 0);
    rows.push(query_row(
        config,
        "matches",
        "extended/matches",
        "FREQ=WEEKLY",
        &Utc,
        move |zone| {
            assert!(rule.matches(start, member, zone).unwrap());
            assert!(
                !rule
                    .matches(start, civil(2024, 1, 2, 0, 0, 0), zone)
                    .unwrap()
            );
            2
        },
    ));
}

#[cfg(feature = "alloc")]
fn explicit_lists(config: &mut Config<'_>, rows: &mut Vec<String>) {
    use chronoweave::rrule::{AllocRecurrenceSet, SetLimits};
    let start = Start::new(civil(2024, 1, 1, 0, 0, 0), TimeDomain::Utc);
    for size in [10, 1000, 10000] {
        let limits = SetLimits {
            rules: 0,
            dates: size,
        };
        for order in ["sorted", "reverse"] {
            if !config.row(super::EXPLICIT) {
                continue;
            }
            let construct = move || {
                let mut set = AllocRecurrenceSet::new(start, limits).unwrap();
                for index in 0..size {
                    let index = if order == "reverse" {
                        size - index
                    } else {
                        index + 1
                    };
                    let local = start
                        .local
                        .checked_add_seconds(i64::try_from(index).unwrap())
                        .unwrap();
                    set.add_rdate_value(Start::new(local, TimeDomain::Utc))
                        .unwrap();
                }
                set
            };
            let set = config.keep(construct());
            rows.push(query_row(
                config,
                "construct",
                &format!("extended/alloc_construct/{size}/{order}"),
                "",
                &Utc,
                move |_| {
                    black_box(construct());
                    size
                },
            ));
            let name = format!("extended/alloc_next/{size}/{order}");
            let calls = Calls::default();
            let counting = Counting {
                inner: &Utc,
                calls: &calls,
            };
            let mut cursor = set.cursor(&counting).unwrap();
            for step in [0, 1] {
                assert_eq!(
                    cursor.next().unwrap().unwrap().instant,
                    Timestamp(start.local.unix_seconds() + step)
                );
            }
            let timing = config.batched(
                "next",
                || set.cursor(&Utc).unwrap(),
                |cursor| (cursor.next(), cursor.next()),
                super::BatchSize::NumIterations(16),
                None,
            );
            rows.push(format!(
                r#"{{"name":"{name}","input":"","results":2,"callbacks":{},"timing":{timing}}}"#,
                calls.json()
            ));
        }
    }
}

#[cfg(feature = "alloc")]
pub(super) fn streams(config: &mut Config<'_>, rows: &mut Vec<String>) {
    use chronoweave::rrule::{AllocRecurrenceSet, SetLimits};
    let start = Start::new(civil(2024, 1, 1, 0, 0, 0), TimeDomain::Utc);
    for size in [10, 1000, 10000] {
        for reverse in [false, true] {
            for mode in ["utc", "alternating", "mixed"] {
                if !config.row(super::LISTS) {
                    continue;
                }
                let order = if reverse { "reverse" } else { "sorted" };
                let name = format!("lists/{size}/{order}/{mode}");
                let mut set = AllocRecurrenceSet::new(
                    start,
                    SetLimits {
                        rules: 0,
                        dates: size,
                    },
                )
                .unwrap();
                for index in 0..size {
                    let step = if reverse { size - index } else { index + 1 };
                    let local = start
                        .local
                        .checked_add_seconds(super::signed(step))
                        .unwrap();
                    let domain = if mode == "mixed" && step == size {
                        TimeDomain::Zoned
                    } else {
                        TimeDomain::Utc
                    };
                    let value = Start::new(local, domain);
                    set.add_rdate_value(value).unwrap();
                    if mode == "alternating" && step % 2 == 0 {
                        set.add_exdate_value(value).unwrap();
                    }
                }
                let set = config.keep(set);
                let cursor = || set.cursor(&Utc).unwrap();
                let expected =
                    (0..=size).filter(|&i| mode != "alternating" || i == 0 || i % 2 != 0);
                let count = expected.clone().count();
                super::no_alloc(|| {
                    let mut stream = cursor();
                    for step in expected {
                        assert_eq!(
                            stream.next().unwrap().unwrap().instant.0,
                            start.local.unix_seconds() + super::signed(step)
                        );
                    }
                    assert!(stream.next().is_none() && stream.next().is_none());
                });
                let first = super::isolated_next(config, cursor, false);
                let stream = config.batched(
                    "stream",
                    cursor,
                    |stream| super::consume(stream),
                    super::BatchSize::PerIteration,
                    Some(super::Throughput::Elements(u64::try_from(count).unwrap())),
                );
                rows.push(format!(
                    r#"{{"name":"{name}","emitted":{count},"first_next":{first},"stream":{stream},"allocations":0}}"#
                ));
            }
        }
    }
}
#[cfg(feature = "periods")]
fn periods(config: &mut Config<'_>, rows: &mut Vec<String>) {
    use chronoweave::rrule::PeriodSet;
    if !config.row(super::PERIOD) {
        return;
    }
    let mut input = String::from("DTSTART:20240101T000000Z\nRDATE;VALUE=PERIOD:");
    for hour in 0..10 {
        if hour != 0 {
            input.push(',');
        }
        write!(input, "20240101T{hour:02}0000Z/PT30M").unwrap();
    }
    let input = config.keep(input).as_str();
    let set = PeriodSet::<0, 10>::parse(input, None).unwrap();
    rows.push(query_row(
        config,
        "construct",
        "extended/period_construct/10",
        input,
        &Utc,
        move |_| {
            black_box(PeriodSet::<0, 10>::parse(black_box(input), None).unwrap());
            10
        },
    ));
    rows.push(query_row(
        config,
        "stream",
        "extended/period_stream/10",
        input,
        &Utc,
        move |zone| {
            let start = civil(2024, 1, 1, 0, 0, 0).unix_seconds();
            let mut count = 0;
            for item in set.cursor(zone).unwrap() {
                let item = item.unwrap();
                assert_eq!(item.occurrence.instant, Timestamp(start + count * 3600));
                assert_eq!(item.end, Some(Timestamp(start + count * 3600 + 1800)));
                count += 1;
            }
            assert_eq!(count, 10);
            usize::try_from(count).unwrap()
        },
    ));
}
