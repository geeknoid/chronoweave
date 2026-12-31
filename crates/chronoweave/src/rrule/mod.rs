//! Find recurring dates from RFC 5545 rules, added dates, and excluded dates.
//!
//! [`Rule::parse`](crate::rrule::Rule::parse) accepts an RRULE value without the `RRULE:` prefix.
//! Use [`RuleBuilder`](crate::rrule::RuleBuilder) to construct a rule from typed configuration instead of text.
//! Supply a [`Start`](crate::rrule::Start) to set DTSTART, the rule's initial date and time.
//! Use [`Rule::cursor`](crate::rrule::Rule::cursor) to request successive occurrences.
//! Use [`Rule::between`](crate::rrule::Rule::between) to request a limited number of occurrences in a date range.
//!
//! A recurrence set combines rules and RDATE additions, then removes EXDATE exclusions.
//! [`RecurrenceSet`](crate::rrule::RecurrenceSet) always includes DTSTART unless an EXDATE removes it.
//! A rule alone treats a nonmatching DTSTART as a lower bound, not an extra occurrence.
//! RFC 5545 leaves that nonmatching case undefined.
//! Each rule's COUNT applies before the set removes duplicates and exclusions.
//!
//! The supported calendar is Gregorian, with years 1 through 9999 and whole seconds.
//! RFC text interprets second 60 as second 59, as RFC 5545 permits when native leap seconds are unavailable.
//! BYSECOND=59,60 produces one candidate, not two.
//! Alternate calendars and complete VTIMEZONE or VCALENDAR documents are unsupported.
//! The optional `periods` feature retains RDATE period end times.
//! A TZID identifies the timezone supplied by the caller.
//! This module does not look up timezone names.
//! The [RFC requirement map](https://github.com/geeknoid/chronoweave/blob/main/crates/chronoweave/docs/recurrence-contract.md)
//! links each applicable grammar and recurrence requirement to executable evidence.
//! Multiple RRULE properties and nonmatching DTSTART use documented extensions.
//!
//! # Example
//!
//! ```
//! use chronoweave::core::{CivilDateTime, Utc};
//! use chronoweave::rrule::{Rule, Start, TimeDomain};
//!
//! let start = Start::new(
//!     CivilDateTime::new(2024, 1, 1, 9, 0, 0)?,
//!     TimeDomain::Utc,
//! );
//! let rule = Rule::parse(
//!     "FREQ=MONTHLY;COUNT=3;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1"
//! )?;
//! let mut cursor = rule.cursor(start, &Utc)?;
//! let first = cursor.next().transpose()?.expect("three occurrences");
//! assert_eq!(first.local, CivilDateTime::new(2024, 1, 31, 9, 0, 0)?);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Time domains
//!
//! [`TimeDomain::Utc`](crate::rrule::TimeDomain::Utc) ignores the supplied resolver.
//! [`TimeDomain::Zoned`](crate::rrule::TimeDomain::Zoned) uses the caller's timezone and requires a UTC UNTIL boundary.
//! Floating values require a local UNTIL boundary.
//! DATE values require a DATE UNTIL boundary and midnight DTSTART.
//! DATE rules reject subdaily frequencies and ignore legacy explicit clock filters.
//!
//! Invalid generated dates do not consume COUNT.
//! Generated local times in a gap, a skipped clock interval, do not consume COUNT.
//! Generated gaps are omitted before BYSETPOS selects positions.
//! A fold, a repeated clock interval, uses its earlier UTC instant.
//!
//! A matching DTSTART is an explicit occurrence that consumes COUNT once.
//! If that DTSTART falls in a gap, it uses the offset before the clock change.
//! Explicit RDATE and EXDATE values also use that offset.
//! RFC rule cursors do not accept alternative gap or fold policies.
//!
//! YEARLY rules select dates from one calendar year, including when BYWEEKNO is present.
//! Week numbers use the WKST-based week year, which can differ from the calendar year.
//! Thus BYWEEKNO=1 can select January and December dates in the same calendar year.
//! BYSETPOS selects from that complete calendar year.
//! These rules follow RFC 5545 section 3.3.10.
//!
//! # Query costs and limits
//!
//! Rules and fixed-capacity sets do not allocate during parsing or iteration.
//! The caller's resolver must also avoid allocation if the complete query needs that guarantee.
//! Choose [`RecurrenceSet`](crate::rrule::RecurrenceSet) capacities for the maximum number of rules and explicit dates.
//! Enable `alloc` when those limits are known only at runtime.
//! Runtime-sized sets can allocate during insertion and cursor construction, but not during normal iteration.
//!
//! Folded input uses a bounded construction buffer.
//! [`RecurrenceSet::parse_folded`](crate::rrule::RecurrenceSet::parse_folded) lets you choose its capacity.
//! Quoted timezone labels can contain colons and semicolons.
//! Labels can contain Unicode but cannot contain quotes or ASCII control characters.
//! Byte-input parsers unfold content before validating UTF-8.
//! [`RecurrenceSet::format_rfc`](`crate::rrule::RecurrenceSet::format_rfc`) exports CRLF endings and UTF-8-safe, 75-octet physical lines.
//! Every TZID must match the caller's timezone label exactly.
//!
//! Distant queries without COUNT can skip earlier occurrences.
//! COUNT rules examine earlier occurrences to retain valid counts and historical timezone errors.
//! Broad BYSETPOS filters and wide timezone offset bounds can make queries slower.
//! Impossible rules stop without an arbitrary search deadline.
//! Timezone failures return errors rather than silently ending the sequence.
//! [`WorkBudget`](crate::rrule::WorkBudget) sets a shared maximum on calendar and candidate work.
//! Exhaustion returns [`Error::WorkLimit`](crate::rrule::Error::WorkLimit) once and fuses the cursor.
//! Construction and backend internals remain outside that limit.
//! On targets without atomic operations for pointer-sized values, all RRULE cursors are non-Send because they can borrow a Cell-backed budget.
#[cfg(feature = "alloc")]
mod alloc_recurrence_set;
#[cfg(feature = "serde")]
mod alloc_recurrence_specification;
mod content_lines;
mod cursor;
#[cfg(feature = "alloc")]
mod date_tree;
#[cfg(feature = "alloc")]
mod date_tree_iter;
#[cfg(feature = "periods")]
mod duration;
mod error;
mod format;
#[cfg(feature = "periods")]
mod period;
#[cfg(feature = "periods")]
mod period_set;
#[cfg(all(feature = "periods", feature = "serde"))]
mod period_specification;
mod query;
mod recurrence_set;
#[cfg(feature = "serde")]
mod recurrence_specification;
mod rule;
mod rule_builder;
mod work_budget;

#[cfg(feature = "alloc")]
pub use alloc_recurrence_set::{
    AllocRecurrenceSet, AllocSetCursor, AllocSetDescription, SetLimits,
};
#[cfg(feature = "serde")]
pub use alloc_recurrence_specification::AllocRecurrenceSpecification;
pub use content_lines::ContentLines;
pub use cursor::{Cursor, Occurrence, Start, TimeDomain};
#[cfg(feature = "periods")]
pub use duration::Duration;
pub use error::{Error, ErrorKind};
#[cfg(feature = "periods")]
pub use period::Period;
#[cfg(feature = "periods")]
pub use period_set::{PeriodCursor, PeriodOccurrence, PeriodSet, PeriodSetDescription};
#[cfg(all(feature = "periods", feature = "serde"))]
pub use period_specification::PeriodSpecification;
pub use recurrence_set::{RecurrenceSet, SetCursor, SetDescription};
#[cfg(feature = "serde")]
pub use recurrence_specification::RecurrenceSpecification;
pub use rule::{Frequency, Rule, Until};
pub use rule_builder::{ByDay, RuleBuilder, RuleField, RuleView};
pub use work_budget::WorkBudget;
