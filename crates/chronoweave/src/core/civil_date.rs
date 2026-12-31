use super::{DateError, Weekday, days_in_month};
use ::core::fmt;

/// A validated Gregorian date, years 1 through 9999.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct CivilDate {
    year: u16,
    month: u8,
    day: u8,
}

impl CivilDate {
    /// Construct a date without normalizing invalid inputs.
    ///
    /// # Errors
    /// Returns an error for invalid dates or unsupported years.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "Validated years 1 through 9999 fit in u16."
    )]
    pub const fn new(year: i32, month: u8, day: u8) -> Result<Self, DateError> {
        if year < 1 || year > super::MAX_YEAR as i32 || day == 0 || day > days_in_month(year, month)
        {
            Err(DateError)
        } else {
            Ok(Self {
                year: year as u16,
                month,
                day,
            })
        }
    }

    /// Calendar year.
    #[must_use]
    pub const fn year(self) -> i32 {
        self.year as i32
    }

    /// Month, 1 through 12.
    #[must_use]
    pub const fn month(self) -> u8 {
        self.month
    }

    /// Day of month, 1 through 31.
    #[must_use]
    pub const fn day(self) -> u8 {
        self.day
    }

    /// Return the number of days since 1970-01-01.
    #[must_use]
    pub const fn unix_days(self) -> i64 {
        // Start the year in March so the leap day is always at the end.
        const BEFORE_MONTH: [u32; 13] = [0, 306, 337, 0, 31, 61, 92, 122, 153, 184, 214, 245, 275];
        let y = self.year as u32 - (self.month <= 2) as u32;
        let days = y * 365 + y / 4 - y / 100
            + y / 400
            + BEFORE_MONTH[self.month as usize]
            + self.day as u32;
        days as i64 - 719_469
    }

    /// Convert days since the Unix epoch to a date.
    ///
    /// # Errors
    /// Returns an error outside the supported range.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "The day bounds guarantee years 1..=9999 and nonnegative March-based cycle remainders."
    )]
    #[inline]
    pub fn from_unix_days(days: i64) -> Result<Self, DateError> {
        // Invert the March-based epoch adjustment used by unix_days.
        if !(-719_162..=2_932_896).contains(&days) {
            return Err(DateError);
        }
        // Count in quarter-days. Each fourth century and each fourth year
        // gets the extra day at the end of its March-based cycle.
        let quarters = (days + 719_468) as u32 * 4 + 3;
        let century = quarters / 146_097;
        let within = (quarters % 146_097) | 3;
        let y = century * 100 + within / 1461;
        let doy = within % 1461 / 4;
        // Neri-Schneider's March-based month map: the high half gives
        // month 3..14 and the low half encodes the day in units of 2141.
        let scaled = 2141 * doy +
            // #[gamma::skip(literal.int_decrement, tag = "equivalent", reason = "For all 366 March-based indices subtracting one crosses neither a month nor a day boundary.")]
            197_913;
        let month = scaled >> 16;
        let d = (scaled &
            // #[gamma::skip(literal.int_decrement, tag = "equivalent", reason = "Clearing the low bit leaves every one of the 366 day quotients unchanged.")]
            0xffff) /
            // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "Divisors 2141 and 2142 agree for every low half produced by the 366 day indices.")]
            2141
            + 1;
        let m = if month > 12 { month - 12 } else { month };
        Ok(Self {
            year: (y + u32::from(m <= 2)) as u16,
            month: m as u8,
            day: d as u8,
        })
    }

    /// Add days, returning `None` at the calendar bounds.
    #[must_use]
    pub fn checked_add_days(self, days: i64) -> Option<Self> {
        // #[gamma::skip(cond.always_false, tag = "equivalent", reason = "Absolute day conversion handles same-month additions too.")]
        if (
            // #[gamma::skip(literal.int_increment, literal.int_decrement, literal.int_to_one, literal.int_to_zero, range.inclusive_to_exclusive, tag = "equivalent", reason = "The sum already limits the step to 27; shorter ranges use exact day conversion.")]
            0..=27).contains(&days) &&
            // #[gamma::skip(relational.le_to_lt, literal.int_decrement, literal.int_to_one, literal.int_to_zero, tag = "equivalent", reason = "Reducing the safe day cutoff only sends more dates through the general conversion.")]
            i64::from(self.day) + days <= 28
        {
            return Some(Self {
                // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "The guarded step is in 0..=27.")]
                day: self.day + u8::try_from(days).ok()?,
                ..self
            });
        }
        Self::from_unix_days(self.unix_days().checked_add(days)?).ok()
    }

    /// Weekday of the date.
    #[must_use]
    pub fn weekday(self) -> Weekday {
        match (self.unix_days() + 3).rem_euclid(7) {
            0 => Weekday::Monday,
            1 => Weekday::Tuesday,
            2 => Weekday::Wednesday,
            3 => Weekday::Thursday,
            4 => Weekday::Friday,
            5 => Weekday::Saturday,
            _ => Weekday::Sunday,
        }
    }

    /// Day of year, 1 through 366.
    #[must_use]
    pub fn ordinal(self) -> u16 {
        const BEFORE_MONTH: [u16; 13] = [0, 0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
        BEFORE_MONTH[usize::from(self.month)]
            + u16::from(self.day)
            + u16::from(self.month > 2 && super::is_leap_year(self.year()))
    }
}

impl fmt::Display for CivilDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}
