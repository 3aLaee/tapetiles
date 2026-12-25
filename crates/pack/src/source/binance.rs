use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use tapetiles_core::Side;
use tapetiles_core::manifest::Input;

use super::columns::parse_id;
use super::rows::{Rows, for_each_csv};
use super::time::{TimeUnit, to_nanos};
use super::{RawTrade, TradeSource, Visitor, whole_number};
use crate::error::{Error, Result};

const COLUMNS: [&str; 7] = [
    "id",
    "price",
    "qty",
    "quoteqty",
    "time",
    "isbuyermaker",
    "isbestmatch",
];

/// Binance spot `trades` files as published, `.csv` or `.zip`, with or without a header row.
///
/// A `<file>.CHECKSUM` next to a file is verified.
#[derive(Debug, Clone)]
pub struct BinanceSpotSource {
    files: Vec<PathBuf>,
}

impl BinanceSpotSource {
    #[must_use]
    pub const fn new(files: Vec<PathBuf>) -> Self {
        Self { files }
    }
}

impl TradeSource for BinanceSpotSource {
    fn name(&self) -> &str {
        "Binance spot trades"
    }

    fn terms(&self) -> Option<&str> {
        Some(
            "Binance's data FAQ does not permit hosting its datasets for others to download. \
             Keep the converted dataset for your own local use.",
        )
    }

    fn files(&self) -> &[PathBuf] {
        &self.files
    }

    fn has_ids(&self) -> bool {
        true
    }

    fn check_inputs(&self, inputs: &[Input]) -> Result<()> {
        self.files
            .iter()
            .zip(inputs)
            .try_for_each(|(file, input)| check_published_hash(file, &input.sha256))
    }

    fn read(&self, visit: &mut Visitor<'_>) -> Result<()> {
        self.files
            .iter()
            .try_for_each(|file| for_each_csv(file, |rows| read_rows(rows, visit)))
    }
}

fn read_rows(rows: &mut Rows<'_>, visit: &mut Visitor<'_>) -> Result<()> {
    rows.first()?;
    if rows.cells().count() != COLUMNS.len() {
        let reason = format!(
            "has {} columns; a spot trades file has {}",
            rows.cells().count(),
            COLUMNS.len()
        );
        return Err(Error::input(rows.position().file, reason));
    }
    let mut more = if is_header(rows) {
        rows.advance()?
    } else {
        true
    };
    while more {
        let position = rows.position();
        let trade = parse(rows).map_err(|reason| position.error(reason))?;
        visit(position, trade)?;
        more = rows.advance()?;
    }
    Ok(())
}

/// Header spelling has varied (`quote_qty`, `quoteQty`), so only the letters are compared.
fn is_header(rows: &Rows<'_>) -> bool {
    rows.cells().zip(COLUMNS).all(|(cell, column)| {
        let letters: String = cell.chars().filter(char::is_ascii_alphabetic).collect();
        letters.eq_ignore_ascii_case(column)
    })
}

fn parse<'a>(rows: &'a Rows<'_>) -> Result<RawTrade<'a>, String> {
    // Not stored, but checking the last column catches a row that was cut short.
    parse_bool("is_best_match", rows.cell(6))?;
    Ok(RawTrade {
        nanos: parse_time(rows.cell(4))?,
        price: rows.cell(1),
        qty: rows.cell(2),
        // A maker buyer had a resting order, so the seller was the aggressor.
        side: if parse_bool("is_buyer_maker", rows.cell(5))? {
            Side::Sell
        } else {
            Side::Buy
        },
        id: Some(parse_id(rows.cell(0))?),
    })
}

/// Files switched from milliseconds to microseconds on 2025-01-01, and one input may
/// hold both, so each row is judged by its own size.
fn parse_time(text: &str) -> Result<i64, String> {
    match whole_number(text).and_then(TimeUnit::by_size) {
        Some(unit @ (TimeUnit::Millis | TimeUnit::Micros)) => to_nanos(text, unit),
        _ => Err(format!(
            "time {text:?} is neither milliseconds nor microseconds since 1970"
        )),
    }
}

fn parse_bool(column: &str, text: &str) -> Result<bool, String> {
    match text {
        "true" | "True" | "TRUE" => Ok(true),
        "false" | "False" | "FALSE" => Ok(false),
        _ => Err(format!("{column} {text:?} is neither true nor false")),
    }
}

/// Compares a file with the `<file>.CHECKSUM` next to it, if there is one.
fn check_published_hash(file: &Path, actual: &str) -> Result<()> {
    /// One hash and one file name; anything longer is not a checksum file.
    const MAX_BYTES: u64 = 4_096;
    let mut path = OsString::from(file);
    path.push(".CHECKSUM");
    let path = PathBuf::from(path);
    let checksum = match File::open(&path) {
        Ok(checksum) => checksum,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(Error::io(&path)(error)),
    };
    let mut text = String::new();
    checksum
        .take(MAX_BYTES)
        .read_to_string(&mut text)
        .map_err(Error::io(&path))?;
    let published = text.split_whitespace().next().unwrap_or_default();
    if published.len() != 64 || !published.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        let file = path.display().to_string();
        return Err(Error::input(file, "does not start with a SHA-256 checksum"));
    }
    if published.eq_ignore_ascii_case(actual) {
        Ok(())
    } else {
        let reason = format!(
            "does not match its published checksum, so download it again (expected {published}, got {actual})"
        );
        Err(Error::input(file.display().to_string(), reason))
    }
}
