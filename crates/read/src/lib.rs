//! Reads and verifies TapeTiles datasets.
//!
//! ```no_run
//! use tapetiles_read::Dataset;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let dataset = Dataset::open("eth-usdc")?;
//! let day = 1_678_406_400_000_000..1_678_492_800_000_000;
//! for bar in dataset.bars("15m".parse()?, day.clone()) {
//!     println!("{:?}", bar?);
//! }
//! let trades = dataset.trades(day).collect::<Result<Vec<_>, _>>()?;
//! # Ok(())
//! # }
//! ```
//!
//! A dataset may come from anywhere, so every file is treated as hostile: its structure is checked
//! against `spec/LAYOUT.md` before a row is read, and buffers are never sized by unchecked numbers.

mod dataset;
mod error;
mod file;
mod pages;
mod rows;
mod schema;
mod shape;
mod thrift;
mod time;
mod verify;

pub use dataset::{Bars, Bins, Dataset, Trades};
pub use error::Error;
pub use thrift::check_schema_depth;
pub use time::format_utc;
pub use verify::{Problem, Report, verify};
