//! Work with calendar dates, UTC instants, and timezone policies.
//!
//! A civil value is a local date or clock reading without a UTC offset.
//! Civil values use the Gregorian calendar for years 1 through 9999 and whole seconds.
//! The calendar does not represent leap seconds.
//! UTC instants count seconds from the Unix epoch, 1970-01-01 at midnight UTC.
//!
//! Use [`Utc`](crate::core::Utc) or [`FixedOffset`](crate::core::FixedOffset) when you do not need a named timezone.
//! Implement [`TimeZoneResolver`](crate::core::TimeZoneResolver) to use another timezone backend.
//! A gap is a local time that a forward clock change skips.
//! A fold is a local time that a backward clock change repeats.
//! [`Policies`](crate::core::Policies) selects what a query returns for gaps and folds.
//! Calendar arithmetic and policy resolution do not allocate.
//!
//! ```
//! use chronoweave::core::{CivilDateTime, LocalResolution, Timestamp, Utc};
//! let local = CivilDateTime::new(2024, 2, 29, 12, 0, 0)?;
//! let instant = Timestamp(local.unix_seconds());
//! assert_eq!(Utc.local_at(instant)?, local);
//! assert_eq!(Utc.resolve(local)?, LocalResolution::Unique(instant));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod calendar;
mod civil_date;
mod civil_date_time;
mod date_error;
mod fixed_offset;
mod parse_location;
#[cfg(feature = "serde")]
mod serialization;
#[cfg(any(feature = "rrule", all(feature = "cron", feature = "serde")))]
mod time_zone_label;
mod time_zone_resolver;
mod timestamp;
mod utc;
mod weekday;
mod window;

#[cfg(any(feature = "cron", feature = "rrule"))]
pub(crate) use calendar::GREGORIAN_CYCLE_YEARS;
pub(crate) use calendar::MAX_YEAR;
#[cfg(any(feature = "cron", feature = "rrule"))]
pub(crate) use calendar::{CALENDAR_PERIOD, MAX_CIVIL, MIN_CIVIL};
pub use calendar::{days_in_month, is_leap_year};
pub use civil_date::CivilDate;
pub use civil_date_time::CivilDateTime;
pub use date_error::DateError;
pub use fixed_offset::FixedOffset;
#[cfg(any(feature = "cron", feature = "rrule"))]
pub(crate) use parse_location::input_offset;
pub use parse_location::{ParseField, ParseLocation};
#[cfg(all(feature = "serde", any(feature = "cron", feature = "rrule")))]
pub(crate) use serialization::DisplayText;
#[cfg(any(feature = "rrule", all(feature = "cron", feature = "serde")))]
pub(crate) use time_zone_label::valid_time_zone_label;
#[cfg(any(feature = "chrono", feature = "jiff"))]
pub(crate) use time_zone_resolver::resolver_methods;
pub use time_zone_resolver::{
    FoldPolicy, GapPolicy, LocalResolution, Policies, ResolveError, TimeZoneResolver, resolve,
};
pub use timestamp::Timestamp;
pub use utc::Utc;
pub use weekday::Weekday;
pub use window::Window;
