//! Recomputes every bar and bin from the trades and compares them with the stored ones.

use tapetiles_core::decimal;
use tapetiles_core::layout::MAX_TIME;
use tapetiles_core::{Bar, BarBuilder, Bin, BinBuilder, Timeframe, ValueError};

use super::{Problem, Report};
use crate::dataset::Dataset;
use crate::rows::{Record, Rows};

const ALL: std::ops::Range<i64> = 0..MAX_TIME + 1;

/// Returns false if the trades could not be read to the end.
pub(super) fn compare(dataset: &Dataset, report: &mut Report) -> bool {
    let mut levels: Vec<Level<'_>> = dataset
        .timeframes
        .iter()
        .enumerate()
        .map(|(index, &timeframe)| Level {
            timeframe,
            builder: BarBuilder::new(timeframe),
            stored: Stored::new(dataset.level_rows(index, ALL), dataset),
        })
        .collect();
    let mut bins = dataset.bin_rows(ALL).map(|rows| Stored::new(rows, dataset));
    let mut bin_builder = dataset
        .manifest()
        .bins
        .as_ref()
        .map(|bins| BinBuilder::new(bins.bin_size));

    for trade in dataset.trade_rows(ALL) {
        let trade = match trade {
            Ok(trade) => trade,
            Err(error) => {
                report.add(error.into());
                return false;
            }
        };
        report.trades += 1;
        if let Err((folder, error)) =
            add_piece(&mut levels, Bar::from_trade(trade.ts, &trade), report)
        {
            report.add(overflow(folder, trade.ts, &error));
            return false;
        }
        if let (Some(builder), Some(stored)) = (&mut bin_builder, &mut bins) {
            match builder.push(&trade) {
                Ok(finished) => finished.iter().for_each(|bin| stored.expect(bin, report)),
                Err(error) => {
                    report.add(overflow("bins/1m".into(), trade.ts, &error));
                    return false;
                }
            }
        }
        if report.gave_up {
            return false;
        }
    }

    // Closing a level's last bar can complete bars of the coarser levels, so go finest first.
    for index in 0..levels.len() {
        let (finer, coarser) = levels.split_at_mut(index + 1);
        let level = &mut finer[index];
        let builder = std::mem::replace(&mut level.builder, BarBuilder::new(level.timeframe));
        if let Some(bar) = builder.finish() {
            level.stored.expect(&bar, report);
            if let Err((folder, error)) = add_piece(coarser, bar, report) {
                report.add(overflow(folder, bar.ts, &error));
                return false;
            }
        }
        level.stored.expect_end(report);
        report.bars += level.stored.seen;
    }
    if let (Some(builder), Some(mut stored)) = (bin_builder, bins) {
        for bin in builder.finish() {
            stored.expect(&bin, report);
        }
        stored.expect_end(report);
        report.bins = stored.seen;
    }
    !report.gave_up
}

struct Level<'a> {
    timeframe: Timeframe,
    builder: BarBuilder,
    stored: Stored<'a, Bar>,
}

/// Adds a trade or a finished finer bar to the first level, and each bar it completes to the next.
fn add_piece(
    levels: &mut [Level<'_>],
    mut piece: Bar,
    report: &mut Report,
) -> Result<(), (String, ValueError)> {
    for level in levels {
        let finished = level
            .builder
            .push_bar(&piece)
            .map_err(|error| (format!("bars/{}", level.timeframe), error))?;
        let Some(bar) = finished else {
            return Ok(());
        };
        level.stored.expect(&bar, report);
        piece = bar;
    }
    Ok(())
}

fn overflow(file: String, ts: i64, error: &ValueError) -> Problem {
    Problem {
        file,
        time: Some(ts),
        what: format!("cannot be recomputed: {error}"),
        values: None,
    }
}

/// A row that can be recomputed from trades.
trait Derived: Record + PartialEq {
    fn key(&self) -> (i64, i64);
    /// Names the row when its time alone does not.
    fn describe(&self, decimals: Decimals) -> String;
    /// Every field besides the key, with its number of decimals.
    fn fields(&self, decimals: Decimals) -> Vec<(&'static str, i128, u32)>;
}

#[derive(Debug, Clone, Copy)]
struct Decimals {
    price: u32,
    qty: u32,
}

impl Derived for Bar {
    fn key(&self) -> (i64, i64) {
        (self.ts, 0)
    }

    fn describe(&self, _: Decimals) -> String {
        "bar".into()
    }

    fn fields(&self, decimals: Decimals) -> Vec<(&'static str, i128, u32)> {
        let Decimals { price, qty } = decimals;
        vec![
            ("open", self.open.into(), price),
            ("high", self.high.into(), price),
            ("low", self.low.into(), price),
            ("close", self.close.into(), price),
            ("volume_buy", self.volume_buy.into(), qty),
            ("volume_sell", self.volume_sell.into(), qty),
            ("volume_unknown", self.volume_unknown.into(), qty),
            ("count", self.count.into(), 0),
            ("notional", self.notional, price + qty),
        ]
    }
}

impl Derived for Bin {
    fn key(&self) -> (i64, i64) {
        (self.ts, self.price)
    }

    fn describe(&self, decimals: Decimals) -> String {
        let price = decimal::format(self.price.into(), decimals.price);
        format!("bin at price {price}")
    }

    fn fields(&self, decimals: Decimals) -> Vec<(&'static str, i128, u32)> {
        let qty = decimals.qty;
        vec![
            ("volume_buy", self.volume_buy.into(), qty),
            ("volume_sell", self.volume_sell.into(), qty),
            ("volume_unknown", self.volume_unknown.into(), qty),
            ("count", self.count.into(), 0),
        ]
    }
}

/// The stored rows of one level or of the bins, walked in step with the recomputed ones.
struct Stored<'a, R: Record> {
    rows: Rows<'a, R>,
    next: Option<R>,
    /// Set after an unreadable row. Rows after it would all look missing.
    broken: bool,
    started: bool,
    seen: u64,
    decimals: Decimals,
}

impl<'a, R: Derived> Stored<'a, R> {
    fn new(rows: Rows<'a, R>, dataset: &Dataset) -> Self {
        let manifest = dataset.manifest();
        Self {
            rows,
            next: None,
            broken: false,
            started: false,
            seen: 0,
            decimals: Decimals {
                price: manifest.price_decimals.into(),
                qty: manifest.qty_decimals.into(),
            },
        }
    }

    fn advance(&mut self, report: &mut Report) {
        self.started = true;
        self.next = match self.rows.next() {
            Some(Ok(row)) => {
                self.seen += 1;
                Some(row)
            }
            Some(Err(error)) => {
                self.broken = true;
                report.add(error.into());
                None
            }
            None => None,
        };
    }

    /// Checks that the next stored row equals a recomputed one.
    fn expect(&mut self, expected: &R, report: &mut Report) {
        if !self.started {
            self.advance(report);
        }
        while let Some(stored) = self.next.filter(|row| row.key() < expected.key()) {
            self.unexpected(&stored, report);
            self.advance(report);
        }
        if self.broken {
            return;
        }
        match self.next {
            Some(stored) if stored.key() == expected.key() => {
                if stored != *expected {
                    self.differences(expected, &stored, report);
                }
                self.advance(report);
            }
            _ => self.report(expected, "is missing", None, report),
        }
    }

    /// Checks that no stored row is left.
    fn expect_end(&mut self, report: &mut Report) {
        if !self.started {
            self.advance(report);
        }
        while let Some(stored) = self.next {
            if report.gave_up {
                return;
            }
            self.unexpected(&stored, report);
            self.advance(report);
        }
    }

    fn unexpected(&self, stored: &R, report: &mut Report) {
        self.report(stored, "is stored but has no trades", None, report);
    }

    fn differences(&self, expected: &R, stored: &R, report: &mut Report) {
        let expected_fields = expected.fields(self.decimals);
        for (wanted, found) in expected_fields.iter().zip(stored.fields(self.decimals)) {
            let (name, value, decimals) = *wanted;
            if value != found.1 {
                let values = (
                    decimal::format(value, decimals),
                    decimal::format(found.1, decimals),
                );
                self.report(expected, name, Some(values), report);
            }
        }
    }

    fn report(&self, row: &R, what: &str, values: Option<(String, String)>, report: &mut Report) {
        report.add(Problem {
            file: self.rows.path().unwrap_or_default().into(),
            time: Some(row.ts()),
            what: format!("{} {what}", row.describe(self.decimals)),
            values,
        });
    }
}
