use std::io;

use parquet::errors::ParquetError;
use tapetiles_core::manifest::ManifestError;
use tapetiles_core::{Timeframe, ValueError};

use crate::time::format_utc;

/// Why a dataset could not be read. File names are relative to the dataset folder.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cannot read {file}")]
    Io { file: String, source: io::Error },
    #[error("{file} is not a readable manifest")]
    Json {
        file: String,
        source: serde_json::Error,
    },
    #[error("{file} is not a valid manifest")]
    Manifest { file: String, source: ManifestError },
    #[error("{file}: {what} cannot be decoded")]
    Parquet {
        file: String,
        what: String,
        source: ParquetError,
    },
    /// The file is Parquet, or claims to be, but not in the shape the layout requires.
    #[error("{file}: {reason}")]
    Layout { file: String, reason: String },
    /// `row` counts from 0 within the file.
    #[error("{file}, row {row}: {reason}")]
    Row {
        file: String,
        row: u64,
        reason: String,
    },
    #[error("cannot build the {timeframe} bar at {}", format_utc(*.ts))]
    Bar {
        timeframe: Timeframe,
        ts: i64,
        source: ValueError,
    },
    #[error("the dataset has no price bins")]
    NoBins,
}
