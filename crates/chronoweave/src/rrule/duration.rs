use super::Error;
use ::core::fmt;
use ::core::str::{self, FromStr};
#[cfg(feature = "serde")]
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A positive RFC duration that adds calendar days before elapsed seconds.
///
/// Across a one-hour daylight-saving change, zoned `P1D` can span 23 or 25 elapsed hours.
/// `PT24H` always adds 86400 elapsed seconds.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Duration {
    days: u32,
    seconds: u32,
}

impl FromStr for Duration {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

#[cfg(feature = "serde")]
impl Serialize for Duration {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

#[cfg(feature = "serde")]
impl<'de> Deserialize<'de> for Duration {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        super::recurrence_specification::parse_text(deserializer)
    }
}
impl Duration {
    /// Construct a positive duration.
    ///
    /// # Errors
    /// Rejects a zero duration.
    pub const fn new(days: u32, seconds: u32) -> Result<Self, Error> {
        if days == 0 && seconds == 0 {
            Err(Error::InvalidRule)
        } else {
            Ok(Self { days, seconds })
        }
    }
    /// Calendar days to add before the elapsed seconds.
    #[must_use]
    pub const fn days(self) -> u32 {
        self.days
    }
    /// Elapsed seconds after adding nominal days.
    #[must_use]
    pub const fn seconds(self) -> u32 {
        self.seconds
    }
    /// Parse positive week, day, and ordered hour/minute/second durations.
    ///
    /// # Errors
    /// Rejects negative, empty, duplicated, unordered and overflowing components.
    pub fn parse(input: impl AsRef<str>) -> Result<Self, Error> {
        Self::parse_str(input.as_ref())
    }

    fn parse_str(input: &str) -> Result<Self, Error> {
        let input = input.strip_prefix('+').unwrap_or(input).as_bytes();
        let [b'P' | b'p', text @ ..] = input else {
            return Err(Error::InvalidRule);
        };
        let mut text = text;
        let mut days = 0;
        let mut seconds = 0_u32;
        let mut time = false;
        let mut previous = 0;
        while !text.is_empty() {
            if let [b'T' | b't', rest @ ..] = text {
                if time {
                    return Err(Error::InvalidRule);
                }
                time = true;
                text = rest;
                if text.is_empty() {
                    return Err(Error::InvalidRule);
                }
                // #[gamma::skip(loop.delete_continue, tag = "equivalent", reason = "Parsing the nonempty suffix immediately is identical to the next iteration; another T is rejected either way.")]
                continue;
            }
            let [first @ b'0'..=b'9', rest @ ..] = text else {
                return Err(Error::InvalidRule);
            };
            let mut number = u32::from(first - b'0');
            text = rest;
            while let [digit @ b'0'..=b'9', rest @ ..] = text {
                number = number
                    .checked_mul(10)
                    .and_then(|n| n.checked_add(u32::from(digit - b'0')))
                    .ok_or(Error::InvalidRule)?;
                text = rest;
            }
            let (unit, rest) = text.split_first().ok_or(Error::InvalidRule)?;
            let suffix = unit.to_ascii_uppercase();
            text = rest;
            let (rank, factor) = match (time, suffix) {
                (false, b'W') if
                    // #[gamma::skip(logical.and_remove_left, tag = "equivalent", reason = "A preceding day component also fails the following rank-order check, and weeks must already be terminal.")]
                    previous == 0 && text.is_empty() => {
                    days = number.checked_mul(7).ok_or(Error::InvalidRule)?;
                    (
                        // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "Weeks are terminal and require previous rank zero, so ranks one and two accept the same input.")]
                        1,
                        // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "The factor is unused before the time separator.")]
                        0)
                }
                (false, b'D') => {
                    days = number;
                    (
                        // #[gamma::skip(literal.int_decrement, tag = "equivalent", reason = "Days remain before all clock units and duplicate days still fail their equal-rank check.")]
                        2,
                        // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "The factor is unused before the time separator.")]
                        0)
                }
                (true, b'H') => (3, 3600),
                (true, b'M') => (4, 60),
                (true, b'S') => (
                    // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "Seconds are the final clock rank; increasing it still rejects duplicates and every subsequent unit.")]
                    5, 1),
                _ => return Err(Error::InvalidRule),
            };
            if rank <= previous {
                return Err(Error::InvalidRule);
            }
            previous = rank;
            if
            // #[gamma::skip(cond.always_true, tag = "equivalent", reason = "Every pre-time component has a zero factor and adds zero to seconds.")]
            time {
                seconds = seconds
                    .checked_add(number.checked_mul(factor).ok_or(Error::InvalidRule)?)
                    .ok_or(Error::InvalidRule)?;
            }
        }
        Self::new(days, seconds)
    }
}
impl fmt::Display for Duration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Two u32 fields and the four markers P, D, T and S.
        // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "Only the overwritten suffix is formatted.")]
        let mut text = [0; 24];
        let mut pos = text.len();
        for (mut value, unit) in [(self.seconds, b'S'), (self.days, b'D')] {
            if value == 0 {
                continue;
            }
            pos -= 1;
            text[pos] = unit;
            while value != 0 {
                pos -= 1;
                text[pos] = b'0' + u8::try_from(value % 10).expect("decimal digit");
                value /= 10;
            }
            if unit == b'S' {
                pos -= 1;
                text[pos] = b'T';
            }
        }
        pos -= 1;
        text[pos] = b'P';
        f.write_str(str::from_utf8(&text[pos..]).expect("ASCII duration"))
    }
}
