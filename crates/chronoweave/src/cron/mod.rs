//! Find upcoming or previous run times from cron expressions.
//!
//! Choose a [`Dialect`](crate::cron::Dialect) before parsing an expression.
//! Dialects differ in field order, weekday numbering, and how day fields combine.
//! Use [`ScheduleBuilder`](crate::cron::ScheduleBuilder) when your application collects typed field values instead of text.
//!
//! [`Schedule::next_after`](crate::cron::Schedule::next_after) finds the next UTC instant after a query boundary.
//! [`Schedule::previous_before`](crate::cron::Schedule::previous_before) finds the last instant before that boundary.
//! [`Schedule::between`](crate::cron::Schedule::between) returns occurrences in a date range with an explicit result limit.
//! Use [`Schedule::next_matching`](crate::cron::Schedule::next_matching) to search local clock readings without timezone conversion.
//!
//! Supply timezone policies for skipped or repeated local clock readings.
//! Forward cursors return strictly increasing UTC instants.
//! Reverse cursors return strictly decreasing UTC instants.
//! Both remove duplicates and stop after the first timezone error.
//!
//! Five-field Vixie and AWS schedules have minute precision. Other forms include
//! seconds. Vixie, Quartz, and Cronos use Gregorian years 1 through 9999.
//! Quartz extends the common vendor year range of 1970 through 2099.
//! AWS years, including wildcard years, are limited to 1970 through 2199.
//! There are no leap seconds.
//!
//! Parsing, formatting, and queries do not allocate.
//! A custom timezone backend must also avoid allocation if your application needs that guarantee.
//!
//! This example finds the first weekday run at 09:00 UTC:
//!
//! ```
//! use chronoweave::cron::{Dialect, Schedule};
//! use chronoweave::core::{CivilDateTime, Policies, Timestamp, Utc};
//!
//! let schedule = Schedule::parse("0 9 * * MON-FRI", Dialect::Vixie)?;
//! let monday = CivilDateTime::new(2024, 1, 1, 9, 0, 0)?;
//! assert!(schedule.matches(monday));
//! assert_eq!(schedule.next_after(Timestamp(monday.unix_seconds() - 1),
//!     &Utc, Policies::default())?, Some(Timestamp(monday.unix_seconds())));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

#[cfg(feature = "serde")]
mod cron_specification;
mod days;
mod description;
mod english;
mod field;
mod language;
mod localized_description;
mod parse_error;
mod parser;
mod reverse_cursor;
mod schedule;
mod schedule_builder;
mod spanish;
mod years;

#[cfg(feature = "serde")]
pub use cron_specification::CronSpecification;
pub use description::Description;
pub use english::English;
pub use language::{Label, Language};
pub use localized_description::LocalizedDescription;
pub use parse_error::{ParseError, ParseErrorKind};
pub use parser::Dialect;
pub use reverse_cursor::ReverseCursor;
pub use schedule::{Cursor, Schedule};
pub use schedule_builder::{CronField, FieldValue, FieldView, ScheduleBuilder};
pub use spanish::Spanish;
