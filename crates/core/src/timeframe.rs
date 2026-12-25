use std::fmt;
use std::str::FromStr;

use crate::layout::MAX_TIME;

const SECOND: i64 = 1_000_000;

/// A bar length in whole seconds, aligned to the Unix epoch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timeframe(i64);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid timeframe {0:?}; use a whole number followed by s, m, h or d, such as 15m")]
pub struct ParseTimeframeError(String);

impl Timeframe {
    pub const MINUTE: Self = Self::seconds(60);

    /// # Panics
    /// Panics if `seconds` is not positive. Use [`str::parse`] for untrusted input.
    #[must_use]
    pub const fn seconds(seconds: i64) -> Self {
        assert!(seconds > 0, "a timeframe must be positive");
        Self(seconds * SECOND)
    }

    /// Length in microseconds.
    #[must_use]
    pub const fn step(self) -> i64 {
        self.0
    }

    /// Start of the bar that contains `ts`, for `ts >= 0`.
    #[must_use]
    pub const fn floor(self, ts: i64) -> i64 {
        ts - ts.rem_euclid(self.0)
    }

    /// Whether bars of this length can be built exactly from bars of `finer`.
    #[must_use]
    pub const fn is_multiple_of(self, finer: Self) -> bool {
        self.0 % finer.0 == 0
    }
}

impl fmt::Display for Timeframe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let seconds = self.0 / SECOND;
        let (count, unit) = [(86_400, 'd'), (3_600, 'h'), (60, 'm')]
            .into_iter()
            .find(|(size, _)| seconds % size == 0)
            .map_or((seconds, 's'), |(size, unit)| (seconds / size, unit));
        write!(f, "{count}{unit}")
    }
}

impl FromStr for Timeframe {
    type Err = ParseTimeframeError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let invalid = || ParseTimeframeError(text.to_owned());
        let unit = text.chars().last().ok_or_else(invalid)?;
        let size = match unit {
            's' => 1,
            'm' => 60,
            'h' => 3_600,
            'd' => 86_400,
            _ => return Err(invalid()),
        };
        let digits = &text[..text.len() - unit.len_utf8()];
        if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(invalid());
        }
        let count: i64 = digits.parse().map_err(|_| invalid())?;
        count
            .checked_mul(size)
            .and_then(|seconds| seconds.checked_mul(SECOND))
            .filter(|step| (1..=MAX_TIME).contains(step))
            .map(Self)
            .ok_or_else(invalid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::LEVELS;

    #[test]
    fn names_round_trip() {
        let names: Vec<String> = LEVELS.iter().map(ToString::to_string).collect();
        assert_eq!(names, ["1s", "10s", "1m", "5m", "30m", "4h", "1d"]);
        for (name, level) in names.iter().zip(LEVELS) {
            assert_eq!(name.parse(), Ok(level));
        }
        assert_eq!("90m".parse::<Timeframe>().unwrap().to_string(), "90m");
        assert_eq!("120m".parse::<Timeframe>().unwrap().to_string(), "2h");
    }

    #[test]
    fn rejects_malformed_names() {
        for text in [
            "",
            "m",
            "0m",
            "-5m",
            "+5m",
            "1.5h",
            "5",
            "5w",
            "5 m",
            "5é",
            "99999999999999d",
        ] {
            assert!(text.parse::<Timeframe>().is_err(), "{text:?} was accepted");
        }
    }

    #[test]
    fn each_level_divides_the_next() {
        assert!(
            LEVELS
                .windows(2)
                .all(|pair| pair[1].is_multiple_of(pair[0]))
        );
    }

    #[test]
    fn floor_is_inclusive_at_the_start() {
        let minute = Timeframe::MINUTE;
        assert_eq!(minute.floor(59_999_999), 0);
        assert_eq!(minute.floor(60_000_000), 60_000_000);
    }
}
