use super::{CivilDate, CivilDateTime};
#[cfg(any(feature = "cron", feature = "rrule"))]
use core::fmt::Display;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

#[cfg(any(feature = "cron", feature = "rrule"))]
pub(crate) struct DisplayText<T>(pub(crate) T);

#[cfg(any(feature = "cron", feature = "rrule"))]
impl<T: Display> Serialize for DisplayText<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&self.0)
    }
}

impl Serialize for CivilDate {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        (self.year(), self.month(), self.day()).serialize(serializer)
    }
}
impl<'de> Deserialize<'de> for CivilDate {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let (year, month, day) = <(i32, u8, u8)>::deserialize(deserializer)?;
        Self::new(year, month, day).map_err(de::Error::custom)
    }
}
impl Serialize for CivilDateTime {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        (
            self.year(),
            self.month(),
            self.day(),
            self.hour(),
            self.minute(),
            self.second(),
        )
            .serialize(serializer)
    }
}
impl<'de> Deserialize<'de> for CivilDateTime {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let (year, month, day, hour, minute, second) =
            <(i32, u8, u8, u8, u8, u8)>::deserialize(deserializer)?;
        Self::new(year, month, day, hour, minute, second).map_err(de::Error::custom)
    }
}
