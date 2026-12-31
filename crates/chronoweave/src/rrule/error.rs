use crate::core::{ParseField, ParseLocation, ResolveError};
use ::core::{error, fmt};

/// A recurrence error category, independent of its parsing location.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum ErrorKind {
    /// Invalid syntax or value.
    InvalidRule,
    /// Unsupported property.
    Unsupported,
    /// Reserved native leap-second error.
    LeapSecond,
    /// Prohibited combination.
    InvalidCombination,
    /// Inconsistent domains or timezone labels.
    DomainMismatch,
    /// Storage or allocation failure.
    Capacity,
    /// Exhausted query work allowance.
    WorkLimit,
    /// Timezone backend failure.
    TimeZone(ResolveError),
}

/// A recurrence syntax, validation, capacity, query-limit, or timezone error.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum Error {
    /// Invalid syntax, field value, duplicate field, or numeric overflow.
    InvalidRule,
    /// An unknown field or unsupported content-line form.
    Unsupported,
    /// Reserved for native leap-second handling. RFC parsing maps second 60 to 59.
    LeapSecond,
    /// RFC 5545 prohibits this combination of fields.
    InvalidCombination,
    /// DTSTART and UNTIL/value domains or timezone identifiers disagree.
    DomainMismatch,
    /// A storage limit is exceeded or storage cannot be allocated.
    Capacity,
    /// The caller's query work allowance is exhausted.
    WorkLimit,
    /// A timezone backend failed or violated its contract.
    TimeZone(ResolveError),
    /// A parser failure with a field and byte position.
    At {
        /// Error category.
        kind: ErrorKind,
        /// Affected field.
        field: ParseField,
        /// Zero-based UTF-8 byte position.
        offset: usize,
    },
}

impl Error {
    /// Error category without parsing context.
    #[must_use]
    pub const fn kind(self) -> ErrorKind {
        match self {
            Self::InvalidRule => ErrorKind::InvalidRule,
            Self::Unsupported => ErrorKind::Unsupported,
            Self::LeapSecond => ErrorKind::LeapSecond,
            Self::InvalidCombination => ErrorKind::InvalidCombination,
            Self::DomainMismatch => ErrorKind::DomainMismatch,
            Self::Capacity => ErrorKind::Capacity,
            Self::WorkLimit => ErrorKind::WorkLimit,
            Self::TimeZone(error) => ErrorKind::TimeZone(error),
            Self::At { kind, .. } => kind,
        }
    }

    /// The same category and cause without a parsing location.
    #[must_use]
    pub const fn without_location(self) -> Self {
        match self.kind() {
            ErrorKind::InvalidRule => Self::InvalidRule,
            ErrorKind::Unsupported => Self::Unsupported,
            ErrorKind::LeapSecond => Self::LeapSecond,
            ErrorKind::InvalidCombination => Self::InvalidCombination,
            ErrorKind::DomainMismatch => Self::DomainMismatch,
            ErrorKind::Capacity => Self::Capacity,
            ErrorKind::WorkLimit => Self::WorkLimit,
            ErrorKind::TimeZone(error) => Self::TimeZone(error),
        }
    }

    /// Field and byte position, for text parser failures.
    #[must_use]
    pub const fn location(self) -> Option<ParseLocation> {
        match self {
            Self::At { field, offset, .. } => Some(ParseLocation { field, offset }),
            _ => None,
        }
    }

    pub(super) const fn at(self, field: ParseField, offset: usize) -> Self {
        Self::At {
            kind: self.kind(),
            field,
            offset,
        }
    }

    pub(super) const fn shifted(self, offset: usize) -> Self {
        match self {
            Self::At {
                kind,
                field,
                offset: local,
            } => Self::At {
                kind,
                field,
                offset: offset.saturating_add(local),
            },
            error => error,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(location) = self.location() {
            return write!(
                f,
                "{} in {} at byte {}",
                self.kind(),
                location.field,
                location.offset
            );
        }
        self.kind().fmt(f)
    }
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TimeZone(cause) => write!(f, "timezone resolution failed: {cause}"),
            Self::InvalidRule => f.write_str("invalid recurrence syntax or value"),
            Self::Unsupported => f.write_str("unsupported recurrence field or content line"),
            Self::LeapSecond => f.write_str("native leap-second instants are unsupported"),
            Self::InvalidCombination => f.write_str("prohibited recurrence field combination"),
            Self::DomainMismatch => f.write_str("inconsistent recurrence time domain or TZID"),
            Self::Capacity => f.write_str("recurrence set capacity exceeded"),
            Self::WorkLimit => f.write_str("recurrence query work limit exhausted"),
        }
    }
}

impl error::Error for Error {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            Self::TimeZone(error)
            | Self::At {
                kind: ErrorKind::TimeZone(error),
                ..
            } => Some(error),
            _ => None,
        }
    }
}

impl From<ResolveError> for Error {
    fn from(error: ResolveError) -> Self {
        Self::TimeZone(error)
    }
}

#[cfg(test)]
mod tests {
    use super::Error;
    use crate::core::{ParseField, ParseLocation};

    #[test]
    fn diagnostic_offsets_saturate_and_unlocated_errors_keep_their_category() {
        for error in [Error::LeapSecond, Error::WorkLimit] {
            assert_eq!(error.shifted(usize::MAX), error);
            let located = error.at(ParseField::ByDay, 7);
            assert_eq!(located.without_location(), error);
            assert_eq!(
                located.shifted(usize::MAX).location(),
                Some(ParseLocation {
                    field: ParseField::ByDay,
                    offset: usize::MAX
                })
            );
        }
    }
}
