use ::core::{error::Error, fmt};

/// A civil value outside the supported Gregorian range.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct DateError;

impl fmt::Display for DateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid civil date or time (supported years: 1..=9999)")
    }
}

impl Error for DateError {}
