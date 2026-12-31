use super::{CivilDateTime, LocalResolution, ResolveError, TimeZoneResolver, Timestamp};

/// UTC, with no transitions.
///
/// ```
/// use chronoweave::core::{FixedOffset, LocalResolution, Timestamp, Utc};
/// let instant = Timestamp(0);
/// let local = Utc.local_at(instant)?;
/// assert_eq!(Utc.resolve(local)?, LocalResolution::Unique(instant));
/// let east = FixedOffset::new(3600)?;
/// assert_eq!(east.local_at(instant)?.hour(), 1);
/// assert_eq!(east.resolve(local)?, LocalResolution::Unique(Timestamp(-3600)));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub struct Utc;

impl TimeZoneResolver for Utc {
    fn guarantees_utc(&self) -> bool {
        true
    }

    fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
        CivilDateTime::from_unix_seconds(instant.0).map_err(Into::into)
    }

    fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        Ok(LocalResolution::Unique(Timestamp(local.unix_seconds())))
    }

    fn offset_bounds(&self) -> (i32, i32) {
        (0, 0)
    }
}
