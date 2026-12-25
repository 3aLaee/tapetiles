use std::fs;
use std::path::Path;

use tapetiles_core::decimal::{self, MAX_DECIMALS};
use tapetiles_core::layout::MAX_INTEGER;
use tapetiles_core::manifest::{Gap, validate_gaps};

use crate::error::{Error, Result};

/// What to build, apart from the trades themselves.
#[derive(Debug, Clone, Default)]
pub struct PackOptions {
    pub symbol: String,
    pub base: Option<String>,
    pub quote: Option<String>,
    /// Decimals kept for prices. `None` finds the fewest that are exact, which
    /// takes an extra pass over the input.
    pub price_decimals: Option<u8>,
    /// Decimals kept for quantities, found the same way.
    pub qty_decimals: Option<u8>,
    /// Price range of one volume-by-price bin, as decimal text in price units.
    /// Bins are only built when this is set.
    pub bin_size: Option<String>,
    /// Cuts times finer than a microsecond, the finest a dataset stores, which are
    /// refused otherwise. The manifest says so if any time was cut.
    pub shorten_times: bool,
    /// Periods known to be incomplete, in time order. They are recorded, never guessed.
    pub gaps: Vec<Gap>,
    pub source: SourceDetails,
}

/// Where the data comes from and how it may be used, as recorded in the manifest.
#[derive(Debug, Clone, Default)]
pub struct SourceDetails {
    /// Defaults to [`TradeSource::name`](crate::TradeSource::name).
    pub name: Option<String>,
    /// The trades were generated and never happened.
    pub synthetic: bool,
    pub url: Option<String>,
    pub licence: Option<String>,
    pub attribution: Option<String>,
    /// What was changed compared with the original data.
    pub changes: Option<String>,
}

impl PackOptions {
    /// Finds mistakes before any time is spent on the input.
    pub(crate) fn check(&self) -> Result<()> {
        ensure(!self.symbol.is_empty(), || "the symbol is empty".into())?;
        for (what, decimals) in [
            ("price", self.price_decimals),
            ("quantity", self.qty_decimals),
        ] {
            ensure(decimals.unwrap_or(0) <= MAX_DECIMALS, || {
                format!("at most {MAX_DECIMALS} {what} decimals can be kept")
            })?;
        }
        if let Some(text) = &self.bin_size {
            decimal::decimals_needed(text)
                .map_err(|error| Error::Option(format!("bin size {text:?}: {error}")))?;
        }
        validate_gaps(&self.gaps).map_err(|error| Error::Option(error.to_string()))
    }

    /// The bin size as a scaled price.
    pub(crate) fn scaled_bin_size(&self, price_decimals: u8) -> Result<Option<i64>> {
        let Some(text) = &self.bin_size else {
            return Ok(None);
        };
        let size = decimal::parse(text, price_decimals)
            .map_err(|error| Error::Option(format!("bin size {text:?}: {error}")))?;
        ensure(size > 0, || "the bin size must be greater than 0".into())?;
        ensure(size <= MAX_INTEGER, || {
            format!(
                "bin size {text:?} is too large with {price_decimals} price decimals; \
                 without the decimal point it must stay below 2^53"
            )
        })?;
        Ok(Some(size))
    }
}

fn ensure(ok: bool, message: impl FnOnce() -> String) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(Error::Option(message()))
    }
}

/// Reads a JSON list of gaps written as in the manifest:
/// `[{ "from": 1678500000000000, "to": 1678503600000000, "kind": "halt", "note": null }]`.
///
/// # Errors
/// Fails if the file cannot be read, is not such a list, or has gaps that are empty, out of
/// order or overlapping.
pub fn read_gaps(path: &Path) -> Result<Vec<Gap>> {
    let json = fs::read(path).map_err(Error::io(path))?;
    let refuse = |reason: String| Error::input(path.display().to_string(), reason);
    let gaps: Vec<Gap> =
        serde_json::from_slice(&json).map_err(|error| refuse(error.to_string()))?;
    validate_gaps(&gaps).map_err(|error| refuse(error.to_string()))?;
    Ok(gaps)
}
