//! Find scheduled times from cron expressions and RFC 5545 recurrence rules.
//!
//! Use this crate to calculate run times, not to run jobs or store their state.
//! Parse a schedule once, then query individual times or iterate over a date range.
//! The default `cron` and `rrule` features need no allocator or standard library.
//! Enable `jiff` or `chrono` to use named timezones.
//! Load timezone data before you start a query.
//!
//! Use [`core`] for calendar arithmetic or to implement another timezone backend.
//! The `cron` feature supports cron dialects and forward or backward queries.
//! The `rrule` feature supports recurrence rules, added dates, and excluded dates.
//! Results use whole-second UTC instants.
//! Iterators report timezone errors once, then stop.
//!
//! Enable `alloc` for recurrence sets with runtime limits.
//! Enable `periods` to retain end times for explicit recurrence dates.
//! Enable `simd` to scan multiple bytes at once for line breaks in folded recurrence input.
//! On targets without vector instructions, the scanner uses ordinary byte operations.
//! Enable `serde` to save and load schedule configuration.
//! Each timezone feature also works without either recurrence engine.
//!
//! This example finds the next weekday run at 09:00 UTC:
//!
//! ```
//! # #[cfg(feature = "cron")] {
//! use chronoweave::{
//!     core::{CivilDateTime, Policies, Timestamp, Utc},
//!     cron::{Dialect, Schedule},
//! };
//!
//! let schedule = Schedule::parse("0 9 * * MON-FRI", Dialect::Vixie)?;
//! let after = Timestamp(CivilDateTime::new(2024, 1, 1, 0, 0, 0)?.unix_seconds());
//! let expected = Timestamp(CivilDateTime::new(2024, 1, 1, 9, 0, 0)?.unix_seconds());
//! assert_eq!(schedule.next_after(after, &Utc, Policies::default())?, Some(expected));
//! # }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! Use calendar arithmetic directly when you do not need a recurrence engine:
//!
//! ```
//! use chronoweave::core::{CivilDate, CivilDateTime, Timestamp};
//! let day = CivilDate::new(2024, 2, 28)?;
//! assert_eq!(day.checked_add_days(1), Some(CivilDate::new(2024, 2, 29)?));
//! let epoch = CivilDateTime::new(1970, 1, 1, 0, 0, 0)?;
//! assert_eq!(Timestamp(epoch.unix_seconds()), Timestamp(0));
//! # Ok::<(), chronoweave::core::DateError>(())
//! ```
#![forbid(unsafe_code)]
#![no_std]
#[cfg(feature = "alloc")]
extern crate alloc;
#[cfg(test)]
extern crate self as chronoweave;
#[cfg(test)]
extern crate std;

/// Gregorian calendar and timezone contracts.
pub mod core;
/// Extended cron parsing and iteration.
#[cfg(feature = "cron")]
pub mod cron;
/// RFC 5545 recurrence rules and recurrence sets.
#[cfg(feature = "rrule")]
pub mod rrule;

/// The optional chrono timezone adapter.
#[cfg(feature = "chrono")]
pub mod chrono;
/// The optional jiff timezone adapter.
#[cfg(feature = "jiff")]
pub mod jiff;
