//! Allocation regression checks for parsing, dense ranks, and recurrence sets.
#![cfg(feature = "rrule")]
use chronoweave::core::{CivilDateTime, Utc};
use chronoweave::rrule::{RecurrenceSet, Rule, Start, TimeDomain};
use std::hint::black_box;
#[path = "support/tracking_allocator.rs"]
mod tracking_allocator;
use tracking_allocator::ALLOCATIONS;

#[test]
fn parser_cursors_and_sets_do_not_allocate() {
    let start = Start::new(
        CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("date"),
        TimeDomain::Utc,
    );
    ALLOCATIONS.with(|n| n.set(Some(0)));
    let rule = Rule::parse(
        "FREQ=YEARLY;COUNT=5;BYDAY=MO,TU,WE,TH,FR,SA,SU;BYHOUR=0,12,23;\
         BYMINUTE=0,30,59;BYSECOND=0,30,59;BYSETPOS=-1",
    )
    .expect("rule");
    let count = rule.cursor(start, &Utc).expect("cursor").fold(0, |n, o| {
        black_box(o.expect("occurrence"));
        n + 1
    });
    let set = RecurrenceSet::<2, 4>::parse(
        "DTSTART:20240101T000000Z\nRRULE:FREQ=DAILY;COUNT=1000\n\
         RRULE:FREQ=WEEKLY;COUNT=100\nRDATE:20240102T000000Z,20250101T000000Z\n\
         EXDATE:20240101T000000Z",
        None,
    )
    .expect("set");
    let set_count = set.cursor(&Utc).expect("set cursor").fold(0, |n, o| {
        black_box(o.expect("occurrence"));
        n + 1
    });
    let allocations = ALLOCATIONS.with(|n| n.replace(None)).expect("measurement");
    assert_eq!(count, 5);
    assert_eq!(set_count, 999);
    assert_eq!(allocations, 0);
}
