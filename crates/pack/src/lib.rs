//! Turns trade files into a TapeTiles dataset.
//!
//! [`pack`] streams a [`TradeSource`] into the files described by `spec/LAYOUT.md`.
//! Memory use does not depend on the size of the input. To add an exchange,
//! implement [`TradeSource`]; [`BinanceSpotSource`] is a short example.

mod calendar;
mod checker;
mod dataset;
mod error;
mod input;
mod options;
mod pack;
mod schema;
mod source;
mod staging;
mod table;

pub use error::{Error, Result};
pub use options::{PackOptions, SourceDetails, read_gaps};
pub use pack::{Pass, Progress, Report, pack};
pub use source::{
    BinanceSpotSource, ColumnMap, CsvSource, ParquetSource, Position, RawTrade, SideWords,
    TimeUnit, TradeSource, Visitor,
};
pub use staging::unfinished_runs;
