//! Where trades come from.

mod binance;
mod columns;
mod csv;
mod parquet;
mod rows;
mod time;

use std::path::PathBuf;

use tapetiles_core::Side;
use tapetiles_core::manifest::Input;

pub use binance::BinanceSpotSource;
pub use columns::{ColumnMap, SideWords};
pub use csv::CsvSource;
pub use parquet::ParquetSource;
pub use time::TimeUnit;

use crate::error::{Error, Result};

/// A place trades can be read from.
///
/// Implement this to add an exchange or a file format. A source only translates:
/// it must hand over every row as it is, in the order of the input, and fail on
/// anything it does not understand. Limits, time order and ids are checked by
/// [`pack`](crate::pack).
pub trait TradeSource {
    /// Recorded in the manifest unless the user names the source.
    fn name(&self) -> &str;

    /// What the provider allows people to do with its data, if known.
    fn terms(&self) -> Option<&str> {
        None
    }

    /// The input files, in reading order.
    fn files(&self) -> &[PathBuf];

    /// Whether every trade carries the provider's own trade id.
    fn has_ids(&self) -> bool;

    /// Compares the files with checksums the provider published, if any.
    /// `inputs` matches [`files`](Self::files) one to one.
    ///
    /// # Errors
    /// Fails if a file is not what the provider published.
    fn check_inputs(&self, inputs: &[Input]) -> Result<()> {
        let _ = inputs;
        Ok(())
    }

    /// Passes every trade to `visit` and stops at its first error. It may be called
    /// more than once and must give the same trades each time. Memory use must not
    /// grow with the input.
    ///
    /// # Errors
    /// Returns errors of `visit` unchanged, and [`Position::error`] for rows it cannot read.
    fn read(&self, visit: &mut Visitor<'_>) -> Result<()>;
}

/// Receives each trade together with the place it was read from.
pub type Visitor<'a> = dyn FnMut(Position<'_>, RawTrade<'_>) -> Result<()> + 'a;

/// One row of one input file.
#[derive(Debug, Clone, Copy)]
pub struct Position<'a> {
    pub file: &'a str,
    /// Counted from 1. In text files the header counts and blank lines do not.
    pub row: u64,
}

impl Position<'_> {
    #[must_use]
    pub fn error(&self, reason: impl ToString) -> Error {
        Error::Row {
            file: self.file.to_owned(),
            row: self.row,
            reason: reason.to_string(),
        }
    }
}

/// A trade as the source states it.
///
/// Price and quantity stay decimal text, so nothing is rounded before the
/// dataset's decimals are known.
#[derive(Debug, Clone, Copy)]
pub struct RawTrade<'a> {
    /// Nanoseconds since the Unix epoch.
    pub nanos: i64,
    pub price: &'a str,
    pub qty: &'a str,
    /// The aggressor.
    pub side: Side,
    pub id: Option<i64>,
}

/// Parses text made only of ASCII digits.
fn whole_number(text: &str) -> Option<i64> {
    let digits_only = text.bytes().all(|byte| byte.is_ascii_digit());
    digits_only.then(|| text.parse().ok()).flatten()
}
