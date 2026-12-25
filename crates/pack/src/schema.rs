//! Columns of the three tables and the Parquet settings the layout asks for.

use std::io::Write;
use std::sync::Arc;

use parquet::basic::{Compression, Encoding, LogicalType, Repetition, TimeUnit, Type as Physical};
use parquet::data_type::{
    ByteArray, FixedLenByteArray, FixedLenByteArrayType, Int32Type, Int64Type,
};
use parquet::errors::Result;
use parquet::file::properties::{EnabledStatistics, WriterProperties, WriterPropertiesPtr};
use parquet::file::writer::{SerializedColumnWriter, SerializedFileWriter};
use parquet::schema::types::{ColumnPath, Type, TypePtr};
use tapetiles_core::{Bar, Bin, Side, Trade};

/// Names the layout rather than this crate's version, so a new release does not
/// change the hash, and with it the name, of files whose data is the same.
const CREATED_BY: &str = "tapetiles layout version 1";
const INT64_DIGITS: i32 = 18;
const NOTIONAL_DIGITS: i32 = 38;
/// Bytes of a stored notional, which is a whole `i128`.
const NOTIONAL_LENGTH: i32 = 16;

/// Decimals of the dataset being written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Decimals {
    pub price: u8,
    pub qty: u8,
}

/// A row type with its columns in file order.
pub(crate) trait Row: Sized + 'static {
    const COLUMNS: &'static [Column<Self>];
    fn ts(&self) -> i64;
}

pub(crate) struct Column<R> {
    name: &'static str,
    values: Values<R>,
}

/// What a column holds and where in a row to find it.
enum Values<R> {
    Time(fn(&R) -> i64),
    Price(fn(&R) -> i64),
    Quantity(fn(&R) -> i64),
    Integer(fn(&R) -> i64),
    Side(fn(&R) -> Side),
    Notional(fn(&R) -> i128),
}

const fn column<R>(name: &'static str, values: Values<R>) -> Column<R> {
    Column { name, values }
}

impl Row for Trade {
    /// `id` comes last so that datasets without ids can leave it out.
    const COLUMNS: &'static [Column<Self>] = &[
        column("ts", Values::Time(|trade| trade.ts)),
        column("price", Values::Price(|trade| trade.price)),
        column("qty", Values::Quantity(|trade| trade.qty)),
        column("side", Values::Side(|trade| trade.side)),
        // The checker has already refused trades without an id.
        column("id", Values::Integer(|trade| trade.id.unwrap_or_default())),
    ];

    fn ts(&self) -> i64 {
        self.ts
    }
}

impl Row for Bar {
    const COLUMNS: &'static [Column<Self>] = &[
        column("ts", Values::Time(|bar| bar.ts)),
        column("open", Values::Price(|bar| bar.open)),
        column("high", Values::Price(|bar| bar.high)),
        column("low", Values::Price(|bar| bar.low)),
        column("close", Values::Price(|bar| bar.close)),
        column("volume_buy", Values::Quantity(|bar| bar.volume_buy)),
        column("volume_sell", Values::Quantity(|bar| bar.volume_sell)),
        column("volume_unknown", Values::Quantity(|bar| bar.volume_unknown)),
        column("count", Values::Integer(|bar| bar.count)),
        column("notional", Values::Notional(|bar| bar.notional)),
    ];

    fn ts(&self) -> i64 {
        self.ts
    }
}

impl Row for Bin {
    const COLUMNS: &'static [Column<Self>] = &[
        column("ts", Values::Time(|bin| bin.ts)),
        column("price", Values::Price(|bin| bin.price)),
        column("volume_buy", Values::Quantity(|bin| bin.volume_buy)),
        column("volume_sell", Values::Quantity(|bin| bin.volume_sell)),
        column("volume_unknown", Values::Quantity(|bin| bin.volume_unknown)),
        column("count", Values::Integer(|bin| bin.count)),
    ];

    fn ts(&self) -> i64 {
        self.ts
    }
}

impl<R> Column<R> {
    fn parquet_type(&self, decimals: Decimals) -> Result<Type> {
        let (price, qty) = (i32::from(decimals.price), i32::from(decimals.qty));
        let decimal = |physical, precision, scale| {
            Type::primitive_type_builder(self.name, physical)
                .with_logical_type(Some(LogicalType::decimal(scale, precision)))
                .with_precision(precision)
                .with_scale(scale)
        };
        let builder = match self.values {
            Values::Time(_) => Type::primitive_type_builder(self.name, Physical::INT64)
                .with_logical_type(Some(LogicalType::timestamp(true, TimeUnit::MICROS))),
            Values::Price(_) => decimal(Physical::INT64, INT64_DIGITS, price),
            Values::Quantity(_) => decimal(Physical::INT64, INT64_DIGITS, qty),
            Values::Integer(_) => Type::primitive_type_builder(self.name, Physical::INT64),
            Values::Side(_) => Type::primitive_type_builder(self.name, Physical::INT32),
            Values::Notional(_) => {
                decimal(Physical::FIXED_LEN_BYTE_ARRAY, NOTIONAL_DIGITS, price + qty)
                    .with_length(NOTIONAL_LENGTH)
            }
        };
        builder.with_repetition(Repetition::REQUIRED).build()
    }

    fn write(&self, rows: &[R], mut writer: SerializedColumnWriter<'_>) -> Result<()> {
        match self.values {
            Values::Time(get)
            | Values::Price(get)
            | Values::Quantity(get)
            | Values::Integer(get) => {
                let values: Vec<i64> = rows.iter().map(get).collect();
                writer
                    .typed::<Int64Type>()
                    .write_batch(&values, None, None)?;
            }
            Values::Side(get) => {
                let values: Vec<i32> = rows.iter().map(|row| get(row).code()).collect();
                writer
                    .typed::<Int32Type>()
                    .write_batch(&values, None, None)?;
            }
            Values::Notional(get) => {
                const WIDTH: usize = size_of::<i128>();
                let bytes: Vec<u8> = rows.iter().flat_map(|row| get(row).to_be_bytes()).collect();
                let bytes = ByteArray::from(bytes);
                let values: Vec<FixedLenByteArray> = (0..rows.len())
                    .map(|row| bytes.slice(row * WIDTH, WIDTH).into())
                    .collect();
                writer
                    .typed::<FixedLenByteArrayType>()
                    .write_batch(&values, None, None)?;
            }
        }
        writer.close()
    }
}

pub(crate) fn parquet_schema<R>(columns: &[Column<R>], decimals: Decimals) -> Result<TypePtr> {
    let fields = columns
        .iter()
        .map(|column| column.parquet_type(decimals).map(Arc::new))
        .collect::<Result<Vec<_>>>()?;
    Type::group_type_builder("schema")
        .with_fields(fields)
        .build()
        .map(Arc::new)
}

pub(crate) fn writer_properties<R>(columns: &[Column<R>]) -> WriterPropertiesPtr {
    let mut properties = WriterProperties::builder()
        .set_created_by(CREATED_BY.to_owned())
        .set_compression(Compression::SNAPPY)
        .set_dictionary_enabled(false)
        .set_statistics_enabled(EnabledStatistics::None)
        .set_offset_index_disabled(true)
        // A column chunk must stay one page however large a row group is.
        .set_data_page_size_limit(usize::MAX)
        .set_data_page_row_count_limit(usize::MAX);
    for column in columns {
        let path = ColumnPath::from(column.name);
        properties = match column.values {
            Values::Time(_) => properties
                .set_column_statistics_enabled(path.clone(), EnabledStatistics::Chunk)
                .set_column_encoding(path, Encoding::DELTA_BINARY_PACKED),
            Values::Price(_) | Values::Quantity(_) | Values::Integer(_) => {
                properties.set_column_encoding(path, Encoding::DELTA_BINARY_PACKED)
            }
            Values::Side(_) => properties.set_column_dictionary_enabled(path, true),
            Values::Notional(_) => {
                properties.set_column_encoding(path, Encoding::BYTE_STREAM_SPLIT)
            }
        };
    }
    Arc::new(properties.build())
}

/// Writes `rows` as one row group.
pub(crate) fn write_row_group<R, W: Write + Send>(
    columns: &[Column<R>],
    rows: &[R],
    file: &mut SerializedFileWriter<W>,
) -> Result<()> {
    let mut group = file.next_row_group()?;
    for column in columns {
        if let Some(writer) = group.next_column()? {
            column.write(rows, writer)?;
        }
    }
    group.close().map(drop)
}
