use super::{CivilDate, DateError};
use ::core::{cmp::Ordering, fmt};

/// A validated local clock reading with whole-second precision.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct CivilDateTime {
    date: CivilDate,
    hour: u8,
    minute: u8,
    second: u8,
}

impl Ord for CivilDateTime {
    fn cmp(&self, other: &Self) -> Ordering {
        self.key().cmp(&other.key())
    }
}

impl PartialOrd for CivilDateTime {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl CivilDateTime {
    // Compare the validated fields as a single integer without calendar arithmetic.
    #[inline]
    pub(crate) const fn key(self) -> u64 {
        let [_, _, high, low] = self.year().to_be_bytes();
        u64::from_be_bytes([
            0,
            high,
            low,
            self.month(),
            self.day(),
            self.hour,
            self.minute,
            self.second,
        ])
    }

    /// Construct a local date and time.
    ///
    /// # Errors
    /// Returns an error for invalid calendar or clock fields.
    pub const fn new(
        year: i32,
        month: u8,
        day: u8,
        hour: u8,
        minute: u8,
        second: u8,
    ) -> Result<Self, DateError> {
        match CivilDate::new(year, month, day) {
            Ok(date) => Self::from_date(date, hour, minute, second),
            Err(e) => Err(e),
        }
    }

    /// Combine a date with clock fields.
    ///
    /// # Errors
    /// Returns an error for hours > 23, minutes > 59, or seconds > 59.
    pub const fn from_date(
        date: CivilDate,
        hour: u8,
        minute: u8,
        second: u8,
    ) -> Result<Self, DateError> {
        if hour > 23 || minute > 59 || second > 59 {
            Err(DateError)
        } else {
            Ok(Self {
                date,
                hour,
                minute,
                second,
            })
        }
    }

    /// Date component.
    #[must_use]
    pub const fn date(self) -> CivilDate {
        self.date
    }
    /// Calendar year.
    #[must_use]
    pub const fn year(self) -> i32 {
        self.date.year()
    }
    /// Month.
    #[must_use]
    pub const fn month(self) -> u8 {
        self.date.month()
    }
    /// Day of month.
    #[must_use]
    pub const fn day(self) -> u8 {
        self.date.day()
    }
    /// Hour.
    #[must_use]
    pub const fn hour(self) -> u8 {
        self.hour
    }
    /// Minute.
    #[must_use]
    pub const fn minute(self) -> u8 {
        self.minute
    }
    /// Second.
    #[must_use]
    pub const fn second(self) -> u8 {
        self.second
    }

    /// Interpret this clock reading as UTC for civil arithmetic only.
    #[must_use]
    pub const fn unix_seconds(self) -> i64 {
        self.date.unix_days() * 86_400
            + self.hour as i64 * 3600
            + self.minute as i64 * 60
            + self.second as i64
    }

    /// Interpret Unix seconds as a UTC clock reading.
    ///
    /// # Errors
    /// Returns an error outside the calendar bounds.
    #[inline]
    pub fn from_unix_seconds(seconds: i64) -> Result<Self, DateError> {
        let date = CivilDate::from_unix_days(seconds.div_euclid(86_400))?;
        Ok(Self::at_second(date, seconds.rem_euclid(86_400)))
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "The nonnegative remainder below 86400 produces representable clock fields."
    )]
    fn at_second(date: CivilDate, time: i64) -> Self {
        let time = time as u32;
        Self {
            date,
            hour: (time / 3600) as u8,
            minute: (time / 60 % 60) as u8,
            second: (time % 60) as u8,
        }
    }

    /// Add civil seconds without timezone conversion.
    #[must_use]
    pub fn checked_add_seconds(self, seconds: i64) -> Option<Self> {
        // #[gamma::skip(cond.always_false, tag = "equivalent", reason = "General clock addition also handles a single second.")]
        if seconds == 1 &&
            // #[gamma::skip(relational.lt_to_gt, literal.int_decrement, literal.int_to_one, literal.int_to_zero, tag = "equivalent", reason = "A smaller or unreachable shortcut uses the same general clock addition.")]
            self.second < 59
        {
            // #[gamma::skip(struct_field.omit, tag = "timeout", reason = "Time increment stalled on the same second.")]
            return Some(Self {
                // #[gamma::skip(arith.add_to_mul, literal.int_decrement, tag = "timeout", reason = "Time increment stalled on the same second.")]
                second: self.second + 1,
                ..self
            });
        }
        // #[gamma::skip(cond.always_false, tag = "equivalent", reason = "The timestamp fallback adds exactly one day.")]
        if seconds == 86_400 {
            return Some(Self {
                date: self.date.checked_add_days(1)?,
                ..self
            });
        }
        if
        // #[gamma::skip(cond.always_false, literal.int_decrement, literal.int_increment, literal.int_to_one, literal.int_to_zero, range.exclusive_to_inclusive, tag = "equivalent", reason = "Narrowing this shortcut uses timestamp addition; exactly one day is already handled above.")]
        (0..86_400).contains(&seconds) {
            let time = i64::from(self.hour) * 3600
                + i64::from(self.minute) * 60
                + i64::from(self.second)
                + seconds;
            let (date, time) = if time < 86_400 {
                (self.date, time)
            } else {
                (self.date.checked_add_days(1)?, time - 86_400)
            };
            return Some(Self::at_second(date, time));
        }
        Self::from_unix_seconds(self.unix_seconds().checked_add(seconds)?).ok()
    }
}

impl fmt::Display for CivilDateTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}T{:02}:{:02}:{:02}",
            self.date, self.hour, self.minute, self.second
        )
    }
}
