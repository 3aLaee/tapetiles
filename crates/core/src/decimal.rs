//! Decimal text to scaled integers and back, without floating point.

use crate::layout::INT64_DECIMAL_LIMIT;

/// Most decimals a price or quantity can keep.
pub const MAX_DECIMALS: u8 = 18;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DecimalError {
    #[error("not a plain decimal number")]
    Malformed,
    #[error("needs {needed} decimals but the dataset keeps {kept}")]
    TooPrecise { needed: usize, kept: u8 },
    #[error("too large for the chosen number of decimals")]
    TooLarge,
}

/// Splits `text` into its integer digits and its fraction digits without trailing zeros.
fn split(text: &str) -> Result<(bool, &str, &str), DecimalError> {
    let (negative, unsigned) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let digits_only = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    if (whole.is_empty() && fraction.is_empty()) || !digits_only(whole) || !digits_only(fraction) {
        return Err(DecimalError::Malformed);
    }
    Ok((negative, whole, fraction.trim_end_matches('0')))
}

/// Number of decimals needed to store `text` exactly.
///
/// # Errors
/// Fails if `text` is not a plain decimal number.
pub fn decimals_needed(text: &str) -> Result<usize, DecimalError> {
    split(text).map(|(_, _, fraction)| fraction.len())
}

/// Parses `text` as an integer scaled by `decimals`.
///
/// # Errors
/// Fails rather than round when `text` has more decimals than are kept.
pub fn parse(text: &str, decimals: u8) -> Result<i64, DecimalError> {
    let (negative, whole, fraction) = split(text)?;
    let kept = usize::from(decimals);
    if fraction.len() > kept {
        return Err(DecimalError::TooPrecise {
            needed: fraction.len(),
            kept: decimals,
        });
    }
    let padding = std::iter::repeat_n(b'0', kept - fraction.len());
    let mut value: i64 = 0;
    for digit in whole.bytes().chain(fraction.bytes()).chain(padding) {
        value = value
            .checked_mul(10)
            .and_then(|shifted| shifted.checked_add(i64::from(digit - b'0')))
            .filter(|&next| next < INT64_DECIMAL_LIMIT)
            .ok_or(DecimalError::TooLarge)?;
    }
    Ok(if negative { -value } else { value })
}

/// Formats a scaled integer with exactly `decimals` digits after the point.
#[must_use]
pub fn format(value: i128, decimals: u32) -> String {
    let sign = if value < 0 { "-" } else { "" };
    let width = decimals as usize + 1;
    let digits = format!("{:0width$}", value.unsigned_abs());
    let (whole, fraction) = digits.split_at(digits.len() - decimals as usize);
    if fraction.is_empty() {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{fraction}")
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn parses_exactly() {
        assert_eq!(parse("42283.58000000", 2), Ok(4_228_358));
        assert_eq!(parse("0.1", 8), Ok(10_000_000));
        assert_eq!(parse(".5", 1), Ok(5));
        assert_eq!(parse("5.", 0), Ok(5));
        assert_eq!(parse("-1.25", 2), Ok(-125));
        assert_eq!(parse("007", 0), Ok(7));
    }

    #[test]
    fn never_rounds() {
        assert_eq!(
            parse("1.005", 2),
            Err(DecimalError::TooPrecise { needed: 3, kept: 2 })
        );
    }

    #[test]
    fn rejects_anything_but_plain_decimals() {
        for text in [
            "", ".", "-", "-.", "+1", "1e5", "1,000", " 1", "1 ", "1.2.3", "NaN", "0x10", "١",
        ] {
            assert_eq!(parse(text, 8), Err(DecimalError::Malformed), "{text:?}");
        }
    }

    #[test]
    fn stops_at_the_decimal_18_limit() {
        assert_eq!(parse("999999999999999999", 0), Ok(INT64_DECIMAL_LIMIT - 1));
        assert_eq!(parse("1000000000000000000", 0), Err(DecimalError::TooLarge));
        assert_eq!(parse("1", 18), Err(DecimalError::TooLarge));
        assert_eq!(
            parse("99999999999999999999999", 0),
            Err(DecimalError::TooLarge)
        );
    }

    #[test]
    fn counts_needed_decimals() {
        assert_eq!(decimals_needed("1.2300"), Ok(2));
        assert_eq!(decimals_needed("100"), Ok(0));
        assert_eq!(decimals_needed("1.000"), Ok(0));
    }

    proptest! {
        #[test]
        fn format_then_parse_is_identity(
            value in -(INT64_DECIMAL_LIMIT - 1)..INT64_DECIMAL_LIMIT,
            decimals in 0..=MAX_DECIMALS,
        ) {
            let text = format(i128::from(value), u32::from(decimals));
            prop_assert_eq!(parse(&text, decimals), Ok(value));
        }
    }
}
