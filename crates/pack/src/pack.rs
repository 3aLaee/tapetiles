use std::fs::File;
use std::io::Write;
use std::path::Path;

use tapetiles_core::Timeframe;
use tapetiles_core::decimal::{self, MAX_DECIMALS};
use tapetiles_core::layout::{FORMAT, MANIFEST_FILE, VERSION};
use tapetiles_core::manifest::{Manifest, Source};

use crate::checker::Checker;
use crate::dataset::{DatasetWriter, Limits};
use crate::error::{Error, Result};
use crate::input::Inputs;
use crate::options::PackOptions;
use crate::schema::Decimals;
use crate::source::TradeSource;
use crate::staging::Staging;

const GENERATOR: &str = concat!("tapetiles ", env!("CARGO_PKG_VERSION"));
const TRADES_PER_UPDATE: u64 = 1 << 18;
const TIMES_WERE_CUT: &str = "Times were cut to whole microseconds.";

/// How far a run has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub pass: Pass,
    /// Trades read so far in this pass.
    pub trades: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pass {
    /// Finding out how many decimals the input needs.
    Decimals,
    /// Writing the dataset.
    Write,
}

/// A finished dataset, with everything the user should know about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub manifest: Manifest,
    /// Levels finer than a minute that were left out because they would save little.
    pub dropped_levels: Vec<Timeframe>,
    /// Places where the trade id grew by more than one.
    pub id_jumps: u64,
    /// Ids missing in those places.
    pub ids_skipped: u64,
    /// Trades whose aggressor the source does not state.
    pub unknown_sides: u64,
    /// Trades whose time was cut to a whole microsecond, the layout's resolution.
    pub shortened_times: u64,
}

/// Packs every trade of `source` into a new dataset at `target`.
///
/// `target` must not exist or be an empty folder. It only appears once the dataset
/// is complete. `progress` is called every few hundred thousand trades.
///
/// # Errors
/// Fails on the first thing in the input that cannot be stored exactly as it is. Only times
/// finer than a microsecond can be cut, if [`PackOptions::shorten_times`] allows it.
/// Nothing is ever sorted, dropped or repaired.
pub fn pack(
    source: &dyn TradeSource,
    options: &PackOptions,
    target: &Path,
    progress: &mut dyn FnMut(Progress),
) -> Result<Report> {
    pack_with_limits(source, options, target, &Limits::LAYOUT, progress)
}

fn pack_with_limits(
    source: &dyn TradeSource,
    options: &PackOptions,
    target: &Path,
    limits: &Limits,
    progress: &mut dyn FnMut(Progress),
) -> Result<Report> {
    options.check()?;
    let staging = Staging::create(target)?;
    let inputs = Inputs::open(source.files())?;
    source.check_inputs(&inputs.recorded)?;

    let decimals = match (options.price_decimals, options.qty_decimals) {
        (Some(price), Some(qty)) => Decimals { price, qty },
        (price, qty) => {
            let needed = find_decimals(source, progress)?;
            Decimals {
                price: price.unwrap_or(needed.price),
                qty: qty.unwrap_or(needed.qty),
            }
        }
    };
    let bin_size = options.scaled_bin_size(decimals.price)?;

    let mut checker = Checker::new(decimals, source.has_ids(), options.shorten_times);
    let mut writer =
        DatasetWriter::create(staging.path(), decimals, source.has_ids(), bin_size, limits)?;
    let mut trades = 0;
    source.read(&mut |position, raw| {
        let trade = checker
            .check(&raw)
            .map_err(|reason| position.error(reason))?;
        writer.push(trade).map_err(|error| match error {
            Error::Total(reason) => position.error(reason),
            other => other,
        })?;
        count(&mut trades, Pass::Write, progress);
        Ok(())
    })?;
    inputs.ensure_unchanged()?;

    let written = writer.finish()?;
    let files = &written.trades.files;
    let (Some(first), Some(last)) = (files.first(), files.last()) else {
        return Err(Error::NoTrades);
    };
    let (first, last) = (first.first, last.last);
    let details = options.source.clone();
    let manifest = Manifest {
        format: FORMAT.to_owned(),
        version: VERSION,
        generator: GENERATOR.to_owned(),
        symbol: options.symbol.clone(),
        base: options.base.clone(),
        quote: options.quote.clone(),
        price_decimals: decimals.price,
        qty_decimals: decimals.qty,
        first,
        last,
        trades: written.trades,
        levels: written.levels,
        bins: written.bins,
        gaps: options.gaps.clone(),
        source: Source {
            name: details.name.unwrap_or_else(|| source.name().to_owned()),
            synthetic: details.synthetic,
            url: details.url,
            licence: details.licence,
            attribution: details.attribution,
            changes: if checker.notes.shortened_times > 0 {
                Some(add_sentence(details.changes, TIMES_WERE_CUT))
            } else {
                details.changes
            },
            inputs: inputs.recorded,
        },
    };
    write_manifest(&manifest, staging.path())?;
    staging.publish()?;
    Ok(Report {
        manifest,
        dropped_levels: written.dropped,
        id_jumps: checker.notes.id_jumps,
        ids_skipped: checker.notes.ids_skipped,
        unknown_sides: checker.notes.unknown_sides,
        shortened_times: checker.notes.shortened_times,
    })
}

/// Puts a sentence after a text that may lack its final full stop.
fn add_sentence(text: Option<String>, sentence: &str) -> String {
    let text = text.unwrap_or_default();
    match text.trim_end().trim_end_matches('.') {
        "" => sentence.to_owned(),
        text => format!("{text}. {sentence}"),
    }
}

/// Reads the whole input to find the fewest decimals that store it exactly.
fn find_decimals(source: &dyn TradeSource, progress: &mut dyn FnMut(Progress)) -> Result<Decimals> {
    let mut decimals = Decimals { price: 0, qty: 0 };
    let mut trades = 0;
    source.read(&mut |position, raw| {
        let widen = |kept: &mut u8, what: &str, text: &str| {
            let needed = decimal::decimals_needed(text)
                .map_err(|error| position.error(format!("{what} {text:?}: {error}")))?;
            match u8::try_from(needed) {
                Ok(needed) if needed <= MAX_DECIMALS => {
                    *kept = needed.max(*kept);
                    Ok(())
                }
                _ => Err(position.error(format!(
                    "{what} {text:?} needs {needed} decimals; at most {MAX_DECIMALS} can be kept"
                ))),
            }
        };
        widen(&mut decimals.price, "price", raw.price)?;
        widen(&mut decimals.qty, "quantity", raw.qty)?;
        count(&mut trades, Pass::Decimals, progress);
        Ok(())
    })?;
    Ok(decimals)
}

fn count(trades: &mut u64, pass: Pass, progress: &mut dyn FnMut(Progress)) {
    *trades += 1;
    if trades.is_multiple_of(TRADES_PER_UPDATE) {
        progress(Progress {
            pass,
            trades: *trades,
        });
    }
}

/// Written last, so a folder without a manifest is never a finished dataset.
fn write_manifest(manifest: &Manifest, root: &Path) -> Result<()> {
    manifest.validate()?;
    let path = root.join(MANIFEST_FILE);
    let mut json =
        serde_json::to_string_pretty(manifest).map_err(|error| Error::write(&path, error))?;
    json.push('\n');
    let mut file = File::create_new(&path).map_err(Error::io(&path))?;
    file.write_all(json.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(Error::io(&path))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use parquet::file::reader::{FileReader, SerializedFileReader};
    use tapetiles_core::manifest::DataFile;
    use tapetiles_core::{Side, Trade};

    use super::*;
    use crate::source::{ColumnMap, ParquetSource, Position, RawTrade, Visitor};
    use crate::table::FileLimits;

    /// One trade every 40 seconds, so a minute holds one or two.
    struct Steady {
        trades: i64,
    }

    impl Steady {
        /// 2024-01-31 23:00 UTC.
        const START: i64 = 1_706_742_000;

        fn trade(index: i64) -> Trade {
            Trade {
                ts: (Self::START + 40 * index) * 1_000_000,
                price: 100 + index,
                qty: index % 7,
                side: Side::Buy,
                id: Some(index),
            }
        }
    }

    impl TradeSource for Steady {
        fn name(&self) -> &str {
            "steady"
        }

        fn files(&self) -> &[PathBuf] {
            &[]
        }

        fn has_ids(&self) -> bool {
            true
        }

        fn read(&self, visit: &mut Visitor<'_>) -> Result<()> {
            for (row, trade) in (1..).zip((0..self.trades).map(Self::trade)) {
                let (price, qty) = (trade.price.to_string(), trade.qty.to_string());
                let raw = RawTrade {
                    nanos: trade.ts * 1_000,
                    price: &price,
                    qty: &qty,
                    side: trade.side,
                    id: trade.id,
                };
                visit(
                    Position {
                        file: "steady",
                        row,
                    },
                    raw,
                )?;
            }
            Ok(())
        }
    }

    fn group_sizes(root: &Path, file: &DataFile) -> Vec<i64> {
        let reader = SerializedFileReader::new(File::open(root.join(&file.path)).unwrap()).unwrap();
        reader
            .metadata()
            .row_groups()
            .iter()
            .map(parquet::file::metadata::RowGroupMetaData::num_rows)
            .collect()
    }

    #[test]
    fn parts_are_split_at_the_row_group_limit() {
        let small = FileLimits {
            rows_per_group: 8,
            groups_per_file: 3,
        };
        let limits = Limits {
            trades: small,
            bars: small,
            bins: small,
        };
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("out");
        let options = PackOptions {
            symbol: "T".into(),
            bin_size: Some("10".into()),
            ..PackOptions::default()
        };
        // The first 90 trades are in January: three full parts of 24 and one of 18.
        // February holds the other 48: exactly two full parts, without an empty third.
        let source = Steady { trades: 138 };
        let report = pack_with_limits(&source, &options, &root, &limits, &mut |_| {}).unwrap();
        let manifest = report.manifest;

        let parts: Vec<(&str, Vec<i64>)> = manifest
            .trades
            .files
            .iter()
            .map(|file| (&file.path[..18], group_sizes(&root, file)))
            .collect();
        assert_eq!(
            parts,
            [
                ("trades/2024-01-000", vec![8, 8, 8]),
                ("trades/2024-01-001", vec![8, 8, 8]),
                ("trades/2024-01-002", vec![8, 8, 8]),
                ("trades/2024-01-003", vec![8, 8, 2]),
                ("trades/2024-02-000", vec![8, 8, 8]),
                ("trades/2024-02-001", vec![8, 8, 8]),
            ]
        );

        // 40-second steps leave two of every three trades in a minute of their own.
        let minutes = &manifest.levels[0];
        assert_eq!((minutes.name.as_str(), minutes.rows), ("1m", 92));
        let sizes: Vec<Vec<i64>> = minutes
            .files
            .iter()
            .map(|file| group_sizes(&root, file))
            .collect();
        assert_eq!(
            sizes,
            [
                vec![8, 8, 8],
                vec![8, 8, 8],
                vec![8, 4],
                vec![8, 8, 8],
                vec![8]
            ]
        );

        let columns = ColumnMap {
            time: "ts".into(),
            id: Some("id".into()),
            ..ColumnMap::default()
        };
        let files = manifest
            .trades
            .files
            .iter()
            .map(|file| root.join(&file.path))
            .collect();
        let mut index = 0;
        ParquetSource::new(files, columns)
            .read(&mut |_, raw| {
                let expected = Steady::trade(index);
                assert_eq!((raw.nanos, raw.id), (expected.ts * 1_000, expected.id));
                assert_eq!(raw.price, expected.price.to_string());
                index += 1;
                Ok(())
            })
            .unwrap();
        assert_eq!(index, 138);
    }

    #[test]
    fn fine_levels_are_dropped_when_they_save_little() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("out");
        let options = PackOptions {
            symbol: "T".into(),
            ..PackOptions::default()
        };
        let report = pack(&Steady { trades: 20 }, &options, &root, &mut |_| {}).unwrap();
        assert_eq!(
            report.dropped_levels,
            [Timeframe::seconds(1), Timeframe::seconds(10)]
        );
        let names: Vec<&str> = report
            .manifest
            .levels
            .iter()
            .map(|level| level.name.as_str())
            .collect();
        assert_eq!(names, ["1m", "5m", "30m", "4h", "1d"]);
        assert!(!root.join("bars/1s").exists() && !root.join("bars/10s").exists());
    }
}
