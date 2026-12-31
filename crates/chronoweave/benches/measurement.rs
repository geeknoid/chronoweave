//! Report recurrence timings and counted resolver work.
//! `cargo bench --all-features --bench measurement -- --criterion`
//! Set `CHRONOWEAVE_SUITE` to run one matrix. Set `CHRONOWEAVE_METRICS` to a
//! file path for fixture details, allocation counts and resolver calls.
//! Suites: `all`, `retained`, `subdaily`, `extended`, `lists`, `clock`, `codec`, `labels`.
//! Matrix cases use `family/workload/phase_index` across engines. To map these
//! IDs to the original fixture names, set `CHRONOWEAVE_METRICS` and run with
//! `--criterion --list`. Use the same features and suite for measurements.
//! Use `scale` separately for million-entry sets. It needs several GiB of free memory.
//! For date visits, run `cargo test --release --all-features --lib full_stream_date_visits -- --nocapture`.
//! Divide the stream time and the number of visits by the number of results for per-result costs.
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "This standalone fixture harness aborts on invalid inputs, oracle disagreement, or I/O failure; it is not production library code"
)]
use chrono::DateTime;
use metabench::__private::criterion::{BatchSize, Criterion, SamplingMode, Throughput};
use rrule::RRuleSet;
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};
use std::{
    alloc::System,
    cell::{Cell, LazyCell},
    collections::BTreeSet,
    env,
    fmt::Write as _,
    fs,
    hint::black_box,
};
use typed_arena::Arena;

use chronoweave::{
    chrono::ChronoResolver,
    core::{
        CivilDateTime, FixedOffset, FoldPolicy, GapPolicy, LocalResolution, Policies, ResolveError,
        TimeZoneResolver, Timestamp, Utc, resolve,
    },
    cron::{Dialect, Schedule},
    jiff::JiffResolver,
    rrule::{Error, Occurrence, RecurrenceSet, Rule, Start, TimeDomain},
};

#[path = "common/extended.rs"]
mod extended;
#[path = "common/matrix.rs"]
mod matrix;
use matrix::{Config, Job, cases, prepare};
#[cfg(feature = "alloc")]
#[path = "common/scale.rs"]
mod scale;

#[cfg(all(feature = "serde", feature = "periods"))]
#[path = "common/codec.rs"]
mod codec;

type Meter = &'static StatsAlloc<System>;
#[expect(
    non_upper_case_globals,
    reason = "Metabench takes one path for the allocator type and value"
)]
const Meter: Meter = &INSTRUMENTED_SYSTEM;

fn isolated_next<'a, I: Iterator + 'a>(
    config: &mut Config<'a>,
    mut construct: impl FnMut() -> I,
    subsequent: bool,
) -> String {
    let phase = if subsequent {
        "subsequent_next"
    } else {
        "first_next"
    };
    config.batched(
        phase,
        || {
            let mut cursor = construct();
            if subsequent {
                black_box(cursor.next());
            }
            cursor
        },
        Iterator::next,
        BatchSize::NumIterations(16),
        None,
    )
}

fn quoted(text: &str) -> String {
    let mut result = String::from("\"");
    for ch in text.chars() {
        match ch {
            '"' => result.push_str("\\\""),
            '\\' => result.push_str("\\\\"),
            '\n' => result.push_str("\\n"),
            '\r' => result.push_str("\\r"),
            '\t' => result.push_str("\\t"),
            c if c.is_control() => write!(result, "\\u{:04x}", u32::from(c)).unwrap(),
            c => result.push(c),
        }
    }
    result.push('"');
    result
}

#[derive(Default)]
struct Calls {
    local: Cell<u64>,
    resolve: Cell<u64>,
    bounds: Cell<u64>,
    window: Cell<u64>,
}

impl Calls {
    fn json(&self) -> String {
        format!(
            "{{\"local_at\":{},\"resolve\":{},\"offset_bounds\":{},\"offset_bounds_between\":{}}}",
            self.local.get(),
            self.resolve.get(),
            self.bounds.get(),
            self.window.get()
        )
    }
}

struct Counting<'a> {
    inner: &'a dyn TimeZoneResolver,
    calls: &'a Calls,
}

impl TimeZoneResolver for Counting<'_> {
    fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
        self.calls.local.set(self.calls.local.get() + 1);
        self.inner.local_at(instant)
    }
    fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        self.calls.resolve.set(self.calls.resolve.get() + 1);
        self.inner.resolve(local)
    }
    fn offset_bounds(&self) -> (i32, i32) {
        self.calls.bounds.set(self.calls.bounds.get() + 1);
        self.inner.offset_bounds()
    }
    fn offset_bounds_between(
        &self,
        start: Timestamp,
        end: Timestamp,
    ) -> Result<(i32, i32), ResolveError> {
        self.calls.window.set(self.calls.window.get() + 1);
        self.inner.offset_bounds_between(start, end)
    }
}

struct Wide(i32);

impl TimeZoneResolver for Wide {
    fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
        Utc.local_at(instant)
    }
    fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        Utc.resolve(local)
    }
    fn offset_bounds(&self) -> (i32, i32) {
        (-self.0, self.0)
    }
}

fn civil(year: i32, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> CivilDateTime {
    CivilDateTime::new(year, month, day, hour, minute, second).unwrap()
}

fn signed(value: usize) -> i64 {
    i64::try_from(value).expect("fixture capacities and counts fit i64")
}

fn consume(mut cursor: impl Iterator<Item = Result<Occurrence, Error>>) -> usize {
    let mut emitted = 0;
    for item in cursor.by_ref() {
        black_box(item.expect("fixture occurrence"));
        emitted += 1;
    }
    assert!(cursor.next().is_none(), "exhaustion must be fused");
    black_box(emitted)
}

fn no_alloc(operation: impl FnOnce()) {
    let region = Region::new(Meter);
    operation();
    let stats = region.change();
    assert_eq!(
        stats.allocations + stats.reallocations,
        0,
        "fixture allocated"
    );
}

fn oracle(expression: &str, local: CivilDateTime) -> Vec<i64> {
    use std::str::FromStr as _;
    let text = format!(
        "DTSTART:{:04}{:02}{:02}T{:02}{:02}{:02}Z\nRRULE:{expression}",
        local.year(),
        local.month(),
        local.day(),
        local.hour(),
        local.minute(),
        local.second()
    );
    let set = RRuleSet::from_str(&text).unwrap();
    (&set)
        .into_iter()
        .take(1024)
        .map(|date| date.timestamp())
        .collect()
}

fn rule_row<'a>(
    config: &mut Config<'a>,
    name: &str,
    expression: &str,
    start: Start,
    zone: &'a dyn TimeZoneResolver,
    expected: &[i64],
    product: usize,
) -> String {
    let expression = config.keep(expression.to_owned()).as_str();
    let product = if product == 0 {
        String::from("null")
    } else {
        product.to_string()
    };
    let rule = config.keep(Rule::parse(expression).unwrap());
    let actual: Vec<_> = rule
        .cursor(start, zone)
        .unwrap()
        .map(|item| item.unwrap().instant.0)
        .collect();
    assert_eq!(actual, expected, "{name}: {expression}");
    no_alloc(|| {
        assert_eq!(consume(rule.cursor(start, zone).unwrap()), expected.len());
    });
    let calls = Calls::default();
    let counting = Counting {
        inner: zone,
        calls: &calls,
    };
    assert_eq!(
        consume(rule.cursor(start, &counting).unwrap()),
        expected.len()
    );
    let construct = config.measure("construct", move || {
        black_box(rule.cursor(black_box(start), zone).unwrap());
    });
    let parse = config.measure("parse", move || {
        black_box(Rule::parse(black_box(expression)).unwrap());
    });
    let first = config.measure("construct_first_next", move || {
        let mut cursor = rule.cursor(start, zone).unwrap();
        black_box(cursor.next());
    });
    // Isolated phases exclude setup; only subsequent_next skips the first result.
    let first_isolated = isolated_next(config, || rule.cursor(start, zone).unwrap(), false);
    let subsequent = isolated_next(config, || rule.cursor(start, zone).unwrap(), true);
    let stream = config.measure("whole_stream", move || {
        consume(rule.cursor(black_box(start), zone).unwrap());
    });
    let parse_stream = config.measure("parse_construct_stream", move || {
        let parsed = Rule::parse(black_box(expression)).unwrap();
        consume(parsed.cursor(start, zone).unwrap());
    });
    format!(
        "{{\"name\":{},\"input\":{},\"start\":{},\"candidate_product_first_period\":{product},\
         \"selected_candidates\":{},\"emitted\":{},\"cursor_bytes\":{},\
         \"callbacks_whole_stream\":{},\"private_work_counters\":null,\
         \"phases\":{{\"parse\":{parse},\"construct\":{construct},\"first_next\":{first_isolated},\
         \"construct_first_next\":{first},\"subsequent_next\":{subsequent},\
         \"whole_stream\":{stream},\"parse_construct_stream\":{parse_stream}}}}}",
        quoted(name),
        quoted(expression),
        quoted(&format!("{start:?}")),
        expected.len(),
        expected.len(),
        size_of_val(&rule.cursor(start, zone).unwrap()),
        calls.json()
    )
}

#[expect(
    clippy::too_many_lines,
    reason = "Keep the positional matrix and its fixed-offset controls together"
)]
fn rule_matrix(config: &mut Config<'_>, rows: &mut Vec<String>) {
    let local = civil(2024, 1, 1, 0, 0, 0);
    let start = Start::new(local, TimeDomain::Zoned);
    let frequencies: &[&str] = if config.suite == "all" {
        &["DAILY", "MONTHLY", "YEARLY"]
    } else {
        &[]
    };
    for &frequency in frequencies {
        for (density, hours, minutes, seconds, times) in [
            ("sparse", "0", "0", "0", 1),
            ("dense", "0,6,12,18", "0,15,30,45", "0,15,30,45", 64),
        ] {
            let dates = match frequency {
                "DAILY" => "",
                "MONTHLY" => ";BYMONTHDAY=1,15",
                _ => ";BYMONTH=1,4,7,10;BYMONTHDAY=1,15",
            };
            let days = match frequency {
                "DAILY" => 1,
                "MONTHLY" => 2,
                _ => 8,
            };
            for position in [1, -1] {
                for count in [2, 32] {
                    let expression = format!(
                        "FREQ={frequency}{dates};BYHOUR={hours};BYMINUTE={minutes};\
                         BYSECOND={seconds};BYSETPOS={position};COUNT={count}"
                    );
                    let expected = LazyCell::new(|| oracle(&expression, local));
                    for width in [0, 1, 1800, 86_399] {
                        if !config.row(POSITIONAL) {
                            continue;
                        }
                        let name = format!(
                            "positional/{frequency}/{density}/pos{position}/count{count}/width{width}"
                        );
                        let zone: &dyn TimeZoneResolver = if width == 0 {
                            &Utc
                        } else {
                            config.keep(Wide(width))
                        };
                        rows.push(rule_row(
                            config,
                            &name,
                            &expression,
                            start,
                            zone,
                            &expected,
                            times * days,
                        ));
                    }
                }
            }
        }
    }
    // Variable offsets would require checking 31 million candidates per year.
    let expression = "FREQ=YEARLY;BYMONTH=1,2,3,4,5,6,7,8,9,10,11,12;\
        BYMONTHDAY=1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31;\
        BYHOUR=0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23;\
        BYMINUTE=0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32,33,34,35,36,37,38,39,40,41,42,43,44,45,46,47,48,49,50,51,52,53,54,55,56,57,58,59;\
        BYSECOND=0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32,33,34,35,36,37,38,39,40,41,42,43,44,45,46,47,48,49,50,51,52,53,54,55,56,57,58,59;BYSETPOS=-1;COUNT=2";
    let expected = [
        civil(2024, 12, 31, 23, 59, 59).unix_seconds(),
        civil(2025, 12, 31, 23, 59, 59).unix_seconds(),
    ];
    if config.row(RETAINED) {
        rows.push(rule_row(
            config,
            "positional/dense-year/fixed",
            expression,
            start,
            &Utc,
            &expected,
            366 * 86400,
        ));
    }
    for (name, expression, local) in [
        (
            "dense",
            "FREQ=SECONDLY;COUNT=32",
            civil(2024, 1, 1, 9, 0, 0),
        ),
        (
            "weekly",
            "FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,SU;WKST=MO;COUNT=32",
            civil(2024, 1, 2, 9, 0, 0),
        ),
        (
            "last-business-day",
            "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1;COUNT=32",
            civil(2024, 1, 31, 9, 0, 0),
        ),
    ] {
        let expected = LazyCell::new(|| oracle(expression, local));
        if config.row(RETAINED) {
            rows.push(rule_row(
                config,
                &format!("rrule-retained/{name}/utc"),
                expression,
                Start::new(local, TimeDomain::Utc),
                &Utc,
                &expected,
                0,
            ));
        }
        if !config.row(RETAINED) {
            continue;
        }
        let fixed = config.keep(FixedOffset::new(19800).unwrap());
        let expected: Vec<_> = expected.iter().map(|instant| instant - 19800).collect();
        rows.push(rule_row(
            config,
            &format!("rrule-retained/{name}/fixed"),
            expression,
            Start::new(local, TimeDomain::Zoned),
            fixed,
            &expected,
            0,
        ));
    }
}

fn subdaily_matrix(config: &mut Config<'_>, rows: &mut Vec<String>) {
    for (frequency, unit) in [("SECONDLY", 1_i64), ("MINUTELY", 60), ("HOURLY", 3600)] {
        for interval in [1, 17, 60, 3600, 86400] {
            for anchor in [civil(2024, 1, 1, 0, 0, 0), civil(2024, 1, 1, 7, 13, 17)] {
                for sparse in [false, true] {
                    for count in [1, 32, 256] {
                        if !config.row(SUBDAILY) {
                            continue;
                        }
                        let expression = format!(
                            "FREQ={frequency};INTERVAL={interval};COUNT={count}{}",
                            if sparse {
                                format!(";BYHOUR={}", anchor.hour())
                            } else {
                                String::from(
                                    ";BYHOUR=0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23",
                                )
                            }
                        );
                        let mut expected = Vec::new();
                        let mut next = anchor.unix_seconds();
                        while expected.len() < count {
                            let date = CivilDateTime::from_unix_seconds(next).unwrap();
                            if !sparse || date.hour() == anchor.hour() {
                                expected.push(next);
                            }
                            next += i64::from(interval) * unit;
                        }
                        rows.push(rule_row(
                            config,
                            &format!(
                                "subdaily/{frequency}/i{interval}/h{}/sparse{sparse}/n{count}",
                                anchor.hour()
                            ),
                            &expression,
                            Start::new(anchor, TimeDomain::Utc),
                            &Utc,
                            &expected,
                            0,
                        ));
                    }
                }
            }
        }
    }
    for (frequency, interval, mask) in [
        ("SECONDLY", 86400, "BYHOUR=1"),
        ("MINUTELY", 60, "BYMINUTE=1"),
        ("HOURLY", 86400, "BYHOUR=1"),
    ] {
        if !config.row(SUBDAILY) {
            continue;
        }
        let expression = format!("FREQ={frequency};INTERVAL={interval};{mask};COUNT=1");
        rows.push(rule_row(
            config,
            &format!("subdaily/impossible/{frequency}"),
            &expression,
            Start::new(civil(2024, 1, 1, 0, 0, 0), TimeDomain::Utc),
            &Utc,
            &[],
            0,
        ));
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "Fixture construction, independent set model and phase measurements share inputs"
)]
fn set_row<'a, const R: usize, const D: usize>(
    config: &mut Config<'a>,
    occupancy: usize,
    dates: usize,
    count: usize,
    exclusion: usize,
    zone_name: &str,
    zone: &'a dyn TimeZoneResolver,
) -> String {
    let retained = R == 4
        && count == 32
        && ((D == 32 && occupancy != 0)
            || (D == 128 && occupancy == 4 && dates == 0 && exclusion == 2));
    let family = if zone_name != "utc" {
        ZONED_SET
    } else if retained {
        RETAINED_SET
    } else {
        SET
    };
    if !config.row(family) {
        return String::new();
    }
    let id = format!("set/R{R}/D{D}/r{occupancy}/d{dates}/n{count}/ex{exclusion}/{zone_name}");
    let name = id.as_str();
    let local = civil(2024, 1, 1, 9, 0, 0);
    let start = Start::new(local, TimeDomain::Zoned);
    let expression = format!("FREQ=DAILY;COUNT={count}");
    let mut set = RecurrenceSet::<R, D>::new(start).unwrap();
    for _ in 0..occupancy {
        set.add_rule(Rule::parse(&expression).unwrap()).unwrap();
    }
    let mut selected = BTreeSet::new();
    let instant = |local| match zone.resolve(local).unwrap() {
        LocalResolution::Unique(t) => t.0,
        _ => panic!("stable set fixture"),
    };
    selected.insert(instant(local));
    if occupancy > 0 {
        for day in 0..count {
            selected.insert(instant(
                CivilDateTime::from_unix_seconds(local.unix_seconds() + signed(day) * 86400)
                    .unwrap(),
            ));
        }
    }
    // Include early, overlapping, and future explicit dates with alternating UTC and zoned domains.
    for day in 0..dates {
        let offset = if day == 0 {
            -1
        } else if day % 2 == 0 {
            signed(count) + signed(day)
        } else {
            signed(day)
        };
        let date = CivilDateTime::from_unix_seconds(local.unix_seconds() + offset * 86400).unwrap();
        let t = instant(date);
        let tagged = if day % 2 == 0 {
            Start::new(
                CivilDateTime::from_unix_seconds(t).unwrap(),
                TimeDomain::Utc,
            )
        } else {
            Start::new(date, TimeDomain::Zoned)
        };
        set.add_rdate_value(tagged).unwrap();
        selected.insert(t);
    }
    let mut excluded = BTreeSet::new();
    for (index, &t) in selected.iter().enumerate() {
        if excluded.len() >= D {
            break;
        }
        if exclusion == 2 || (exclusion == 1 && index % 2 == 0) {
            let value = Start::new(
                CivilDateTime::from_unix_seconds(t).unwrap(),
                TimeDomain::Utc,
            );
            set.add_exdate_value(value).unwrap();
            excluded.insert(t);
        }
    }
    let set = config.keep(set);
    let expected: Vec<_> = selected.difference(&excluded).copied().collect();
    let actual: Vec<_> = set
        .cursor(zone)
        .unwrap()
        .map(|item| item.unwrap().instant.0)
        .collect();
    assert_eq!(actual, expected);
    no_alloc(|| {
        assert_eq!(consume(set.cursor(zone).unwrap()), expected.len());
    });
    let calls = Calls::default();
    let counting = Counting {
        inner: zone,
        calls: &calls,
    };
    consume(set.cursor(&counting).unwrap());
    let construct = config.measure("construct", move || {
        black_box(set.cursor(zone).unwrap());
    });
    let first = isolated_next(config, || set.cursor(zone).unwrap(), false);
    let subsequent = isolated_next(config, || set.cursor(zone).unwrap(), true);
    let whole = config.measure("whole_stream", move || {
        consume(set.cursor(zone).unwrap());
    });
    let mut text = String::from("DTSTART;TZID=Fixture:20240101T090000\n");
    for _ in 0..occupancy {
        writeln!(text, "RRULE:{expression}").unwrap();
    }
    for date in set_explicit_text(local, dates, count, zone) {
        text.push_str(&date);
    }
    for &t in &excluded {
        let date = CivilDateTime::from_unix_seconds(t).unwrap();
        writeln!(text, "EXDATE:{}", compact(date, true)).unwrap();
    }
    let parsed = RecurrenceSet::<R, D>::parse(&text, Some("Fixture")).unwrap();
    assert_eq!(
        parsed
            .cursor(zone)
            .unwrap()
            .map(|o| o.unwrap().instant.0)
            .collect::<Vec<_>>(),
        expected
    );
    let text = config.keep(text);
    let parse_whole = config.measure("parse_construct_stream", move || {
        let parsed = RecurrenceSet::<R, D>::parse(black_box(text), Some("Fixture")).unwrap();
        consume(parsed.cursor(zone).unwrap());
    });
    format!(
        "{{\"name\":{},\"input\":{},\"rule_capacity\":{R},\"date_capacity\":{D},\
         \"rule_occupancy\":{occupancy},\"date_occupancy\":{dates},\
         \"selected_candidates\":{},\"emitted\":{},\"excluded\":{},\
         \"cursor_bytes\":{},\"callbacks_whole_stream\":{},\
         \"explicit_callbacks_separable\":{},\
         \"phases\":{{\"construct\":{construct},\"first_next\":{first},\"subsequent_next\":{subsequent},\
         \"whole_stream\":{whole},\"parse_construct_stream\":{parse_whole}}}}}",
        quoted(name),
        quoted(text),
        selected.len(),
        expected.len(),
        excluded.len(),
        size_of_val(&set.cursor(zone).unwrap()),
        calls.json(),
        occupancy == 0
    )
}

fn compact(date: CivilDateTime, utc: bool) -> String {
    format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}{}",
        date.year(),
        date.month(),
        date.day(),
        date.hour(),
        date.minute(),
        date.second(),
        if utc { "Z" } else { "" }
    )
}

fn set_explicit_text(
    local: CivilDateTime,
    dates: usize,
    count: usize,
    zone: &dyn TimeZoneResolver,
) -> Vec<String> {
    (0..dates)
        .map(|day| {
            let offset = if day == 0 {
                -1
            } else if day % 2 == 0 {
                signed(count) + signed(day)
            } else {
                signed(day)
            };
            let date =
                CivilDateTime::from_unix_seconds(local.unix_seconds() + offset * 86400).unwrap();
            if day % 2 == 0 {
                let LocalResolution::Unique(t) = zone.resolve(date).unwrap() else {
                    panic!("stable fixture");
                };
                format!(
                    "RDATE:{}\n",
                    compact(CivilDateTime::from_unix_seconds(t.0).unwrap(), true)
                )
            } else {
                format!("RDATE;TZID=Fixture:{}\n", compact(date, false))
            }
        })
        .collect()
}

fn set_capacity<const R: usize, const D: usize>(config: &mut Config<'_>, rows: &mut Vec<String>) {
    let mut occupancies = vec![0, 1, R];
    occupancies.dedup();
    let mut date_occupancies = vec![0, D / 2, D];
    date_occupancies.dedup();
    for occupancy in occupancies {
        for &dates in &date_occupancies {
            for count in [32, 256, 1024] {
                for exclusion in [0, 1, 2] {
                    if D == 0 && exclusion > 0 {
                        continue;
                    }
                    // "all" fills EXDATE capacity, which can be smaller than the stream.
                    rows.push(set_row::<R, D>(
                        config, occupancy, dates, count, exclusion, "utc", &Utc,
                    ));
                }
            }
        }
    }
}

fn set_matrix(config: &mut Config<'_>, rows: &mut Vec<String>) {
    macro_rules! capacities {
        ($r:literal) => {
            set_capacity::<$r, 0>(config, rows);
            set_capacity::<$r, 4>(config, rows);
            set_capacity::<$r, 32>(config, rows);
            set_capacity::<$r, 128>(config, rows);
        };
    }
    if config.suite == "all" {
        capacities!(1);
        capacities!(4);
        capacities!(16);
    } else {
        for occupancy in [1, 4] {
            for dates in [0, 16, 32] {
                for exclusion in [0, 1, 2] {
                    rows.push(set_row::<4, 32>(
                        config, occupancy, dates, 32, exclusion, "utc", &Utc,
                    ));
                }
            }
        }
    }
    let fixed = config.keep(FixedOffset::new(19800).unwrap());
    let jiff = config.keep(JiffResolver::new("America/New_York").unwrap());
    let chrono = config.keep(ChronoResolver::new("America/New_York").unwrap());
    // Explicit-only fixtures isolate calls for explicit dates. The short window
    // keeps the fixed-offset control equivalent.
    for (name, zone) in [
        ("fixed", fixed as &dyn TimeZoneResolver),
        ("jiff", jiff),
        ("chrono", chrono),
    ] {
        rows.push(set_row::<4, 32>(config, 0, 16, 32, 1, name, zone));
        rows.push(set_row::<4, 32>(config, 4, 16, 32, 1, name, zone));
    }
    if config.suite != "all" {
        rows.push(set_row::<4, 128>(config, 4, 0, 32, 2, "utc", &Utc));
    }
}

fn cron_row<'a>(
    config: &mut Config<'a>,
    name: &str,
    expression: &str,
    after: Timestamp,
    zone: &'a dyn TimeZoneResolver,
    control: &dyn TimeZoneResolver,
    policies: Policies,
) -> String {
    let schedule = config.keep(Schedule::parse(expression, Dialect::Vixie).unwrap());
    let expected: Vec<_> = schedule
        .cursor(after, control, policies)
        .take(10)
        .map(|o| o.unwrap().0)
        .collect();
    let actual: Vec<_> = schedule
        .cursor(after, zone, policies)
        .take(10)
        .map(|o| o.unwrap().0)
        .collect();
    assert_eq!(actual, expected, "{name}");
    assert_eq!(
        schedule
            .next_after(after, zone, policies)
            .unwrap()
            .map(|t| t.0),
        expected.first().copied()
    );
    no_alloc(|| {
        for item in schedule.cursor(after, zone, policies).take(10) {
            black_box(item.unwrap());
        }
    });
    let calls = Calls::default();
    let counting = Counting {
        inner: zone,
        calls: &calls,
    };
    for item in schedule.cursor(after, &counting, policies).take(10) {
        black_box(item.unwrap());
    }
    let construct = config.measure("construct", move || {
        black_box(schedule.cursor(black_box(after), zone, policies));
    });
    let first = isolated_next(config, || schedule.cursor(after, zone, policies), false);
    let subsequent = isolated_next(config, || schedule.cursor(after, zone, policies), true);
    let whole = config.measure("whole_stream", move || {
        for item in schedule.cursor(black_box(after), zone, policies).take(10) {
            black_box(item.unwrap());
        }
    });
    format!(
        "{{\"name\":{},\"input\":{},\"after\":{},\"policies\":{},\"emitted\":10,\
        \"cursor_bytes\":{},\"callbacks_whole_stream\":{},\
        \"phases\":{{\"construct\":{construct},\"first_next\":{first},\"subsequent_next\":{subsequent},\"whole_stream\":{whole}}}}}",
        quoted(name),
        quoted(expression),
        after.0,
        quoted(&format!("{policies:?}")),
        size_of_val(&schedule.cursor(after, zone, policies)),
        calls.json()
    )
}

#[expect(
    clippy::too_many_lines,
    reason = "Transition inputs and equivalent-backend assertions form one fixture matrix"
)]
fn transition_matrix(config: &mut Config<'_>, rows: &mut Vec<String>) {
    for (name, expression, reference_expression) in [
        ("dense", "* * * * * *", "* * * * * * *"),
        ("weekly", "0 0 0 * * FRI", "0 0 0 * * FRI *"),
        ("leap-day", "0 0 0 29 FEB *", "0 0 0 29 FEB * *"),
    ] {
        use std::str::FromStr as _;
        let after = Timestamp(civil(2024, 1, 1, 0, 0, 0).unix_seconds());
        if config.row(CRON) {
            let reference = cron::Schedule::from_str(reference_expression).unwrap();
            let expected: Vec<_> = reference
                .after(&DateTime::from_timestamp(after.0, 0).unwrap())
                .take(10)
                .map(|date| date.timestamp())
                .collect();
            let schedule = Schedule::parse(expression, Dialect::Vixie).unwrap();
            assert_eq!(
                schedule
                    .cursor(after, &Utc, Policies::default())
                    .take(10)
                    .map(|o| o.unwrap().0)
                    .collect::<Vec<_>>(),
                expected
            );
            rows.push(cron_row(
                config,
                &format!("cron/{name}/utc"),
                expression,
                after,
                &Utc,
                &Utc,
                Policies::default(),
            ));
        }
        if !config.row(CRON) {
            continue;
        }
        let fixed = config.keep(FixedOffset::new(19800).unwrap());
        rows.push(cron_row(
            config,
            &format!("cron/{name}/fixed"),
            expression,
            Timestamp(after.0 - 19800),
            fixed,
            fixed,
            Policies::default(),
        ));
    }
    for (zone_name, fixtures) in [
        (
            "America/New_York",
            vec![
                (
                    "stable",
                    "* * * * * *",
                    civil(2024, 3, 7, 12, 0, 0),
                    GapPolicy::Skip,
                ),
                (
                    "shifted",
                    "* * * * * *",
                    civil(2024, 3, 7, 12, 0, 0),
                    GapPolicy::ShiftForward,
                ),
                (
                    "gap",
                    "0 30 2 * * *",
                    civil(2024, 3, 10, 7, 10, 0),
                    GapPolicy::ShiftForward,
                ),
                (
                    "fold",
                    "0 */15 * * * *",
                    civil(2024, 11, 3, 5, 45, 0),
                    GapPolicy::Skip,
                ),
            ],
        ),
        (
            "Australia/Lord_Howe",
            vec![
                (
                    "fold",
                    "0 */15 * * * *",
                    civil(2024, 4, 6, 14, 45, 0),
                    GapPolicy::Skip,
                ),
                (
                    "gap",
                    "0 15 2 * * *",
                    civil(2024, 10, 5, 15, 0, 0),
                    GapPolicy::ShiftForward,
                ),
            ],
        ),
        (
            "Pacific/Apia",
            vec![(
                "gap",
                "0 0 12 * * *",
                civil(2011, 12, 29, 10, 0, 0),
                GapPolicy::ShiftForward,
            )],
        ),
    ] {
        let jiff = config.keep(JiffResolver::new(zone_name).unwrap());
        let chrono = config.keep(ChronoResolver::new(zone_name).unwrap());
        if config.row(RESOLVER) {
            let jiff_construct = config.measure("jiff", move || {
                black_box(JiffResolver::new(black_box(zone_name)).unwrap());
            });
            let chrono_construct = config.measure("chrono", move || {
                black_box(ChronoResolver::new(black_box(zone_name)).unwrap());
            });
            rows.push(format!(
                "{{\"name\":{},\"input\":{},\"phases\":{{\"construct\":{jiff_construct}}}}}",
                quoted(&format!("resolver/{zone_name}/jiff")),
                quoted(zone_name)
            ));
            rows.push(format!(
                "{{\"name\":{},\"input\":{},\"phases\":{{\"construct\":{chrono_construct}}}}}",
                quoted(&format!("resolver/{zone_name}/chrono")),
                quoted(zone_name)
            ));
        }
        for (name, expression, after, gap) in fixtures {
            let policies = Policies {
                gap,
                fold: FoldPolicy::Both,
            };
            let after = Timestamp(after.unix_seconds());
            let jiff = jiff as &dyn TimeZoneResolver;
            let chrono = chrono as &dyn TimeZoneResolver;
            let backends = [("jiff", jiff, chrono), ("chrono", chrono, jiff)];
            for (backend, zone, control) in backends {
                if config.row(CRON) {
                    rows.push(cron_row(
                        config,
                        &format!("cron/{zone_name}/{name}/{backend}"),
                        expression,
                        after,
                        zone,
                        control,
                        policies,
                    ));
                }
            }
            for (backend, zone, _) in backends {
                if !config.row(TRANSITION) {
                    continue;
                }
                let local = jiff.local_at(after).unwrap();
                let rule_expression = "FREQ=DAILY;BYHOUR=2;BYMINUTE=15;COUNT=2";
                let rule = Rule::parse(rule_expression).unwrap();
                let start = Start::new(local, TimeDomain::Zoned);
                let expected: Vec<_> = rule
                    .cursor(start, chrono)
                    .unwrap()
                    .map(|o| o.unwrap().instant.0)
                    .collect();
                rows.push(rule_row(
                    config,
                    &format!("rrule/{zone_name}/{name}/{backend}"),
                    rule_expression,
                    start,
                    zone,
                    &expected,
                    1,
                ));
            }
        }
    }
}

struct Failing;
impl TimeZoneResolver for Failing {
    fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
        Utc.local_at(instant)
    }
    fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        if local.hour() == 10 {
            Err(ResolveError::OutOfRange)
        } else {
            Utc.resolve(local)
        }
    }
    fn offset_bounds(&self) -> (i32, i32) {
        (-1, 1)
    }
}

fn consume_error(mut cursor: impl Iterator<Item = Result<Occurrence, Error>>) -> (usize, usize) {
    let mut successful = 0;
    let mut errors = 0;
    for item in cursor.by_ref() {
        match item {
            Ok(occurrence) => {
                black_box(occurrence);
                successful += 1;
            }
            Err(error) => {
                assert_eq!(error, Error::TimeZone(ResolveError::OutOfRange));
                errors += 1;
            }
        }
    }
    assert!(cursor.next().is_none());
    assert_eq!(errors, 1);
    (successful, errors)
}

fn edge_checks(config: &mut Config<'_>, rows: &mut Vec<String>) {
    if config.row(EDGES) {
        rows.push(failing_set(config));
    }
    shifted_collisions(config, rows);
}

fn failing_set(config: &mut Config<'_>) -> String {
    let mut set =
        RecurrenceSet::<4, 32>::new(Start::new(civil(2024, 1, 1, 9, 0, 0), TimeDomain::Zoned))
            .unwrap();
    set.add_rule(Rule::parse("FREQ=HOURLY;COUNT=3").unwrap())
        .unwrap();
    set.add_rule(Rule::parse("FREQ=DAILY;COUNT=3").unwrap())
        .unwrap();
    let mut cursor = set.cursor(&Failing).unwrap();
    let mut errors = 0;
    while let Some(item) = cursor.next() {
        if item.is_err() {
            errors += 1;
            assert!(cursor.next().is_none());
        }
    }
    assert_eq!(errors, 1);
    assert!(cursor.next().is_none());
    let set = config.keep(set);
    let expected = consume_error(set.cursor(&Failing).unwrap());
    no_alloc(|| {
        assert_eq!(consume_error(set.cursor(&Failing).unwrap()), expected);
    });
    let construct = config.measure("construct", move || {
        black_box(set.cursor(&Failing).unwrap());
    });
    let first = isolated_next(config, || set.cursor(&Failing).unwrap(), false);
    let subsequent = isolated_next(config, || set.cursor(&Failing).unwrap(), true);
    let whole = config.measure("whole_stream", move || {
        assert_eq!(consume_error(set.cursor(&Failing).unwrap()), expected);
    });
    format!(
        "{{\"name\":\"set/failing-with-pending-rule\",\"input\":\"FREQ=HOURLY;COUNT=3 + FREQ=DAILY;COUNT=3; fail local hour10\",\
         \"emitted\":{},\"errors\":{},\"phases\":{{\"construct\":{construct},\
         \"first_next\":{first},\"subsequent_next\":{subsequent},\"whole_stream\":{whole}}}}}",
        expected.0, expected.1
    )
}

fn shifted_collisions(config: &mut Config<'_>, rows: &mut Vec<String>) {
    for name in ["America/New_York", "Australia/Lord_Howe", "Pacific/Apia"] {
        if !config.row(EDGES) {
            continue;
        }
        let (a, b) = (
            JiffResolver::new(name).unwrap(),
            ChronoResolver::new(name).unwrap(),
        );
        let local = match name {
            "America/New_York" => civil(2024, 3, 10, 2, 30, 0),
            "Australia/Lord_Howe" => civil(2024, 10, 6, 2, 15, 0),
            _ => civil(2011, 12, 30, 12, 0, 0),
        };
        let mut set = RecurrenceSet::<4, 32>::new(Start::new(local, TimeDomain::Zoned)).unwrap();
        set.add_rule(Rule::parse("FREQ=DAILY;COUNT=3").unwrap())
            .unwrap();
        set.add_rdate(local).unwrap();
        let resolved = resolve(
            &a,
            local,
            Policies {
                gap: GapPolicy::ShiftForward,
                fold: FoldPolicy::Earlier,
            },
        )
        .unwrap()[0]
            .unwrap();
        set.add_rdate_value(Start::new(
            CivilDateTime::from_unix_seconds(resolved.0).unwrap(),
            TimeDomain::Utc,
        ))
        .unwrap();
        let x: Vec<_> = set.cursor(&a).unwrap().collect();
        let y: Vec<_> = set.cursor(&b).unwrap().collect();
        assert_eq!(x, y);
        assert_eq!(
            x.iter()
                .filter(|o| o.as_ref().unwrap().instant == resolved)
                .count(),
            1
        );
        no_alloc(|| {
            consume(set.cursor(&a).unwrap());
        });
        let id = format!("set/shifted-explicit-collision/{name}");
        let name = id.as_str();
        let set = config.keep(set);
        let a = config.keep(a);
        let emitted = x.len();
        let construct = config.measure("construct", move || {
            black_box(set.cursor(a).unwrap());
        });
        let first = isolated_next(config, || set.cursor(a).unwrap(), false);
        let subsequent = isolated_next(config, || set.cursor(a).unwrap(), true);
        let whole = config.measure("whole_stream", move || {
            assert_eq!(consume(set.cursor(a).unwrap()), emitted);
        });
        rows.push(format!(
            "{{\"name\":{},\"input\":{},\"emitted\":{},\"cursor_bytes\":{},\
             \"phases\":{{\"construct\":{construct},\"first_next\":{first},\
             \"subsequent_next\":{subsequent},\"whole_stream\":{whole}}}}}",
            quoted(name),
            quoted(&format!(
                "{local:?}; zoned + UTC explicit collision; FREQ=DAILY;COUNT=3"
            )),
            x.len(),
            size_of_val(&set.cursor(a).unwrap())
        ));
    }
}

fn clock(config: &mut Config<'_>, rows: &mut Vec<String>) {
    let local = civil(2024, 1, 1, 0, 0, 0);
    let start = Start::new(local, TimeDomain::Utc);
    let all = (0..60).map(|n| n.to_string()).collect::<Vec<_>>().join(",");
    for (name, fields, position, expected) in [
        ("dense", all.as_str(), "", (0..3600).collect::<Vec<i64>>()),
        ("sparse", "0,30", "", vec![0, 30, 1800, 1830]),
        ("last", all.as_str(), ";BYSETPOS=-1", vec![3599]),
    ] {
        if !config.row(CLOCK) {
            continue;
        }
        let text = format!(
            "FREQ=DAILY;BYHOUR=0;BYMINUTE={fields};BYSECOND={fields}{position};COUNT={}",
            expected.len()
        );
        let rule = Rule::parse(text).unwrap();
        let rule = config.keep(rule);
        let cursor = move || rule.cursor(start, &Utc).unwrap();
        assert!(
            cursor()
                .map(|item| item.unwrap().instant.0 - local.unix_seconds())
                .eq(expected.iter().copied())
        );
        let count = expected.len();
        let timing = config.timed(
            "stream",
            Some(Throughput::Elements(u64::try_from(count).unwrap())),
            false,
            move || consume(cursor()),
        );
        rows.push(format!(
            r#"{{"name":"clock/{name}","timing":{timing},"emitted":{count},"cursor_bytes":{}}}"#,
            size_of_val(&cursor())
        ));
    }
}

fn parse_rule() -> Rule {
    Rule::parse(black_box("FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1")).unwrap()
}

fn benchmarks(driver: &mut Criterion) {
    let fixtures = Arena::new();
    let mut config = Config::new(&fixtures, Some(driver));
    let rows = matrices(&mut config);
    assert!(!rows.is_empty(), "unknown suite or missing feature");
    if let Some(path) = env::var_os("CHRONOWEAVE_METRICS") {
        fs::write(path, format!("[{}]\n", rows.join(",\n"))).unwrap();
    }
}

fn matrices(config: &mut Config<'_>) -> Vec<String> {
    let mut rows = Vec::new();
    let all = config.suite == "all";
    if all || config.suite == "retained" {
        if config.row(PARSE_RULE) {
            config.measure("monthly", parse_rule);
        }
        edge_checks(config, &mut rows);
        rule_matrix(config, &mut rows);
        set_matrix(config, &mut rows);
        transition_matrix(config, &mut rows);
    }
    if all || config.suite == "subdaily" {
        subdaily_matrix(config, &mut rows);
    }
    if all || config.suite == "extended" {
        extended::matrix(config, &mut rows);
    }
    if all || config.suite == "clock" {
        clock(config, &mut rows);
    }
    #[cfg(feature = "alloc")]
    if all || config.suite == "lists" {
        extended::streams(config, &mut rows);
    }
    #[cfg(feature = "alloc")]
    if config.suite == "scale" {
        scale::matrix(config, &mut rows);
    }
    #[cfg(all(feature = "serde", feature = "periods"))]
    if all || config.suite == "codec" {
        codec::matrix(config, &mut rows);
    }
    #[cfg(all(feature = "serde", feature = "periods"))]
    if all || config.suite == "labels" {
        codec::labels(config, &mut rows);
    }
    rows
}

macro_rules! workloads {
    ($($id:ident, $run:ident, $family:literal, $name:literal, [$($phase:ident),+];)+) => {
        $(
            #[metabench::benchmark($id, $family, $name)]
            $(#[benches::$phase(iter = cases($id, stringify!($phase)), setup = prepare)])+
            fn $run(mut job: Job) -> Job {
                job.run();
                job
            }
        )+
        metabench::main!(
            criterion = benchmarks,
            gungraun = {
                config = gungraun::LibraryBenchmarkConfig::default().pass_through_env("CHRONOWEAVE_SUITE");
            },
            benchmarks = [$($id),+],
            allocator = Meter
        );
    };
}

workloads! {
    PARSE_RULE, parse, "rrule", "parse", [monthly];
    POSITIONAL, positional, "positional", "rule", [construct, parse, construct_first_next, first_next, subsequent_next, whole_stream, parse_construct_stream];
    RETAINED, retained, "rrule-retained", "rule", [construct, parse, construct_first_next, first_next, subsequent_next, whole_stream, parse_construct_stream];
    SUBDAILY, subdaily, "subdaily", "rule", [construct, parse, construct_first_next, first_next, subsequent_next, whole_stream, parse_construct_stream];
    TRANSITION, transition, "rrule", "transition", [construct, parse, construct_first_next, first_next, subsequent_next, whole_stream, parse_construct_stream];
    NAMED, named, "extended", "rrule", [construct, parse, construct_first_next, first_next, subsequent_next, whole_stream, parse_construct_stream];
    SET, set, "set", "capacity", [construct, first_next, subsequent_next, whole_stream, parse_construct_stream];
    ZONED_SET, zoned_set, "set", "zoned", [construct, first_next, subsequent_next, whole_stream, parse_construct_stream];
    RETAINED_SET, retained_set, "set", "retained", [construct, first_next, subsequent_next, whole_stream, parse_construct_stream];
    EDGES, edges, "set", "edge", [construct, first_next, subsequent_next, whole_stream];
    CRON, cron, "cron", "cursor", [construct, first_next, subsequent_next, whole_stream];
    RESOLVER, resolver, "resolver", "timezone", [jiff, chrono];
    CLOCK, clocks, "clock", "daily", [stream];
    COUNT, count, "extended", "count", [query];
    PREVIOUS, previous, "extended", "cron", [previous_before, previous_matching, cron_parse];
    WEEKLY, weekly, "extended", "weekly", [between, matches];
    EXPLICIT, explicit, "extended", "alloc", [construct, next];
    PERIOD, period, "extended", "period", [construct, stream];
    LISTS, lists, "lists", "dates", [first_next, stream];
    SAVE, save, "codec", "save", [stream, owned];
    LOAD, load, "codec", "load", [str, reader];
    LABELS, labels, "labels", "storage", [construct, clone];
    DATES, dates, "scale", "dates", [build, seek, stream];
    RULES, rules, "scale", "rules", [first];
    MILLION_RULES, million_rules, "scale", "rules_million", [first, next_after];
}
