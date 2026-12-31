use super::{CivilDateTime, LocalResolution, ResolveError, TimeZoneResolver, Timestamp, Utc};

/// A fixed offset, in seconds east of UTC.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct FixedOffset(i32);

impl FixedOffset {
    /// Create an offset of less than 24 hours in either direction.
    ///
    /// # Errors
    /// Returns an error for offsets outside -86399 through 86399.
    pub const fn new(seconds: i32) -> Result<Self, ResolveError> {
        if seconds <= -86_400 || seconds >= 86_400 {
            Err(ResolveError::OutOfRange)
        } else {
            Ok(Self(seconds))
        }
    }
}

impl TimeZoneResolver for FixedOffset {
    fn guarantees_utc(&self) -> bool {
        self.0 == 0
    }

    fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
        let local = instant
            .checked_add(i64::from(self.0))
            .ok_or(ResolveError::OutOfRange)?;
        Utc.local_at(local)
    }

    fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        Ok(LocalResolution::Unique(Timestamp(
            local.unix_seconds() - i64::from(self.0),
        )))
    }

    fn offset_bounds(&self) -> (i32, i32) {
        (self.0, self.0)
    }
}
