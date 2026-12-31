use super::{CivilDateTime, DateError, FixedOffset, Timestamp, Utc};
use ::core::error;
use ::core::fmt;
use ::core::ops::RangeInclusive;

/// Resolution of a local clock reading.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum LocalResolution {
    /// One UTC instant.
    Unique(Timestamp),
    /// A skipped local time.
    ///
    /// `before` is the last valid second before the gap.
    /// `after` is the first valid second after it.
    Gap {
        /// Last second before the transition.
        before: Timestamp,
        /// First second after the transition.
        after: Timestamp,
    },
    /// Two UTC instants, in strictly increasing order.
    Fold {
        /// First occurrence.
        earlier: Timestamp,
        /// Second occurrence.
        later: Timestamp,
    },
}

/// Policy for nonexistent local times.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum GapPolicy {
    /// Omit the nonexistent occurrence.
    #[default]
    Skip,
    /// Use the first valid instant after the gap (02:30 becomes 03:00).
    ClampForward,
    /// Preserve displacement into the gap (02:30 becomes 03:30).
    ShiftForward,
}

/// Policy for repeated local times.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum FoldPolicy {
    /// Use only the first occurrence.
    #[default]
    Earlier,
    /// Use only the second occurrence.
    Later,
    /// Use both instants. Recurrence cursors order them by UTC and remove duplicates.
    Both,
}

/// DST behavior for a query.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(deny_unknown_fields))]
pub struct Policies {
    /// Nonexistent-time behavior.
    pub gap: GapPolicy,
    /// Ambiguous-time behavior.
    pub fold: FoldPolicy,
}

/// A timezone conversion failure, distinct from recurrence exhaustion.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum ResolveError {
    /// The date or instant is not supported by the resolver.
    OutOfRange,
    /// A resolver violated its ordering or gap-boundary contract.
    InvalidResolution,
}

impl fmt::Display for ResolveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::OutOfRange => "timezone value is out of range",
            Self::InvalidResolution => "invalid timezone resolution",
        })
    }
}

impl error::Error for ResolveError {}

impl From<DateError> for ResolveError {
    fn from(_: DateError) -> Self {
        Self::OutOfRange
    }
}

/// Convert local clock readings and UTC instants with a custom timezone backend.
///
/// Implement this trait to use a backend other than the supplied timezone adapters.
/// Offset bounds must cover every offset the resolver uses, in seconds east of UTC.
/// Conservative bounds are correct, but wide bounds can make queries slower.
/// The resolver must return exact gap boundaries and strictly ordered fold instants.
/// Queries need no I/O if the backend loads its timezone data before use.
///
/// This adapter delegates to UTC. A transitioning backend must instead report exact gaps and folds.
///
/// ```
/// use chronoweave::core::{
///     CivilDateTime, LocalResolution, ResolveError, TimeZoneResolver, Timestamp, Utc,
/// };
/// struct MyBackend;
/// impl TimeZoneResolver for MyBackend {
///     fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
///         Utc.local_at(instant)
///     }
///     fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
///         Utc.resolve(local)
///     }
///     fn offset_bounds(&self) -> (i32, i32) { (0, 0) }
/// }
/// assert_eq!(MyBackend.local_at(Timestamp(0))?.year(), 1970);
/// # Ok::<(), ResolveError>(())
/// ```
pub trait TimeZoneResolver {
    /// Convert an instant to its local clock reading.
    ///
    /// # Errors
    /// Returns an error if the instant is outside the backend's range.
    fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError>;

    /// Resolve a local clock reading, retaining gap and fold information.
    ///
    /// # Errors
    /// Returns an error if the clock reading is outside the backend's range.
    fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError>;

    /// Inclusive minimum and maximum UTC offsets, in seconds east of UTC.
    fn offset_bounds(&self) -> (i32, i32);

    /// Whether every supported civil reading always resolves exactly as in [`Utc`].
    ///
    /// Returning `true` permits skipping calls to `resolve` for explicit dates.
    /// Zero offset bounds alone do not guarantee this: a backend can reject
    /// readings or change its answer between calls.
    fn guarantees_utc(&self) -> bool {
        false
    }

    /// Return offset bounds for an inclusive UTC range.
    ///
    /// The default delegates to [`Self::offset_bounds_between`] so existing
    /// resolvers keep their interval-specific bounds.
    ///
    /// # Errors
    /// Rejects reversed ranges and propagates backend errors.
    fn offset_bounds_in(
        &self,
        range: RangeInclusive<Timestamp>,
    ) -> Result<(i32, i32), ResolveError> {
        if range.is_empty() {
            return Err(ResolveError::OutOfRange);
        }
        let (start, end) = range.into_inner();
        self.offset_bounds_between(start, end)
    }

    /// Return offset bounds for the inclusive UTC interval `[start, end]`.
    ///
    /// The bounds must cover the whole interval, not only its endpoints.
    /// A backend can return tighter bounds than its global bounds.
    /// Callers must include any earlier instants needed for shifted gap occurrences.
    /// `start` must not exceed `end`.
    ///
    /// # Errors
    /// The default rejects reversed intervals.
    /// A backend can also reject unsupported instants.
    fn offset_bounds_between(
        &self,
        start: Timestamp,
        end: Timestamp,
    ) -> Result<(i32, i32), ResolveError> {
        if start > end {
            Err(ResolveError::OutOfRange)
        } else {
            Ok(self.offset_bounds())
        }
    }
}

macro_rules! resolver_methods {
    ($ty:ty) => {
        impl $ty {
            /// Convert a UTC instant to local time.
            ///
            /// # Errors
            /// Rejects instants outside the supported range.
            pub fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
                TimeZoneResolver::local_at(self, instant)
            }

            /// Resolve a local reading to one instant, a gap, or a fold.
            ///
            /// # Errors
            /// Returns the resolver's conversion error.
            pub fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
                TimeZoneResolver::resolve(self, local)
            }
        }
    };
}
#[cfg(any(feature = "jiff", feature = "chrono"))]
pub(crate) use resolver_methods;

resolver_methods!(Utc);
resolver_methods!(FixedOffset);

/// Apply policies to a clock reading, yielding zero, one, or two instants.
///
/// # Errors
/// Propagates backend errors. Rejects unordered folds and nonadjacent gap boundaries.
/// Only `ShiftForward` checks that the requested reading falls inside the reported gap.
/// `Skip` and `ClampForward` rely on the resolver for that check.
pub fn resolve<T: TimeZoneResolver + ?Sized>(
    zone: &T,
    local: CivilDateTime,
    policies: Policies,
) -> Result<[Option<Timestamp>; 2], ResolveError> {
    match zone.resolve(local)? {
        LocalResolution::Unique(t) => Ok([Some(t), None]),
        LocalResolution::Fold { earlier, later } => {
            if earlier >= later {
                return Err(ResolveError::InvalidResolution);
            }
            Ok(match policies.fold {
                FoldPolicy::Earlier => [Some(earlier), None],
                FoldPolicy::Later => [Some(later), None],
                FoldPolicy::Both => [Some(earlier), Some(later)],
            })
        }
        LocalResolution::Gap { before, after } => {
            if before.checked_add(1) != Some(after) {
                return Err(ResolveError::InvalidResolution);
            }
            match policies.gap {
                GapPolicy::Skip => Ok([None, None]),
                GapPolicy::ClampForward => Ok([Some(after), None]),
                GapPolicy::ShiftForward => {
                    let start = zone.local_at(before)?.unix_seconds() + 1;
                    let end = zone.local_at(after)?.unix_seconds();
                    let wall = local.unix_seconds();
                    if wall < start || wall >= end {
                        return Err(ResolveError::InvalidResolution);
                    }
                    let t = after
                        .checked_add(wall - start)
                        .ok_or(ResolveError::OutOfRange)?;
                    Ok([Some(t), None])
                }
            }
        }
    }
}
