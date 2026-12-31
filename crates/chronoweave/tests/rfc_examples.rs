//! Published RFC recurrence dates checked with Eastern US timezone assumptions.
#![cfg(all(feature = "rrule", feature = "chrono"))]
#![expect(
    clippy::unwrap_used,
    reason = "Published fixtures and independent reference dates are fixed valid inputs"
)]

use chrono::{Datelike as _, Duration, NaiveDate, NaiveDateTime, TimeZone as _, Timelike as _};
use chrono_tz::America::New_York;
#[cfg(feature = "jiff")]
use chronoweave::jiff::JiffResolver;
use chronoweave::{
    chrono::ChronoResolver,
    core::{CivilDateTime, TimeZoneResolver},
    rrule::{RecurrenceSet, Rule, Start, TimeDomain},
};

fn naive(text: &str) -> NaiveDateTime {
    if text.len() == 8 {
        NaiveDate::parse_from_str(text, "%Y%m%d")
            .unwrap()
            .and_hms_opt(9, 0, 0)
            .unwrap()
    } else {
        NaiveDateTime::parse_from_str(text, "%Y%m%dT%H%M%S").unwrap()
    }
}

fn civil(date: NaiveDateTime) -> CivilDateTime {
    CivilDateTime::new(
        date.year(),
        u8::try_from(date.month()).unwrap(),
        u8::try_from(date.day()).unwrap(),
        u8::try_from(date.hour()).unwrap(),
        u8::try_from(date.minute()).unwrap(),
        u8::try_from(date.second()).unwrap(),
    )
    .unwrap()
}

fn check(rule: &str, start: &str, expected: &str) {
    let expected: Vec<_> = expected.split_whitespace().map(naive).collect();
    check_dates(rule, start, &expected);
}

fn check_dates(text: &str, start: &str, expected: &[NaiveDateTime]) {
    let zone = ChronoResolver::new("America/New_York").unwrap();
    let start = Start::new(civil(naive(start)), TimeDomain::Zoned);
    let rule = text.parse::<Rule>().unwrap();
    #[cfg(feature = "jiff")]
    let jiff = JiffResolver::new("America/New_York").unwrap();
    #[cfg(feature = "jiff")]
    let backends = [
        &zone as &dyn TimeZoneResolver,
        &jiff as &dyn TimeZoneResolver,
    ];
    #[cfg(not(feature = "jiff"))]
    let backends = [&zone as &dyn TimeZoneResolver];
    for backend in backends {
        let mut cursor = rule.cursor(start, backend).unwrap();
        for date in expected {
            let actual = cursor.next().unwrap().unwrap();
            let reference = New_York.from_local_datetime(date).earliest().unwrap();
            assert_eq!(actual.local, civil(*date), "{text}");
            assert_eq!(actual.instant.0, reference.timestamp(), "{text}");
        }
        if text.contains("COUNT=") || text.contains("UNTIL=") {
            assert_eq!(cursor.next(), None, "{text}");
            assert_eq!(cursor.next(), None, "{text}");
        }
    }
}

#[test]
fn published_daily_examples_include_every_date_and_the_timezone_change() {
    check(
        "FREQ=DAILY;COUNT=10",
        "19970902",
        "19970902 19970903 19970904 19970905 19970906 19970907 19970908 19970909 19970910 19970911",
    );
    let first = naive("19970902");
    let last = naive("19971223");
    let dates: Vec<_> = (0..=(last - first).num_days())
        .map(|day| first + Duration::days(day))
        .collect();
    check_dates("FREQ=DAILY;UNTIL=19971224T000000Z", "19970902", &dates);
    let last = naive("19971203");
    let dates: Vec<_> = (0..=(last - first).num_days())
        .step_by(2)
        .map(|day| first + Duration::days(day))
        .collect();
    check_dates("FREQ=DAILY;INTERVAL=2", "19970902", &dates);
    check(
        "FREQ=DAILY;INTERVAL=10;COUNT=5",
        "19970902",
        "19970902 19970912 19970922 19971002 19971012",
    );
    let january: Vec<_> = (1998..=2000)
        .flat_map(|year| {
            (1..=31).map(move |day| {
                NaiveDate::from_ymd_opt(year, 1, day)
                    .unwrap()
                    .and_hms_opt(9, 0, 0)
                    .unwrap()
            })
        })
        .collect();
    for rule in [
        "FREQ=YEARLY;UNTIL=20000131T140000Z;BYMONTH=1;BYDAY=SU,MO,TU,WE,TH,FR,SA",
        "FREQ=DAILY;UNTIL=20000131T140000Z;BYMONTH=1",
    ] {
        check_dates(rule, "19980101", &january);
    }
}

#[test]
fn published_weekly_examples_cover_both_wkst_choices() {
    for (rule, start, dates) in [
        (
            "FREQ=WEEKLY;COUNT=10",
            "19970902",
            "19970902 19970909 19970916 19970923 19970930 19971007 19971014 19971021 19971028 19971104",
        ),
        (
            "FREQ=WEEKLY;UNTIL=19971224T000000Z",
            "19970902",
            "19970902 19970909 19970916 19970923 19970930 19971007 19971014 19971021 19971028 19971104 19971111 19971118 19971125 19971202 19971209 19971216 19971223",
        ),
        (
            "FREQ=WEEKLY;INTERVAL=2;WKST=SU",
            "19970902",
            "19970902 19970916 19970930 19971014 19971028 19971111 19971125 19971209 19971223 19980106 19980120 19980203 19980217",
        ),
        (
            "FREQ=WEEKLY;UNTIL=19971007T000000Z;WKST=SU;BYDAY=TU,TH",
            "19970902",
            "19970902 19970904 19970909 19970911 19970916 19970918 19970923 19970925 19970930 19971002",
        ),
        (
            "FREQ=WEEKLY;COUNT=10;WKST=SU;BYDAY=TU,TH",
            "19970902",
            "19970902 19970904 19970909 19970911 19970916 19970918 19970923 19970925 19970930 19971002",
        ),
        (
            "FREQ=WEEKLY;INTERVAL=2;UNTIL=19971224T000000Z;WKST=SU;BYDAY=MO,WE,FR",
            "19970901",
            "19970901 19970903 19970905 19970915 19970917 19970919 19970929 19971001 19971003 19971013 19971015 19971017 19971027 19971029 19971031 19971110 19971112 19971114 19971124 19971126 19971128 19971208 19971210 19971212 19971222",
        ),
        (
            "FREQ=WEEKLY;INTERVAL=2;COUNT=8;WKST=SU;BYDAY=TU,TH",
            "19970902",
            "19970902 19970904 19970916 19970918 19970930 19971002 19971014 19971016",
        ),
        (
            "FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=MO",
            "19970805",
            "19970805 19970810 19970819 19970824",
        ),
        (
            "FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=SU",
            "19970805",
            "19970805 19970817 19970819 19970831",
        ),
    ] {
        check(rule, start, dates);
    }
}

#[test]
fn published_monthly_examples_cover_ordinals_intersections_and_positions() {
    for (rule, start, dates) in [
        (
            "FREQ=MONTHLY;COUNT=10;BYDAY=1FR",
            "19970905",
            "19970905 19971003 19971107 19971205 19980102 19980206 19980306 19980403 19980501 19980605",
        ),
        (
            "FREQ=MONTHLY;UNTIL=19971224T000000Z;BYDAY=1FR",
            "19970905",
            "19970905 19971003 19971107 19971205",
        ),
        (
            "FREQ=MONTHLY;INTERVAL=2;COUNT=10;BYDAY=1SU,-1SU",
            "19970907",
            "19970907 19970928 19971102 19971130 19980104 19980125 19980301 19980329 19980503 19980531",
        ),
        (
            "FREQ=MONTHLY;COUNT=6;BYDAY=-2MO",
            "19970922",
            "19970922 19971020 19971117 19971222 19980119 19980216",
        ),
        (
            "FREQ=MONTHLY;BYMONTHDAY=-3",
            "19970928",
            "19970928 19971029 19971128 19971229 19980129 19980226",
        ),
        (
            "FREQ=MONTHLY;COUNT=10;BYMONTHDAY=2,15",
            "19970902",
            "19970902 19970915 19971002 19971015 19971102 19971115 19971202 19971215 19980102 19980115",
        ),
        (
            "FREQ=MONTHLY;COUNT=10;BYMONTHDAY=1,-1",
            "19970930",
            "19970930 19971001 19971031 19971101 19971130 19971201 19971231 19980101 19980131 19980201",
        ),
        (
            "FREQ=MONTHLY;INTERVAL=18;COUNT=10;BYMONTHDAY=10,11,12,13,14,15",
            "19970910",
            "19970910 19970911 19970912 19970913 19970914 19970915 19990310 19990311 19990312 19990313",
        ),
        (
            "FREQ=MONTHLY;INTERVAL=2;BYDAY=TU",
            "19970902",
            "19970902 19970909 19970916 19970923 19970930 19971104 19971111 19971118 19971125 19980106 19980113 19980120 19980127 19980303 19980310 19980317 19980324 19980331",
        ),
        (
            "FREQ=MONTHLY;BYDAY=SA;BYMONTHDAY=7,8,9,10,11,12,13",
            "19970913",
            "19970913 19971011 19971108 19971213 19980110 19980207 19980307 19980411 19980509 19980613",
        ),
        (
            "FREQ=MONTHLY;COUNT=3;BYDAY=TU,WE,TH;BYSETPOS=3",
            "19970904",
            "19970904 19971007 19971106",
        ),
        (
            "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-2",
            "19970929",
            "19970929 19971030 19971127 19971230 19980129 19980226 19980330",
        ),
        (
            "FREQ=MONTHLY;BYMONTHDAY=15,30;COUNT=5",
            "20070115",
            "20070115 20070130 20070215 20070315 20070330",
        ),
    ] {
        check(rule, start, dates);
    }
}

#[test]
fn published_yearly_examples_retain_dtstart_defaults_and_leap_day_positions() {
    for (rule, start, dates) in [
        (
            "FREQ=YEARLY;COUNT=10;BYMONTH=6,7",
            "19970610",
            "19970610 19970710 19980610 19980710 19990610 19990710 20000610 20000710 20010610 20010710",
        ),
        (
            "FREQ=YEARLY;INTERVAL=2;COUNT=10;BYMONTH=1,2,3",
            "19970310",
            "19970310 19990110 19990210 19990310 20010110 20010210 20010310 20030110 20030210 20030310",
        ),
        (
            "FREQ=YEARLY;INTERVAL=3;COUNT=10;BYYEARDAY=1,100,200",
            "19970101",
            "19970101 19970410 19970719 20000101 20000409 20000718 20030101 20030410 20030719 20060101",
        ),
        (
            "FREQ=YEARLY;BYDAY=20MO",
            "19970519",
            "19970519 19980518 19990517",
        ),
        (
            "FREQ=YEARLY;BYWEEKNO=20;BYDAY=MO",
            "19970512",
            "19970512 19980511 19990517",
        ),
        (
            "FREQ=YEARLY;BYMONTH=3;BYDAY=TH",
            "19970313",
            "19970313 19970320 19970327 19980305 19980312 19980319 19980326 19990304 19990311 19990318 19990325",
        ),
        (
            "FREQ=YEARLY;BYDAY=TH;BYMONTH=6,7,8",
            "19970605",
            "19970605 19970612 19970619 19970626 19970703 19970710 19970717 19970724 19970731 19970807 19970814 19970821 19970828 19980604 19980611 19980618 19980625 19980702 19980709 19980716 19980723 19980730 19980806 19980813 19980820 19980827 19990603 19990610 19990617 19990624 19990701 19990708 19990715 19990722 19990729 19990805 19990812 19990819 19990826",
        ),
        (
            "FREQ=YEARLY;INTERVAL=4;BYMONTH=11;BYDAY=TU;BYMONTHDAY=2,3,4,5,6,7,8",
            "19961105",
            "19961105 20001107 20041102",
        ),
    ] {
        check(rule, start, dates);
    }
}

#[test]
fn published_subdaily_examples_and_normative_utc_until() {
    // The published hourly example lists 15:00 EDT, but its 17:00Z UNTIL is 13:00 EDT.
    check(
        "FREQ=HOURLY;INTERVAL=3;UNTIL=19970902T170000Z",
        "19970902",
        "19970902T090000 19970902T120000",
    );
    check(
        "FREQ=MINUTELY;INTERVAL=15;COUNT=6",
        "19970902",
        "19970902T090000 19970902T091500 19970902T093000 19970902T094500 19970902T100000 19970902T101500",
    );
    check(
        "FREQ=MINUTELY;INTERVAL=90;COUNT=4",
        "19970902",
        "19970902T090000 19970902T103000 19970902T120000 19970902T133000",
    );
    let times: Vec<_> = (2..=3)
        .flat_map(|day| {
            (9..=16).flat_map(move |hour| {
                [0, 20, 40].map(move |minute| {
                    NaiveDate::from_ymd_opt(1997, 9, day)
                        .unwrap()
                        .and_hms_opt(hour, minute, 0)
                        .unwrap()
                })
            })
        })
        .collect();
    for rule in [
        "FREQ=DAILY;BYHOUR=9,10,11,12,13,14,15,16;BYMINUTE=0,20,40",
        "FREQ=MINUTELY;INTERVAL=20;BYHOUR=9,10,11,12,13,14,15,16",
    ] {
        check_dates(rule, "19970902", &times);
    }
}

#[test]
fn published_friday_the_thirteenth_excludes_the_original_anchor() {
    let input = "DTSTART;TZID=America/New_York:19970902T090000\n\
        EXDATE;TZID=America/New_York:19970902T090000\n\
        RRULE:FREQ=MONTHLY;BYDAY=FR;BYMONTHDAY=13";
    let set = RecurrenceSet::<1, 1>::parse(input, Some("America/New_York")).unwrap();
    let zone = ChronoResolver::new("America/New_York").unwrap();
    let actual: Vec<_> = set
        .cursor(&zone)
        .unwrap()
        .take(5)
        .map(|v| v.unwrap().local)
        .collect();
    let expected: Vec<_> = "19980213 19980313 19981113 19990813 20001013"
        .split_whitespace()
        .map(|text| civil(naive(text)))
        .collect();
    assert_eq!(actual, expected);
    assert_eq!(set.start().local, civil(naive("19970902")));
}
