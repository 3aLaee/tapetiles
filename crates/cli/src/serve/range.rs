//! The `Range` request header, as defined in RFC 9110.

use std::ops::Range;

/// What a `Range` header asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wanted {
    /// Everything. Also the answer to headers that are malformed or ask for several ranges, which
    /// the standard lets a server ignore.
    Everything,
    Part(Range<u64>),
    /// A valid range that holds none of the bytes.
    Nothing,
}

/// Reads a `Range` header for a resource of `size` bytes.
pub fn parse(header: &str, size: u64) -> Wanted {
    parse_single(header, size).unwrap_or(Wanted::Everything)
}

fn parse_single(header: &str, size: u64) -> Option<Wanted> {
    let (unit, range) = header.split_once('=')?;
    if !unit.trim().eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (first, last) = range.trim().split_once('-')?;
    let range = if first.is_empty() {
        size.saturating_sub(number(last)?)..size
    } else {
        let first = number(first)?;
        let last = if last.is_empty() {
            u64::MAX
        } else {
            number(last)?
        };
        if last < first {
            return None;
        }
        first..last.saturating_add(1).min(size)
    };
    Some(if range.is_empty() {
        Wanted::Nothing
    } else {
        Wanted::Part(range)
    })
}

/// Numbers too large for 64 bits lie past the end of any file, so they may be cut off.
fn number(text: &str) -> Option<u64> {
    let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    digits.then(|| text.parse().unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_ranges() {
        for (header, range) in [
            ("bytes=0-0", 0..1),
            ("bytes=10-19", 10..20),
            ("bytes=10-", 10..100),
            ("bytes=99-", 99..100),
            ("bytes=90-1000", 90..100),
            ("bytes=0-99999999999999999999999", 0..100),
            ("bytes=-1", 99..100),
            ("bytes=-100", 0..100),
            ("bytes=-101", 0..100),
            ("Bytes= 1-2 ", 1..3),
        ] {
            assert_eq!(parse(header, 100), Wanted::Part(range), "{header}");
        }
    }

    #[test]
    fn ranges_outside_the_file() {
        for header in [
            "bytes=100-",
            "bytes=100-200",
            "bytes=99999999999999999999-",
            "bytes=-0",
        ] {
            assert_eq!(parse(header, 100), Wanted::Nothing, "{header}");
        }
    }

    #[test]
    fn anything_else_is_ignored() {
        for header in [
            "",
            "bytes",
            "bytes=",
            "bytes=-",
            "bytes=5-4",
            "bytes=a-b",
            "bytes=1-2,5-6",
            "bytes=+1-2",
            "bytes=1--2",
            "bytes=1 -2",
            "items=0-1",
            "0-1",
        ] {
            assert_eq!(parse(header, 100), Wanted::Everything, "{header}");
        }
    }
}
