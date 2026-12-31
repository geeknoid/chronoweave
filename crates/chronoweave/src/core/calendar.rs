pub(crate) const GREGORIAN_CYCLE_YEARS: i32 = 400;
/// Last year in the civil calendar and the cron year mask.
pub(crate) const MAX_YEAR: u16 = 9999;
#[cfg(any(feature = "cron", feature = "rrule"))]
pub(crate) const MIN_CIVIL: i64 = -62_135_596_800;
#[cfg(any(feature = "cron", feature = "rrule"))]
pub(crate) const MAX_CIVIL: i64 = 253_402_300_799;
#[cfg(any(feature = "cron", feature = "rrule"))]
pub(crate) const CALENDAR_PERIOD: i64 = 146_097 * 86_400;

/// Return whether a Gregorian year is a leap year, including century exceptions.
#[must_use]
pub const fn is_leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % GREGORIAN_CYCLE_YEARS == 0)
}

/// Number of days in a Gregorian month, or zero for an invalid month.
#[must_use]
pub const fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}
