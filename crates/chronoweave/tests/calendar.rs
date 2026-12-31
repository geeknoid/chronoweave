//! Exhaustive Gregorian and generated whole-second arithmetic checks.
use chronoweave::core::{CivilDate, CivilDateTime, Weekday, days_in_month, is_leap_year};
use proptest::prelude::*;

#[test]
fn calendar_roundtrips_every_supported_day() {
    for day in -719_162..=2_932_896 {
        let date = CivilDate::from_unix_days(day).expect("supported day");
        assert_eq!(date.unix_days(), day);
        assert!((1..=days_in_month(date.year(), date.month())).contains(&date.day()));
        if let Some(next) = date.checked_add_days(1) {
            assert_eq!((date.weekday() as u8 + 1) % 7, next.weekday() as u8);
        }
    }
}

#[test]
fn century_boundaries_and_invalid_dates() {
    for (year, leap) in [(1900, false), (2000, true), (2024, true), (2100, false)] {
        assert_eq!(is_leap_year(year), leap);
        assert_eq!(CivilDate::new(year, 2, 29).is_ok(), leap);
        let last = CivilDate::new(year, 2, days_in_month(year, 2)).expect("month end");
        assert_eq!(last.checked_add_days(1), CivilDate::new(year, 3, 1).ok());
        assert_eq!(
            CivilDate::new(year, 3, 1).expect("March").ordinal(),
            60 + u16::from(leap)
        );
    }

    CivilDate::new(2024, 0, 1).expect_err("month zero");
    CivilDate::new(2024, 13, 1).expect_err("month thirteen");
    CivilDate::new(2024, 2, 30).expect_err("February thirty");
    CivilDateTime::new(2024, 1, 1, 24, 0, 0).expect_err("hour twenty-four");
    CivilDateTime::new(2024, 1, 1, 0, 0, 60).expect_err("leap second unsupported");
    assert_eq!(
        CivilDate::new(1970, 1, 1).expect("epoch").weekday(),
        Weekday::Thursday
    );
}

#[test]
fn endpoints_and_overflow() {
    let first = CivilDateTime::new(1, 1, 1, 0, 0, 0).expect("first");
    assert_eq!(
        first.checked_add_seconds(86_399),
        CivilDateTime::new(1, 1, 1, 23, 59, 59).ok()
    );
    let last = CivilDateTime::new(9999, 12, 31, 23, 59, 59).expect("last");
    assert_eq!(first.checked_add_seconds(-1), None);
    assert_eq!(last.checked_add_seconds(1), None);
    CivilDateTime::from_unix_seconds(i64::MIN).expect_err("timestamp underflow");
    CivilDateTime::from_unix_seconds(i64::MAX).expect_err("timestamp overflow");
    CivilDate::from_unix_days(i64::MIN).expect_err("day underflow");
    CivilDate::from_unix_days(i64::MAX).expect_err("day overflow");
    assert_eq!(first.date().checked_add_days(i64::MIN), None);
    assert_eq!(last.date().checked_add_days(i64::MAX), None);
    assert_eq!(first.checked_add_seconds(i64::MIN), None);
    assert_eq!(last.checked_add_seconds(i64::MAX), None);
}

proptest! {
    #[test]
    fn seconds_roundtrip_and_addition(seconds in -62_135_596_800_i64..=253_402_300_799_i64, delta in -1_000_000_i64..1_000_000) {
        let civil = CivilDateTime::from_unix_seconds(seconds).expect("in range");
        prop_assert_eq!(civil.unix_seconds(), seconds);
        if let Some(next) = civil.checked_add_seconds(delta) {
            prop_assert_eq!(next.unix_seconds(), seconds + delta);
        }
    }
}

#[test]
fn calendar_views_preserve_weekday_ordinal_and_iso_formatting() {
    let monday = CivilDate::new(2024, 1, 1).expect("Monday");
    for index in 0..7 {
        let date = monday
            .checked_add_days(i64::from(index))
            .expect("same week");
        assert_eq!(Weekday::from_monday_index(index), Some(date.weekday()));
        assert_eq!(date.ordinal(), u16::from(index) + 1);
    }
    for invalid in [7, u8::MAX] {
        assert_eq!(Weekday::from_monday_index(invalid), None);
    }
    for (year, ordinal) in [(1900, 365), (2000, 366), (2024, 366), (2100, 365)] {
        assert_eq!(
            CivilDate::new(year, 12, 31).expect("year end").ordinal(),
            ordinal
        );
    }
    let local = CivilDateTime::new(1, 2, 3, 4, 5, 6).expect("padded fields");
    assert_eq!(local.date().to_string(), "0001-02-03");
    assert_eq!(local.to_string(), "0001-02-03T04:05:06");
    assert_eq!(
        CivilDateTime::new(9999, 12, 31, 23, 59, 59)
            .expect("last second")
            .to_string(),
        "9999-12-31T23:59:59",
    );
}

#[test]
fn invalid_datetime_fields_return_the_documented_date_error() {
    for fields in [
        (0, 1, 1, 0, 0, 0),
        (10_000, 1, 1, 0, 0, 0),
        (2024, 1, 0, 0, 0, 0),
        (2024, 2, 30, 0, 0, 0),
        (2024, 1, 1, 0, 60, 0),
        (2024, 1, 1, 0, 0, 60),
    ] {
        let (year, month, day, hour, minute, second) = fields;
        let error = CivilDateTime::new(year, month, day, hour, minute, second)
            .expect_err("invalid calendar or clock field");
        assert_eq!(
            error.to_string(),
            "invalid civil date or time (supported years: 1..=9999)"
        );
    }
}
