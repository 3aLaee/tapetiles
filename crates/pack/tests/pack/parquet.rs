//! Parquet input, intact and damaged.

use std::fs::{self, File};
use std::sync::Arc;

use parquet::basic::Encoding;
use parquet::data_type::{
    ByteArray, ByteArrayType, DataType, DoubleType, FixedLenByteArray, FixedLenByteArrayType,
    Int32Type, Int64Type,
};
use parquet::file::properties::{EnabledStatistics, WriterProperties};
use parquet::file::writer::{SerializedColumnWriter, SerializedFileWriter};
use parquet::schema::parser::parse_message_type;
use tapetiles_pack::{ColumnMap, Error, PackOptions, ParquetSource, TimeUnit, TradeSource};

use crate::support::*;

type WriteColumn<'a> = Box<dyn Fn(&mut SerializedColumnWriter<'_>) + 'a>;

/// Writes a Parquet file one column at a time.
struct ParquetFile<'a> {
    writer: SerializedFileWriter<File>,
    columns: Vec<WriteColumn<'a>>,
}

impl<'a> ParquetFile<'a> {
    fn new(inputs: &Inputs, name: &str, schema: &str) -> Self {
        Self::with_properties(inputs, name, schema, WriterProperties::builder().build())
    }

    fn with_properties(
        inputs: &Inputs,
        name: &str,
        schema: &str,
        properties: WriterProperties,
    ) -> Self {
        let schema = Arc::new(parse_message_type(&format!("message m {{ {schema} }}")).unwrap());
        let file = File::create(inputs.path(name)).unwrap();
        let writer = SerializedFileWriter::new(file, schema, Arc::new(properties)).unwrap();
        Self {
            writer,
            columns: Vec::new(),
        }
    }

    fn column<T: DataType>(self, values: &'a [T::T]) -> Self {
        self.nullable::<T>(values, None)
    }

    fn nullable<T: DataType>(mut self, values: &'a [T::T], levels: Option<&'a [i16]>) -> Self {
        self.columns.push(Box::new(move |writer| {
            writer
                .typed::<T>()
                .write_batch(values, levels, None)
                .unwrap();
        }));
        self
    }

    fn finish(mut self) {
        let mut group = self.writer.next_row_group().unwrap();
        for write in &self.columns {
            let mut column = group.next_column().unwrap().unwrap();
            write(&mut column);
            column.close().unwrap();
        }
        group.close().unwrap();
        self.writer.close().unwrap();
    }
}

fn parquet(inputs: &Inputs, name: &str, columns: ColumnMap) -> ParquetSource {
    ParquetSource::new(vec![inputs.path(name)], columns)
}

fn bytes(text: &str) -> ByteArray {
    ByteArray::from(text)
}

#[test]
fn parquet_types_are_read_exactly() {
    let inputs = Inputs::new();
    let wide = |value: i128| FixedLenByteArray::from(value.to_be_bytes().to_vec());
    ParquetFile::new(
        &inputs,
        "t.parquet",
        "required int64 time (TIMESTAMP(NANOS,true));
         required fixed_len_byte_array(16) price (DECIMAL(38,18));
         required binary qty (STRING);
         required binary side (STRING);
         required int32 id (INTEGER(32,false));",
    )
    .column::<Int64Type>(&[
        YEAR_2024 * 1_000_000_000 + 1_500,
        YEAR_2024 * 1_000_000_000 + 2_000,
    ])
    .column::<FixedLenByteArrayType>(&[
        wide(1_500_000_000_000_000_000),
        wide(250_000_000_000_000_000),
    ])
    .column::<ByteArrayType>(&[bytes("0.10"), bytes("7")])
    .column::<ByteArrayType>(&[bytes("Buy"), bytes("SELL")])
    // The second id only fits an unsigned column.
    .column::<Int32Type>(&[5, -1])
    .finish();
    let options = PackOptions {
        shorten_times: true,
        ..options()
    };
    let packed = pack_new(&parquet(&inputs, "t.parquet", full_columns()), &options).unwrap();
    let manifest = &packed.report.manifest;
    assert_eq!((manifest.price_decimals, manifest.qty_decimals), (2, 1));
    assert_eq!(
        packed.trades(),
        [
            [START + 1, 150, 1, 1, 5],
            [START + 2, 25, 70, 2, i128::from(u32::MAX)]
        ]
    );
    assert_eq!(packed.report.shortened_times, 1);
}

#[test]
fn parquet_nulls_are_never_guessed() {
    let inputs = Inputs::new();
    let schema = "optional int64 time; optional int64 price; optional int64 qty; optional binary side (STRING);";
    let times = [YEAR_2024, YEAR_2024 + 1];
    let write = |name: &str, prices: &[i64], price_levels: &[i16]| {
        ParquetFile::new(&inputs, name, schema)
            .nullable::<Int64Type>(&times, Some(&[1, 1]))
            .nullable::<Int64Type>(prices, Some(price_levels))
            .nullable::<Int64Type>(&[3, 4], Some(&[1, 1]))
            .nullable::<ByteArrayType>(&[bytes("buy")], Some(&[0, 1]))
            .finish();
    };
    let columns = || ColumnMap {
        side: Some("side".into()),
        ..ColumnMap::default()
    };
    write("good.parquet", &[1, 2], &[1, 1]);
    let packed = pack_new(&parquet(&inputs, "good.parquet", columns()), &options()).unwrap();
    assert_eq!(
        packed.trades(),
        [[START, 1, 3, 0], [START + 1_000_000, 2, 4, 1]]
    );

    write("null.parquet", &[1], &[1, 0]);
    let result = pack_new(&parquet(&inputs, "null.parquet", columns()), &options());
    assert_row_error(result, "null.parquet", 2, "price \"\"");
}

#[test]
fn parquet_floats_need_permission() {
    let inputs = Inputs::new();
    ParquetFile::new(
        &inputs,
        "t.parquet",
        "required int64 time; required double price; required double qty;",
    )
    .column::<Int64Type>(&[YEAR_2024, YEAR_2024])
    .column::<DoubleType>(&[42_283.58, 0.1])
    .column::<DoubleType>(&[0.000_000_01, 3.0])
    .finish();
    let source = parquet(&inputs, "t.parquet", ColumnMap::default());
    assert_error(
        pack_new(&source, &options()),
        "column \"price\" holds floating-point numbers",
    );

    let packed = pack_new(&source.allow_floats(true), &options()).unwrap();
    let manifest = &packed.report.manifest;
    assert_eq!((manifest.price_decimals, manifest.qty_decimals), (2, 8));
    assert_eq!(
        packed.trades(),
        [[START, 4_228_358, 1, 0], [START, 10, 300_000_000, 0]]
    );
}

#[test]
fn parquet_floats_that_are_not_numbers_are_refused() {
    let inputs = Inputs::new();
    ParquetFile::new(
        &inputs,
        "t.parquet",
        "required int64 time; required double price; required int64 qty;",
    )
    .column::<Int64Type>(&[YEAR_2024, YEAR_2024])
    .column::<DoubleType>(&[1.0, f64::NAN])
    .column::<Int64Type>(&[1, 1])
    .finish();
    let source = parquet(&inputs, "t.parquet", ColumnMap::default()).allow_floats(true);
    assert_row_error(
        pack_new(&source, &options()),
        "t.parquet",
        2,
        "price \"NaN\"",
    );
}

#[test]
fn parquet_columns_that_cannot_be_read_are_explained() {
    let inputs = Inputs::new();
    let refuse = |schema: &str, columns: ColumnMap, reason: &str| {
        ParquetFile::new(&inputs, "t.parquet", schema)
            .column::<Int64Type>(&[1])
            .column::<Int64Type>(&[1])
            .column::<Int64Type>(&[1])
            .finish();
        assert_error(
            pack_new(&parquet(&inputs, "t.parquet", columns), &options()),
            reason,
        );
    };
    let plain = "required int64 time; required int64 price; required int64 qty;";
    refuse(
        plain,
        full_columns(),
        "no column named \"side\"; its columns are time, price, qty",
    );
    refuse(
        "required int64 time (TIME(MICROS,true)); required int64 price; required int64 qty;",
        ColumnMap::default(),
        "only a time of day",
    );
    let millis =
        "required int64 time (TIMESTAMP(MILLIS,true)); required int64 price; required int64 qty;";
    let seconds = ColumnMap {
        time_unit: TimeUnit::Seconds,
        ..ColumnMap::default()
    };
    refuse(millis, seconds, "stores Millis but Seconds was asked for");

    let text = inputs.file("text.parquet", "not parquet");
    assert_error(
        pack_new(
            &ParquetSource::new(vec![text], ColumnMap::default()),
            &options(),
        ),
        "text.parquet",
    );
}

const PLAIN: &str = "required int64 time; required int64 price; required int64 qty;";

/// Zigzag varint of a row count that takes two bytes.
fn count(rows: u8) -> [u8; 2] {
    let doubled = u16::from(rows) * 2;
    let [low, high] = [doubled & 0x7f, doubled >> 7].map(|part| u8::try_from(part).unwrap());
    [low | 0x80, high]
}

/// Changes the row counts in a footer from 200 to 100, one place at a time and all together.
#[test]
fn a_wrong_row_count_never_loses_trades() {
    let inputs = Inputs::new();
    let times: Vec<i64> = (0..200).map(|second| YEAR_2024 + second).collect();
    let ones = [1; 200];
    let properties = WriterProperties::builder()
        .set_dictionary_enabled(false)
        .set_statistics_enabled(EnabledStatistics::None)
        .build();
    ParquetFile::with_properties(&inputs, "intact.parquet", PLAIN, properties)
        .column::<Int64Type>(&times)
        .column::<Int64Type>(&ones)
        .column::<Int64Type>(&ones)
        .finish();
    let pack = |name| pack_new(&parquet(&inputs, name, ColumnMap::default()), &options());
    assert_eq!(pack("intact.parquet").unwrap().trades().len(), 200);

    let intact = fs::read(inputs.path("intact.parquet")).unwrap();
    let [.., a, b, c, d, _, _, _, _] = intact[..] else {
        panic!("a Parquet file ends with 8 fixed bytes");
    };
    let footer = intact.len() - 8 - u32::from_le_bytes([a, b, c, d]) as usize;
    let places: Vec<usize> = (footer..intact.len() - 1)
        .filter(|&at| intact[at..at + 2] == count(200))
        .collect();
    // The file, the row group and three columns.
    assert_eq!(places.len(), 5);
    let mut all = intact.clone();
    for at in places {
        let mut one = intact.clone();
        one[at..at + 2].copy_from_slice(&count(100));
        all[at..at + 2].copy_from_slice(&count(100));
        inputs.file("forged.parquet", one);
        assert_error(pack("forged.parquet"), "forged.parquet: ");
    }
    inputs.file("forged.parquet", all);
    let reason = "a column has more or fewer values than rows";
    assert_error(pack("forged.parquet"), reason);
}

#[test]
fn an_empty_parquet_file_holds_no_trades() {
    let inputs = Inputs::new();
    ParquetFile::new(&inputs, "t.parquet", PLAIN)
        .column::<Int64Type>(&[])
        .column::<Int64Type>(&[])
        .column::<Int64Type>(&[])
        .finish();
    let result = pack_new(
        &parquet(&inputs, "t.parquet", ColumnMap::default()),
        &options(),
    );
    assert!(matches!(result, Err(Error::NoTrades)));
}

#[test]
fn a_deeply_nested_parquet_schema_is_refused() {
    let inputs = Inputs::new();
    let nested = format!(
        "{PLAIN} {} required int64 x; {}",
        "required group g {".repeat(70),
        "}".repeat(70)
    );
    ParquetFile::new(&inputs, "t.parquet", &nested)
        .column::<Int64Type>(&[YEAR_2024])
        .column::<Int64Type>(&[1])
        .column::<Int64Type>(&[1])
        .column::<Int64Type>(&[1])
        .finish();
    let result = pack_new(
        &parquet(&inputs, "t.parquet", ColumnMap::default()),
        &options(),
    );
    assert_error(result, "nested more than 64 levels");
}

/// Changes every byte of a small file in turn. The library panics on some of the results.
#[test]
fn a_damaged_parquet_file_is_an_error_and_not_a_crash() {
    let inputs = Inputs::new();
    let properties = WriterProperties::builder()
        .set_dictionary_enabled(false)
        .set_encoding(Encoding::DELTA_BINARY_PACKED)
        .set_column_encoding("price".into(), Encoding::DELTA_LENGTH_BYTE_ARRAY)
        .build();
    let schema = "required int64 time; required binary price (STRING); required int64 qty;";
    ParquetFile::with_properties(&inputs, "intact.parquet", schema, properties)
        .column::<Int64Type>(&[YEAR_2024, YEAR_2024 + 1, YEAR_2024 + 5])
        .column::<ByteArrayType>(&[bytes("1.5"), bytes("22"), bytes("3")])
        .column::<Int64Type>(&[1, 2, 3])
        .finish();
    let intact = fs::read(inputs.path("intact.parquet")).unwrap();
    let source = parquet(&inputs, "damaged.parquet", ColumnMap::default());
    let mut panics = 0;
    for at in 0..intact.len() {
        let mut damaged = intact.clone();
        damaged[at] = 0xff;
        inputs.file("damaged.parquet", damaged);
        if let Err(error) = source.read(&mut |_, _| Ok(())) {
            panics += u32::from(error.to_string().contains("the file is damaged"));
        }
    }
    assert!(panics > 0, "no change made the library panic");
}
