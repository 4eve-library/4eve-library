//! Injectable clock with explicit uncertainty.
//!
//! Time-limited permissions must never be silently restored when the device
//! clock moves backward or is unknown. Interchange timestamps are UTC with
//! second precision: `YYYY-MM-DDTHH:MM:SSZ`.

use crate::error::{Code, Error, Result};
use serde::{Deserialize, Serialize};
use time::format_description::FormatItem;
use time::macros::format_description;
use time::{OffsetDateTime, PrimitiveDateTime};

const FORMAT: &[FormatItem<'static>] = format_description!("[year]-[month]-[day]T[hour]:[minute]:[second]Z");

/// Seconds since the Unix epoch, UTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(pub i64);

impl Timestamp {
    pub fn parse(text: &str) -> Result<Self> {
        let parsed = PrimitiveDateTime::parse(text, FORMAT)
            .map_err(|_| Error::new(Code::SchemaInvalid, format!("timestamp must be YYYY-MM-DDTHH:MM:SSZ: {text:.40}")))?;
        Ok(Self(parsed.assume_utc().unix_timestamp()))
    }

    pub fn format(self) -> String {
        OffsetDateTime::from_unix_timestamp(self.0).ok().and_then(|t| t.format(FORMAT).ok()).unwrap_or_else(|| "invalid-time".to_owned())
    }

    pub fn plus_days(self, days: i64) -> Self {
        Self(self.0 + days * 86_400)
    }
}

impl Serialize for Timestamp {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&self.format())
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        Timestamp::parse(&text).map_err(serde::de::Error::custom)
    }
}

/// How much the current reading can be relied upon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClockStatus {
    /// The reading is consistent with all previously observed times.
    Consistent,
    /// The reading is earlier than a previously observed time.
    MovedBackward,
    /// No usable time is available.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClockReading {
    pub now: Option<Timestamp>,
    pub status: ClockStatus,
    /// The latest time ever observed; expiry checks must use the later of `now` and this value.
    pub high_water: Option<Timestamp>,
}

impl ClockReading {
    /// The time to use for expiry checks: never earlier than the high-water mark.
    pub fn effective_for_expiry(&self) -> Option<Timestamp> {
        match (self.now, self.high_water) {
            (Some(n), Some(h)) => Some(n.max(h)),
            (Some(n), None) => Some(n),
            (None, h) => h,
        }
    }

    /// The time to use for start-of-validity checks: requires a consistent clock.
    pub fn effective_for_start(&self) -> Option<Timestamp> {
        match self.status {
            ClockStatus::Consistent => self.now,
            _ => None,
        }
    }
}

pub trait Clock: Send + Sync {
    fn now(&self) -> Option<Timestamp>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Option<Timestamp> {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
        i64::try_from(secs).ok().map(Timestamp)
    }
}

/// A controllable clock for tests, demos and reproducible fixtures.
#[derive(Debug, Clone, Copy)]
pub struct FixedClock(pub Option<Timestamp>);

impl Clock for FixedClock {
    fn now(&self) -> Option<Timestamp> {
        self.0
    }
}

/// Tracks the latest observed time so a clock moving backward is detected.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct MonotonicGuard {
    pub high_water: Option<Timestamp>,
}

/// Tolerance for small clock adjustments (seconds).
pub const BACKWARD_TOLERANCE_SECS: i64 = 300;

impl MonotonicGuard {
    pub fn observe(&mut self, clock: &dyn Clock) -> ClockReading {
        let now = clock.now();
        let status = match (now, self.high_water) {
            (None, _) => ClockStatus::Unknown,
            (Some(n), Some(h)) if n.0 + BACKWARD_TOLERANCE_SECS < h.0 => ClockStatus::MovedBackward,
            _ => ClockStatus::Consistent,
        };
        if let Some(n) = now {
            if self.high_water.is_none_or(|h| n > h) {
                self.high_water = Some(n);
            }
        }
        ClockReading { now, status, high_water: self.high_water }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_round_trip() {
        let t = Timestamp::parse("2026-12-24T00:00:00Z").expect("parse");
        assert_eq!(t.format(), "2026-12-24T00:00:00Z");
        assert!(Timestamp::parse("2026-12-24T00:00:00+02:00").is_err());
        assert!(Timestamp::parse("2026-12-24").is_err());
    }

    #[test]
    fn backward_clock_is_detected_and_expiry_uses_high_water() {
        let mut guard = MonotonicGuard::default();
        let later = Timestamp::parse("2027-02-01T00:00:00Z").expect("t");
        let earlier = Timestamp::parse("2026-06-01T00:00:00Z").expect("t");
        let r1 = guard.observe(&FixedClock(Some(later)));
        assert_eq!(r1.status, ClockStatus::Consistent);
        let r2 = guard.observe(&FixedClock(Some(earlier)));
        assert_eq!(r2.status, ClockStatus::MovedBackward);
        assert_eq!(r2.effective_for_expiry(), Some(later));
        assert_eq!(r2.effective_for_start(), None);
        let r3 = guard.observe(&FixedClock(None));
        assert_eq!(r3.status, ClockStatus::Unknown);
        assert_eq!(r3.effective_for_expiry(), Some(later));
    }
}
