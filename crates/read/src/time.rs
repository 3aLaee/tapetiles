//! UTC calendar dates for file names and messages.

const SECOND: i64 = 1_000_000;
const DAY: i64 = 86_400 * SECOND;

/// Proleptic Gregorian year, month and day of a time in microseconds since 1970.
pub(crate) fn date(ts: i64) -> (i64, i64, i64) {
    // Counting years from 1 March puts the leap day last, so month lengths follow one formula.
    // The calendar repeats every 400 years, or 146,097 days.
    let days = ts.div_euclid(DAY) + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = era * 400 + year_of_era + i64::from(month <= 2);
    (year, month, day)
}

/// Formats microseconds since 1970 as ISO 8601, such as `2024-01-10T06:00:00Z`.
/// The fraction appears only when it is not zero.
#[must_use]
pub fn format_utc(ts: i64) -> String {
    let (year, month, day) = date(ts);
    let within_day = ts.rem_euclid(DAY);
    let seconds = within_day / SECOND;
    let (hour, minute, second) = (seconds / 3_600, seconds / 60 % 60, seconds % 60);
    let fraction = match within_day % SECOND {
        0 => String::new(),
        micros => format!(".{micros:06}"),
    };
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}{fraction}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_known_times() {
        for (seconds, expected) in [
            (0, "1970-01-01T00:00:00Z"),
            (951_782_400, "2000-02-29T00:00:00Z"),
            (1_704_067_199, "2023-12-31T23:59:59Z"),
            (1_709_164_800, "2024-02-29T00:00:00Z"),
            (4_107_542_400, "2100-03-01T00:00:00Z"),
        ] {
            assert_eq!(format_utc(seconds * SECOND), expected);
        }
        assert_eq!(format_utc(1_000_042), "1970-01-01T00:00:01.000042Z");
    }

    #[test]
    fn every_day_follows_the_one_before() {
        let (mut year, mut month, mut day) = (1970, 1, 1);
        for index in 0..200_000 {
            assert_eq!(date(index * DAY), (year, month, day));
            let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
            let length = match month {
                2 if leap => 29,
                2 => 28,
                4 | 6 | 9 | 11 => 30,
                _ => 31,
            };
            day += 1;
            if day > length {
                (month, day) = (month + 1, 1);
            }
            if month > 12 {
                (year, month) = (year + 1, 1);
            }
        }
    }
}
