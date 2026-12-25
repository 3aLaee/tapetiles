//! Exact values, bar building and the manifest for TapeTiles datasets.
//!
//! This crate does no I/O. `spec/LAYOUT.md` is the reference for every rule here.

pub mod bar;
pub mod bin;
pub mod decimal;
pub mod layout;
pub mod manifest;
pub mod timeframe;
pub mod trade;

pub use bar::{Bar, BarBuilder};
pub use bin::{Bin, BinBuilder};
pub use timeframe::Timeframe;
pub use trade::{Side, Trade};

/// A value that cannot be stored exactly under the layout's limits.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ValueError {
    #[error("time {0} is outside 0..=2^53-1 microseconds")]
    Time(i64),
    #[error("price {0} (scaled) must be greater than 0 and below 10^18")]
    Price(i64),
    #[error("quantity {0} (scaled) must be 0 or greater and below 10^18")]
    Quantity(i64),
    #[error("trade id {0} must be 0 or greater")]
    Id(i64),
    #[error("{0} total does not fit; use fewer decimals")]
    TotalTooLarge(&'static str),
    #[error("time went backwards from {previous} to {next} microseconds")]
    OutOfOrder { previous: i64, next: i64 },
}
