use std::collections::BTreeMap;

use crate::ValueError;
use crate::bar::add_total;
use crate::timeframe::Timeframe;
use crate::trade::{Side, Trade};

/// Volume traded inside one price range during one minute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bin {
    /// Inclusive start of the minute, in microseconds.
    pub ts: i64,
    /// Lower edge of the price range.
    pub price: i64,
    pub volume_buy: i64,
    pub volume_sell: i64,
    pub volume_unknown: i64,
    pub count: i64,
}

impl Bin {
    fn add(&mut self, trade: &Trade) -> Result<(), ValueError> {
        let (total, what) = match trade.side {
            Side::Buy => (&mut self.volume_buy, "buy volume"),
            Side::Sell => (&mut self.volume_sell, "sell volume"),
            Side::Unknown => (&mut self.volume_unknown, "volume"),
        };
        *total = add_total(*total, trade.qty, what)?;
        self.count = add_total(self.count, 1, "trade count")?;
        Ok(())
    }
}

/// Builds per-minute price bins from time-ordered trades.
#[derive(Debug, Clone)]
pub struct BinBuilder {
    bin_size: i64,
    ts: i64,
    bins: BTreeMap<i64, Bin>,
}

impl BinBuilder {
    /// # Panics
    /// Panics if `bin_size` is not positive.
    #[must_use]
    pub const fn new(bin_size: i64) -> Self {
        assert!(bin_size > 0, "the bin size must be positive");
        Self {
            bin_size,
            ts: 0,
            bins: BTreeMap::new(),
        }
    }

    /// Adds a trade. Returns the previous minute's bins, lowest price first,
    /// once the trade starts a new minute. Otherwise returns nothing.
    ///
    /// # Errors
    /// Fails if the trade belongs to an earlier minute or a total overflows.
    pub fn push(&mut self, trade: &Trade) -> Result<Vec<Bin>, ValueError> {
        let ts = Timeframe::MINUTE.floor(trade.ts);
        if ts < self.ts {
            return Err(ValueError::OutOfOrder {
                previous: self.ts,
                next: trade.ts,
            });
        }
        let finished = if ts > self.ts {
            self.take()
        } else {
            Vec::new()
        };
        self.ts = ts;
        let price = trade.price - trade.price.rem_euclid(self.bin_size);
        self.bins
            .entry(price)
            .or_insert(Bin {
                ts,
                price,
                volume_buy: 0,
                volume_sell: 0,
                volume_unknown: 0,
                count: 0,
            })
            .add(trade)?;
        Ok(finished)
    }

    /// Returns the bins of the last minute.
    #[must_use]
    pub fn finish(mut self) -> Vec<Bin> {
        self.take()
    }

    fn take(&mut self) -> Vec<Bin> {
        std::mem::take(&mut self.bins).into_values().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trade(ts: i64, price: i64, qty: i64, side: Side) -> Trade {
        Trade {
            ts,
            price,
            qty,
            side,
            id: None,
        }
    }

    #[test]
    fn groups_by_minute_and_price() {
        let mut builder = BinBuilder::new(10);
        assert_eq!(builder.push(&trade(0, 109, 1, Side::Buy)), Ok(vec![]));
        assert_eq!(builder.push(&trade(1, 95, 2, Side::Sell)), Ok(vec![]));
        assert_eq!(builder.push(&trade(2, 100, 4, Side::Unknown)), Ok(vec![]));
        let first = builder.push(&trade(60_000_000, 100, 8, Side::Buy)).unwrap();
        assert_eq!(
            first,
            [
                Bin {
                    ts: 0,
                    price: 90,
                    volume_buy: 0,
                    volume_sell: 2,
                    volume_unknown: 0,
                    count: 1
                },
                Bin {
                    ts: 0,
                    price: 100,
                    volume_buy: 1,
                    volume_sell: 0,
                    volume_unknown: 4,
                    count: 2
                },
            ]
        );
        let last = builder.finish();
        assert_eq!(last.len(), 1);
        assert_eq!((last[0].ts, last[0].volume_buy), (60_000_000, 8));
    }

    #[test]
    fn refuses_to_go_back_to_an_earlier_minute() {
        let mut builder = BinBuilder::new(1);
        builder.push(&trade(60_000_000, 1, 1, Side::Buy)).unwrap();
        assert!(builder.push(&trade(59_999_999, 1, 1, Side::Buy)).is_err());
    }
}
