use super::whole_number;

/// Unit of the times in an input, counted from the Unix epoch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TimeUnit {
    /// Judge each row by its size. Right for every time from March 1973 to the
    /// year 5138; earlier times are refused.
    #[default]
    Auto,
    Seconds,
    Millis,
    Micros,
    Nanos,
}

impl TimeUnit {
    /// Neighbouring units differ by 1,000, and so do these limits, so a time in
    /// the documented range fits exactly one unit.
    pub(super) const fn by_size(whole: i64) -> Option<Self> {
        match whole {
            ..100_000_000 => None,
            100_000_000..100_000_000_000 => Some(Self::Seconds),
            100_000_000_000..100_000_000_000_000 => Some(Self::Millis),
            100_000_000_000_000..100_000_000_000_000_000 => Some(Self::Micros),
            _ => Some(Self::Nanos),
        }
    }

    /// Decimal digits between this unit and a nanosecond.
    const fn digits(self) -> Option<u32> {
        match self {
            Self::Auto => None,
            Self::Seconds => Some(9),
            Self::Millis => Some(6),
            Self::Micros => Some(3),
            Self::Nanos => Some(0),
        }
    }
}

/// Converts a time such as `1704067200123` or `1704067200.123` to nanoseconds, exactly.
pub(super) fn to_nanos(text: &str, unit: TimeUnit) -> Result<i64, String> {
    let (whole_text, fraction) = text.split_once('.').unwrap_or((text, ""));
    let fraction = fraction.trim_end_matches('0');
    let not_a_time =
        || format!("time {text:?} is not a number of seconds, ms, us or ns since 1970-01-01 UTC");
    let whole = whole_number(whole_text).ok_or_else(not_a_time)?;
    let digits = unit
        .digits()
        .or_else(|| TimeUnit::by_size(whole)?.digits())
        .ok_or_else(|| format!("time {text:?} is too small to tell its unit; name the unit"))?;

    let padding = usize::try_from(digits)
        .ok()
        .and_then(|digits| digits.checked_sub(fraction.len()))
        .ok_or_else(|| format!("time {text:?} is finer than a nanosecond"))?;
    let fraction = match fraction {
        "" => 0,
        _ => whole_number(&format!("{fraction}{}", "0".repeat(padding))).ok_or_else(not_a_time)?,
    };
    whole
        .checked_mul(10_i64.pow(digits))
        .and_then(|nanos| nanos.checked_add(fraction))
        .ok_or_else(|| format!("time {text:?} is too large"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NANOS: i64 = 1_704_067_200_123_456_789;

    #[test]
    fn every_unit_is_recognised_by_size() {
        for (text, nanos) in [
            ("1704067200", 1_704_067_200_000_000_000),
            ("1704067200123", 1_704_067_200_123_000_000),
            ("1704067200123456", 1_704_067_200_123_456_000),
            ("1704067200123456789", NANOS),
        ] {
            assert_eq!(to_nanos(text, TimeUnit::Auto), Ok(nanos), "{text}");
        }
    }

    #[test]
    fn fractions_are_exact() {
        assert_eq!(
            to_nanos("1704067200.123456789", TimeUnit::Seconds),
            Ok(NANOS)
        );
        assert_eq!(to_nanos("1704067200.1234567890", TimeUnit::Auto), Ok(NANOS));
        assert_eq!(
            to_nanos("1704067200123.5", TimeUnit::Millis),
            Ok(1_704_067_200_123_500_000)
        );
        assert_eq!(to_nanos("5.0", TimeUnit::Nanos), Ok(5));
        assert!(
            to_nanos("5.1", TimeUnit::Nanos)
                .unwrap_err()
                .contains("finer")
        );
        assert!(
            to_nanos("0.0000000001", TimeUnit::Seconds)
                .unwrap_err()
                .contains("finer")
        );
    }

    #[test]
    fn a_named_unit_is_not_second_guessed() {
        assert_eq!(to_nanos("0", TimeUnit::Seconds), Ok(0));
        assert_eq!(
            to_nanos("1704067200", TimeUnit::Millis),
            Ok(1_704_067_200_000_000)
        );
    }

    #[test]
    fn refuses_what_it_cannot_read() {
        for text in [
            "",
            ".",
            ".5",
            "-1",
            "+1",
            "1e9",
            "2024-01-01 00:00:00",
            "1.2.3",
            "1.x",
            " 1",
        ] {
            let error = to_nanos(text, TimeUnit::Seconds).unwrap_err();
            assert!(error.contains("is not a number"), "{text:?}: {error}");
        }
        assert!(
            to_nanos("99999999", TimeUnit::Auto)
                .unwrap_err()
                .contains("too small")
        );
        for text in ["9999999999999999", "99999999999999999999"] {
            assert!(to_nanos(text, TimeUnit::Seconds).is_err(), "{text}");
        }
    }
}
