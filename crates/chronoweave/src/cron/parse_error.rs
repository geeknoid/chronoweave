use crate::core::{ParseField, ParseLocation};
use ::core::{error, fmt};

/// A cron parsing error category, independent of its input location.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum ParseErrorKind {
    /// Wrong number of fields.
    FieldCount,
    /// Invalid syntax.
    Syntax,
    /// Out-of-range value.
    OutOfRange,
    /// Incompatible day fields.
    DayRule,
    /// Unknown macro.
    Macro,
    /// Missing hash seed.
    MissingSeed,
    /// Unsupported extension.
    Unsupported,
    /// Input exceeds the parsing limit.
    InputTooLong,
}

/// An invalid cron expression or unsupported extension, optionally with its input location.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum ParseError {
    /// Wrong number of fields.
    FieldCount,
    /// Invalid syntax.
    Syntax,
    /// Out-of-range value.
    OutOfRange,
    /// Incompatible day fields.
    DayRule,
    /// Unknown macro.
    Macro,
    /// Missing hash seed.
    MissingSeed,
    /// Unsupported extension.
    Unsupported,
    /// Input exceeds 64 KiB.
    InputTooLong,
    /// A parsing failure with a field and byte position.
    At {
        /// Error category.
        kind: ParseErrorKind,
        /// Affected field.
        field: ParseField,
        /// Zero-based byte position.
        offset: usize,
    },
}

impl ParseError {
    /// Category without location information.
    #[must_use]
    pub const fn kind(self) -> ParseErrorKind {
        match self {
            Self::FieldCount => ParseErrorKind::FieldCount,
            Self::Syntax => ParseErrorKind::Syntax,
            Self::OutOfRange => ParseErrorKind::OutOfRange,
            Self::DayRule => ParseErrorKind::DayRule,
            Self::Macro => ParseErrorKind::Macro,
            Self::MissingSeed => ParseErrorKind::MissingSeed,
            Self::Unsupported => ParseErrorKind::Unsupported,
            Self::InputTooLong => ParseErrorKind::InputTooLong,
            Self::At { kind, .. } => kind,
        }
    }

    /// Original error category as an error without a location.
    #[must_use]
    pub const fn without_location(self) -> Self {
        match self.kind() {
            ParseErrorKind::FieldCount => Self::FieldCount,
            ParseErrorKind::Syntax => Self::Syntax,
            ParseErrorKind::OutOfRange => Self::OutOfRange,
            ParseErrorKind::DayRule => Self::DayRule,
            ParseErrorKind::Macro => Self::Macro,
            ParseErrorKind::MissingSeed => Self::MissingSeed,
            ParseErrorKind::Unsupported => Self::Unsupported,
            ParseErrorKind::InputTooLong => Self::InputTooLong,
        }
    }

    /// Field and byte position, when this error comes from text parsing.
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
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(location) = self.location() {
            return write!(
                f,
                "{} in {} at byte {}",
                self.without_location(),
                location.field,
                location.offset
            );
        }
        f.write_str(match self.kind() {
            ParseErrorKind::FieldCount => "invalid cron field count",
            ParseErrorKind::Syntax => "invalid cron syntax",
            ParseErrorKind::OutOfRange => "cron field value is out of range",
            ParseErrorKind::DayRule => "invalid cron day-field combination",
            ParseErrorKind::Macro => "unknown cron macro",
            ParseErrorKind::MissingSeed => "hashed cron fields require a seed",
            ParseErrorKind::Unsupported => "unsupported cron dialect extension",
            ParseErrorKind::InputTooLong => "cron expression exceeds 65536 bytes",
        })
    }
}

impl error::Error for ParseError {}
