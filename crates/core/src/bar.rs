use crate::ValueError;
use crate::layout::{INT64_DECIMAL_LIMIT, NOTIONAL_LIMIT};
use crate::timeframe::Timeframe;
use crate::trade::{Side, Trade};

/// Trades of one time step, summarised exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bar {
    /// Inclusive start, in microseconds.
    pub ts: i64,
    pub open: i64,
    pub high: i64,
    pub low: i64,
    pub close: i64,
    pub volume_buy: i64,
    pub volume_sell: i64,
    pub volume_unknown: i64,
    pub count: i64,
    /// Sum of price × quantity, scaled by the sum of both decimals.
    pub notional: i128,
}

/// Adds two non-negative totals, refusing to pass the `DECIMAL(18)` limit.
pub(crate) fn add_total(a: i64, b: i64, what: &'static str) -> Result<i64, ValueError> {
    a.checked_add(b)
        .filter(|&sum| sum < INT64_DECIMAL_LIMIT)
        .ok_or(ValueError::TotalTooLarge(what))
}

impl Bar {
    /// A bar at `ts` holding a single trade.
    #[must_use]
    pub fn from_trade(ts: i64, trade: &Trade) -> Self {
        let volume = |side| if trade.side == side { trade.qty } else { 0 };
        Self {
            ts,
            open: trade.price,
            high: trade.price,
            low: trade.price,
            close: trade.price,
            volume_buy: volume(Side::Buy),
            volume_sell: volume(Side::Sell),
            volume_unknown: volume(Side::Unknown),
            count: 1,
            notional: trade.notional(),
        }
    }

    /// Appends a later bar's trades to this one. `self.ts` is kept.
    ///
    /// # Errors
    /// Fails if a total passes the layout's limits.
    pub fn merge(&mut self, later: &Self) -> Result<(), ValueError> {
        let merged = Self {
            ts: self.ts,
            open: self.open,
            high: self.high.max(later.high),
            low: self.low.min(later.low),
            close: later.close,
            volume_buy: add_total(self.volume_buy, later.volume_buy, "buy volume")?,
            volume_sell: add_total(self.volume_sell, later.volume_sell, "sell volume")?,
            volume_unknown: add_total(self.volume_unknown, later.volume_unknown, "volume")?,
            count: add_total(self.count, later.count, "trade count")?,
            notional: self
                .notional
                .checked_add(later.notional)
                .filter(|&sum| sum < NOTIONAL_LIMIT)
                .ok_or(ValueError::TotalTooLarge("notional"))?,
        };
        *self = merged;
        Ok(())
    }
}

/// Builds bars of one timeframe from a time-ordered stream of trades or finer bars.
#[derive(Debug, Clone)]
pub struct BarBuilder {
    timeframe: Timeframe,
    current: Option<Bar>,
}

impl BarBuilder {
    #[must_use]
    pub const fn new(timeframe: Timeframe) -> Self {
        Self {
            timeframe,
            current: None,
        }
    }

    /// Adds a trade. Returns the previous bar once the trade starts a new one.
    ///
    /// # Errors
    /// Fails if the trade belongs to an earlier bar or a total overflows.
    pub fn push_trade(&mut self, trade: &Trade) -> Result<Option<Bar>, ValueError> {
        self.push_bar(&Bar::from_trade(trade.ts, trade))
    }

    /// Adds a finer bar whose timeframe divides this one.
    ///
    /// # Errors
    /// Fails if the bar belongs to an earlier bar or a total overflows.
    pub fn push_bar(&mut self, finer: &Bar) -> Result<Option<Bar>, ValueError> {
        let ts = self.timeframe.floor(finer.ts);
        match &mut self.current {
            Some(current) if current.ts == ts => current.merge(finer).map(|()| None),
            Some(current) if current.ts > ts => Err(ValueError::OutOfOrder {
                previous: current.ts,
                next: finer.ts,
            }),
            _ => Ok(self.current.replace(Bar { ts, ..*finer })),
        }
    }

    /// Returns the last bar, if any.
    #[must_use]
    pub fn finish(self) -> Option<Bar> {
        self.current
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::layout::LEVELS;

    fn trade(ts: i64, price: i64, qty: i64, side: Side) -> Trade {
        Trade {
            ts,
            price,
            qty,
            side,
            id: None,
        }
    }

    fn from_trades(timeframe: Timeframe, trades: &[Trade]) -> Vec<Bar> {
        let mut builder = BarBuilder::new(timeframe);
        let mut bars: Vec<Bar> = trades
            .iter()
            .filter_map(|trade| builder.push_trade(trade).unwrap())
            .collect();
        bars.extend(builder.finish());
        bars
    }

    fn from_bars(timeframe: Timeframe, finer: &[Bar]) -> Vec<Bar> {
        let mut builder = BarBuilder::new(timeframe);
        let mut bars: Vec<Bar> = finer
            .iter()
            .filter_map(|bar| builder.push_bar(bar).unwrap())
            .collect();
        bars.extend(builder.finish());
        bars
    }

    /// Straight from the definition, sharing no code with the builder.
    fn brute_force(timeframe: Timeframe, trades: &[Trade]) -> Vec<Bar> {
        let mut starts: Vec<i64> = trades
            .iter()
            .map(|t| t.ts / timeframe.step() * timeframe.step())
            .collect();
        starts.dedup();
        let volume = |group: &[&Trade], side| {
            group
                .iter()
                .filter(|t| t.side == side)
                .map(|t| t.qty)
                .sum::<i64>()
        };
        starts
            .into_iter()
            .map(|ts| {
                let group: Vec<&Trade> = trades
                    .iter()
                    .filter(|t| t.ts >= ts && t.ts < ts + timeframe.step())
                    .collect();
                Bar {
                    ts,
                    open: group[0].price,
                    high: group.iter().map(|t| t.price).max().unwrap(),
                    low: group.iter().map(|t| t.price).min().unwrap(),
                    close: group[group.len() - 1].price,
                    volume_buy: volume(&group, Side::Buy),
                    volume_sell: volume(&group, Side::Sell),
                    volume_unknown: volume(&group, Side::Unknown),
                    count: i64::try_from(group.len()).unwrap(),
                    notional: group
                        .iter()
                        .map(|t| i128::from(t.price) * i128::from(t.qty))
                        .sum(),
                }
            })
            .collect()
    }

    fn trades() -> impl Strategy<Value = Vec<Trade>> {
        let step = prop_oneof![Just(0_i64), 0..2_000_000_i64, 0..90_000_000_000_i64];
        let row = (step, 1..1_000_000_i64, 0..1_000_000_i64, 0..3_i32);
        prop::collection::vec(row, 1..120).prop_map(|rows| {
            let mut ts = 0;
            rows.into_iter()
                .map(|(step, price, qty, side)| {
                    ts += step;
                    trade(ts, price, qty, Side::from_code(side).unwrap())
                })
                .collect()
        })
    }

    #[test]
    fn open_and_close_follow_trade_order_within_one_timestamp() {
        let bars = from_trades(
            Timeframe::MINUTE,
            &[
                trade(5, 30, 1, Side::Buy),
                trade(5, 10, 2, Side::Sell),
                trade(5, 20, 4, Side::Unknown),
            ],
        );
        let expected = Bar {
            ts: 0,
            open: 30,
            high: 30,
            low: 10,
            close: 20,
            volume_buy: 1,
            volume_sell: 2,
            volume_unknown: 4,
            count: 3,
            notional: 130,
        };
        assert_eq!(bars, [expected]);
    }

    #[test]
    fn refuses_to_go_back_to_an_earlier_bar() {
        let mut builder = BarBuilder::new(Timeframe::MINUTE);
        builder
            .push_trade(&trade(60_000_000, 1, 1, Side::Buy))
            .unwrap();
        assert_eq!(
            builder.push_trade(&trade(59_999_999, 1, 1, Side::Buy)),
            Err(ValueError::OutOfOrder {
                previous: 60_000_000,
                next: 59_999_999
            })
        );
    }

    #[test]
    fn overflowing_volume_is_an_error_and_leaves_the_bar_unchanged() {
        let big = trade(0, 1, INT64_DECIMAL_LIMIT - 1, Side::Buy);
        let mut bar = Bar::from_trade(0, &big);
        let before = bar;
        assert_eq!(
            bar.merge(&before),
            Err(ValueError::TotalTooLarge("buy volume"))
        );
        assert_eq!(bar, before);
    }

    proptest! {
        #[test]
        fn matches_brute_force(trades in trades(), minutes in 1..3_000_i64) {
            let timeframe = Timeframe::seconds(minutes * 60);
            prop_assert_eq!(from_trades(timeframe, &trades), brute_force(timeframe, &trades));
        }

        #[test]
        fn building_through_every_level_equals_building_from_trades(trades in trades()) {
            let mut finer = from_trades(LEVELS[0], &trades);
            for level in &LEVELS[1..] {
                finer = from_bars(*level, &finer);
                prop_assert_eq!(&finer, &from_trades(*level, &trades));
            }
        }
    }
}
