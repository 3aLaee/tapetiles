use std::fs;
use std::path::{Path, PathBuf};

use tapetiles_core::layout::{
    BAR_GROUPS_PER_FILE, BAR_ROWS_PER_GROUP, BIN_GROUPS_PER_FILE, BIN_ROWS_PER_GROUP, LEVELS,
    MIN_TRADES_PER_FINE_BAR, TRADE_GROUPS_PER_FILE, TRADE_ROWS_PER_GROUP,
};
use tapetiles_core::manifest::{Bins, DataFile, Level, Trades};
use tapetiles_core::{Bar, BarBuilder, Bin, BinBuilder, Timeframe, Trade, ValueError};
use tapetiles_read::format_utc;

use crate::calendar::Partition;
use crate::error::{Error, Result};
use crate::schema::{Decimals, Row};
use crate::table::{FileLimits, Table};

/// File sizes of every table. Only tests use anything but the layout's own.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    pub trades: FileLimits,
    pub bars: FileLimits,
    pub bins: FileLimits,
}

impl Limits {
    pub const LAYOUT: Self = Self {
        trades: FileLimits {
            rows_per_group: TRADE_ROWS_PER_GROUP,
            groups_per_file: TRADE_GROUPS_PER_FILE,
        },
        bars: FileLimits {
            rows_per_group: BAR_ROWS_PER_GROUP,
            groups_per_file: BAR_GROUPS_PER_FILE,
        },
        bins: FileLimits {
            rows_per_group: BIN_ROWS_PER_GROUP,
            groups_per_file: BIN_GROUPS_PER_FILE,
        },
    };
}

/// Writes trades and everything computed from them in one pass.
pub(crate) struct DatasetWriter {
    root: PathBuf,
    trades: Table<Trade>,
    has_ids: bool,
    levels: Vec<BarLevel>,
    bins: Option<BinTable>,
}

struct BarLevel {
    timeframe: Timeframe,
    builder: BarBuilder,
    table: Table<Bar>,
}

struct BinTable {
    size: i64,
    builder: BinBuilder,
    table: Table<Bin>,
}

/// The data part of a manifest.
pub(crate) struct Written {
    pub trades: Trades,
    pub levels: Vec<Level>,
    pub bins: Option<Bins>,
    /// Fine levels that were left out.
    pub dropped: Vec<Timeframe>,
}

impl DatasetWriter {
    pub fn create(
        root: &Path,
        decimals: Decimals,
        has_ids: bool,
        bin_size: Option<i64>,
        limits: &Limits,
    ) -> Result<Self> {
        let columns = Trade::COLUMNS;
        let columns = if has_ids {
            columns
        } else {
            &columns[..columns.len() - 1]
        };
        let trades = Table::create(
            root,
            "trades".into(),
            columns,
            decimals,
            Partition::Month,
            limits.trades,
        )?;
        let levels = LEVELS
            .into_iter()
            .map(|timeframe| {
                let folder = format!("bars/{timeframe}");
                let partition = bar_partition(timeframe);
                Ok(BarLevel {
                    timeframe,
                    builder: BarBuilder::new(timeframe),
                    table: Table::create(
                        root,
                        folder,
                        Bar::COLUMNS,
                        decimals,
                        partition,
                        limits.bars,
                    )?,
                })
            })
            .collect::<Result<_>>()?;
        let bins = bin_size
            .map(|size| {
                let folder = format!("bins/{}", Timeframe::MINUTE);
                Ok::<_, Error>(BinTable {
                    size,
                    builder: BinBuilder::new(size),
                    table: Table::create(
                        root,
                        folder,
                        Bin::COLUMNS,
                        decimals,
                        Partition::Month,
                        limits.bins,
                    )?,
                })
            })
            .transpose()?;
        Ok(Self {
            root: root.to_owned(),
            trades,
            has_ids,
            levels,
            bins,
        })
    }

    /// Adds the next trade, which must not be earlier than the one before it.
    pub fn push(&mut self, trade: Trade) -> Result<()> {
        self.trades.push(trade)?;
        if let Some(finest) = self.levels.first_mut()
            && let Some(bar) = finest
                .builder
                .push_trade(&trade)
                .map_err(|error| too_large(&error, finest.timeframe, "bar", trade.ts))?
        {
            store_bar(&mut self.levels, bar)?;
        }
        if let Some(bins) = &mut self.bins {
            let finished = bins
                .builder
                .push(&trade)
                .map_err(|error| too_large(&error, Timeframe::MINUTE, "bin", trade.ts))?;
            for bin in finished {
                bins.table.push(bin)?;
            }
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<Written> {
        // Ending a level can complete a bar of the next one, so go from fine to coarse.
        for index in 0..self.levels.len() {
            if let Some(bar) = self.levels[index].builder.clone().finish() {
                store_bar(&mut self.levels[index..], bar)?;
            }
        }
        let trades = self.trades.finish()?;
        let trade_count = count_rows(&trades);

        let mut levels = Vec::with_capacity(self.levels.len());
        let mut dropped = Vec::new();
        for level in self.levels {
            let files = level.table.finish()?;
            let rows = count_rows(&files);
            let saves_little = rows.saturating_mul(MIN_TRADES_PER_FINE_BAR) > trade_count;
            if level.timeframe < Timeframe::MINUTE && saves_little {
                let folder = self.root.join("bars").join(level.timeframe.to_string());
                fs::remove_dir_all(&folder).map_err(Error::io(&folder))?;
                dropped.push(level.timeframe);
            } else {
                levels.push(Level {
                    name: level.timeframe.to_string(),
                    step: level.timeframe.step(),
                    rows,
                    files,
                });
            }
        }

        let bins = match self.bins {
            Some(mut bins) => {
                for bin in bins.builder.finish() {
                    bins.table.push(bin)?;
                }
                let files = bins.table.finish()?;
                Some(Bins {
                    step: Timeframe::MINUTE.step(),
                    bin_size: bins.size,
                    rows: count_rows(&files),
                    files,
                })
            }
            None => None,
        };
        Ok(Written {
            trades: Trades {
                rows: trade_count,
                has_ids: self.has_ids,
                files: trades,
            },
            levels,
            bins,
            dropped,
        })
    }
}

/// Stores a finished bar of the first level and feeds it to the next, coarser one,
/// which may finish a bar of its own.
fn store_bar(levels: &mut [BarLevel], bar: Bar) -> Result<()> {
    let Some((level, coarser)) = levels.split_first_mut() else {
        return Ok(());
    };
    level.table.push(bar)?;
    match coarser.first_mut() {
        Some(next) => match next.builder.push_bar(&bar) {
            Ok(Some(finished)) => store_bar(coarser, finished),
            Ok(None) => Ok(()),
            Err(error) => Err(too_large(&error, next.timeframe, "bar", bar.ts)),
        },
        None => Ok(()),
    }
}

/// Names the bar or bin around `ts` that has a total past the layout's limits.
fn too_large(error: &ValueError, timeframe: Timeframe, what: &str, ts: i64) -> Error {
    let reason = match error {
        ValueError::TotalTooLarge(total) => {
            format!("the {total} has too many digits, counting its decimals")
        }
        other => other.to_string(),
    };
    let start = format_utc(timeframe.floor(ts));
    Error::Total(format!("{timeframe} {what} starting at {start}: {reason}"))
}

fn bar_partition(timeframe: Timeframe) -> Partition {
    const HALF_HOUR: Timeframe = Timeframe::seconds(30 * 60);
    if timeframe <= Timeframe::MINUTE {
        Partition::Month
    } else if timeframe <= HALF_HOUR {
        Partition::Year
    } else {
        Partition::All
    }
}

fn count_rows(files: &[DataFile]) -> u64 {
    files.iter().map(|file| file.rows).sum()
}
