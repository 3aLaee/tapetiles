//! UTC dates for partition names.

use tapetiles_core::Timeframe;

const DAY: Timeframe = Timeframe::seconds(86_400);

/// How a table's rows are split into files by time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Partition {
    Month,
    Year,
    All,
}

impl Partition {
    /// Partition of a day counted from the Unix epoch, as it appears in file names.
    pub fn name(self, day: i64) -> String {
        let (year, month) = year_and_month(day);
        match self {
            Self::Month => format!("{year:04}-{month:02}"),
            Self::Year => format!("{year:04}"),
            Self::All => "all".to_owned(),
        }
    }
}

/// Days from the Unix epoch to `ts`, in microseconds.
pub(crate) const fn day_of(ts: i64) -> i64 {
    ts.div_euclid(DAY.step())
}

/// Converts days since 1970-01-01 to a proleptic Gregorian year and month.
///
/// Works on years that start on 1 March, so the leap day comes last and every
/// month length follows one formula.
/// See <https://howardhinnant.github.io/date_algorithms.html#civil_from_days>.
const fn year_and_month(day: i64) -> (i64, i64) {
    const DAYS_PER_ERA: i64 = 146_097;
    const DAYS_FROM_YEAR_ZERO: i64 = 719_468;
    let shifted = day + DAYS_FROM_YEAR_ZERO;
    let era = shifted.div_euclid(DAYS_PER_ERA);
    let day_of_era = shifted.rem_euclid(DAYS_PER_ERA);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    if month_from_march < 10 {
        (era * 400 + year_of_era, month_from_march + 3)
    } else {
        (era * 400 + year_of_era + 1, month_from_march - 9)
    }
}

#[cfg(test)]
mod tests {
    use tapetiles_core::layout::MAX_TIME;

    use super::*;

    #[test]
    fn every_day_of_the_layouts_range_lands_in_the_right_month() {
        let leap = |year: i64| year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let mut day = 0;
        for year in 1970..=2255 {
            let february = if leap(year) { 29 } else { 28 };
            let lengths = [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
            for (month, length) in (1..).zip(lengths) {
                for _ in 0..length {
                    assert_eq!(year_and_month(day), (year, month), "day {day}");
                    day += 1;
                }
            }
        }
        assert!(day > day_of(MAX_TIME));
    }

    #[test]
    fn names_follow_the_layout() {
        let day = day_of(1_678_406_400_000_000);
        assert_eq!(Partition::Month.name(day), "2023-03");
        assert_eq!(Partition::Year.name(day), "2023");
        assert_eq!(Partition::All.name(day), "all");
        assert_eq!(
            day_of(1_704_067_199_999_999) + 1,
            day_of(1_704_067_200_000_000)
        );
    }
}
