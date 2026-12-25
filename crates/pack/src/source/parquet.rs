use std::fmt::Write as _;
use std::fs::File;
use std::ops::Deref;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use parquet::basic::{ConvertedType, LogicalType, TimeUnit as ParquetUnit, Type};
use parquet::column::reader::{ColumnReader, ColumnReaderImpl};
use parquet::data_type::DataType;
use parquet::errors::ParquetError;
use parquet::file::FOOTER_SIZE;
use parquet::file::metadata::{FooterTail, ParquetMetaData};
use parquet::file::reader::{ChunkReader, FileReader, Length, SerializedFileReader};
use parquet::schema::types::ColumnDescriptor;
use tapetiles_core::decimal;
use tapetiles_read::check_schema_depth;

use super::columns::{ColumnMap, Mapped};
use super::time::TimeUnit;
use super::{Position, TradeSource, Visitor};
use crate::error::{Error, Result};

const ROWS_PER_BATCH: usize = 8_192;
/// Most digits a 128-bit decimal can hold.
const MAX_PRECISION: i32 = 38;

/// Parquet files with one row per trade.
///
/// Prices and quantities may be integers, decimals or text. Timestamps that carry no
/// time zone are taken as UTC. Snappy, gzip and uncompressed files can be read.
#[derive(Debug, Clone)]
pub struct ParquetSource {
    files: Vec<PathBuf>,
    columns: ColumnMap,
    allow_floats: bool,
}

impl ParquetSource {
    #[must_use]
    pub const fn new(files: Vec<PathBuf>, columns: ColumnMap) -> Self {
        Self {
            files,
            columns,
            allow_floats: false,
        }
    }

    /// Accepts floating-point columns, which are refused by default.
    ///
    /// A float cannot hold most decimal prices: 0.1 is stored as
    /// 0.1000000000000000055511151231257827. With this option each value becomes the
    /// shortest decimal that reads back as the same float, here 0.1. That recovers the
    /// original as long as it had at most 15 significant digits (6 for 32-bit floats)
    /// and was never calculated with.
    #[must_use]
    pub const fn allow_floats(mut self, allow: bool) -> Self {
        self.allow_floats = allow;
        self
    }

    fn read_file(&self, path: &Path, visit: &mut Visitor<'_>) -> Result<()> {
        let file = path.display().to_string();
        let failed = |error: ParquetError| Error::input(&file, error);
        let refuse = |reason: String| Error::input(&file, reason);
        let input = File::open(path).map_err(Error::io(path))?;
        check_schema_depth(&footer(&input).map_err(failed)?).map_err(refuse)?;
        let reader = guarded(|| SerializedFileReader::new(input)).map_err(failed)?;
        let metadata = reader.metadata();
        let (columns, time_unit) = self
            .resolve(metadata.file_metadata().schema_descr().columns())
            .map_err(refuse)?;
        check_rows(metadata, columns).map_err(refuse)?;

        let mut position = Position {
            file: &file,
            row: 0,
        };
        for index in 0..reader.num_row_groups() {
            let group = guarded(|| reader.get_row_group(index)).map_err(failed)?;
            let mut left = usize::try_from(group.metadata().num_rows())
                .map_err(|_| Error::input(&file, "has a row group with a negative row count"))?;
            let mut columns = columns
                .try_map(|column| {
                    let reader = guarded(|| group.get_column_reader(column.index))?;
                    Ok(TextColumn::new(reader, column))
                })
                .map_err(failed)?;
            loop {
                let rows = left.min(ROWS_PER_BATCH);
                left -= rows;
                columns = columns.try_map(|mut column| {
                    column.fill(position, rows, left == 0).map(|()| column)
                })?;
                for row in 0..rows {
                    position.row += 1;
                    let cells = columns.map(|column| column.cell(row));
                    let trade = self
                        .columns
                        .trade(&cells, time_unit)
                        .map_err(|reason| position.error(reason))?;
                    visit(position, trade)?;
                }
                if left == 0 {
                    break;
                }
            }
        }
        Ok(())
    }

    /// Finds the mapped columns and checks that each can be read exactly.
    fn resolve(
        &self,
        present: &[parquet::schema::types::ColumnDescPtr],
    ) -> Result<(Mapped<Column>, TimeUnit), String> {
        let names: Vec<String> = present
            .iter()
            .map(|column| column.path().string())
            .collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let located = self.columns.locate(&names)?;
        let explain = |index: usize, reason: String| format!("column {:?} {reason}", names[index]);
        let time_unit = time_unit(&present[located.time], self.columns.time_unit)
            .map_err(|reason| explain(located.time, reason))?;
        let columns = located.try_map(|index| {
            Column::new(index, &present[index], self.allow_floats)
                .map_err(|reason| explain(index, reason))
        })?;
        Ok((columns, time_unit))
    }
}

impl TradeSource for ParquetSource {
    fn name(&self) -> &str {
        "Parquet trades"
    }

    fn files(&self) -> &[PathBuf] {
        &self.files
    }

    fn has_ids(&self) -> bool {
        self.columns.id.is_some()
    }

    fn read(&self, visit: &mut Visitor<'_>) -> Result<()> {
        self.files
            .iter()
            .try_for_each(|file| self.read_file(file, visit))
    }
}

/// Runs library code on an untrusted file, turning a panic into an error.
fn guarded<T>(decode: impl FnOnce() -> Result<T, ParquetError>) -> Result<T, ParquetError> {
    panic::catch_unwind(AssertUnwindSafe(decode))
        .unwrap_or_else(|_| Err(ParquetError::General("the file is damaged".into())))
}

/// The metadata at the end of a file, as raw bytes.
fn footer(file: &File) -> Result<impl Deref<Target = [u8]> + use<>, ParquetError> {
    let too_short = || ParquetError::EOF("the file is shorter than its footer".into());
    let tail_start = file
        .len()
        .checked_sub(FOOTER_SIZE as u64)
        .ok_or_else(too_short)?;
    let tail = file.get_bytes(tail_start, FOOTER_SIZE)?;
    let tail = FooterTail::try_from(tail.as_ref())?;
    let start = tail_start
        .checked_sub(tail.metadata_length() as u64)
        .ok_or_else(too_short)?;
    file.get_bytes(start, tail.metadata_length())
}

/// Checks that a file states the same number of rows everywhere. A count that is too small
/// would lose trades.
fn check_rows(metadata: &ParquetMetaData, columns: Mapped<Column>) -> Result<(), String> {
    let mut total = 0;
    for (index, group) in metadata.row_groups().iter().enumerate() {
        let rows = group.num_rows();
        total += i128::from(rows);
        columns.try_map(|column| {
            let values = group
                .columns()
                .get(column.index)
                .map_or(0, parquet::file::metadata::ColumnChunkMetaData::num_values);
            if values == rows {
                Ok(())
            } else {
                Err(format!(
                    "has {rows} rows in row group {index}, but one of its columns has {values}"
                ))
            }
        })?;
    }
    let stated = metadata.file_metadata().num_rows();
    if total == i128::from(stated) {
        Ok(())
    } else {
        Err(format!(
            "says it has {stated} rows, but its row groups have {total}"
        ))
    }
}

/// How stored values become the text every source hands over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Signed,
    Unsigned,
    Decimal { scale: u32 },
    Text,
    Float,
    Bool,
}

#[derive(Debug, Clone, Copy)]
struct Column {
    index: usize,
    format: Format,
    /// Definition level of a value that is not null.
    present_level: i16,
}

impl Column {
    fn new(index: usize, column: &ColumnDescriptor, allow_floats: bool) -> Result<Self, String> {
        if column.max_rep_level() > 0 {
            return Err("is a list; one value per row is needed".into());
        }
        Ok(Self {
            index,
            format: format_of(column, allow_floats)?,
            present_level: column.max_def_level(),
        })
    }
}

fn format_of(column: &ColumnDescriptor, allow_floats: bool) -> Result<Format, String> {
    let (logical, converted) = (column.logical_type_ref(), column.converted_type());
    let is_decimal =
        matches!(logical, Some(LogicalType::Decimal(_))) || converted == ConvertedType::DECIMAL;
    let is_unsigned = match logical {
        Some(LogicalType::Integer(integer)) => !integer.is_signed,
        _ => matches!(
            converted,
            ConvertedType::UINT_8
                | ConvertedType::UINT_16
                | ConvertedType::UINT_32
                | ConvertedType::UINT_64
        ),
    };
    match column.physical_type() {
        Type::FLOAT | Type::DOUBLE if allow_floats => Ok(Format::Float),
        Type::FLOAT | Type::DOUBLE => Err(
            "holds floating-point numbers, which cannot store most decimal prices exactly; \
             convert it to a decimal or text, or allow floats to take the shortest matching decimal"
                .into(),
        ),
        Type::INT96 => {
            Err("holds INT96 timestamps, which are deprecated; write it as TIMESTAMP".into())
        }
        Type::BOOLEAN => Ok(Format::Bool),
        _ if is_decimal => match u32::try_from(column.type_scale()) {
            Ok(scale) if column.type_precision() <= MAX_PRECISION => Ok(Format::Decimal { scale }),
            _ => Err(format!(
                "is a decimal with more than {MAX_PRECISION} digits"
            )),
        },
        Type::INT32 | Type::INT64 if is_unsigned => Ok(Format::Unsigned),
        Type::INT32 | Type::INT64 => Ok(Format::Signed),
        Type::BYTE_ARRAY => Ok(Format::Text),
        Type::FIXED_LEN_BYTE_ARRAY => Err("holds raw bytes, not numbers or text".into()),
    }
}

/// A timestamp column knows its own unit. Other columns use the one the user named.
fn time_unit(column: &ColumnDescriptor, named: TimeUnit) -> Result<TimeUnit, String> {
    let stored = match (column.logical_type_ref(), column.converted_type()) {
        (Some(LogicalType::Timestamp(timestamp)), _) => match timestamp.unit {
            ParquetUnit::MILLIS => TimeUnit::Millis,
            ParquetUnit::MICROS => TimeUnit::Micros,
            ParquetUnit::NANOS => TimeUnit::Nanos,
        },
        (_, ConvertedType::TIMESTAMP_MILLIS) => TimeUnit::Millis,
        (_, ConvertedType::TIMESTAMP_MICROS) => TimeUnit::Micros,
        (Some(LogicalType::Date | LogicalType::Time(_)), _)
        | (_, ConvertedType::DATE | ConvertedType::TIME_MILLIS | ConvertedType::TIME_MICROS) => {
            return Err("holds only a date or only a time of day".into());
        }
        _ => return Ok(named),
    };
    if named == TimeUnit::Auto || named == stored {
        Ok(stored)
    } else {
        Err(format!("stores {stored:?} but {named:?} was asked for"))
    }
}

/// One column of a row group, read in batches and held as text.
struct TextColumn {
    reader: ColumnReader,
    column: Column,
    text: String,
    /// End of each cell in `text`. A cell starts where the one before it ends.
    ends: Vec<usize>,
}

impl TextColumn {
    const fn new(reader: ColumnReader, column: Column) -> Self {
        Self {
            reader,
            column,
            text: String::new(),
            ends: Vec::new(),
        }
    }

    /// Text of a cell in the current batch. A null is empty.
    fn cell(&self, row: usize) -> &str {
        let start = row.checked_sub(1).map_or(0, |previous| self.ends[previous]);
        &self.text[start..self.ends[row]]
    }

    /// Replaces the batch with the next `rows` rows, which follow `before`. The last batch
    /// must reach the end of the column.
    fn fill(&mut self, before: Position<'_>, rows: usize, is_last: bool) -> Result<()> {
        self.text.clear();
        self.ends.clear();
        let Self {
            reader,
            column,
            text,
            ends,
        } = self;
        let mut batch = Batch {
            before,
            rows,
            is_last,
            present_level: column.present_level,
            text,
            ends,
        };
        let format = column.format;
        match reader {
            ColumnReader::BoolColumnReader(reader) => batch.read(reader, |value, text| {
                text.push_str(if *value { "true" } else { "false" });
                Ok(())
            }),
            ColumnReader::Int32ColumnReader(reader) => batch.read(reader, |&value, text| {
                push_integer(value.into(), value.cast_unsigned().into(), format, text);
                Ok(())
            }),
            ColumnReader::Int64ColumnReader(reader) => batch.read(reader, |&value, text| {
                push_integer(value.into(), value.cast_unsigned().into(), format, text);
                Ok(())
            }),
            ColumnReader::FloatColumnReader(reader) => batch.read(reader, push_display),
            ColumnReader::DoubleColumnReader(reader) => batch.read(reader, push_display),
            ColumnReader::ByteArrayColumnReader(reader) => {
                batch.read(reader, |value, text| push_bytes(value.data(), format, text))
            }
            ColumnReader::FixedLenByteArrayColumnReader(reader) => {
                batch.read(reader, |value, text| push_bytes(value.data(), format, text))
            }
            ColumnReader::Int96ColumnReader(_) => {
                Err(Error::input(before.file, "INT96 timestamps cannot be read"))
            }
        }
    }
}

struct Batch<'a> {
    before: Position<'a>,
    rows: usize,
    is_last: bool,
    present_level: i16,
    text: &'a mut String,
    ends: &'a mut Vec<usize>,
}

impl Batch<'_> {
    fn read<T: DataType>(
        &mut self,
        reader: &mut ColumnReaderImpl<T>,
        push: impl Fn(&T::T, &mut String) -> Result<(), String>,
    ) -> Result<()> {
        let mut values = Vec::with_capacity(self.rows);
        let mut levels = Vec::new();
        // Asking for one more row than there should be shows whether the column goes on.
        let wanted = self.rows + usize::from(self.is_last);
        let (read, _, _) =
            guarded(|| reader.read_records(wanted, Some(&mut levels), None, &mut values))
                .map_err(|error| Error::input(self.before.file, error))?;
        let mismatch = || {
            Error::input(
                self.before.file,
                "a column has more or fewer values than rows",
            )
        };
        if read != self.rows {
            return Err(mismatch());
        }
        let mut position = self.before;
        let mut values = values.iter();
        for row in 0..self.rows {
            position.row += 1;
            // Columns that cannot be null have no levels.
            if levels
                .get(row)
                .is_none_or(|&level| level == self.present_level)
            {
                let value = values.next().ok_or_else(mismatch)?;
                push(value, self.text).map_err(|reason| position.error(reason))?;
            }
            self.ends.push(self.text.len());
        }
        Ok(())
    }
}

fn push_integer(signed: i128, unsigned: i128, format: Format, text: &mut String) {
    match format {
        Format::Unsigned => text.push_str(&unsigned.to_string()),
        Format::Decimal { scale } => text.push_str(&decimal::format(signed, scale)),
        _ => text.push_str(&signed.to_string()),
    }
}

/// Rust prints floats as the shortest plain decimal that reads back as the same value.
fn push_display(value: &impl std::fmt::Display, text: &mut String) -> Result<(), String> {
    write!(text, "{value}").map_err(|error| error.to_string())
}

fn push_bytes(bytes: &[u8], format: Format, text: &mut String) -> Result<(), String> {
    if let Format::Decimal { scale } = format {
        let value = big_endian(bytes).ok_or("a decimal is stored in more than 16 bytes")?;
        text.push_str(&decimal::format(value, scale));
    } else {
        text.push_str(std::str::from_utf8(bytes).map_err(|_| "a cell is not UTF-8 text")?);
    }
    Ok(())
}

/// Reads a two's complement big-endian integer of up to 16 bytes.
fn big_endian(bytes: &[u8]) -> Option<i128> {
    let negative = bytes.first().is_some_and(|&first| first >= 0x80);
    let mut wide = [if negative { 0xff } else { 0 }; 16];
    let start = wide.len().checked_sub(bytes.len())?;
    wide[start..].copy_from_slice(bytes);
    Some(i128::from_be_bytes(wide))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn big_endian_keeps_the_sign() {
        assert_eq!(big_endian(&[0x01, 0x00]), Some(256));
        assert_eq!(big_endian(&[0xff]), Some(-1));
        assert_eq!(big_endian(&(-5_i128).to_be_bytes()), Some(-5));
        assert_eq!(big_endian(&[]), Some(0));
        assert_eq!(big_endian(&[0; 17]), None);
    }
}
