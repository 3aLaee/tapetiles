//! Constants fixed by version 1 of the layout.

use crate::timeframe::Timeframe;

pub const FORMAT: &str = "tapetiles";
pub const VERSION: u32 = 1;
pub const MANIFEST_FILE: &str = "manifest.json";

pub const TRADE_ROWS_PER_GROUP: usize = 16_384;
pub const TRADE_GROUPS_PER_FILE: usize = 128;
pub const BAR_ROWS_PER_GROUP: usize = 4_096;
pub const BAR_GROUPS_PER_FILE: usize = 64;
pub const BIN_ROWS_PER_GROUP: usize = 8_192;
pub const BIN_GROUPS_PER_FILE: usize = 128;

/// Largest integer a manifest may hold. JavaScript numbers are exact up to here.
pub const MAX_INTEGER: i64 = (1 << 53) - 1;
/// Largest time the layout allows.
pub const MAX_TIME: i64 = MAX_INTEGER;
/// Exclusive limit of a `DECIMAL(18)` stored in 64 bits.
pub const INT64_DECIMAL_LIMIT: i64 = 1_000_000_000_000_000_000;
/// Exclusive limit of a `DECIMAL(38)` stored in 128 bits.
pub const NOTIONAL_LIMIT: i128 = 100_000_000_000_000_000_000_000_000_000_000_000_000;

/// Standard zoom levels, finest first. Each step divides the next.
pub const LEVELS: [Timeframe; 7] = [
    Timeframe::seconds(1),
    Timeframe::seconds(10),
    Timeframe::MINUTE,
    Timeframe::seconds(5 * 60),
    Timeframe::seconds(30 * 60),
    Timeframe::seconds(4 * 3_600),
    Timeframe::seconds(86_400),
];

/// A level finer than a minute is dropped when it holds more than one bar per this many trades.
pub const MIN_TRADES_PER_FINE_BAR: u64 = 8;
