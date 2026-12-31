use super::{BatchSize, Criterion, SamplingMode, Throughput, matrices, quoted};
use metabench::BenchmarkIdentity;
use std::{any::Any, collections::BTreeMap, env, hint::black_box, sync::LazyLock};
use typed_arena::Arena;

type Fixtures = Arena<Box<dyn Any>>;
type Operation<'a> = Box<dyn FnMut() + 'a>;

// An isolated next() borrows the set and resolver for the entire measurement.
self_cell::self_cell! {
    pub(super) struct Job {
        owner: Fixtures,
        #[covariant]
        dependent: Operation,
    }
}

impl Job {
    pub(super) fn run(&mut self) {
        self.with_dependent_mut(|_, op| op());
    }
}

#[derive(Clone, Copy)]
pub(super) struct Case {
    family: BenchmarkIdentity,
    index: usize,
    phase: &'static str,
}

pub(super) struct Config<'a> {
    pub(super) suite: String,
    fixtures: &'a Fixtures,
    driver: Option<&'a mut Criterion>,
    selected: Option<Case>,
    counts: BTreeMap<BenchmarkIdentity, usize>,
    current: Option<(BenchmarkIdentity, usize)>,
    operation: Option<Operation<'a>>,
}

impl<'a> Config<'a> {
    pub(super) fn new(fixtures: &'a Fixtures, driver: Option<&'a mut Criterion>) -> Self {
        Self {
            suite: env::var("CHRONOWEAVE_SUITE").unwrap_or_else(|_| "all".into()),
            fixtures,
            driver,
            selected: None,
            counts: BTreeMap::new(),
            current: None,
            operation: None,
        }
    }

    pub(super) fn keep<T: 'static>(&self, value: T) -> &'a T {
        self.fixtures.alloc(Box::new(value)).downcast_ref().unwrap()
    }

    // Discovery walks the same matrix as Criterion without building the inputs.
    // Each indexed native worker prepares only its own row.
    pub(super) fn row(&mut self, family: BenchmarkIdentity) -> bool {
        let count = self.counts.entry(family).or_default();
        let index = *count;
        *count += 1;
        self.current = Some((family, index));
        self.driver.is_some()
            || self
                .selected
                .is_some_and(|case| case.family == family && case.index == index)
    }

    pub(super) fn id(&self, phase: &str) -> String {
        let (family, index) = self.current.unwrap();
        format!("{family}/{phase}_{index}")
    }

    pub(super) fn measure<T>(&mut self, phase: &str, op: impl FnMut() -> T + 'a) -> String {
        self.timed(phase, None, false, op)
    }

    pub(super) fn timed<T>(
        &mut self,
        phase: &str,
        throughput: Option<Throughput>,
        flat: bool,
        mut op: impl FnMut() -> T + 'a,
    ) -> String {
        let id = self.id(phase);
        if let Some(driver) = &mut self.driver {
            let (group, name) = id.rsplit_once('/').unwrap();
            let mut group = driver.benchmark_group(group);
            if let Some(throughput) = throughput {
                group.throughput(throughput);
            }
            if flat {
                group.sampling_mode(SamplingMode::Flat);
            }
            group.bench_function(name, |b| b.iter(&mut op));
        } else if self.selected.unwrap().phase == phase {
            self.operation = Some(Box::new(move || {
                black_box(op());
            }));
        }
        quoted(&id)
    }

    pub(super) fn batched<I: 'a, T: 'a>(
        &mut self,
        phase: &str,
        mut setup: impl FnMut() -> I,
        mut op: impl FnMut(&mut I) -> T + 'a,
        batch: BatchSize,
        throughput: Option<Throughput>,
    ) -> String {
        let id = self.id(phase);
        if let Some(driver) = &mut self.driver {
            let (group, name) = id.rsplit_once('/').unwrap();
            let mut group = driver.benchmark_group(group);
            if let Some(throughput) = throughput {
                group
                    .sampling_mode(SamplingMode::Flat)
                    .throughput(throughput);
            }
            group.bench_function(name, |b| b.iter_batched_ref(&mut setup, &mut op, batch));
        } else if self.selected.unwrap().phase == phase {
            let mut input = setup();
            let mut output = None;
            self.operation = Some(Box::new(move || {
                black_box(output.insert(op(&mut input)));
            }));
        }
        quoted(&id)
    }
}

pub(super) fn cases(family: BenchmarkIdentity, phase: &'static str) -> impl Iterator<Item = Case> {
    static COUNTS: LazyLock<BTreeMap<BenchmarkIdentity, usize>> = LazyLock::new(|| {
        let fixtures = Fixtures::new();
        let mut config = Config::new(&fixtures, None);
        matrices(&mut config);
        assert!(
            !config.counts.is_empty(),
            "unknown suite or missing feature"
        );
        config.counts
    });
    (0..COUNTS.get(&family).copied().unwrap_or_default()).map(move |index| Case {
        family,
        index,
        phase,
    })
}

pub(super) fn prepare(case: Case) -> Job {
    Job::new(Fixtures::new(), |fixtures| {
        let mut config = Config::new(fixtures, None);
        config.selected = Some(case);
        matrices(&mut config);
        config.operation.expect("registered phase")
    })
}
