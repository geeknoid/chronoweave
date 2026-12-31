//! Use named `chrono-tz` timezones for recurrence queries.
//!
//! Enable the optional `chrono` feature to use [`ChronoResolver`](crate::chrono::ChronoResolver).
//! Construct a resolver before you query a schedule, then reuse it.
//! Names use `chrono-tz`'s compiled database.
//! Conversion performs no I/O or allocation.
//!
//! This example resolves a clock reading from the day that Apia skipped in 2011:
//!
//! ```
//! # #[cfg(feature = "chrono")] {
//! use chronoweave::core::{CivilDateTime, LocalResolution};
//! use chronoweave::chrono::ChronoResolver;
//! let zone = ChronoResolver::new("Pacific/Apia")?;
//! let local = CivilDateTime::new(2011, 12, 30, 12, 0, 0)?;
//! let LocalResolution::Gap { after, .. } = zone.resolve(local)? else { panic!("expected gap") };
//! assert_eq!(zone.local_at(after)?.day(), 31);
//! # }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! Unknown names return `chrono_tz::ParseError`.
//! Conversion failures return `chronoweave::core::ResolveError`, not recurrence exhaustion.
//! Local readings must fit years 1 through 9999.
//! Instants must fit Chrono and resolve to a supported local reading.
//!
//! Global offset bounds cover all historical and future offsets.
//! The pinned 0.10.4 database has no offset changes less than 601,200 seconds apart.
//! For shorter intervals, endpoint offsets certify the entire interval.
//! A database-version guard falls back to conservative bounds if the certificate does not apply.
//! That fallback samples every second only for intervals of at most 128 seconds.
//! Longer intervals use conservative global bounds.
//! Reversed intervals or unsupported endpoints return `ResolveError::OutOfRange`.

mod chrono_resolver;

pub use chrono_resolver::ChronoResolver;
