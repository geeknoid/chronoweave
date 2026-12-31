//! Distant-start queries, with COUNT replay measured separately.
use chronoweave::{
    core::{CivilDateTime, Timestamp, Utc},
    rrule::{Rule, Start, TimeDomain},
};
use metabench::__private::criterion::{BenchmarkId, Criterion};
use std::{hint::black_box, time::Duration};

fn fixture(text: &str, year: i32) -> (Rule, Start, Timestamp) {
    let query = Timestamp(
        CivilDateTime::new(2024, 1, 1, 0, 0, 0)
            .expect("date")
            .unix_seconds(),
    );
    let start = Start::new(
        CivilDateTime::new(year, 1, 1, 0, 0, 0).expect("date"),
        TimeDomain::Utc,
    );
    (Rule::parse(text).expect("rule"), start, query)
}

const SECONDLY: &str = "FREQ=SECONDLY;INTERVAL=7";
const MONTHLY: &str = "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1";
const COUNTED: &str = "FREQ=DAILY;COUNT=10000";

#[metabench::benchmark(SEEK, "seeking", "next_after")]
#[bench::secondly_from_year_1(fixture(SECONDLY, 1))]
#[bench::monthly_from_year_1(fixture(MONTHLY, 1))]
#[bench::daily_count_from_2000(fixture(COUNTED, 2000))]
fn seek((rule, start, query): (Rule, Start, Timestamp)) -> Option<Timestamp> {
    rule.next_after(start, black_box(query), &Utc)
        .expect("query")
        .map(|occurrence| occurrence.instant)
}

fn seeking(c: &mut Criterion) {
    let mut group = c.benchmark_group(SEEK.group_name());
    group
        .sample_size(10)
        .warm_up_time(Duration::from_millis(250))
        .measurement_time(Duration::from_secs(1));
    for (name, text, year) in [
        ("secondly_from_year_1", SECONDLY, 1),
        ("monthly_from_year_1", MONTHLY, 1),
        ("daily_count_from_2000", COUNTED, 2000),
    ] {
        let input = fixture(text, year);
        group.bench_with_input(
            BenchmarkId::new(SEEK.benchmark_name(), name),
            &input,
            |b, &case| b.iter(|| seek(case)),
        );
    }
    group.finish();
}
metabench::main!(criterion = seeking, benchmarks = [SEEK]);
