//! Use named Jiff timezones for recurrence queries.
//!
//! Enable the optional `jiff` feature to use [`JiffResolver`](crate::jiff::JiffResolver).
//! Construct a resolver before you query a schedule, then reuse it.
//! Construction walks transitions through year 9999 and can inspect thousands of clock changes.
//! A short fixed sample cannot certify caller-supplied timezone data.
//! Conversion performs no I/O or allocation.
//! Supply an already loaded `jiff::tz::TimeZone` to use a custom database or fixed offset.
//!
//! This example resolves a clock reading that New York's spring clock change skips:
//!
//! ```
//! # #[cfg(feature = "jiff")] {
//! use chronoweave::core::{CivilDateTime, LocalResolution};
//! use chronoweave::jiff::JiffResolver;
//! let zone = JiffResolver::new("America/New_York")?;
//! let local = CivilDateTime::new(2024, 3, 10, 2, 30, 0)?;
//! let LocalResolution::Gap { after, .. } = zone.resolve(local)? else { panic!("expected gap") };
//! assert_eq!(zone.local_at(after)?.hour(), 3);
//! # }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! Unknown or unavailable names return Jiff lookup errors.
//! Conversion failures return `chronoweave::core::ResolveError`, not recurrence exhaustion.
//! Local readings must fit years 1 through 9999.
//! UTC instants must also fit Jiff's timestamp range.
//!
//! The resolver provides exact offset bounds across supported UTC intervals.
//! Setup cost depends on the zone's transition history.
//! Reuse a resolver instead of constructing one for each occurrence.
//! Reversed intervals, unsupported timestamps, and unsupported local readings return `ResolveError::OutOfRange`.

mod jiff_resolver;

pub use jiff_resolver::JiffResolver;
