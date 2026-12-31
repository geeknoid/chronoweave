//! Compare scalar, word-at-a-time and SIMD kernels with the public parser and cursor.
//! Run with and without `--features chronoweave/simd` to measure the integrated path.
//! On an AMD EPYC 7763 with SSE2, the 16 KiB boundary case took 144 to 154 us
//! without SIMD and 118 to 124 us with SIMD. The 48-byte case took 674 to 675 ns
//! and 598 to 639 ns. The short, frequently folded case varied from 630 to 871 ns
//! with SIMD, versus 673 to 715 ns without it.
//! A vector timestamp decoder increased single-value parse time from 36 to 65 ns.
//! For 2024, building vector masks took 14 to 16 us versus 2 to 10 us for the cursor.
//! A reverse lookup with an immediate match took 4 ns with vectors versus 2 ns without.
use chronoweave::{
    core::{CivilDate, CivilDateTime, Timestamp, Utc},
    cron::{Dialect, Schedule},
    rrule::{AllocRecurrenceSet, RecurrenceSet, Rule, SetLimits, Start, TimeDomain, Until},
};
use chronoweaver_simd::find_fold;
use metabench::__private::criterion::{Criterion, Throughput};
use std::hint::black_box;
use wide::{u8x16, u64x2};

fn scalar(input: &[u8]) -> Option<usize> {
    input
        .windows(3)
        .position(|w| matches!(w, b"\r\n " | b"\r\n\t"))
}

fn portable(input: &[u8]) -> Option<usize> {
    let (words, tail) = input.as_chunks::<8>();
    for (i, word) in words.iter().enumerate() {
        let x = u64::from_ne_bytes(*word) ^ u64::from_ne_bytes([b'\r'; 8]);
        if x.wrapping_sub(0x0101_0101_0101_0101) & !x & 0x8080_8080_8080_8080 != 0 {
            let offset = i * 8;
            if let Some(index) = scalar(&input[offset..input.len().min(offset + 10)]) {
                return Some(offset + index);
            }
        }
    }
    scalar(tail).map(|i| i + words.len() * 8)
}

fn unfold<'a>(
    mut bytes: &'a [u8],
    output: &'a mut [u8],
    find: impl Fn(&[u8]) -> Option<usize>,
) -> &'a [u8] {
    let mut used = 0;
    while let Some(n) = find(bytes) {
        output[used..used + n].copy_from_slice(&bytes[..n]);
        used += n;
        bytes = &bytes[n + 3..];
    }
    if used == 0 {
        return bytes;
    }
    output[used..used + bytes.len()].copy_from_slice(bytes);
    &output[..used + bytes.len()]
}

#[metabench::benchmark(FOLD, "fold", "boundary")]
fn boundary() -> Option<usize> {
    find_fold(black_box(b"DTSTART;TZID=ab\r\n c:20240101T000000"))
}

struct Line {
    label: String,
    raw: Vec<u8>,
    buf: [u8; 16384],
}

impl Line {
    fn new(len: usize, stride: usize) -> Self {
        let label = format!(
            "abé{}",
            "x".repeat(len - 4 - "DTSTART;TZID=:20240101T000000".len())
        );
        let text = format!("DTSTART;TZID={label}:20240101T000000");
        let expected = RecurrenceSet::<0, 0>::parse(&text, Some(&label)).expect("fixture");
        let mut raw = vec![0];
        for (i, &byte) in text.as_bytes().iter().enumerate() {
            if i > 0 && stride != 0 && i % stride == 0 {
                raw.extend_from_slice(b"\r\n\t");
            }
            raw.push(byte);
        }
        let bytes = &raw[1..];
        assert_eq!(
            RecurrenceSet::<0, 0>::parse_bytes(bytes, Some(&label)).expect("line"),
            expected
        );
        let mut buf = [0; 16384];
        for search in [scalar, portable, find_fold] {
            assert_eq!(unfold(bytes, &mut buf, search), text.as_bytes());
        }
        Self { label, raw, buf }
    }

    fn throughput(&self) -> Throughput {
        Throughput::Bytes((self.raw.len() - 1).try_into().expect("length"))
    }

    fn parser(&self) {
        black_box(
            RecurrenceSet::<0, 0>::parse_bytes(black_box(&self.raw[1..]), Some(&self.label))
                .expect("line"),
        );
    }

    fn search(&mut self, find: fn(&[u8]) -> Option<usize>) {
        black_box(unfold(black_box(&self.raw[1..]), &mut self.buf, find));
    }
}

fn timestamp(text: &str, vector: bool) -> Option<Until> {
    let bytes: [u8; 16] = text.as_bytes().try_into().ok()?;
    if bytes[8] != b'T' || bytes[15] != b'Z' {
        return None;
    }
    let digits = if vector {
        let raw = u8x16::new(bytes) - u8x16::splat(b'0');
        let valid = raw
            .saturating_sub(u8x16::splat(9))
            .cmp_eq(u8x16::splat(0))
            .move_mask();
        if valid & 0x7eff != 0x7eff {
            return None;
        }
        raw.to_array()
    } else {
        if !bytes[..8]
            .iter()
            .chain(&bytes[9..15])
            .all(u8::is_ascii_digit)
        {
            return None;
        }
        bytes.map(|b| b - b'0')
    };
    let pair = |i: usize| digits[i] * 10 + digits[i + 1];
    let year = i32::from(pair(0)) * 100 + i32::from(pair(2));
    let local = CivilDateTime::new(year, pair(4), pair(6), pair(9), pair(11), pair(13)).ok()?;
    Some(Until::Utc(Timestamp(local.unix_seconds())))
}

struct Timestamps {
    input: String,
    list: String,
    count: u64,
}

impl Timestamps {
    fn new(kind: &str, text: &str) -> Self {
        let n = if kind == "single" { 1 } else { 1000 };
        let input = vec![text; n].join(",");
        let expected = text.parse::<Until>().ok();
        assert_eq!(timestamp(text, false), expected);
        assert_eq!(timestamp(text, true), expected);
        let list = format!("DTSTART:20240101T000000Z\n{kind}:{input}");
        let fixture = Self {
            input,
            list,
            count: n.try_into().expect("count"),
        };
        if n > 1 {
            assert_eq!(fixture.properties(), expected.is_some());
        }
        fixture
    }

    fn throughput(&self) -> Throughput {
        Throughput::Elements(self.count)
    }

    fn parse(&self, parser: fn(&str) -> Option<Until>) {
        for value in black_box(&self.input).split(',') {
            black_box(parser(value));
        }
    }

    fn properties(&self) -> bool {
        black_box(AllocRecurrenceSet::parse(
            black_box(&self.list),
            None,
            SetLimits {
                rules: 0,
                dates: 1000,
            },
        ))
        .is_ok()
    }
}

fn first(words: &[u64]) -> Option<usize> {
    words
        .iter()
        .enumerate()
        .find(|(_, w)| **w != 0)
        .map(|(i, w)| i * 64 + w.trailing_zeros() as usize)
}

type Masks = [[u64; 6]; 3];

struct Calendar {
    rule: Rule,
    start: Start,
    dense: bool,
    cached: Masks,
}

impl Calendar {
    fn new(year: i32, dense: bool) -> Self {
        let filters = if dense {
            "BYDAY=MO,TU,WE,TH,FR"
        } else {
            "BYMONTH=12;BYMONTHDAY=24,25,26,27,28,29,30,31;BYDAY=MO"
        };
        let rule = Rule::parse(format!("FREQ=YEARLY;{filters}")).expect("rule");
        let start = Start::new(
            CivilDateTime::new(year, 1, 1, 0, 0, 0).expect("start"),
            TimeDomain::Utc,
        );
        let mut fixture = Self {
            rule,
            start,
            dense,
            cached: [[0; 6]; 3],
        };
        fixture.cached = fixture.masks();
        let expected = usize::try_from(fixture.cursor()).expect("ordinal");
        for vector in [false, true] {
            assert_eq!(fixture.cached(vector), Some(expected));
        }
        fixture
    }

    fn cursor(&self) -> i64 {
        self.rule
            .cursor(black_box(self.start), &Utc)
            .expect("cursor")
            .next()
            .expect("date")
            .expect("result")
            .local
            .date()
            .unix_days()
            - self.start.local.date().unix_days()
    }

    fn masks(&self) -> Masks {
        let base = self.start.local.date().unix_days();
        let year = self.start.local.year();
        let dense = self.dense;
        let mut masks = [[0u64; 6]; 3];
        for i in 0..366 {
            let date =
                CivilDate::from_unix_days(base + i64::try_from(i).expect("day")).expect("day");
            if date.year() != year {
                break;
            }
            let selected = [
                (date.weekday() as u8) < if dense { 5 } else { 1 },
                dense || date.month() == 12,
                dense || date.day() >= 24,
            ];
            for (mask, include) in masks.iter_mut().zip(selected) {
                mask[i / 64] |= u64::from(include) << (i % 64);
            }
        }
        masks
    }

    fn select(masks: &Masks, vector: bool) -> Option<usize> {
        let [a, b, d] = masks;
        let mut out = [0; 6];
        if vector {
            for i in (0..6).step_by(2) {
                let pair = |w: &[u64; 6]| u64x2::new([w[i], w[i + 1]]);
                out[i..i + 2].copy_from_slice(&(pair(a) & pair(b) & pair(d)).to_array());
            }
        } else {
            for i in 0..6 {
                out[i] = a[i] & b[i] & d[i];
            }
        }
        first(&out)
    }

    fn cached(&self, vector: bool) -> Option<usize> {
        Self::select(black_box(&self.cached), vector)
    }

    fn build(&self, vector: bool) -> Option<usize> {
        Self::select(black_box(&self.masks()), vector)
    }
}

struct Years {
    reverse: bool,
    words: [u64; 157],
    schedule: Schedule,
    date: CivilDateTime,
}

impl Years {
    fn new(reverse: bool, index: Option<usize>) -> Self {
        let mut words = [0u64; 157];
        if let Some(i) = index {
            words[if reverse { 156 - i } else { i }] = 1 << 5;
        }
        let start = if reverse { 9999 } else { 1 };
        let target = match index {
            Some(0) => start,
            Some(_) if reverse => 1,
            Some(_) => 9999,
            None if reverse => 9999,
            None => 1,
        };
        let schedule =
            Schedule::parse(format!("0 0 0 1 1 ? {target}"), Dialect::Quartz).expect("schedule");
        let year = if index.is_some() {
            start
        } else if reverse {
            9998
        } else {
            2
        };
        let date = CivilDateTime::new(year, 1, 1, 0, 0, 0).expect("year");
        let fixture = Self {
            reverse,
            words,
            schedule,
            date,
        };
        assert_eq!(fixture.scalar(), index);
        assert_eq!(fixture.pairs(false), index);
        assert_eq!(fixture.pairs(true), index);
        assert_eq!(
            fixture.schedule().map(CivilDateTime::year),
            index.map(|_| target)
        );
        fixture
    }

    fn word(&self, i: usize) -> u64 {
        black_box(&self.words)[if self.reverse { 156 - i } else { i }]
    }

    fn scalar(&self) -> Option<usize> {
        (0..157).find(|&i| self.word(i) != 0)
    }

    fn pairs(&self, vector: bool) -> Option<usize> {
        for i in (0..156).step_by(2) {
            let pair = [self.word(i), self.word(i + 1)];
            let empty = if vector {
                u64x2::new(pair) == u64x2::splat(0)
            } else {
                pair[0] | pair[1] == 0
            };
            if !empty {
                return Some(i + usize::from(pair[0] == 0));
            }
        }
        (self.word(156) != 0).then_some(156)
    }

    fn schedule(&self) -> Option<CivilDateTime> {
        if self.reverse {
            self.schedule.previous_matching(black_box(self.date))
        } else {
            self.schedule.next_matching(black_box(self.date))
        }
    }
}

// A case owns its prepared input until after native measurement. Criterion
// reuses the same fixture and operation across its iterations.
macro_rules! register {
    ($id:ident, $run:ident, $group:literal, $name:literal, $fixture:expr,
        [$($case:ident => $method:ident($($arg:expr),*)),+ $(; $throughput:ident)?]) => {
        #[metabench::benchmark($id, $group, $name)]
        $(#[bench::$case({
            let mut input = $fixture;
            Box::new(move || {
                let fixture = &mut input;
                black_box(fixture.$method($($arg),*));
            })
        })])+
        fn $run<F: FnMut()>(mut input: Box<F>) -> Box<F> {
            input();
            input
        }

        mod $run {
            use super::*;

            pub(super) fn register(c: &mut Criterion) {
                let mut input = $fixture;
                let mut group = c.benchmark_group($id.to_string());
                $(group.throughput(input.$throughput());)?
                let fixture = &mut input;
                $(group.bench_function(stringify!($case), |b| b.iter(|| fixture.$method($($arg),*)));)+
            }
        }
    };
}

macro_rules! operations {
    ($($cases:tt {
        $($id:ident, $run:ident, $group:literal, $name:literal, $fixture:expr;)+
    })+) => {
        $($(register!($id, $run, $group, $name, $fixture, $cases);)+)+
        fn benchmarks(c: &mut Criterion) {
            c.benchmark_group(FOLD.group_name())
                .bench_function(FOLD.benchmark_name(), |b| b.iter(boundary));
            $($($run::register(c);)+)+
        }
        metabench::main!(criterion = benchmarks, benchmarks = [FOLD, $($($id,)+)+]);
    };
}

const VALID: &str = "20240229T123456Z";
const START: &str = "X0240229T123456Z";
const END: &str = "20240229T12345XZ";

operations! {
    [parser => parser(), scalar => search(scalar), word => search(portable),
     simd => search(find_fold); throughput] {
        SHORT, short, "lines/48", "plain", Line::new(48, 0);
        SHORT_FREQUENT, short_frequent, "lines/48", "frequent", Line::new(48, 10);
        SHORT_BOUNDARY, short_boundary, "lines/48", "boundary", Line::new(48, 15);
        SHORT_UTF8, short_utf8, "lines/48", "utf8", Line::new(48, 16);
        LONG, long, "lines/16384", "plain", Line::new(16384, 0);
        LONG_FREQUENT, long_frequent, "lines/16384", "frequent", Line::new(16384, 10);
        LONG_BOUNDARY, long_boundary, "lines/16384", "boundary", Line::new(16384, 15);
        LONG_UTF8, long_utf8, "lines/16384", "utf8", Line::new(16384, 16);
    }
    [parser => parse(|s| s.parse().ok()), scalar => parse(|s| timestamp(s, false)),
     simd => parse(|s| timestamp(s, true)); throughput] {
        SINGLE, single, "timestamp/single", "valid", Timestamps::new("single", VALID);
        SINGLE_START, single_start, "timestamp/single", "start", Timestamps::new("single", START);
        SINGLE_END, single_end, "timestamp/single", "end", Timestamps::new("single", END);
    }
    [parser => parse(|s| s.parse().ok()), scalar => parse(|s| timestamp(s, false)),
     simd => parse(|s| timestamp(s, true)), properties => properties(); throughput] {
        RDATE, rdate, "timestamp/RDATE", "valid", Timestamps::new("RDATE", VALID);
        RDATE_START, rdate_start, "timestamp/RDATE", "start", Timestamps::new("RDATE", START);
        RDATE_END, rdate_end, "timestamp/RDATE", "end", Timestamps::new("RDATE", END);
        EXDATE, exdate, "timestamp/EXDATE", "valid", Timestamps::new("EXDATE", VALID);
        EXDATE_START, exdate_start, "timestamp/EXDATE", "start", Timestamps::new("EXDATE", START);
        EXDATE_END, exdate_end, "timestamp/EXDATE", "end", Timestamps::new("EXDATE", END);
    }
    [cursor => cursor()] {
        DENSE, dense, "calendar/2023", "dense", Calendar::new(2023, true);
        SPARSE, sparse, "calendar/2023", "sparse", Calendar::new(2023, false);
        LEAP_DENSE, leap_dense, "calendar/2024", "dense", Calendar::new(2024, true);
        LEAP_SPARSE, leap_sparse, "calendar/2024", "sparse", Calendar::new(2024, false);
    }
    [cached => cached(false), build => build(false)] {
        WORD_DENSE, word_dense, "calendar/2023/dense", "word", Calendar::new(2023, true);
        WORD_SPARSE, word_sparse, "calendar/2023/sparse", "word", Calendar::new(2023, false);
        WORD_LEAP_DENSE, word_leap_dense, "calendar/2024/dense", "word", Calendar::new(2024, true);
        WORD_LEAP_SPARSE, word_leap_sparse, "calendar/2024/sparse", "word", Calendar::new(2024, false);
    }
    [cached => cached(true), build => build(true)] {
        SIMD_DENSE, simd_dense, "calendar/2023/dense", "simd", Calendar::new(2023, true);
        SIMD_SPARSE, simd_sparse, "calendar/2023/sparse", "simd", Calendar::new(2023, false);
        SIMD_LEAP_DENSE, simd_leap_dense, "calendar/2024/dense", "simd", Calendar::new(2024, true);
        SIMD_LEAP_SPARSE, simd_leap_sparse, "calendar/2024/sparse", "simd", Calendar::new(2024, false);
    }
    [scalar => scalar(), word => pairs(false), simd => pairs(true), schedule => schedule()] {
        IMMEDIATE, immediate, "year/false", "immediate", Years::new(false, Some(0));
        DISTANT, distant, "year/false", "distant", Years::new(false, Some(156));
        NONE, none, "year/false", "none", Years::new(false, None);
        REVERSE_IMMEDIATE, reverse_immediate, "year/true", "immediate", Years::new(true, Some(0));
        REVERSE_DISTANT, reverse_distant, "year/true", "distant", Years::new(true, Some(156));
        REVERSE_NONE, reverse_none, "year/true", "none", Years::new(true, None);
    }
}
