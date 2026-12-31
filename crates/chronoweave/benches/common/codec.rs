use super::{BatchSize, Config, Meter, Region, civil, signed};
use chronoweave::{
    core::Policies,
    cron::{CronSpecification, Dialect, Schedule},
    rrule::{
        AllocRecurrenceSet, AllocRecurrenceSpecification, Duration, Period, PeriodSet,
        PeriodSpecification, RecurrenceSet, RecurrenceSpecification, Rule, SetLimits, Start,
        TimeDomain,
    },
};
use compact_str::CompactString;
use serde::{Serialize, de::DeserializeOwned};
use std::{cell::LazyCell, fmt::Debug, hint::black_box, iter, mem, ops::Deref};

fn record<'a, T>(
    config: &mut Config<'a>,
    rows: &mut Vec<String>,
    name: &str,
    phase: &str,
    mut op: impl FnMut() -> T + 'a,
) -> T {
    let region = Region::new(Meter);
    let result = op();
    let stats = region.change();
    rows.push(
        serde_json::json!({
            "name": format!("{name}/{phase}"), "timing":config.id(phase),
            "allocations": stats.allocations, "reallocations": stats.reallocations,
            "bytes": stats.bytes_allocated,
        })
        .to_string(),
    );
    config.measure(phase, op);
    result
}

fn codec<T: Serialize + DeserializeOwned + Eq + Debug + Clone + 'static>(
    config: &mut Config<'_>,
    rows: &mut Vec<String>,
    name: &str,
    value: &T,
    escape: Option<char>,
) {
    let json = LazyCell::new(|| serde_json::to_string(value).unwrap());
    if config.row(super::SAVE) {
        let value = config.keep(value.clone());
        let path = format!("save/{name}");
        let mut output = Vec::with_capacity(json.len());
        serde_json::to_writer(&mut output, value).unwrap();
        assert_eq!(output, json.as_bytes());
        record(config, rows, &path, "stream", move || {
            output.clear();
            serde_json::to_writer(&mut output, black_box(value)).unwrap();
            black_box(&output);
        });
        let owned = record(config, rows, &path, "owned", move || {
            serde_json::to_value(black_box(value)).unwrap()
        });
        assert_eq!(
            owned,
            serde_json::from_str::<serde_json::Value>(&json).unwrap()
        );
    }
    for escape in iter::once(None).chain(escape.map(Some)) {
        if !config.row(super::LOAD) {
            continue;
        }
        let (kind, input) = if let Some(c) = escape {
            let escaped = json.replacen(c, &format!("\\u{:04x}", u32::from(c)), 1);
            assert_ne!(escaped, *json);
            ("escaped", escaped)
        } else {
            ("plain", json.clone())
        };
        let input = config.keep(input).as_str();
        let path = format!("load/{name}/{kind}");
        let from_str = record(config, rows, &path, "str", move || {
            serde_json::from_str::<T>(black_box(input)).unwrap()
        });
        let reader = record(config, rows, &path, "reader", move || {
            serde_json::from_reader::<_, T>(black_box(input.as_bytes())).unwrap()
        });
        assert_eq!(&from_str, value);
        assert_eq!(reader, from_str);
    }
}

pub(super) fn matrix(config: &mut Config<'_>, rows: &mut Vec<String>) {
    codec(
        config,
        rows,
        "rule",
        &Rule::parse("FREQ=DAILY;COUNT=2").unwrap(),
        Some('F'),
    );
    codec(
        config,
        rows,
        "duration",
        &Duration::parse("PT1H").unwrap(),
        Some('P'),
    );
    codec(
        config,
        rows,
        "cron",
        &Schedule::parse("0 9 * * *", Dialect::Vixie).unwrap(),
        Some('9'),
    );
    codec(
        config,
        rows,
        "period",
        &Period::parse("20240101T090000Z/PT1H", TimeDomain::Utc).unwrap(),
        Some('2'),
    );
    for label in [None, Some("Europe/Paris")] {
        let start = start(label);
        let zone = if label.is_some() { "zoned" } else { "utc" };
        let policies = Policies::default();
        let mut fixed = RecurrenceSet::<1, 10>::new(start).unwrap();
        fixed
            .add_rule(Rule::parse("FREQ=DAILY;COUNT=2").unwrap())
            .unwrap();
        for day in 1..=10 {
            fixed
                .add_rdate(start.local.checked_add_seconds(day * 86_400).unwrap())
                .unwrap();
        }
        let spec = RecurrenceSpecification::new(fixed, label.map(str::to_owned), policies).unwrap();
        codec(config, rows, &format!("fixed/{zone}"), &spec, None);
        let mut periods = PeriodSet::new(RecurrenceSet::<0, 10>::new(start).unwrap());
        for day in 1..=10 {
            let date = Start::new(
                start.local.checked_add_seconds(day * 86_400).unwrap(),
                start.domain,
            );
            periods
                .add_period(Period::lasting(date, Duration::parse("PT1H").unwrap()).unwrap())
                .unwrap();
        }
        let spec = PeriodSpecification::new(periods, label.map(str::to_owned), policies).unwrap();
        codec(config, rows, &format!("periods/{zone}"), &spec, None);
        for dates in [10, 1000, 10_000] {
            let mut set = AllocRecurrenceSet::new(start, SetLimits { rules: 0, dates }).unwrap();
            for i in 1..=dates {
                set.add_rdate_value(Start::new(
                    start.local.checked_add_seconds(signed(i)).unwrap(),
                    start.domain,
                ))
                .unwrap();
            }
            let spec =
                AllocRecurrenceSpecification::new(set, label.map(str::to_owned), policies).unwrap();
            codec(
                config,
                rows,
                &format!("dynamic/{zone}/{dates}"),
                &spec,
                None,
            );
        }
    }
}

fn start(label: Option<&str>) -> Start {
    Start::new(
        civil(2024, 1, 1, 9, 0, 0),
        if label.is_some() {
            TimeDomain::Zoned
        } else {
            TimeDomain::Utc
        },
    )
}

// Use the same compiled payload and policies for both private storage layouts.
fn storage<T: Clone + 'static, L: Clone + From<String> + Deref<Target = str> + 'static>(
    config: &mut Config<'_>,
    rows: &mut Vec<String>,
    id: &str,
    payload: &T,
    label: Option<&str>,
    count: usize,
) {
    if !config.row(super::LABELS) {
        return;
    }
    let payload = config.keep(payload.clone());
    let prepare = || {
        (0..count)
            .map(|_| label.map(str::to_owned))
            .collect::<Vec<_>>()
    };
    let construct = move |labels: Vec<Option<String>>| {
        labels
            .into_iter()
            .map(|s| (payload.clone(), Policies::default(), s.map(L::from)))
            .collect::<Vec<_>>()
    };
    let region = Region::new(Meter);
    let input = prepare();
    let caller = region.change();
    let saved = construct(input);
    let live = region.change();
    let heap =
        live.bytes_allocated - live.bytes_deallocated - saved.capacity() * size_of_val(&saved[0]);
    let retained = live.allocations - live.deallocations - 1;
    if label.is_none() {
        assert_eq!((heap, retained), (0, 0));
    }
    assert!(saved.iter().all(|s| s.2.as_deref() == label));
    rows.push(serde_json::json!({
        "name":id, "count":count, "pointer_bits":usize::BITS, "object_bytes":size_of_val(&saved[0]),
        "phases":{"construct":config.id("construct"),"clone":config.id("clone")},
        "caller_bytes":caller.bytes_allocated - count * size_of::<Option<String>>(),
        "caller_allocations":caller.allocations - 1,
        "live_bytes":heap, "live_allocations":retained,
        "label_bytes_per_spec":heap / count, "label_allocations_per_spec":retained / count,
    }).to_string());
    config.batched(
        "construct",
        prepare,
        move |input| construct(mem::take(input)),
        BatchSize::LargeInput,
        None,
    );
    config.measure("clone", move || black_box(&saved).clone());
}

fn compare<T: Clone + 'static, S>(
    config: &mut Config<'_>,
    rows: &mut Vec<String>,
    kind: &str,
    payload: &T,
    label: Option<&str>,
) {
    assert_eq!(size_of::<S>(), size_of::<(T, Policies, Option<String>)>());
    for count in [1, 1000] {
        let id = format!("labels/{kind}/{count}/{}", label.unwrap_or("none"));
        storage::<_, String>(config, rows, &format!("{id}/string"), payload, label, count);
        storage::<_, CompactString>(
            config,
            rows,
            &format!("{id}/compact"),
            payload,
            label,
            count,
        );
    }
}

pub(super) fn labels(config: &mut Config<'_>, rows: &mut Vec<String>) {
    let max = "x".repeat(size_of::<CompactString>());
    let above = format!("{max}x");
    for label in [
        None,
        Some("Europe/Paris"),
        Some("America/New_York"),
        Some(max.as_str()),
        Some(above.as_str()),
    ] {
        let start = start(label);
        let fixed = RecurrenceSet::<0, 1>::new(start).unwrap();
        let dynamic = AllocRecurrenceSet::new(start, SetLimits { rules: 0, dates: 1 }).unwrap();
        let schedule = Schedule::parse("0 9 * * *", Dialect::Vixie).unwrap();
        compare::<_, CronSpecification>(config, rows, "cron", &schedule, label);
        compare::<_, RecurrenceSpecification<0, 1>>(config, rows, "fixed", &fixed, label);
        compare::<_, PeriodSpecification<0, 1>>(
            config,
            rows,
            "period",
            &PeriodSet::new(fixed),
            label,
        );
        compare::<_, AllocRecurrenceSpecification>(config, rows, "dynamic", &dynamic, label);
    }
}
