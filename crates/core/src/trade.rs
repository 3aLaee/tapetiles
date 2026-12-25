use crate::ValueError;
use crate::layout::{INT64_DECIMAL_LIMIT, MAX_TIME};

/// Which side crossed the spread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Side {
    #[default]
    Unknown,
    Buy,
    Sell,
}

impl Side {
    #[must_use]
    pub const fn code(self) -> i32 {
        match self {
            Self::Unknown => 0,
            Self::Buy => 1,
            Self::Sell => 2,
        }
    }

    #[must_use]
    pub const fn from_code(code: i32) -> Option<Self> {
        match code {
            0 => Some(Self::Unknown),
            1 => Some(Self::Buy),
            2 => Some(Self::Sell),
            _ => None,
        }
    }
}

/// One execution. Price and quantity are integers scaled by the dataset's decimals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trade {
    /// Microseconds since the Unix epoch.
    pub ts: i64,
    pub price: i64,
    pub qty: i64,
    pub side: Side,
    pub id: Option<i64>,
}

impl Trade {
    /// Checks the layout's value limits.
    ///
    /// # Errors
    /// Returns the first limit the trade breaks.
    pub fn validate(&self) -> Result<(), ValueError> {
        if !(0..=MAX_TIME).contains(&self.ts) {
            return Err(ValueError::Time(self.ts));
        }
        if !(1..INT64_DECIMAL_LIMIT).contains(&self.price) {
            return Err(ValueError::Price(self.price));
        }
        if !(0..INT64_DECIMAL_LIMIT).contains(&self.qty) {
            return Err(ValueError::Quantity(self.qty));
        }
        if let Some(id @ ..0) = self.id {
            return Err(ValueError::Id(id));
        }
        Ok(())
    }

    /// Exact price × quantity, scaled by the sum of both decimals.
    #[must_use]
    pub fn notional(&self) -> i128 {
        i128::from(self.price) * i128::from(self.qty)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_at_the_limits_are_valid_and_values_past_them_are_not() {
        let trade = |ts, price, qty, id| {
            Trade {
                ts,
                price,
                qty,
                side: Side::Buy,
                id: Some(id),
            }
            .validate()
        };
        let limit = INT64_DECIMAL_LIMIT;
        assert_eq!(trade(0, 1, 0, 0), Ok(()));
        assert_eq!(trade(MAX_TIME, limit - 1, limit - 1, i64::MAX), Ok(()));
        for (result, expected) in [
            (trade(-1, 1, 0, 0), ValueError::Time(-1)),
            (trade(MAX_TIME + 1, 1, 0, 0), ValueError::Time(1 << 53)),
            (trade(0, 0, 0, 0), ValueError::Price(0)),
            (trade(0, limit, 0, 0), ValueError::Price(limit)),
            (trade(0, 1, -1, 0), ValueError::Quantity(-1)),
            (trade(0, 1, limit, 0), ValueError::Quantity(limit)),
            (trade(0, 1, 0, -1), ValueError::Id(-1)),
        ] {
            assert_eq!(result, Err(expected));
        }
    }
}
