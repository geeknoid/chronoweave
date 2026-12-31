//! RFC 5545 examples, calendar edge cases, and recurrence-set behavior.
//! Trait objects let valid and invalid cases exercise the same compiled resolver code.
#![cfg(feature = "rrule")]
use std::format;
use std::prelude::rust_2024::*;
use std::{cell::Cell, error, hint, iter};

use chronoweave::core::{
    CivilDateTime, DateError, FixedOffset, LocalResolution, ResolveError, TimeZoneResolver,
    Timestamp, Utc,
};
#[cfg(feature = "alloc")]
use chronoweave::rrule::{AllocRecurrenceSet, SetLimits};
use chronoweave::rrule::{
    Error, Frequency, Occurrence, RecurrenceSet, Rule, Start, TimeDomain, Until, WorkBudget,
};

#[test]
#[cfg(feature = "periods")]
fn period_and_exclusion_before_dtstart_survive_the_property_pass() {
    use chronoweave::rrule::PeriodSet;
    let set = PeriodSet::<2, 4>::parse(
        "RDATE;VALUE=PERIOD:19700101T020000Z/PT1H\n\
         EXDATE:19700101T000000Z\n\
         DTSTART:19700101T000000Z\n\
         RRULE:FREQ=HOURLY;COUNT=3",
        None,
    )
    .expect("out-of-order properties");
    let mut events = set.cursor(&Utc).expect("cursor");
    let first = events.next().expect("first").expect("hour");
    assert_eq!(first.occurrence.instant, Timestamp(3600));
    assert_eq!(first.end, None);
    let second = events.next().expect("second").expect("period");
    assert_eq!(second.occurrence.instant, Timestamp(7200));
    assert_eq!(second.end, Some(Timestamp(10800)));
    assert_eq!(events.next(), None);
}

#[test]
fn explicit_set_budget_stages_share_the_merge_error_contract() {
    let set =
        RecurrenceSet::<0, 1>::parse("DTSTART:20240101T000000Z\nEXDATE:20240101T000000Z", None)
            .expect("excluded start");
    for limit in [0, 1, 3] {
        let budget = WorkBudget::new(limit);
        let mut cursor = set
            .cursor(&Utc as &dyn TimeZoneResolver)
            .expect("cursor")
            .with_work_budget(&budget);
        assert_eq!(
            cursor.next(),
            if limit == 3 {
                None
            } else {
                Some(Err(Error::WorkLimit))
            }
        );
        assert_eq!(cursor.next(), None);
    }
}

#[test]
fn non_ascii_rules_are_invalid_before_unsupported_field_classification() {
    for text in [
        "FREQ=DAILY;UNKNOWN=\u{e9}",
        "FREQ=DAILY;BYUNKNOWN=\u{65e5}",
        "UNKNOWN=\u{e9};FREQ=DAILY",
    ] {
        assert_eq!(
            Rule::parse(text)
                .map_err(Error::without_location)
                .expect_err("invalid rule"),
            Error::InvalidRule,
            "{text}"
        );
    }
    assert_eq!(
        Rule::parse("FREQ=DAILY;UNKNOWN=value")
            .map_err(Error::without_location)
            .expect_err("unsupported field"),
        Error::Unsupported,
    );
}

#[test]
fn explicit_dates_reject_non_ascii_before_utf8_slicing() {
    for property in ["DTSTART", "RDATE", "EXDATE"] {
        for value in ["1234567\u{e9}000000", "20240101\u{e9}00000"] {
            let text = if property == "DTSTART" {
                format!("{property}:{value}")
            } else {
                format!("DTSTART:20240101T000000Z\n{property}:{value}Z")
            };
            assert_eq!(
                RecurrenceSet::<4, 8>::parse(&text, None)
                    .map_err(Error::without_location)
                    .expect_err("invalid explicit date"),
                Error::InvalidRule,
                "{text}",
            );
        }
    }
}

#[test]
fn positive_signed_date_selectors_accept_explicit_plus_signs() {
    check(
        "FREQ=MONTHLY;COUNT=2;BYMONTHDAY=+31",
        "20240101T000000",
        &["20240131T000000", "20240331T000000"],
    );
    check(
        "FREQ=MONTHLY;COUNT=2;BYDAY=+1MO",
        "20240101T000000",
        &["20240101T000000", "20240205T000000"],
    );
}

#[test]
fn content_line_rejections_keep_their_error_classifications() {
    for (text, tzid, expected) in [
        ("DTSTART:20240101", None, Error::DomainMismatch),
        (
            "DTSTART;VALUE=DATE:20240101T000000",
            None,
            Error::DomainMismatch,
        ),
        (
            "DTSTART;VALUE=DATE:20240101T000000Z",
            None,
            Error::DomainMismatch,
        ),
        (
            "DTSTART;VALUE=DATE;TZID=Zone:20240101",
            Some("Zone"),
            Error::DomainMismatch,
        ),
        (
            "DTSTART;TZID=Zone:20240101T000000Z",
            Some("Zone"),
            Error::DomainMismatch,
        ),
        (
            "DTSTART;VALUE=JUNK:20240101T000000Z",
            None,
            Error::Unsupported,
        ),
        (
            "DTSTART:20240101T000000Z,20240102T000000Z",
            None,
            Error::InvalidRule,
        ),
        (
            "DTSTART:20240101T000000Z\nRRULE:FREQ=BOGUS",
            None,
            Error::InvalidRule,
        ),
        (
            "DTSTART:20240101T000000Z\nRRULE:FREQ=DAILY;COUNT=1\nRRULE:FREQ=DAILY",
            None,
            Error::Capacity,
        ),
        (
            "DTSTART:20240101T000000Z\nRDATE:20240102T000000Z/PT1H",
            None,
            Error::Unsupported,
        ),
        (
            "DTSTART:20240101T000000Z\nX:\u{e9}",
            None,
            Error::InvalidRule,
        ),
        ("DTSTART:20240101T000000Z\nX:", None, Error::InvalidRule),
        (
            "DTSTART:20240101T000000Z\n\nRDATE:20240102T000000Z",
            None,
            Error::Unsupported,
        ),
        (
            "DTSTART:20240101T000000Z\n\tRDATE:20240102T000000Z",
            None,
            Error::Unsupported,
        ),
        (
            "DTSTART:20240101T000000Z\nRDATE:20240102T000\r000Z",
            None,
            Error::Unsupported,
        ),
        (
            "DTSTART:20240101T000000Z\nRDATE;VALUE:20240102T000000Z",
            None,
            Error::InvalidRule,
        ),
    ] {
        assert_eq!(
            RecurrenceSet::<1, 2>::parse(text, tzid)
                .map_err(Error::without_location)
                .expect_err("invalid content"),
            expected,
            "{text}",
        );
    }
}

#[test]
fn date_set_validation_and_exclusion_capacity_do_not_change_inclusions() {
    let invalid = Start::new(dt("20240101T010000"), TimeDomain::Date);
    assert_eq!(
        RecurrenceSet::<1, 1>::new(invalid).expect_err("DATE must be midnight"),
        Error::DomainMismatch,
    );
    let start = Start::new(dt("20240101T000000"), TimeDomain::Date);
    let mut set = RecurrenceSet::<1, 1>::new(start).expect("DATE set");
    assert_eq!(
        set.add_rdate_value(invalid).expect_err("invalid inclusion"),
        Error::DomainMismatch,
    );
    assert_eq!(
        set.add_exdate_value(invalid)
            .expect_err("invalid exclusion"),
        Error::DomainMismatch,
    );
    set.add_exdate(dt("20240102T000000"))
        .expect("first exclusion");
    assert_eq!(
        set.add_exdate(dt("20240103T000000"))
            .expect_err("exclusion capacity"),
        Error::Capacity,
    );
    let values: Vec<_> = set.cursor(&Utc).expect("cursor").collect();
    assert_eq!(
        values,
        [Ok(Occurrence {
            local: start.local,
            instant: Timestamp(start.local.unix_seconds())
        })]
    );
}

fn dt(value: &str) -> CivilDateTime {
    CivilDateTime::new(
        value[0..4].parse().expect("year"),
        value[4..6].parse().expect("month"),
        value[6..8].parse().expect("day"),
        value[9..11].parse().expect("hour"),
        value[11..13].parse().expect("minute"),
        value[13..15].parse().expect("second"),
    )
    .expect("valid test date")
}

fn locals(rule: &str, start: &str, n: usize) -> Vec<CivilDateTime> {
    Rule::parse(rule)
        .expect("valid rule")
        .cursor(
            Start::new(dt(start), TimeDomain::Utc),
            (&Utc) as &dyn TimeZoneResolver,
        )
        .expect("cursor")
        .take(n)
        .map(|o| o.expect("occurrence").local)
        .collect()
}

fn check(rule: &str, start: &str, expected: &[&str]) {
    assert_eq!(
        locals(rule, start, expected.len()),
        expected.iter().map(|v| dt(v)).collect::<Vec<_>>()
    );
}

#[test]
fn rfc_daily_count_until_and_intervals() {
    check(
        "FREQ=DAILY;COUNT=10",
        "19970902T090000",
        &[
            "19970902T090000",
            "19970903T090000",
            "19970904T090000",
            "19970905T090000",
            "19970906T090000",
            "19970907T090000",
            "19970908T090000",
            "19970909T090000",
            "19970910T090000",
            "19970911T090000",
        ],
    );
    check(
        "FREQ=DAILY;INTERVAL=2;COUNT=5",
        "19970902T090000",
        &[
            "19970902T090000",
            "19970904T090000",
            "19970906T090000",
            "19970908T090000",
            "19970910T090000",
        ],
    );
    assert_eq!(
        locals("FREQ=DAILY;UNTIL=19970905T090000Z", "19970902T090000", 20).len(),
        4
    );
    assert_eq!(
        locals("FREQ=DAILY;UNTIL=19970905T085959Z", "19970902T090000", 20).len(),
        3
    );
}

#[test]
fn rfc_weekly_and_wkst() {
    check(
        "FREQ=WEEKLY;COUNT=6;BYDAY=TU,TH",
        "19970902T090000",
        &[
            "19970902T090000",
            "19970904T090000",
            "19970909T090000",
            "19970911T090000",
            "19970916T090000",
            "19970918T090000",
        ],
    );
    check(
        "FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=MO",
        "19970805T090000",
        &[
            "19970805T090000",
            "19970810T090000",
            "19970819T090000",
            "19970824T090000",
        ],
    );
    check(
        "FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=SU",
        "19970805T090000",
        &[
            "19970805T090000",
            "19970817T090000",
            "19970819T090000",
            "19970831T090000",
        ],
    );
}

#[test]
fn rfc_monthly_ordinal_days() {
    check(
        "FREQ=MONTHLY;COUNT=5;BYDAY=1FR",
        "19970905T090000",
        &[
            "19970905T090000",
            "19971003T090000",
            "19971107T090000",
            "19971205T090000",
            "19980102T090000",
        ],
    );
    check(
        "FREQ=MONTHLY;INTERVAL=2;COUNT=5;BYDAY=1SU,-1SU",
        "19970907T090000",
        &[
            "19970907T090000",
            "19970928T090000",
            "19971102T090000",
            "19971130T090000",
            "19980104T090000",
        ],
    );
    check(
        "FREQ=MONTHLY;COUNT=6;BYDAY=-2MO",
        "19970922T090000",
        &[
            "19970922T090000",
            "19971020T090000",
            "19971117T090000",
            "19971222T090000",
            "19980119T090000",
            "19980216T090000",
        ],
    );
}

#[test]
fn rfc_monthdays_and_weekday_intersection() {
    check(
        "FREQ=MONTHLY;COUNT=5;BYMONTHDAY=-3",
        "19970928T090000",
        &[
            "19970928T090000",
            "19971029T090000",
            "19971128T090000",
            "19971229T090000",
            "19980129T090000",
        ],
    );
    check(
        "FREQ=MONTHLY;COUNT=6;BYMONTHDAY=1,-1",
        "19970930T090000",
        &[
            "19970930T090000",
            "19971001T090000",
            "19971031T090000",
            "19971101T090000",
            "19971130T090000",
            "19971201T090000",
        ],
    );
    check(
        "FREQ=MONTHLY;COUNT=3;BYDAY=FR;BYMONTHDAY=13",
        "19970902T090000",
        &["19980213T090000", "19980313T090000", "19981113T090000"],
    );
}

#[test]
fn rfc_yearly_expansions() {
    check(
        "FREQ=YEARLY;COUNT=6;BYMONTH=6,7",
        "19970610T090000",
        &[
            "19970610T090000",
            "19970710T090000",
            "19980610T090000",
            "19980710T090000",
            "19990610T090000",
            "19990710T090000",
        ],
    );
    check(
        "FREQ=YEARLY;INTERVAL=3;COUNT=6;BYYEARDAY=1,100,200",
        "19970101T090000",
        &[
            "19970101T090000",
            "19970410T090000",
            "19970719T090000",
            "20000101T090000",
            "20000409T090000",
            "20000718T090000",
        ],
    );
    check(
        "FREQ=YEARLY;COUNT=3;BYDAY=20MO",
        "19970519T090000",
        &["19970519T090000", "19980518T090000", "19990517T090000"],
    );
    check(
        "FREQ=YEARLY;COUNT=3;BYWEEKNO=20;BYDAY=MO",
        "19970512T090000",
        &["19970512T090000", "19980511T090000", "19990517T090000"],
    );
}

#[test]
fn rfc_election_and_time_expansion() {
    check(
        "FREQ=YEARLY;INTERVAL=4;COUNT=3;BYMONTH=11;BYDAY=TU;BYMONTHDAY=2,3,4,5,6,7,8",
        "19961105T090000",
        &["19961105T090000", "20001107T090000", "20041102T090000"],
    );
    check(
        "FREQ=HOURLY;INTERVAL=3;UNTIL=19970902T170000Z",
        "19970902T090000",
        &["19970902T090000", "19970902T120000", "19970902T150000"],
    );
    check(
        "FREQ=MINUTELY;INTERVAL=15;COUNT=6",
        "19970902T090000",
        &[
            "19970902T090000",
            "19970902T091500",
            "19970902T093000",
            "19970902T094500",
            "19970902T100000",
            "19970902T101500",
        ],
    );
    check(
        "FREQ=MINUTELY;INTERVAL=90;COUNT=4",
        "19970902T090000",
        &[
            "19970902T090000",
            "19970902T103000",
            "19970902T120000",
            "19970902T133000",
        ],
    );
    check(
        "FREQ=DAILY;COUNT=5;BYHOUR=9,10;BYMINUTE=0,20,40;BYSECOND=5",
        "19970902T090005",
        &[
            "19970902T090005",
            "19970902T092005",
            "19970902T094005",
            "19970902T100005",
            "19970902T102005",
        ],
    );
}

#[test]
fn full_period_setpos_precedes_dtstart_filter() {
    check(
        "FREQ=MONTHLY;COUNT=3;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1",
        "19970902T090000",
        &["19970930T090000", "19971031T090000", "19971128T090000"],
    );
    check(
        "FREQ=MONTHLY;COUNT=3;BYDAY=TU,WE,TH;BYSETPOS=3",
        "19970904T090000",
        &["19970904T090000", "19971007T090000", "19971106T090000"],
    );
    check(
        "FREQ=MONTHLY;COUNT=2;BYMONTHDAY=1,2,3;BYSETPOS=1",
        "20240102T090000",
        &["20240201T090000", "20240301T090000"],
    );
    check(
        "FREQ=DAILY;COUNT=3;BYHOUR=8,9,10;BYSETPOS=1,-1",
        "20240101T090000",
        &["20240101T100000", "20240102T080000", "20240102T100000"],
    );
    check(
        "FREQ=YEARLY;COUNT=2;BYMONTH=1,12;BYMONTHDAY=1,31;BYSETPOS=-1",
        "20240601T090000",
        &["20241231T090000", "20251231T090000"],
    );
}

#[test]
fn invalid_dates_do_not_count_or_truncate() {
    check(
        "FREQ=MONTHLY;COUNT=5",
        "20240131T120000",
        &[
            "20240131T120000",
            "20240331T120000",
            "20240531T120000",
            "20240731T120000",
            "20240831T120000",
        ],
    );
    check(
        "FREQ=MONTHLY;COUNT=3;BYMONTHDAY=30,31;BYSETPOS=-1",
        "20240101T000000",
        &["20240131T000000", "20240331T000000", "20240430T000000"],
    );
    check(
        "FREQ=YEARLY;COUNT=3",
        "20960229T000000",
        &["20960229T000000", "21040229T000000", "21080229T000000"],
    );
    check(
        "FREQ=YEARLY;INTERVAL=3;COUNT=3;BYMONTH=2;BYMONTHDAY=29",
        "20240101T000000",
        &["20240229T000000", "20360229T000000", "20480229T000000"],
    );
}

#[test]
fn signed_year_days_and_week_numbers() {
    check(
        "FREQ=YEARLY;COUNT=4;BYYEARDAY=-1,-366",
        "20240101T000000",
        &[
            "20240101T000000",
            "20241231T000000",
            "20251231T000000",
            "20261231T000000",
        ],
    );
    check(
        "FREQ=YEARLY;COUNT=3;BYWEEKNO=1;BYDAY=MO",
        "20141201T000000",
        &["20141229T000000", "20160104T000000", "20170102T000000"],
    );
    check(
        "FREQ=YEARLY;COUNT=3;BYWEEKNO=-1;BYDAY=SU",
        "20140101T000000",
        &["20141228T000000", "20160103T000000", "20170101T000000"],
    );
    check(
        "FREQ=YEARLY;COUNT=3;BYWEEKNO=1;BYDAY=SU;WKST=SU",
        "20140101T000000",
        &["20150104T000000", "20160103T000000", "20170101T000000"],
    );
}

#[test]
fn yearly_interval_uses_calendar_years_not_week_years() {
    check(
        "FREQ=YEARLY;INTERVAL=2;BYWEEKNO=1;BYDAY=MO;COUNT=12",
        "20240101T090000",
        &[
            "20240101T090000",
            "20241230T090000",
            "20280103T090000",
            "20301230T090000",
            "20340102T090000",
            "20361229T090000",
            "20380104T090000",
            "20400102T090000",
            "20401231T090000",
            "20421229T090000",
            "20440104T090000",
            "20460101T090000",
        ],
    );
}

#[test]
fn week_number_expansion_without_byday_includes_every_day() {
    check(
        "FREQ=YEARLY;BYWEEKNO=1;COUNT=10",
        "20240101T090000",
        &[
            "20240101T090000",
            "20240102T090000",
            "20240103T090000",
            "20240104T090000",
            "20240105T090000",
            "20240106T090000",
            "20240107T090000",
            "20241230T090000",
            "20241231T090000",
            "20250101T090000",
        ],
    );
}

#[test]
fn week_number_setpos_ranks_the_complete_calendar_year() {
    check(
        "FREQ=YEARLY;INTERVAL=2;BYWEEKNO=1;BYDAY=MO;BYSETPOS=-1;COUNT=6",
        "20240101T090000",
        &[
            "20241230T090000",
            "20280103T090000",
            "20301230T090000",
            "20340102T090000",
            "20361229T090000",
            "20380104T090000",
        ],
    );
}

#[test]
fn secondly_minutely_hourly_expand_and_limit() {
    check(
        "FREQ=SECONDLY;INTERVAL=7;COUNT=4",
        "20240101T000058",
        &[
            "20240101T000058",
            "20240101T000105",
            "20240101T000112",
            "20240101T000119",
        ],
    );
    check(
        "FREQ=MINUTELY;COUNT=4;BYSECOND=10,20",
        "20240101T000015",
        &[
            "20240101T000020",
            "20240101T000110",
            "20240101T000120",
            "20240101T000210",
        ],
    );
    check(
        "FREQ=HOURLY;COUNT=4;BYHOUR=9,17;BYMINUTE=15,45;BYSECOND=0",
        "20240101T090000",
        &[
            "20240101T091500",
            "20240101T094500",
            "20240101T171500",
            "20240101T174500",
        ],
    );
    check(
        "FREQ=SECONDLY;COUNT=3;BYSECOND=0;BYMINUTE=0;BYHOUR=12",
        "20240101T000000",
        &["20240101T120000", "20240102T120000", "20240103T120000"],
    );
}

#[test]
fn impossible_rules_exhaust_the_interval_residue() {
    assert_eq!(
        locals(
            "FREQ=YEARLY;INTERVAL=4;BYMONTH=2;BYMONTHDAY=29",
            "20230101T000000",
            1
        ),
        []
    );
    assert_eq!(
        locals(
            "FREQ=MONTHLY;INTERVAL=12;BYMONTH=2;BYMONTHDAY=30",
            "20240201T000000",
            1
        ),
        []
    );
    assert_eq!(
        locals("FREQ=DAILY;BYMONTH=2;BYMONTHDAY=30", "20240101T000000", 1),
        []
    );
    assert_eq!(
        locals(
            "FREQ=SECONDLY;INTERVAL=2;BYSECOND=1,3,5",
            "20240101T000000",
            1
        ),
        []
    );
    assert_eq!(
        locals(
            "FREQ=MINUTELY;INTERVAL=120;BYHOUR=1,3,5",
            "20240101T000000",
            1
        ),
        []
    );
    assert_eq!(
        locals("FREQ=HOURLY;INTERVAL=24;BYHOUR=1", "20240101T000000", 1),
        []
    );
    assert_eq!(
        locals("FREQ=SECONDLY;BYSECOND=0;BYSETPOS=2", "20240101T000000", 1),
        []
    );
    assert_eq!(
        locals(
            "FREQ=MINUTELY;BYSECOND=0,1;BYSETPOS=-3",
            "20240101T000000",
            1
        ),
        []
    );
    check(
        "FREQ=YEARLY;INTERVAL=400;COUNT=1;BYMONTH=1;BYMONTHDAY=1",
        "20240201T000000",
        &["24240101T000000"],
    );
}

#[test]
fn bounds_and_fused_iteration() {
    let rule = Rule::parse("FREQ=SECONDLY").expect("rule");
    let mut cursor = rule
        .cursor(
            Start::new(dt("99991231T235959"), TimeDomain::Utc),
            (&Utc) as &dyn TimeZoneResolver,
        )
        .expect("cursor");
    assert_eq!(
        cursor.next().expect("last").expect("instant").local,
        dt("99991231T235959")
    );
    assert_eq!(cursor.next(), None);
    assert_eq!(cursor.next(), None);
    check(
        "FREQ=YEARLY;BYWEEKNO=-1;BYDAY=FR;COUNT=2",
        "99990101T000000",
        &["99990101T000000", "99991231T000000"],
    );
    check(
        "FREQ=WEEKLY;COUNT=2;WKST=SU",
        "00010101T000000",
        &["00010101T000000", "00010108T000000"],
    );
}

#[test]
fn parser_rejects_invalid_and_unsupported_rules() {
    let invalid = [
        "",
        "COUNT=2",
        "FREQ=DAILY;",
        "FREQ=DAILY;FREQ=DAILY",
        "FREQ=DAILY;COUNT=1;COUNT=2",
        "FREQ=DAILY;INTERVAL=0",
        "FREQ=DAILY;COUNT=-1",
        "FREQ=DAILY;COUNT=4294967296",
        "FREQ=DAILY;INTERVAL=99999999999999999999999999999",
        "FREQ=DAILY;BYSECOND=61",
        "FREQ=DAILY;BYHOUR=24",
        "FREQ=DAILY;BYHOUR=+1",
        "FREQ=DAILY;BYSECOND=-0",
        "FREQ=DAILY;BYMONTH=001",
        "FREQ=DAILY;BYMONTHDAY=001",
        "FREQ=YEARLY;BYYEARDAY=0001",
        "FREQ=MONTHLY;BYDAY=001MO",
        "FREQ=DAILY;BYMONTH=0",
        "FREQ=DAILY;BYDAY=0MO",
        "FREQ=DAILY;BYDAY=MO,",
        "FREQ=MONTHLY;BYDAY=54MO",
        "FREQ=YEARLY;BYYEARDAY=0",
        "FREQ=YEARLY;BYWEEKNO=-54",
        "FREQ=DAILY;BYSETPOS=367",
        "FREQ=DAILY;BYMINUTE=",
        "FREQ=DAILY;UNTIL=20240230T120000Z",
        "FREQ=DAILY;UNTIL=20240101T120061Z",
        "FREQ=DAILY;UNTIL=20240101Z",
        "FREQ=DAILY;UNTIL=+0240101T120000Z",
        "FREQ=DAILY;BYDAY=é",
        "FREQ=月LY",
    ];
    for input in invalid {
        assert_eq!(
            Rule::parse(input).map_err(Error::without_location).err(),
            Some(Error::InvalidRule),
            "{input}"
        );
    }
    for input in ["FREQ=DAILY;X-UNKNOWN=2", "FREQ=DAILY;RSCALE=HEBREW"] {
        assert_eq!(
            Rule::parse(input).map_err(Error::without_location).err(),
            Some(Error::Unsupported),
            "{input}"
        );
    }
    assert_eq!(
        Rule::parse("FREQ=DAILY;BYSECOND=60")
            .expect("RFC fallback")
            .to_string(),
        "FREQ=DAILY;BYSECOND=59"
    );
    for input in [
        "FREQ=DAILY;COUNT=1;UNTIL=20250101T000000Z",
        "FREQ=DAILY;BYDAY=1MO",
        "FREQ=WEEKLY;BYMONTHDAY=1",
        "FREQ=MONTHLY;BYYEARDAY=1",
        "FREQ=DAILY;BYYEARDAY=1",
        "FREQ=WEEKLY;BYYEARDAY=1",
        "FREQ=MONTHLY;BYWEEKNO=1",
        "FREQ=YEARLY;BYWEEKNO=1;BYDAY=1MO",
        "FREQ=DAILY;BYSETPOS=1",
    ] {
        assert_eq!(
            Rule::parse(input).map_err(Error::without_location).err(),
            Some(Error::InvalidCombination),
            "{input}"
        );
    }
    Rule::parse("freq=weekly;byday=mo,tu;wkst=su;interval=1").expect("case-insensitive rule");
}

#[test]
fn malformed_ascii_and_unicode_never_panic() {
    for n in 0..=255_u8 {
        let mut value = String::from("FREQ=DAILY;BYDAY=");
        value.push(char::from(n));
        let _ = Rule::parse(&value).map_err(Error::without_location);
        let _ = RecurrenceSet::<2, 2>::parse(&value, None).map_err(Error::without_location);
    }
    for value in [
        "é",
        "💥",
        "FREQ=DAILY;UNTIL=2024é101T010000",
        "DTSTART:💥",
        "RRULE:",
    ] {
        let _ = Rule::parse(value).map_err(Error::without_location);
        let _ = RecurrenceSet::<2, 2>::parse(value, None).map_err(Error::without_location);
    }
}

#[test]
fn utc_until_uses_resolved_instants_and_domains_are_explicit() {
    let zone = FixedOffset::new(7200).expect("offset");
    let rule = Rule::parse("FREQ=DAILY;UNTIL=20240102T080000Z").expect("rule");
    let results = rule
        .cursor(
            Start::new(dt("20240101T100000"), TimeDomain::Zoned),
            (&zone) as &dyn TimeZoneResolver,
        )
        .expect("cursor")
        .collect::<Result<Vec<_>, _>>()
        .expect("occurrences");
    assert_eq!(results.len(), 2);
    assert_eq!(
        results[1].instant,
        Timestamp(dt("20240102T080000").unix_seconds())
    );
    assert_eq!(
        rule.cursor(
            Start::new(dt("20240101T100000"), TimeDomain::Floating),
            (&zone) as &dyn TimeZoneResolver
        )
        .err(),
        Some(Error::DomainMismatch)
    );
    let rule = Rule::parse("FREQ=DAILY;UNTIL=20240102T100000").expect("rule");
    let mut cursor = rule
        .cursor(
            Start::new(dt("20240101T100000"), TimeDomain::Floating),
            (&zone) as &dyn TimeZoneResolver,
        )
        .expect("floating cursor");
    for (local, utc) in [
        ("20240101T100000", "20240101T080000"),
        ("20240102T100000", "20240102T080000"),
    ] {
        assert_eq!(
            cursor.next(),
            Some(Ok(Occurrence {
                local: dt(local),
                instant: Timestamp(dt(utc).unix_seconds()),
            }))
        );
    }
    assert_eq!(cursor.next(), None);
    assert_eq!(cursor.next(), None);
    assert_eq!(
        rule.cursor(
            Start::new(dt("20240101T100000"), TimeDomain::Zoned),
            (&zone) as &dyn TimeZoneResolver
        )
        .err(),
        Some(Error::DomainMismatch)
    );
    assert_eq!(
        rule.cursor(
            Start::new(dt("20240101T100000"), TimeDomain::Utc),
            (&Utc) as &dyn TimeZoneResolver
        )
        .err(),
        Some(Error::DomainMismatch)
    );
}

#[derive(Debug)]
struct Transitions;

impl TimeZoneResolver for Transitions {
    fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
        let spring = dt("20240331T020000").unix_seconds();
        let fall = dt("20241027T020000").unix_seconds();
        let offset = if (spring..fall).contains(&instant.0) {
            3600
        } else {
            0
        };
        CivilDateTime::from_unix_seconds(instant.0 + offset)
            .map_err(|DateError| ResolveError::OutOfRange)
    }
    fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        let wall = local.unix_seconds();
        if local.date() == dt("20240331T000000").date() && local.hour() == 2 {
            let after = Timestamp(dt("20240331T020000").unix_seconds());
            Ok(LocalResolution::Gap {
                before: Timestamp(after.0 - 1),
                after,
            })
        } else if local.date() == dt("20241027T000000").date() && local.hour() == 2 {
            Ok(LocalResolution::Fold {
                earlier: Timestamp(wall - 3600),
                later: Timestamp(wall),
            })
        } else {
            let offset = if (dt("20240331T030000")..dt("20241027T030000")).contains(&local) {
                3600
            } else {
                0
            };
            Ok(LocalResolution::Unique(Timestamp(wall - offset)))
        }
    }
    fn offset_bounds(&self) -> (i32, i32) {
        (0, 3600)
    }
}

#[test]
fn gaps_do_not_consume_count_and_folds_use_earlier() {
    let rule = Rule::parse("FREQ=DAILY;COUNT=3").expect("rule");
    let values = rule
        .cursor(
            Start::new(dt("20240330T023000"), TimeDomain::Zoned),
            (&Transitions) as &dyn TimeZoneResolver,
        )
        .expect("cursor")
        .collect::<Result<Vec<_>, _>>()
        .expect("values");
    assert_eq!(
        values.iter().map(|o| o.local).collect::<Vec<_>>(),
        [
            dt("20240330T023000"),
            dt("20240401T023000"),
            dt("20240402T023000"),
        ]
    );
    let rule = Rule::parse("FREQ=HOURLY;COUNT=5").expect("rule");
    let values = rule
        .cursor(
            Start::new(dt("20241027T003000"), TimeDomain::Zoned),
            (&Transitions) as &dyn TimeZoneResolver,
        )
        .expect("cursor")
        .collect::<Result<Vec<_>, _>>()
        .expect("values");
    assert_eq!(
        values[2].instant,
        Timestamp(dt("20241027T013000").unix_seconds())
    );
    assert!(values.windows(2).all(|p| p[0].instant < p[1].instant));
}

#[derive(Debug)]
struct NewYork2024;

impl TimeZoneResolver for NewYork2024 {
    fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
        let offset = if (dt("20240310T070000").unix_seconds()..dt("20241103T060000").unix_seconds())
            .contains(&instant.0)
        {
            -14_400
        } else {
            -18_000
        };
        CivilDateTime::from_unix_seconds(instant.0 + offset)
            .map_err(|DateError| ResolveError::OutOfRange)
    }

    fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        let wall = local.unix_seconds();
        if (dt("20240310T020000")..dt("20240310T030000")).contains(&local) {
            let after = Timestamp(dt("20240310T070000").unix_seconds());
            return Ok(LocalResolution::Gap {
                before: Timestamp(after.0 - 1),
                after,
            });
        }
        if (dt("20241103T010000")..dt("20241103T020000")).contains(&local) {
            Ok(LocalResolution::Fold {
                earlier: Timestamp(wall + 14_400),
                later: Timestamp(wall + 18_000),
            })
        } else {
            let offset = if (dt("20240310T030000")..dt("20241103T020000")).contains(&local) {
                14_400
            } else {
                18_000
            };
            Ok(LocalResolution::Unique(Timestamp(wall + offset)))
        }
    }

    fn offset_bounds(&self) -> (i32, i32) {
        (-18_000, -14_400)
    }
}

#[test]
fn equal_instants_keep_the_first_rule_before_explicit_gap_values() {
    let start = Start::new(dt("20240310T023000"), TimeDomain::Zoned);
    for (rules, expected) in [
        (
            &["FREQ=DAILY;BYHOUR=2;COUNT=1", "FREQ=DAILY;BYHOUR=3;COUNT=1"][..],
            start.local,
        ),
        (&["FREQ=DAILY;BYHOUR=3;COUNT=1"][..], dt("20240310T033000")),
    ] {
        let mut set = RecurrenceSet::<2, 0>::new(start).expect("set");
        for rule in rules {
            set.add_rule(Rule::parse(rule).expect("rule"))
                .expect("capacity");
        }
        let values = set
            .cursor(&NewYork2024 as &dyn TimeZoneResolver)
            .expect("cursor")
            .collect::<Result<Vec<_>, _>>()
            .expect("values");
        assert_eq!(
            values,
            [Occurrence {
                local: expected,
                instant: Timestamp(dt("20240310T073000").unix_seconds()),
            }],
            "{rules:?}"
        );
    }
}

#[test]
fn utc_until_at_new_york_fold_uses_the_earlier_resolved_instant() {
    let start = Start::new(dt("20241103T003000"), TimeDomain::Zoned);
    let rule = Rule::parse("FREQ=HOURLY;UNTIL=20241103T053000Z").expect("rule");
    let values = rule
        .cursor(start, (&NewYork2024) as &dyn TimeZoneResolver)
        .expect("cursor")
        .collect::<Result<Vec<_>, _>>()
        .expect("values");
    assert_eq!(
        values.iter().map(|o| o.local).collect::<Vec<_>>(),
        [dt("20241103T003000"), dt("20241103T013000"),]
    );
    assert_eq!(
        values[1].instant,
        Timestamp(dt("20241103T053000").unix_seconds())
    );
    let rule = Rule::parse("FREQ=HOURLY;UNTIL=20241103T052959Z").expect("rule");
    assert_eq!(
        rule.cursor(start, (&NewYork2024) as &dyn TimeZoneResolver)
            .expect("cursor")
            .count(),
        1
    );
    let rule = Rule::parse("FREQ=HOURLY;UNTIL=20241103T063000Z").expect("rule");
    assert_eq!(
        rule.cursor(start, (&NewYork2024) as &dyn TimeZoneResolver)
            .expect("cursor")
            .count(),
        2
    );
    let rule = Rule::parse("FREQ=HOURLY;UNTIL=20241103T073000Z").expect("rule");
    assert_eq!(
        rule.cursor(start, (&NewYork2024) as &dyn TimeZoneResolver)
            .expect("cursor")
            .count(),
        3
    );
}

#[test]
fn explicit_gap_dtstart_uses_pre_gap_offset_and_consumes_count() {
    let start = Start::new(dt("20240310T023000"), TimeDomain::Zoned);
    let rule = Rule::parse("FREQ=DAILY;COUNT=3").expect("rule");
    let values = rule
        .cursor(start, (&NewYork2024) as &dyn TimeZoneResolver)
        .expect("cursor")
        .collect::<Result<Vec<_>, _>>()
        .expect("values");
    assert_eq!(
        values.iter().map(|o| o.instant).collect::<Vec<_>>(),
        [
            Timestamp(dt("20240310T073000").unix_seconds()),
            Timestamp(dt("20240311T063000").unix_seconds()),
            Timestamp(dt("20240312T063000").unix_seconds()),
        ]
    );
    assert!(
        rule.matches(start, start.local, (&NewYork2024) as &dyn TimeZoneResolver)
            .expect("explicit start matches")
    );
    let mut set = RecurrenceSet::<1, 2>::parse(
        "DTSTART;TZID=America/New_York:20240310T023000\nRRULE:FREQ=DAILY;COUNT=3",
        Some("America/New_York"),
    )
    .expect("set");
    assert_eq!(
        set.cursor((&NewYork2024) as &dyn TimeZoneResolver)
            .expect("cursor")
            .count(),
        3
    );
    set.add_exdate_value(Start::new(dt("20240310T073000"), TimeDomain::Utc))
        .expect("exclude DTSTART");
    let values = set
        .cursor((&NewYork2024) as &dyn TimeZoneResolver)
        .expect("cursor")
        .collect::<Result<Vec<_>, _>>()
        .expect("values");
    assert_eq!(values.len(), 2);
    assert_eq!(values[1].local, dt("20240312T023000"));
    let rule = Rule::parse("FREQ=DAILY;UNTIL=20240310T073000Z").expect("rule");
    assert_eq!(
        rule.cursor(start, (&NewYork2024) as &dyn TimeZoneResolver)
            .expect("inclusive UNTIL")
            .count(),
        1
    );
    let rule = Rule::parse("FREQ=DAILY;UNTIL=20240310T072959Z").expect("rule");
    assert_eq!(
        rule.cursor(start, (&NewYork2024) as &dyn TimeZoneResolver)
            .expect("before UNTIL")
            .count(),
        0
    );
}

#[test]
fn explicit_gap_start_is_valid_for_setpos_but_generated_gaps_still_skip() {
    let rule = Rule::parse("FREQ=DAILY;COUNT=2;BYHOUR=1,2,3;BYMINUTE=30;BYSETPOS=2").expect("rule");
    let start = Start::new(dt("20240310T023000"), TimeDomain::Zoned);
    let values = rule
        .cursor(start, (&NewYork2024) as &dyn TimeZoneResolver)
        .expect("cursor")
        .collect::<Result<Vec<_>, _>>()
        .expect("values");
    assert_eq!(values[0].local, start.local);
    assert_eq!(values[1].local, dt("20240311T023000"));
    let start = Start::new(dt("20240310T000000"), TimeDomain::Zoned);
    let first = rule
        .cursor(start, (&NewYork2024) as &dyn TimeZoneResolver)
        .expect("cursor")
        .next()
        .expect("first")
        .expect("occurrence");
    assert_eq!(first.local, dt("20240310T033000"));
}

#[test]
fn explicit_gap_rdate_and_fold_use_rfc_offsets_and_utc_exclusions() {
    let mut set = RecurrenceSet::<0, 3>::parse(
        "DTSTART;TZID=America/New_York:20240309T023000\n\
         RDATE;TZID=America/New_York:20240310T023000,20241103T013000",
        Some("America/New_York"),
    )
    .expect("set");
    let values = set
        .cursor((&NewYork2024) as &dyn TimeZoneResolver)
        .expect("cursor")
        .collect::<Result<Vec<_>, _>>()
        .expect("values");
    assert_eq!(
        values[1].instant,
        Timestamp(dt("20240310T073000").unix_seconds())
    );
    assert_eq!(
        values[2].instant,
        Timestamp(dt("20241103T053000").unix_seconds())
    );
    set.add_exdate_value(Start::new(dt("20240310T073000"), TimeDomain::Utc))
        .expect("exclude gap RDATE");
    assert_eq!(
        set.cursor((&NewYork2024) as &dyn TimeZoneResolver)
            .expect("cursor")
            .count(),
        2
    );
}

#[test]
fn gaps_are_ignored_before_setpos_ranking() {
    let rule = Rule::parse("FREQ=DAILY;COUNT=2;BYHOUR=1,2,3;BYMINUTE=30;BYSETPOS=2").expect("rule");
    let values = rule
        .cursor(
            Start::new(dt("20240331T000000"), TimeDomain::Zoned),
            (&Transitions) as &dyn TimeZoneResolver,
        )
        .expect("cursor")
        .collect::<Result<Vec<_>, _>>()
        .expect("values");
    assert_eq!(values[0].local, dt("20240331T033000"));
    assert_eq!(values[1].local, dt("20240401T023000"));
}

#[derive(Debug)]
struct Reordering;

impl TimeZoneResolver for Reordering {
    fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
        CivilDateTime::from_unix_seconds(instant.0).map_err(|DateError| ResolveError::OutOfRange)
    }
    fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        // Non-monotonic offsets within the declared bounds test ordering beyond normal DST.
        let offset = if local.hour() == 2 { 7200 } else { 0 };
        Ok(LocalResolution::Unique(Timestamp(
            local.unix_seconds() - offset,
        )))
    }
    fn offset_bounds(&self) -> (i32, i32) {
        (0, 7200)
    }
}

#[test]
fn offset_bounds_rescan_orders_and_deduplicates_instants() {
    let rule = Rule::parse("FREQ=HOURLY;COUNT=4").expect("rule");
    let values = rule
        .cursor(
            Start::new(dt("20240101T000000"), TimeDomain::Zoned),
            (&Reordering) as &dyn TimeZoneResolver,
        )
        .expect("cursor")
        .collect::<Result<Vec<_>, _>>()
        .expect("values");
    assert_eq!(
        values.iter().map(|o| o.instant).collect::<Vec<_>>(),
        [
            Timestamp(dt("20240101T000000").unix_seconds()),
            Timestamp(dt("20240101T010000").unix_seconds()),
            Timestamp(dt("20240101T030000").unix_seconds()),
            Timestamp(dt("20240101T040000").unix_seconds()),
        ]
    );
}

#[test]
fn recurrence_set_lazily_merges_deduplicates_and_excludes_without_refilling_count() {
    let mut set = RecurrenceSet::<3, 8>::new(Start::new(dt("20240101T090000"), TimeDomain::Utc))
        .expect("set");
    set.add_rule(Rule::parse("FREQ=DAILY;COUNT=3").expect("rule"))
        .expect("add");
    set.add_rule(Rule::parse("FREQ=DAILY;INTERVAL=2;COUNT=3").expect("rule"))
        .expect("add");
    set.add_rdate(dt("20240110T090000")).expect("add");
    set.add_rdate(dt("20240102T090000")).expect("add");
    set.add_rdate(dt("20231231T090000")).expect("add");
    set.add_rdate(dt("20240102T090000")).expect("dedup");
    set.add_exdate(dt("20240101T090000"))
        .expect("exclude DTSTART");
    set.add_exdate(dt("20240103T090000"))
        .expect("exclude rules");
    let values = set
        .cursor((&Utc) as &dyn TimeZoneResolver)
        .expect("cursor")
        .collect::<Result<Vec<_>, _>>()
        .expect("values");
    assert_eq!(
        values.iter().map(|o| o.local).collect::<Vec<_>>(),
        [
            dt("20231231T090000"),
            dt("20240102T090000"),
            dt("20240105T090000"),
            dt("20240110T090000"),
        ]
    );
}

#[test]
fn recurrence_set_includes_mismatching_dtstart_and_can_exclude_everything() {
    let mut set = RecurrenceSet::<1, 2>::new(Start::new(dt("20240102T090000"), TimeDomain::Utc))
        .expect("set");
    set.add_rule(Rule::parse("FREQ=MONTHLY;COUNT=1;BYMONTHDAY=1").expect("rule"))
        .expect("add");
    assert_eq!(
        set.cursor((&Utc) as &dyn TimeZoneResolver)
            .expect("cursor")
            .count(),
        2
    );
    set.add_exdate(dt("20240102T090000")).expect("exclude");
    set.add_exdate(dt("20240201T090000")).expect("exclude");
    let mut cursor = set.cursor((&Utc) as &dyn TimeZoneResolver).expect("cursor");
    assert_eq!(cursor.next(), None);
    assert_eq!(cursor.next(), None);
}

#[test]
fn content_lines_utc_date_floating_and_bound_tzid() {
    let set = RecurrenceSet::<2, 4>::parse(
        "RRULE:FREQ=DAILY;COUNT=3\r\nDTSTART:20240101T090000Z\r\n\
        RDATE:20240105T090000Z,20240104T090000Z\r\nEXDATE:20240102T090000Z\r\n",
        None,
    )
    .expect("parse");
    assert_eq!(
        set.cursor((&Utc) as &dyn TimeZoneResolver)
            .expect("cursor")
            .map(|o| o.expect("value").local)
            .collect::<Vec<_>>(),
        [
            dt("20240101T090000"),
            dt("20240103T090000"),
            dt("20240104T090000"),
            dt("20240105T090000"),
        ]
    );
    let set = RecurrenceSet::<1, 2>::parse(
        "DTSTART;VALUE=DATE:20240228\nRRULE:FREQ=DAILY;UNTIL=20240301\nEXDATE;VALUE=DATE:20240229",
        None,
    )
    .expect("date");
    assert_eq!(
        set.cursor((&Utc) as &dyn TimeZoneResolver)
            .expect("cursor")
            .count(),
        2
    );
    let set = RecurrenceSet::<1, 2>::parse(
        "DTSTART:20240101T100000\nRRULE:FREQ=DAILY;UNTIL=20240102T100000\n\
         RDATE:20240102T100000",
        None,
    )
    .expect("floating");
    let zone = FixedOffset::new(7200).expect("offset");
    let mut cursor = set
        .cursor((&zone) as &dyn TimeZoneResolver)
        .expect("floating cursor");
    for (local, utc) in [
        ("20240101T100000", "20240101T080000"),
        ("20240102T100000", "20240102T080000"),
    ] {
        assert_eq!(
            cursor.next(),
            Some(Ok(Occurrence {
                local: dt(local),
                instant: Timestamp(dt(utc).unix_seconds()),
            }))
        );
    }
    assert_eq!(cursor.next(), None);
    assert_eq!(cursor.next(), None);
    let set = RecurrenceSet::<1, 2>::parse(
        "DTSTART;TZID=Test/Zone:20240101T100000\nRRULE:FREQ=DAILY;UNTIL=20240102T080000Z\n\
        RDATE;TZID=Test/Zone:20240103T100000",
        Some("Test/Zone"),
    )
    .expect("zoned");
    assert_eq!(
        set.cursor((&FixedOffset::new(7200).expect("offset")) as &dyn TimeZoneResolver)
            .expect("cursor")
            .count(),
        3
    );
}

#[test]
fn utc_rdates_and_exdates_can_mix_with_bound_zoned_values() {
    let set = RecurrenceSet::<1, 4>::parse(
        "DTSTART;TZID=Test/Zone:20240101T090000\nRRULE:FREQ=DAILY;COUNT=2\n\
         RDATE:20240101T070000Z,20240102T050000Z\n\
         RDATE;TZID=Test/Zone:20240102T070000\n\
         EXDATE:20240101T070000Z",
        Some("Test/Zone"),
    )
    .expect("mixed datetime representations");
    let zone = FixedOffset::new(7200).expect("offset");
    let values = set
        .cursor((&zone) as &dyn TimeZoneResolver)
        .expect("cursor")
        .collect::<Result<Vec<_>, _>>()
        .expect("values");
    assert_eq!(
        values.iter().map(|o| o.instant).collect::<Vec<_>>(),
        [
            Timestamp(dt("20240102T050000").unix_seconds()),
            Timestamp(dt("20240102T070000").unix_seconds()),
        ]
    );
}

#[test]
fn quoted_timezone_parameters_bind_to_the_same_identifier() {
    let set = RecurrenceSet::<0, 1>::parse(
        "DTSTART;TZID=\"Test/Zone\":20240101T090000\n\
         RDATE;TZID=\"Test/Zone\":20240102T090000",
        Some("Test/Zone"),
    )
    .expect("quoted TZID");
    assert_eq!(
        set.cursor((&Utc) as &dyn TimeZoneResolver)
            .expect("cursor")
            .count(),
        2
    );
    assert_eq!(
        RecurrenceSet::<0, 0>::parse("DTSTART;TZID=\"Wrong\":20240101T090000", Some("Test/Zone"),)
            .map_err(Error::without_location)
            .err(),
        Some(Error::DomainMismatch)
    );
}

#[test]
fn content_line_errors_are_explicit() {
    for (input, error) in [
        ("", Error::InvalidRule),
        (" \r\n", Error::Unsupported),
        (
            "DTSTART:20240101T090000Z\nEXDATE:\u{e9}",
            Error::InvalidRule,
        ),
        ("DTSTART:20240101T090000Z\nRDATE:", Error::InvalidRule),
        (
            "DTSTART:20240101T090000Z\nX-UNKNOWN:value",
            Error::Unsupported,
        ),
        (
            "BEGIN:VCALENDAR\nDTSTART:20240101T000000Z\nEND:VCALENDAR",
            Error::Unsupported,
        ),
        (
            "DTSTART:20240101T090000Z\nEND:VCALENDAR",
            Error::Unsupported,
        ),
    ] {
        assert_eq!(
            RecurrenceSet::<2, 4>::parse(input, None)
                .map_err(Error::without_location)
                .err(),
            Some(error)
        );
    }
    let cases = [
        (
            "DTSTART:20240101T000000Z\nRDATE;VALUE=PERIOD:20240101T000000Z/PT1H",
            Error::Unsupported,
        ),
        (
            "DTSTART:20240101T000000Z\nRDATE:20240101T000000Z/PT1H",
            Error::Unsupported,
        ),
        (
            "DTSTART:20240101T000000Z\n RRULE:FREQ=DAILY",
            Error::Unsupported,
        ),
        (
            "DTSTART:20240101T000000Z\nDTSTART:20240101T000000Z",
            Error::InvalidRule,
        ),
        ("DTSTART;TZID=Wrong:20240101T000000", Error::DomainMismatch),
        (
            "DTSTART;TZID=Test/Zone:20240101T000000Z",
            Error::DomainMismatch,
        ),
        ("DTSTART;VALUE=DATE:20240101T000000", Error::DomainMismatch),
        (
            "DTSTART:20240101T000000Z\nEXDATE;VALUE=DATE:20240101",
            Error::DomainMismatch,
        ),
        (
            "DTSTART;TZID=Test/Zone:20240101T000000\nRDATE;TZID=Wrong:20240102T000000",
            Error::DomainMismatch,
        ),
        (
            "DTSTART;TZID=Test/Zone:20240101T000000\nRDATE;VALUE=DATE:20240102",
            Error::DomainMismatch,
        ),
        ("DTSTART;VALUE=DATE;VALUE=DATE:20240101", Error::InvalidRule),
        (
            "DTSTART:20240101T000000Z\nRRULE;VALUE=DATE-TIME:FREQ=DAILY",
            Error::Unsupported,
        ),
    ];
    for (value, expected) in cases {
        assert_eq!(
            RecurrenceSet::<2, 4>::parse(value, Some("Test/Zone"))
                .expect_err("invalid properties")
                .without_location(),
            expected,
            "{value}"
        );
    }
}

#[test]
fn capacities_duplicate_dates_and_explicit_gap_values() {
    let mut set = RecurrenceSet::<0, 1>::new(Start::new(dt("20240331T023000"), TimeDomain::Zoned))
        .expect("set");
    set.add_rdate(dt("20240401T023000")).expect("add");
    set.add_rdate(dt("20240401T023000")).expect("dedup");
    assert_eq!(
        set.add_rdate(dt("20240402T023000")).err(),
        Some(Error::Capacity)
    );
    assert_eq!(
        set.add_rule(Rule::parse("FREQ=DAILY").expect("rule")).err(),
        Some(Error::Capacity)
    );
    let values = set
        .cursor((&Transitions) as &dyn TimeZoneResolver)
        .expect("cursor")
        .collect::<Result<Vec<_>, _>>()
        .expect("values");
    assert_eq!(
        values[0].instant,
        Timestamp(dt("20240331T023000").unix_seconds())
    );
    assert_eq!(values.len(), 2);
}

#[derive(Debug)]
struct BrokenZone;

impl TimeZoneResolver for BrokenZone {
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
fn backend_errors_are_not_exhaustion_and_cursors_fuse() {
    let rule = Rule::parse("FREQ=DAILY;COUNT=1").expect("rule");
    let mut cursor = rule
        .cursor(
            Start::new(dt("20240101T000000"), TimeDomain::Zoned),
            (&BrokenZone) as &dyn TimeZoneResolver,
        )
        .expect("cursor");
    assert_eq!(
        cursor.next(),
        Some(Err(Error::TimeZone(ResolveError::OutOfRange)))
    );
    assert_eq!(cursor.next(), None);
    let set = RecurrenceSet::<0, 0>::new(Start::new(dt("20240101T000000"), TimeDomain::Zoned))
        .expect("set");
    let mut cursor = set
        .cursor((&BrokenZone) as &dyn TimeZoneResolver)
        .expect("cursor");
    assert_eq!(
        cursor.next(),
        Some(Err(Error::TimeZone(ResolveError::OutOfRange)))
    );
    assert_eq!(cursor.next(), None);
}

#[derive(Debug)]
struct LateRuleFailure(CivilDateTime);

impl TimeZoneResolver for LateRuleFailure {
    fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
        CivilDateTime::from_unix_seconds(instant.0).map_err(|DateError| ResolveError::OutOfRange)
    }

    fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        if local == self.0 {
            Err(ResolveError::OutOfRange)
        } else {
            Ok(LocalResolution::Unique(Timestamp(local.unix_seconds())))
        }
    }

    fn offset_bounds(&self) -> (i32, i32) {
        (0, 0)
    }
}

#[test]
fn recurrence_set_late_rule_failure_discards_pending_streams_and_fuses() {
    let start = Start::new(dt("20240101T090000"), TimeDomain::Zoned);
    let mut set = RecurrenceSet::<2, 2>::new(start).expect("set");
    set.add_rule(Rule::parse("FREQ=DAILY;INTERVAL=3;COUNT=3").expect("slower rule"))
        .expect("add slower rule");
    set.add_rule(Rule::parse("FREQ=DAILY;COUNT=4").expect("failing rule"))
        .expect("add failing rule");
    set.add_rdate(dt("20240101T120000")).expect("prefix date");
    set.add_rdate(dt("20240105T090000")).expect("pending date");
    let zone = LateRuleFailure(dt("20240103T090000"));
    let mut cursor = set
        .cursor((&zone) as &dyn TimeZoneResolver)
        .expect("cursor");
    for local in ["20240101T090000", "20240101T120000", "20240102T090000"] {
        let local = dt(local);
        assert_eq!(
            cursor.next(),
            Some(Ok(Occurrence {
                local,
                instant: Timestamp(local.unix_seconds()),
            }))
        );
    }
    assert_eq!(
        cursor.next(),
        Some(Err(Error::TimeZone(ResolveError::OutOfRange)))
    );
    assert_eq!(cursor.next(), None);
    assert_eq!(cursor.next(), None);
}

#[test]
fn dense_setpos_needs_no_candidate_array() {
    let seconds = (0..60).map(|n| n.to_string()).collect::<Vec<_>>().join(",");
    let minutes = seconds.clone();
    let hours = (0..24).map(|n| n.to_string()).collect::<Vec<_>>().join(",");
    let rule = format!(
        "FREQ=YEARLY;COUNT=2;BYDAY=MO,TU,WE,TH,FR,SA,SU;BYHOUR={hours};BYMINUTE={minutes};BYSECOND={seconds};BYSETPOS=-1"
    );
    check(
        &rule,
        "20240101T000000",
        &["20241231T235959", "20251231T235959"],
    );
}

#[test]
fn matches_accounts_for_count_until_period_rank_and_gaps() {
    let start = Start::new(dt("20240102T090000"), TimeDomain::Utc);
    let rule = Rule::parse("FREQ=MONTHLY;COUNT=2;BYMONTHDAY=1,2,3;BYSETPOS=1").expect("rule");
    assert!(
        !rule
            .matches(
                start,
                dt("20240102T090000"),
                (&Utc) as &dyn TimeZoneResolver
            )
            .expect("query")
    );
    assert!(
        rule.matches(
            start,
            dt("20240201T090000"),
            (&Utc) as &dyn TimeZoneResolver
        )
        .expect("query")
    );
    assert!(
        !rule
            .matches(
                start,
                dt("20240401T090000"),
                (&Utc) as &dyn TimeZoneResolver
            )
            .expect("COUNT")
    );
    let start = Start::new(dt("20240330T023000"), TimeDomain::Zoned);
    let rule = Rule::parse("FREQ=DAILY;COUNT=2").expect("rule");
    assert!(
        !rule
            .matches(
                start,
                dt("20240331T023000"),
                (&Transitions) as &dyn TimeZoneResolver
            )
            .expect("gap")
    );
    assert!(
        rule.matches(
            start,
            dt("20240401T023000"),
            (&Transitions) as &dyn TimeZoneResolver
        )
        .expect("COUNT skips gap")
    );
    let rule = Rule::parse("FREQ=DAILY;UNTIL=20240102T090000Z").expect("rule");
    let start = Start::new(dt("20240101T090000"), TimeDomain::Utc);
    assert!(
        rule.matches(
            start,
            dt("20240102T090000"),
            (&Utc) as &dyn TimeZoneResolver
        )
        .expect("inclusive UNTIL")
    );
    assert!(
        !rule
            .matches(
                start,
                dt("20240103T090000"),
                (&Utc) as &dyn TimeZoneResolver
            )
            .expect("past UNTIL")
    );
}

#[test]
fn rule_metadata_and_cursor_diagnostics_follow_iteration() {
    let rule = hint::black_box(Rule::parse("FREQ=DAILY;INTERVAL=2;COUNT=1").expect("rule"));
    assert_eq!(rule.frequency(), Frequency::Daily);
    assert_eq!(rule.interval(), 2);
    assert_eq!(rule.count(), Some(1));
    assert_eq!(rule.until(), None);
    let bounded = hint::black_box(Rule::parse("FREQ=DAILY;UNTIL=20240103T090000Z").expect("rule"));
    assert_eq!(
        bounded.until(),
        Some(Until::Utc(Timestamp(dt("20240103T090000").unix_seconds())))
    );
    let start = Start::new(dt("20240101T090000"), TimeDomain::Utc);
    let mut cursor = rule
        .cursor(start, (&Utc) as &dyn TimeZoneResolver)
        .expect("cursor");
    assert_eq!(
        format!("{cursor:?}"),
        "Cursor { emitted: 0, last: None, done: false, .. }"
    );
    assert_eq!(
        cursor.next().expect("first").expect("value").local,
        start.local
    );
    assert_eq!(cursor.next(), None);
    assert!(format!("{cursor:?}").contains("emitted: 1"));
    assert!(format!("{cursor:?}").contains("done: true"));
    assert!(
        !rule
            .matches(
                start,
                dt("20231231T090000"),
                (&Utc) as &dyn TimeZoneResolver
            )
            .expect("before start")
    );
    let mut set = RecurrenceSet::<1, 1>::new(start).expect("set");
    assert_eq!(hint::black_box(&set).start(), start);
    set.add_rule(rule).expect("rule");
    let mut cursor = set.cursor((&Utc) as &dyn TimeZoneResolver).expect("cursor");
    assert_eq!(
        format!("{cursor:?}"),
        "SetCursor { last: None, done: false, .. }"
    );
    assert_eq!(
        cursor.next().expect("first").expect("value").local,
        start.local
    );
    assert_eq!(cursor.next(), None);
    assert!(format!("{cursor:?}").contains("done: true"));
}

#[test]
fn errors_describe_distinct_rejected_inputs() {
    for (error, message) in [
        (Error::InvalidRule, "invalid recurrence syntax or value"),
        (
            Error::Unsupported,
            "unsupported recurrence field or content line",
        ),
        (
            Error::LeapSecond,
            "native leap-second instants are unsupported",
        ),
        (
            Error::InvalidCombination,
            "prohibited recurrence field combination",
        ),
        (
            Error::DomainMismatch,
            "inconsistent recurrence time domain or TZID",
        ),
        (Error::Capacity, "recurrence set capacity exceeded"),
        (
            Error::TimeZone(ResolveError::OutOfRange),
            "timezone resolution failed: timezone value is out of range",
        ),
    ] {
        assert_eq!(error.to_string(), message);
        let source = error::Error::source(&error).map(ToString::to_string);
        assert_eq!(
            source,
            matches!(error, Error::TimeZone(_))
                .then(|| "timezone value is out of range".to_owned())
        );
    }
    for value in [
        "FREQ=DAILY;UNTIL=202401",
        "FREQ=DAILY;UNTIL=20240101X090000",
        "FREQ=DAILY;UNTIL=20240101T0X0000",
    ] {
        assert_eq!(
            Rule::parse(value).map_err(Error::without_location).err(),
            Some(Error::InvalidRule),
            "{value}"
        );
    }
    for value in [
        "DTSTART:",
        "DTSTART;VALUE=DATE\"TIME:20240101T090000",
        "DTSTART;TZID=\"Zone:20240101T090000",
        "DTSTART;TZID=Zone;TZID=Zone:20240101T090000",
    ] {
        assert_eq!(
            RecurrenceSet::<0, 0>::parse(value, Some("Zone"))
                .map_err(Error::without_location)
                .err(),
            Some(Error::InvalidRule),
            "{value}"
        );
    }
}

#[test]
fn date_starts_reject_clock_values_and_subdaily_filters() {
    for local in [
        dt("20240101T010000"),
        dt("20240101T000100"),
        dt("20240101T000001"),
    ] {
        let start = Start::new(local, TimeDomain::Date);
        assert_eq!(
            RecurrenceSet::<0, 0>::new(start).err(),
            Some(Error::DomainMismatch)
        );
        assert_eq!(
            Rule::parse("FREQ=DAILY")
                .expect("rule")
                .cursor(start, (&Utc) as &dyn TimeZoneResolver)
                .err(),
            Some(Error::DomainMismatch)
        );
    }
    let start = Start::new(dt("20240101T000000"), TimeDomain::Date);
    for source in ["FREQ=SECONDLY", "FREQ=MINUTELY", "FREQ=HOURLY"] {
        assert_eq!(
            Rule::parse(source)
                .expect("rule")
                .cursor(start, (&Utc) as &dyn TimeZoneResolver)
                .err(),
            Some(Error::InvalidCombination),
            "{source}"
        );
    }
    check(
        "FREQ=HOURLY;COUNT=3;BYMINUTE=10,20;BYSECOND=5,15;BYSETPOS=2,-1",
        "20240101T000000",
        &["20240101T001015", "20240101T002015", "20240101T011015"],
    );
    check(
        "FREQ=HOURLY;COUNT=2;BYMINUTE=10;BYSETPOS=1",
        "20240101T000005",
        &["20240101T001005", "20240101T011005"],
    );
    check(
        "FREQ=HOURLY;COUNT=2;BYSECOND=10;BYSETPOS=-1",
        "20240101T000000",
        &["20240101T000010", "20240101T010010"],
    );
    check(
        "FREQ=MINUTELY;COUNT=2;BYMINUTE=0,1;BYSETPOS=1",
        "20240101T000005",
        &["20240101T000005", "20240101T000105"],
    );
}

#[derive(Clone, Copy, Debug)]
struct ContractZone {
    resolution: Result<LocalResolution, ResolveError>,
    bounds: (i32, i32),
}

impl TimeZoneResolver for ContractZone {
    fn local_at(&self, _: Timestamp) -> Result<CivilDateTime, ResolveError> {
        Err(ResolveError::OutOfRange)
    }

    fn resolve(&self, _: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        self.resolution
    }

    fn offset_bounds(&self) -> (i32, i32) {
        self.bounds
    }
}

#[test]
fn malformed_backend_contracts_fail_once_in_rules_and_explicit_sets() {
    let start = Start::new(dt("20240101T090000"), TimeDomain::Zoned);
    let rule = Rule::parse("FREQ=DAILY;COUNT=1").expect("rule");
    let set = RecurrenceSet::<0, 0>::new(start).expect("set");
    let mut dates_set = RecurrenceSet::<0, 3>::new(start).expect("set with dates");
    dates_set
        .add_rdate(start.local.checked_add_seconds(86_400).expect("next day"))
        .expect("date capacity");
    let invalid = Error::TimeZone(ResolveError::InvalidResolution);
    let wall = start.local.unix_seconds();
    let reversed = ContractZone {
        resolution: Ok(LocalResolution::Unique(Timestamp(wall))),
        bounds: (1, 0),
    };
    assert_eq!(
        rule.cursor(start, (&reversed) as &dyn TimeZoneResolver)
            .err(),
        Some(invalid)
    );
    assert_eq!(
        set.cursor((&reversed) as &dyn TimeZoneResolver).err(),
        Some(invalid)
    );
    for resolution in [
        LocalResolution::Fold {
            earlier: Timestamp(wall),
            later: Timestamp(wall),
        },
        LocalResolution::Fold {
            earlier: Timestamp(wall + 1),
            later: Timestamp(wall),
        },
        LocalResolution::Gap {
            before: Timestamp(wall),
            after: Timestamp(wall + 2),
        },
        LocalResolution::Gap {
            before: Timestamp(i64::MAX),
            after: Timestamp(i64::MIN),
        },
        LocalResolution::Unique(Timestamp(i64::MIN)),
        LocalResolution::Unique(Timestamp(wall - 1)),
        LocalResolution::Unique(Timestamp(wall + 1)),
    ] {
        let zone = ContractZone {
            resolution: Ok(resolution),
            bounds: (0, 0),
        };
        let mut cursor = rule
            .cursor(start, (&zone) as &dyn TimeZoneResolver)
            .expect("cursor");
        assert_eq!(cursor.next(), Some(Err(invalid)), "{resolution:?}");
        assert_eq!(cursor.next(), None);
        let mut cursor = set
            .cursor((&zone) as &dyn TimeZoneResolver)
            .expect("cursor");
        assert_eq!(cursor.next(), Some(Err(invalid)), "{resolution:?}");
        assert_eq!(cursor.next(), None);
        let mut cursor = dates_set
            .cursor(&zone as &dyn TimeZoneResolver)
            .expect("cursor with pending dates");
        assert_eq!(cursor.next(), Some(Err(invalid)), "{resolution:?}");
        assert_eq!(cursor.next(), None);
    }
}

#[derive(Debug)]
struct FixedBoundsGap(CivilDateTime);

impl TimeZoneResolver for FixedBoundsGap {
    fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
        CivilDateTime::from_unix_seconds(instant.0).map_err(|DateError| ResolveError::OutOfRange)
    }

    fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        let instant = Timestamp(local.unix_seconds());
        Ok(if local == self.0 {
            LocalResolution::Unique(instant)
        } else {
            LocalResolution::Gap {
                before: Timestamp(instant.0 - 1),
                after: instant,
            }
        })
    }

    fn offset_bounds(&self) -> (i32, i32) {
        (0, 0)
    }
}

#[test]
fn fixed_bounds_generated_gaps_skip_without_consuming_count() {
    let start = Start::new(dt("99991230T090000"), TimeDomain::Zoned);
    let zone = FixedBoundsGap(start.local);
    let rule = Rule::parse("FREQ=DAILY;COUNT=2").expect("rule");
    let mut cursor = rule
        .cursor(start, (&zone) as &dyn TimeZoneResolver)
        .expect("cursor");
    assert_eq!(
        cursor.next().expect("start").expect("value").local,
        start.local
    );
    assert_eq!(cursor.next(), None);
    assert_eq!(cursor.next(), None);
    assert!(
        !rule
            .matches(
                start,
                dt("99991231T090000"),
                (&zone) as &dyn TimeZoneResolver
            )
            .expect("gap")
    );
}
#[test]
fn consumed_explicit_dates_preserve_stateful_resolver_failures() {
    use std::cell::Cell;
    struct Zone {
        fail: Cell<bool>,
        old: CivilDateTime,
    }
    impl TimeZoneResolver for Zone {
        fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
            Utc.local_at(instant)
        }
        fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
            if self.fail.get() && local == self.old {
                Err(ResolveError::OutOfRange)
            } else {
                Utc.resolve(local)
            }
        }
        fn offset_bounds(&self) -> (i32, i32) {
            (0, 0)
        }
    }
    let start = CivilDateTime::new(2024, 1, 1, 10, 0, 0).expect("date");
    let zone = Zone {
        fail: Cell::new(false),
        old: start,
    };
    let set = RecurrenceSet::<1, 2>::parse(
        "DTSTART:20240101T100000\nRRULE:FREQ=DAILY;COUNT=3\nRDATE:20240105T100000",
        None,
    )
    .expect("set");
    let mut cursor = set.cursor(&zone as &dyn TimeZoneResolver).expect("cursor");
    assert_eq!(
        cursor.next().expect("first").expect("occurrence").local,
        start
    );
    zone.fail.set(true);
    assert_eq!(
        cursor.next(),
        Some(Err(Error::TimeZone(ResolveError::OutOfRange)))
    );
    assert_eq!(cursor.next(), None);
}

#[test]
fn folded_two_rule_sets_preserve_the_lazy_union_and_reject_invalid_rules() {
    use chronoweave::core::{CivilDateTime, Utc};
    use chronoweave::rrule::RecurrenceSet;
    let input = "DTSTART:20240101T000000Z\nRRULE:FREQ=DA\r\n ILY;COUNT=3\nRRULE:FREQ=WEEKLY;COUNT=2\nRDATE:20240104T000000Z,\r\n\t20240105T000000Z\nEXDATE:20240102T000000Z";
    let set = RecurrenceSet::<2, 4>::parse(input, None).expect("folded set");
    let actual = set
        .cursor(&Utc)
        .expect("cursor")
        .map(|o| o.map(|o| o.local))
        .collect::<Result<Vec<_>, _>>()
        .expect("values");
    let expected: Vec<_> = [1, 3, 4, 5, 8]
        .into_iter()
        .map(|day| CivilDateTime::new(2024, 1, day, 0, 0, 0).expect("date"))
        .collect();
    assert_eq!(actual, expected);
    RecurrenceSet::<2, 4>::parse(
        "DTSTART:20240101T000000Z\nRRULE:FREQ=DA\r\n ILY;COUNT=0",
        None,
    )
    .map_err(Error::without_location)
    .expect_err("invalid folded rule");
    for input in [
        "DTSTART:20240101T000000Z\nRDATE:20240102T000000Z\u{00e9}",
        "DTSTART:20240101T000000Z\nRDATE:20240102T000000Z\r\n \u{00e9}",
    ] {
        RecurrenceSet::<2, 4>::parse(input, None)
            .map_err(Error::without_location)
            .expect_err("non-ASCII recurrence input");
    }
    assert_eq!(
        RecurrenceSet::<2,4>::parse("DTSTART:20240101T000000Z\nRRULE:FREQ=DAILY;COUNT=1\nRRULE:FREQ=WEEKLY;COUNT=1\nRRULE:FREQ=MONTHLY;COUNT=1",None).map_err(Error::without_location).expect_err("third rule"),
        Error::Capacity
    );
    RecurrenceSet::<2, 4>::parse("DTSTART;TZID=\"A\"B:20240101T000000", Some("A"))
        .map_err(Error::without_location)
        .expect_err("quoted parameter with an unquoted suffix");
    let dates = iter::repeat_n("20240102T000000Z", 1100)
        .collect::<Vec<_>>()
        .join(",");
    let oversized =
        format!("DTSTART:20240101T000000Z\nRRULE:FREQ=DA\r\n ILY;COUNT=1\nRDATE:{dates}");
    assert_eq!(
        RecurrenceSet::<2, 4>::parse(&oversized, None)
            .map_err(Error::without_location)
            .expect_err("default unfolding capacity"),
        Error::Capacity
    );
}

#[test]
fn rule_selectors_validate_signed_unsigned_and_lexical_boundaries() {
    for (field, bound, frequency) in [
        ("BYMONTH", 12, "YEARLY"),
        ("BYMINUTE", 59, "YEARLY"),
        ("BYMONTHDAY", 31, "YEARLY"),
        ("BYYEARDAY", 366, "YEARLY"),
        ("BYWEEKNO", 53, "YEARLY"),
        ("BYSETPOS", 366, "YEARLY;BYMONTH=1"),
    ] {
        let signed = !matches!(field, "BYMONTH" | "BYMINUTE");
        for value in [bound - 1, bound, bound + 1] {
            let input = format!("FREQ={frequency};{field}={value}");
            assert_eq!(Rule::parse(&input).is_ok(), value <= bound, "{input}");
            if signed {
                let input = format!("FREQ={frequency};{field}=-{value}");
                assert_eq!(Rule::parse(&input).is_ok(), value <= bound, "{input}");
            }
        }
        for value in ["", "x", "1x", "+", "-"] {
            let input = format!("FREQ={frequency};{field}={value}");
            assert!(
                matches!(
                    Rule::parse(&input).map_err(Error::without_location),
                    Err(Error::InvalidRule)
                ),
                "{input}"
            );
        }
    }
    for value in [-54_i32, -53, -52, 52, 53, 54] {
        let input = format!("FREQ=YEARLY;BYDAY={value}MO");
        assert_eq!(Rule::parse(&input).is_ok(), value.abs() <= 53, "{input}");
    }
    for (field, value) in [
        ("FREQ", "UNKNOWN"),
        ("BYDAY", "ZZ"),
        ("BYDAY", "xMO"),
        ("WKST", "ZZ"),
        ("BYSECOND", "x"),
        ("BYSECOND", ""),
        ("BYDAY", ""),
        ("WKST", ""),
        ("COUNT", ""),
        ("INTERVAL", ""),
        ("UNTIL", ""),
    ] {
        let input = if field == "FREQ" {
            format!("FREQ={value}")
        } else {
            format!("FREQ=YEARLY;{field}={value}")
        };
        assert!(
            matches!(
                Rule::parse(&input).map_err(Error::without_location),
                Err(Error::InvalidRule)
            ),
            "{input}"
        );
    }
    assert!(matches!(
        Rule::parse("FREQ=YEARLY;BYMINUTE=60").map_err(Error::without_location),
        Err(Error::InvalidRule)
    ));
    for (field, value, valid) in [
        ("BYWEEKNO", "001", false),
        ("BYWEEKNO", "+001", false),
        ("BYMONTHDAY", "001", false),
        ("BYYEARDAY", "001", true),
        ("BYSETPOS", "-001", true),
    ] {
        let input = format!("FREQ=YEARLY;BYMONTH=1;{field}={value}");
        assert_eq!(Rule::parse(&input).is_ok(), valid, "{input}");
    }
}

#[test]
fn explicit_values_detect_bounds_that_change_after_cursor_construction() {
    struct ChangingBounds(Cell<usize>);
    impl TimeZoneResolver for ChangingBounds {
        fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
            Utc.local_at(instant)
        }
        fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
            Utc.resolve(local)
        }
        fn offset_bounds(&self) -> (i32, i32) {
            let calls = self.0.get();
            self.0.set(calls + 1);
            if calls == 0 { (0, 0) } else { (1, -1) }
        }
    }
    let zone = ChangingBounds(Cell::new(0));
    let start = Start::new(
        CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("date"),
        TimeDomain::Zoned,
    );
    let set = RecurrenceSet::<0, 0>::new(start).expect("set");
    assert_eq!(
        zone.local_at(Timestamp(start.local.unix_seconds())),
        Ok(start.local)
    );
    let mut cursor = set.cursor(&zone).expect("initial bounds");
    assert_eq!(
        cursor.next(),
        Some(Err(Error::TimeZone(ResolveError::InvalidResolution)))
    );
    assert_eq!(cursor.next(), None);
    assert_eq!(zone.0.get(), 2);
}

#[test]
fn budgeted_zero_offset_merge_charges_exclusions_even_when_they_match() {
    let start = CivilDateTime::from_unix_seconds(0).expect("date");
    let later = start.checked_add_seconds(1).expect("date");
    let mut set = RecurrenceSet::<0, 1>::new(Start::new(start, TimeDomain::Zoned)).expect("set");
    set.add_rdate(later).expect("capacity");
    set.add_exdate_value(Start::new(start, TimeDomain::Utc))
        .expect("capacity");
    let east = FixedOffset::new(3600).expect("offset");
    let first = set
        .cursor(&east)
        .expect("cursor")
        .next()
        .expect("included")
        .expect("resolved");
    assert_eq!(first.instant, Timestamp(-3600));

    let zero = FixedOffset::new(0).expect("offset");
    let budget = WorkBudget::new(6);
    let mut cursor = set.cursor(&zero).expect("cursor").with_work_budget(&budget);
    assert_eq!(
        cursor.next().expect("included").expect("resolved").local,
        later
    );
    assert_eq!(budget.used(), 6);
    assert_eq!(cursor.next(), Some(Err(Error::WorkLimit)));
}

#[test]
fn utc_start_does_not_make_zoned_explicit_dates_utc() {
    let start = CivilDateTime::new(2024, 1, 1, 9, 0, 0).expect("start");
    let zone = FixedOffset::new(3600).expect("offset");
    let mut set = RecurrenceSet::<1, 2>::new(Start::new(start, TimeDomain::Utc)).expect("set");
    let zoned = |seconds| {
        Start::new(
            start.checked_add_seconds(seconds).expect("date"),
            TimeDomain::Zoned,
        )
    };
    set.add_exdate_value(zoned(3600)).expect("exclude DTSTART");
    set.add_rdate_value(zoned(0))
        .expect("include before DTSTART");
    let instants = |set: &RecurrenceSet<1, 2>| {
        set.cursor(&zone as &dyn TimeZoneResolver)
            .expect("cursor")
            .map(|value| value.expect("occurrence").instant.0 - start.unix_seconds())
            .collect::<Vec<_>>()
    };
    assert_eq!(instants(&set), [-3600]);
    set.add_rule(Rule::parse("FREQ=DAILY;COUNT=2").expect("rule"))
        .expect("rule capacity");
    assert_eq!(instants(&set), [-3600, 86_400]);
}

#[test]
fn zero_offset_merge_deduplicates_mixed_domains_before_and_after_start() {
    let local = CivilDateTime::new(2024, 1, 2, 0, 0, 0).expect("date");
    let start = Start::new(local, TimeDomain::Zoned);
    let mut fixed = RecurrenceSet::<0, 6>::new(start).expect("set");
    #[cfg(feature = "alloc")]
    let mut dynamic =
        AllocRecurrenceSet::new(start, SetLimits { rules: 0, dates: 6 }).expect("set");
    for delta in [-86_400, 0, 86_400] {
        let date = local.checked_add_seconds(delta).expect("date");
        for domain in [TimeDomain::Utc, TimeDomain::Zoned] {
            let value = Start::new(date, domain);
            fixed.add_rdate_value(value).expect("capacity");
            #[cfg(feature = "alloc")]
            dynamic.add_rdate_value(value).expect("capacity");
        }
    }
    let days = |value: Result<Occurrence, Error>| value.expect("occurrence").local.day();
    assert_eq!(
        fixed
            .cursor(&Utc)
            .expect("cursor")
            .map(days)
            .collect::<Vec<_>>(),
        [1, 2, 3]
    );
    #[cfg(feature = "alloc")]
    assert_eq!(
        dynamic
            .cursor(&Utc)
            .expect("cursor")
            .map(days)
            .collect::<Vec<_>>(),
        [1, 2, 3]
    );
}

#[test]
fn exclusions_stop_before_a_later_failing_explicit_date() {
    struct RejectLocal(Cell<usize>);
    impl TimeZoneResolver for RejectLocal {
        fn local_at(&self, _: Timestamp) -> Result<CivilDateTime, ResolveError> {
            Err(ResolveError::OutOfRange)
        }
        fn resolve(&self, _: CivilDateTime) -> Result<LocalResolution, ResolveError> {
            self.0.set(self.0.get() + 1);
            Err(ResolveError::OutOfRange)
        }
        fn offset_bounds(&self) -> (i32, i32) {
            (0, 0)
        }
    }
    let local = CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("date");
    let mut set = RecurrenceSet::<0, 2>::new(Start::new(local, TimeDomain::Utc)).expect("set");
    set.add_exdate_value(Start::new(local, TimeDomain::Utc))
        .expect("capacity");
    set.add_exdate_value(Start::new(
        local.checked_add_seconds(86400).expect("date"),
        TimeDomain::Zoned,
    ))
    .expect("capacity");
    let zone = RejectLocal(Cell::new(0));
    assert_eq!(zone.local_at(Timestamp(0)), Err(ResolveError::OutOfRange));
    assert_eq!(zone.offset_bounds(), (0, 0));
    let mut cursor = set.cursor(&zone).expect("cursor");
    assert_eq!(cursor.next(), None);
    assert_eq!(zone.0.get(), 0);
    let mut failing = RecurrenceSet::<0, 1>::new(Start::new(local, TimeDomain::Utc)).expect("set");
    failing
        .add_exdate_value(Start::new(local, TimeDomain::Zoned))
        .expect("capacity");
    let mut cursor = failing.cursor(&zone).expect("cursor");
    assert_eq!(
        cursor.next(),
        Some(Err(Error::TimeZone(ResolveError::OutOfRange)))
    );
    assert_eq!(cursor.next(), None);
    assert_eq!(zone.0.get(), 1);
}

#[test]
fn all_rule_domains_are_checked_even_when_their_strides_agree() {
    let local = CivilDateTime::from_unix_seconds(0).expect("epoch");
    let valid = Rule::parse("FREQ=DAILY;COUNT=2").expect("daily");
    let invalid = Rule::parse("FREQ=HOURLY;INTERVAL=24;COUNT=3").expect("hourly");
    for rules in [[invalid, valid], [valid, invalid]] {
        let mut set = RecurrenceSet::<3, 0>::new(Start::new(local, TimeDomain::Date)).expect("set");
        for rule in rules {
            set.add_rule(rule).expect("capacity");
        }
        assert!(matches!(set.cursor(&Utc), Err(Error::InvalidCombination)));
    }
}

#[test]
fn ordered_date_only_sets_coalesce_domains_before_exclusion() {
    let text = "DTSTART:20240102T000000\n\
                RDATE:20240101T000000,20240102T000000,20240103T000000\n\
                RDATE:20240101T000000Z,20240102T000000Z,20240103T000000Z\n\
                EXDATE:20240102T000000Z";
    let set = RecurrenceSet::<0, 6>::parse(text, None).expect("dates");
    let mut cursor = set.cursor(&Utc).expect("cursor");
    assert_eq!(cursor.next().expect("early").expect("date").local.day(), 1);
    assert_eq!(cursor.next().expect("late").expect("date").local.day(), 3);
    assert_eq!(cursor.next(), None);
    #[cfg(feature = "alloc")]
    {
        let set =
            AllocRecurrenceSet::parse(text, None, SetLimits { rules: 0, dates: 6 }).expect("dates");
        let mut cursor = set.cursor(&Utc).expect("cursor");
        assert_eq!(cursor.next().expect("early").expect("date").local.day(), 1);
        assert_eq!(cursor.next().expect("late").expect("date").local.day(), 3);
        assert_eq!(cursor.next(), None);
    }
}

#[cfg(feature = "alloc")]
#[test]
fn later_rdate_does_not_displace_dtstart_before_the_first_repeat() {
    let set = AllocRecurrenceSet::parse(
        "DTSTART:19700101T000000Z\nRRULE:FREQ=DAILY;COUNT=2\nRDATE:19700101T120000Z",
        None,
        SetLimits { rules: 1, dates: 1 },
    )
    .expect("set");
    for (after, expected) in [(-1, 0), (0, 43_200), (43_200, 86_400)] {
        let next = set.next_after(Timestamp(after), &Utc).expect("UTC query");
        assert_eq!(next.expect("occurrence").instant, Timestamp(expected));
    }
}
