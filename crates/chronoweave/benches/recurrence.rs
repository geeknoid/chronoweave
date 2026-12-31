//! Compare equivalent cron queries and recurrence streams after parsing.
use chrono::DateTime;
use chronoweave::{
    chrono::ChronoResolver,
    core::{CivilDateTime, FoldPolicy, GapPolicy, Policies, Timestamp, Utc},
    cron::{Dialect, Schedule},
    jiff::JiffResolver,
    rrule::{Rule, Start, TimeDomain},
};
use metabench::__private::criterion::{Criterion, Throughput};
use rrule::RRuleSet;
use std::{hint::black_box, str::FromStr as _};

#[metabench::benchmark(PARSE_CRON, "cron", "parse")]
fn parse_cron() -> Schedule {
    Schedule::parse(black_box("0 0 0 * * FRI"), Dialect::Vixie).expect("valid expression")
}

struct Cron {
    schedule: Schedule,
    reference: cron::Schedule,
    croner: croner::Cron,
    after: DateTime<chrono::Utc>,
}

impl Cron {
    fn new(expression: &str, reference: &str) -> Self {
        let fixture = Self {
            schedule: Schedule::parse(expression, Dialect::Vixie).expect("cron expression"),
            reference: cron::Schedule::from_str(reference).expect("cron reference"),
            croner: croner::Cron::from_str(expression).expect("croner reference"),
            after: DateTime::from_timestamp(Self::EPOCH, 0).expect("benchmark date"),
        };
        let expected = fixture
            .schedule
            .next_after(Timestamp(Self::EPOCH), &Utc, Policies::default())
            .expect("UTC")
            .expect("occurrence")
            .0;
        assert_eq!(
            fixture
                .reference
                .after(&fixture.after)
                .next()
                .expect("reference")
                .timestamp(),
            expected
        );
        assert_eq!(
            fixture
                .croner
                .find_next_occurrence(&fixture.after, false)
                .expect("reference")
                .timestamp(),
            expected
        );
        fixture
    }

    const EPOCH: i64 = 1_704_067_200;

    fn chronoweave(&self) {
        let _ = black_box(self.schedule.next_after(
            black_box(Timestamp(Self::EPOCH)),
            &Utc,
            Policies::default(),
        ));
    }

    fn cron(&self) {
        black_box(self.reference.after(black_box(&self.after)).next());
    }

    fn croner(&self) {
        let _ = black_box(
            self.croner
                .find_next_occurrence(black_box(&self.after), false),
        );
    }
}

struct Timezone {
    schedule: Schedule,
    after: Timestamp,
    policies: Policies,
    jiff: JiffResolver,
    chrono: ChronoResolver,
}

impl Timezone {
    fn new(expression: &str, date: (u8, u8, u8, u8), gap: GapPolicy) -> Self {
        let jiff = JiffResolver::new("America/New_York").expect("timezone");
        let chrono = ChronoResolver::new("America/New_York").expect("timezone");
        let policies = Policies {
            gap,
            fold: FoldPolicy::Both,
        };
        let (month, day, hour, minute) = date;
        let after = Timestamp(
            CivilDateTime::new(2024, month, day, hour, minute, 0)
                .expect("date")
                .unix_seconds(),
        );
        let schedule = Schedule::parse(expression, Dialect::Vixie).expect("cron expression");
        assert_eq!(
            schedule.next_after(after, &jiff, policies).expect("jiff"),
            schedule
                .next_after(after, &chrono, policies)
                .expect("chrono"),
        );
        Self {
            schedule,
            after,
            policies,
            jiff,
            chrono,
        }
    }

    fn jiff(&self) {
        let _ = black_box(self.schedule.next_after(
            black_box(self.after),
            &self.jiff,
            self.policies,
        ));
    }

    fn chrono(&self) {
        let _ = black_box(self.schedule.next_after(
            black_box(self.after),
            &self.chrono,
            self.policies,
        ));
    }
}

struct Stream {
    start: Start,
    rule: Rule,
    reference: RRuleSet,
}

impl Stream {
    fn new(day: u8, expression: &str) -> Self {
        let start = Start::new(
            CivilDateTime::new(2024, 1, day, 9, 0, 0).expect("date"),
            TimeDomain::Utc,
        );
        let rule = Rule::parse(expression).expect("rule");
        let reference = RRuleSet::from_str(&format!(
            "DTSTART:202401{day:02}T090000Z\nRRULE:{expression}"
        ))
        .expect("reference");
        let actual: Vec<_> = rule
            .cursor(start, &Utc)
            .expect("cursor")
            .map(|t| t.expect("occurrence").instant.0)
            .collect();
        let expected: Vec<_> = (&reference)
            .into_iter()
            .take(32)
            .map(|t| t.timestamp())
            .collect();
        assert_eq!(actual, expected, "{expression}");
        Self {
            start,
            rule,
            reference,
        }
    }

    fn chronoweave(&self) {
        let cursor = self
            .rule
            .cursor(black_box(self.start), &Utc)
            .expect("cursor");
        black_box(cursor.take(32).last());
    }

    fn rrule(&self) {
        black_box(black_box(&self.reference).into_iter().take(32).last());
    }
}

// Return the owned fixture so native engines exclude its destruction.
macro_rules! comparisons {
    ($($id:ident, $run:ident, $group:literal, $name:literal, $fixture:expr,
       [$($method:ident),+] $(, $throughput:expr)?;)+) => {
        $(
            #[metabench::benchmark($id, $group, $name)]
            $(#[bench::$method({
                let input = $fixture;
                Box::new(move || input.$method())
            })])+
            fn $run<F: Fn()>(input: Box<F>) -> Box<F> {
                input();
                input
            }
        )+

        fn benchmarks(c: &mut Criterion) {
            c.benchmark_group(PARSE_CRON.group_name())
                .bench_function(PARSE_CRON.benchmark_name(), |b| b.iter(parse_cron));
            $({
                let input = $fixture;
                let mut group = c.benchmark_group($id.to_string());
                $(group.throughput($throughput);)?
                $(group.bench_function(stringify!($method), |b| b.iter(|| input.$method()));)+
            })+
        }

        metabench::main!(criterion = benchmarks, benchmarks = [PARSE_CRON, $($id),+]);
    };
}

comparisons! {
    DENSE, dense, "cron", "dense", Cron::new("* * * * * *", "* * * * * * *"), [chronoweave, cron, croner];
    WEEKLY, weekly, "cron", "weekly", Cron::new("0 0 0 * * FRI", "0 0 0 * * FRI *"), [chronoweave, cron, croner];
    LEAP, leap, "cron", "leap-day", Cron::new("0 0 0 29 FEB *", "0 0 0 29 FEB * *"), [chronoweave, cron, croner];
    STABLE, stable, "timezone", "stable-dense",
        Timezone::new("* * * * * *", (3, 7, 12, 0), GapPolicy::Skip), [jiff, chrono];
    SHIFTED, shifted, "timezone", "shifted-dense",
        Timezone::new("* * * * * *", (3, 7, 12, 0), GapPolicy::ShiftForward), [jiff, chrono];
    GAP, gap, "timezone", "gap",
        Timezone::new("0 30 2 * * *", (3, 10, 7, 10), GapPolicy::ShiftForward), [jiff, chrono];
    FOLD, fold, "timezone", "fold",
        Timezone::new("0 */15 * * * *", (11, 3, 5, 45), GapPolicy::Skip), [jiff, chrono];
    SECONDS, seconds, "rrule", "dense",
        Stream::new(1, "FREQ=SECONDLY;COUNT=32"), [chronoweave, rrule], Throughput::Elements(32);
    WEEKS, weeks, "rrule", "weekly",
        Stream::new(2, "FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,SU;WKST=MO;COUNT=32"),
        [chronoweave, rrule], Throughput::Elements(32);
    BUSINESS, business, "rrule", "last-business-day",
        Stream::new(31, "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1;COUNT=32"),
        [chronoweave, rrule], Throughput::Elements(32);
}
