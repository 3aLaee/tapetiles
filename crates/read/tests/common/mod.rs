//! Helpers shared by the integration tests. Nothing here uses the reader or the bar builders, so
//! the tests compare the crate with independent calculations.

#![allow(
    dead_code,
    reason = "each test file uses its own part of these helpers"
)]
#![allow(clippy::unwrap_used, reason = "a failed helper should fail the test")]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use parquet::basic::{Compression, Encoding};
use parquet::data_type::{FixedLenByteArray, FixedLenByteArrayType, Int32Type, Int64Type};
use parquet::file::properties::{EnabledStatistics, WriterProperties, WriterPropertiesBuilder};
use parquet::file::writer::SerializedFileWriter;
use parquet::schema::parser::parse_message_type;
use parquet::schema::types::ColumnPath;
use sha2::{Digest, Sha256};
use tapetiles_core::manifest::{DataFile, Manifest};
use tapetiles_core::{Bar, Bin, Side, Trade};
use tapetiles_read::Dataset;
use tempfile::TempDir;

pub const SECOND: i64 = 1_000_000;
pub const MINUTE: i64 = 60 * SECOND;
pub const BIN_SIZE: i64 = 50;

pub fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures/synthetic")
}

/// A copy of the fixture that a test may damage.
pub struct Sandbox {
    pub folder: TempDir,
    pub manifest: Manifest,
}

impl Sandbox {
    pub fn new() -> Self {
        let folder = TempDir::new().unwrap();
        copy_folder(&fixture(), folder.path());
        let text = fs::read(folder.path().join("manifest.json")).unwrap();
        Self {
            folder,
            manifest: serde_json::from_slice(&text).unwrap(),
        }
    }

    pub fn path(&self, path: &str) -> PathBuf {
        self.folder.path().join(path)
    }

    /// Saves the manifest and opens the dataset.
    pub fn open(&self) -> Dataset {
        let text = serde_json::to_vec_pretty(&self.manifest).unwrap();
        fs::write(self.path("manifest.json"), text).unwrap();
        Dataset::open(self.folder.path()).unwrap()
    }

    pub fn level(&mut self, name: &str) -> &mut tapetiles_core::manifest::Level {
        let levels = &mut self.manifest.levels;
        levels.iter_mut().find(|level| level.name == name).unwrap()
    }
}

fn copy_folder(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_folder(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Stores new contents for a listed file and makes its name, checksum and sizes match them.
pub fn replace(folder: &Path, entry: &mut DataFile, bytes: &[u8]) {
    let digest: String = Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let stem = entry.path.rsplit_once('-').unwrap().0;
    entry.path = format!("{stem}-{}.parquet", &digest[..16]);
    entry.sha256 = digest;
    entry.bytes = bytes.len() as u64;
    entry.footer_bytes = footer_bytes(bytes);
    fs::write(folder.join(&entry.path), bytes).unwrap();
}

pub fn footer_bytes(file: &[u8]) -> u64 {
    let length = file[file.len() - 8..file.len() - 4].try_into().unwrap();
    u64::from(u32::from_le_bytes(length)) + 8
}

pub enum Values {
    Int64(Vec<i64>),
    Int32(Vec<i32>),
    Wide(Vec<i128>),
}

pub const BAR_SCHEMA: &str = "message bars {
    REQUIRED INT64 ts (TIMESTAMP(MICROS,true));
    REQUIRED INT64 open (DECIMAL(18,2));
    REQUIRED INT64 high (DECIMAL(18,2));
    REQUIRED INT64 low (DECIMAL(18,2));
    REQUIRED INT64 close (DECIMAL(18,2));
    REQUIRED INT64 volume_buy (DECIMAL(18,6));
    REQUIRED INT64 volume_sell (DECIMAL(18,6));
    REQUIRED INT64 volume_unknown (DECIMAL(18,6));
    REQUIRED INT64 count;
    REQUIRED FIXED_LEN_BYTE_ARRAY (16) notional (DECIMAL(38,8));
}";

pub const TRADE_SCHEMA: &str = "message trades {
    REQUIRED INT64 ts (TIMESTAMP(MICROS,true));
    REQUIRED INT64 price (DECIMAL(18,2));
    REQUIRED INT64 qty (DECIMAL(18,6));
    REQUIRED INT32 side;
    REQUIRED INT64 id;
}";

pub const BIN_SCHEMA: &str = "message bins {
    REQUIRED INT64 ts (TIMESTAMP(MICROS,true));
    REQUIRED INT64 price (DECIMAL(18,2));
    REQUIRED INT64 volume_buy (DECIMAL(18,6));
    REQUIRED INT64 volume_sell (DECIMAL(18,6));
    REQUIRED INT64 volume_unknown (DECIMAL(18,6));
    REQUIRED INT64 count;
}";

pub fn bin_columns(bins: &[Bin]) -> Vec<Values> {
    let column = |get: fn(&Bin) -> i64| Values::Int64(bins.iter().map(get).collect());
    vec![
        column(|bin| bin.ts),
        column(|bin| bin.price),
        column(|bin| bin.volume_buy),
        column(|bin| bin.volume_sell),
        column(|bin| bin.volume_unknown),
        column(|bin| bin.count),
    ]
}

pub fn bar_columns(bars: &[Bar]) -> Vec<Values> {
    let column = |get: fn(&Bar) -> i64| Values::Int64(bars.iter().map(get).collect());
    vec![
        column(|bar| bar.ts),
        column(|bar| bar.open),
        column(|bar| bar.high),
        column(|bar| bar.low),
        column(|bar| bar.close),
        column(|bar| bar.volume_buy),
        column(|bar| bar.volume_sell),
        column(|bar| bar.volume_unknown),
        column(|bar| bar.count),
        Values::Wide(bars.iter().map(|bar| bar.notional).collect()),
    ]
}

pub fn trade_columns(trades: &[Trade]) -> Vec<Values> {
    let column = |get: fn(&Trade) -> i64| Values::Int64(trades.iter().map(get).collect());
    vec![
        column(|trade| trade.ts),
        column(|trade| trade.price),
        column(|trade| trade.qty),
        Values::Int32(trades.iter().map(|trade| trade.side.code()).collect()),
        column(|trade| trade.id.unwrap()),
    ]
}

/// Writer settings from section 6 of the layout.
pub fn settings() -> WriterPropertiesBuilder {
    let path = |name: &str| ColumnPath::from(name);
    WriterProperties::builder()
        .set_compression(Compression::SNAPPY)
        .set_encoding(Encoding::DELTA_BINARY_PACKED)
        .set_column_encoding(path("notional"), Encoding::BYTE_STREAM_SPLIT)
        .set_dictionary_enabled(false)
        .set_column_dictionary_enabled(path("side"), true)
        .set_statistics_enabled(EnabledStatistics::None)
        .set_column_statistics_enabled(path("ts"), EnabledStatistics::Chunk)
        .set_offset_index_disabled(true)
        .set_data_page_size_limit(1 << 30)
        .set_data_page_row_count_limit(1 << 20)
}

/// Writes a Parquet file with the given rows in each row group.
pub fn parquet(schema: &str, settings: WriterPropertiesBuilder, groups: &[Vec<Values>]) -> Vec<u8> {
    let schema = Arc::new(parse_message_type(schema).unwrap());
    let properties = Arc::new(settings.build());
    let mut writer = SerializedFileWriter::new(Vec::new(), schema, properties).unwrap();
    for columns in groups {
        let mut group = writer.next_row_group().unwrap();
        for values in columns {
            let mut column = group.next_column().unwrap().unwrap();
            match values {
                Values::Int64(values) => {
                    column.typed::<Int64Type>().write_batch(values, None, None)
                }
                Values::Int32(values) => {
                    column.typed::<Int32Type>().write_batch(values, None, None)
                }
                Values::Wide(values) => {
                    let values: Vec<FixedLenByteArray> = values
                        .iter()
                        .map(|value| value.to_be_bytes().to_vec().into())
                        .collect();
                    column
                        .typed::<FixedLenByteArrayType>()
                        .write_batch(&values, None, None)
                }
            }
            .unwrap();
            column.close().unwrap();
        }
        group.close().unwrap();
    }
    writer.into_inner().unwrap()
}

/// Bars computed straight from the definition in the layout.
pub fn naive_bars(trades: &[Trade], step: i64) -> Vec<Bar> {
    let mut groups: BTreeMap<i64, Vec<&Trade>> = BTreeMap::new();
    for trade in trades {
        groups
            .entry(trade.ts / step * step)
            .or_default()
            .push(trade);
    }
    groups
        .into_iter()
        .map(|(ts, group)| {
            let prices = || group.iter().map(|trade| trade.price);
            let volume = |side: Side| volume(&group, side);
            Bar {
                ts,
                open: group[0].price,
                high: prices().max().unwrap(),
                low: prices().min().unwrap(),
                close: group[group.len() - 1].price,
                volume_buy: volume(Side::Buy),
                volume_sell: volume(Side::Sell),
                volume_unknown: volume(Side::Unknown),
                count: i64::try_from(group.len()).unwrap(),
                notional: group
                    .iter()
                    .map(|trade| i128::from(trade.price) * i128::from(trade.qty))
                    .sum(),
            }
        })
        .collect()
}

pub fn naive_bins(trades: &[Trade]) -> Vec<Bin> {
    let mut groups: BTreeMap<(i64, i64), Vec<&Trade>> = BTreeMap::new();
    for trade in trades {
        let key = (
            trade.ts / MINUTE * MINUTE,
            trade.price / BIN_SIZE * BIN_SIZE,
        );
        groups.entry(key).or_default().push(trade);
    }
    groups
        .into_iter()
        .map(|((ts, price), group)| Bin {
            ts,
            price,
            volume_buy: volume(&group, Side::Buy),
            volume_sell: volume(&group, Side::Sell),
            volume_unknown: volume(&group, Side::Unknown),
            count: i64::try_from(group.len()).unwrap(),
        })
        .collect()
}

fn volume(group: &[&Trade], side: Side) -> i64 {
    group
        .iter()
        .filter(|trade| trade.side == side)
        .map(|trade| trade.qty)
        .sum()
}
