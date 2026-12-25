//! One Parquet file of a dataset, checked against the layout before any row is read.

use std::fs::File;
use std::path::Path;
use std::sync::Arc;

use parquet::basic::Compression;
use parquet::data_type::{AsBytes, FixedLenByteArrayType, Int32Type, Int64Type};
use parquet::file::metadata::{ColumnChunkMetaData, ParquetMetaData, ParquetMetaDataReader};
use parquet::file::reader::ChunkReader;
use parquet::file::statistics::Statistics;
use tapetiles_core::manifest::DataFile;

use crate::error::Error;
use crate::pages::{Fault, check_pages, guarded, read_column};
use crate::schema::{Column, Found, Kind, Table};
use crate::shape::FOOTER;
use crate::thrift::{self, ChunkColumn};
use crate::time::format_utc;

const MAGIC: &[u8; 4] = b"PAR1";
/// The layout's limits on row groups keep real footers far below this.
const MAX_FOOTER_BYTES: u64 = 1 << 20;

/// A row group as described by the footer.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Group {
    /// Rows of the file that come before this group.
    pub offset: u64,
    pub rows: usize,
    pub first: i64,
    pub last: i64,
}

/// Decoded columns of one row group. Every vector holds exactly `Group::rows` values.
#[derive(Debug, Default)]
pub(crate) struct Columns {
    /// All 64-bit columns, in file order.
    pub int64: Vec<Vec<i64>>,
    pub side: Vec<i32>,
    pub notional: Vec<i128>,
}

#[derive(Debug)]
pub(crate) struct ParquetFile<'a> {
    name: &'a str,
    table: &'a Table,
    file: Arc<File>,
    metadata: ParquetMetaData,
    groups: Vec<Group>,
}

impl<'a> ParquetFile<'a> {
    /// Opens a file and checks its footer against the layout and its manifest entry.
    pub(crate) fn open(path: &Path, entry: &'a DataFile, table: &'a Table) -> Result<Self, Error> {
        let file = open_sized(path, entry)?;
        let (metadata, groups) = read_footer(&file, entry, table)
            .map_err(|fault| attach(&entry.path, || "the footer".into(), fault))?;
        Ok(Self {
            name: &entry.path,
            table,
            file: Arc::new(file),
            metadata,
            groups,
        })
    }

    pub(crate) fn groups(&self) -> &[Group] {
        &self.groups
    }

    /// Checks the page headers of every column chunk without decoding any page.
    pub(crate) fn check_pages(&self) -> Result<(), Error> {
        for (index, group) in self.groups.iter().enumerate() {
            for (chunk, column) in self.chunks(index) {
                check_pages(&self.file, chunk, column, group.rows)
                    .map_err(|fault| self.locate(index, column, fault))?;
            }
        }
        Ok(())
    }

    /// Decodes one row group.
    pub(crate) fn read_group(&self, index: usize) -> Result<Columns, Error> {
        let rows = self.groups[index].rows;
        let mut columns = Columns::default();
        for (chunk, column) in self.chunks(index) {
            self.read_chunk(chunk, column, rows, &mut columns)
                .map_err(|fault| self.locate(index, column, fault))?;
        }
        Ok(columns)
    }

    fn chunks(&self, group: usize) -> impl Iterator<Item = (&ColumnChunkMetaData, Column)> {
        let chunks = self.metadata.row_group(group).columns();
        chunks.iter().zip(self.table.columns.iter().copied())
    }

    fn read_chunk(
        &self,
        chunk: &ColumnChunkMetaData,
        column: Column,
        rows: usize,
        into: &mut Columns,
    ) -> Result<(), Fault> {
        match column.kind {
            Kind::Time | Kind::Decimal(_) | Kind::Count => {
                into.int64
                    .push(read_column::<Int64Type>(&self.file, chunk, column, rows)?);
            }
            Kind::Side => into.side = read_column::<Int32Type>(&self.file, chunk, column, rows)?,
            Kind::Notional(_) => {
                into.notional =
                    read_column::<FixedLenByteArrayType>(&self.file, chunk, column, rows)?
                        .iter()
                        .map(|value| value.as_bytes().try_into().map(i128::from_be_bytes))
                        .collect::<Result<_, _>>()
                        .map_err(|_| Fault::from("holds a value that is not 16 bytes long"))?;
            }
        }
        Ok(())
    }

    fn locate(&self, group: usize, column: Column, fault: Fault) -> Error {
        attach(
            self.name,
            || format!("column {} of row group {group}", column.name),
            fault,
        )
    }
}

fn attach(file: &str, what: impl FnOnce() -> String, fault: Fault) -> Error {
    match fault {
        Fault::Parquet(source) => Error::Parquet {
            file: file.into(),
            what: what(),
            source,
        },
        Fault::Layout(reason) => Error::Layout {
            file: file.into(),
            reason: format!("{} {reason}", what()),
        },
    }
}

/// Opens a listed file and checks its size.
pub(crate) fn open_sized(path: &Path, entry: &DataFile) -> Result<File, Error> {
    let io = |source| Error::Io {
        file: entry.path.clone(),
        source,
    };
    let file = File::open(path).map_err(io)?;
    let bytes = file.metadata().map_err(io)?.len();
    if bytes == entry.bytes {
        Ok(file)
    } else {
        Err(Error::Layout {
            file: entry.path.clone(),
            reason: format!("is {bytes} bytes but the manifest says {}", entry.bytes),
        })
    }
}

fn read_footer(
    file: &File,
    entry: &DataFile,
    table: &Table,
) -> Result<(ParquetMetaData, Vec<Group>), Fault> {
    let size = entry.footer_bytes;
    if size > MAX_FOOTER_BYTES {
        return Err(format!("is {size} bytes, more than any valid footer").into());
    }
    let data_end = entry
        .bytes
        .checked_sub(size)
        .ok_or("is larger than the file")?;
    let bytes = file.get_bytes(data_end, usize::try_from(size).unwrap_or(usize::MAX))?;
    let Some((metadata, &[a, b, c, d, ref magic @ ..])) = bytes.split_last_chunk::<8>() else {
        return Err("is too short".into());
    };
    if magic != MAGIC || *file.get_bytes(0, MAGIC.len())? != *MAGIC {
        return Err("has no Parquet marker".into());
    }
    let declared = u64::from(u32::from_le_bytes([a, b, c, d])) + 8;
    if declared != size {
        return Err(format!("is {declared} bytes but the manifest says {size}").into());
    }

    FOOTER.check(metadata)?;
    thrift::check_flat_schema(metadata, table.columns.len())?;
    let chunk_columns = thrift::chunk_columns(metadata)?;
    let metadata = guarded(|| Ok(ParquetMetaDataReader::decode_metadata(metadata)?))?;
    check_columns(&metadata, table)?;
    let groups = check_groups(&metadata, &chunk_columns, entry, table, data_end)?;
    Ok((metadata, groups))
}

fn check_columns(metadata: &ParquetMetaData, table: &Table) -> Result<(), Fault> {
    let found = metadata.file_metadata().schema_descr().columns();
    if found.len() != table.columns.len() {
        return Err("has the wrong number of columns".into());
    }
    match table
        .columns
        .iter()
        .zip(found)
        .find(|(column, found)| !column.matches(found))
    {
        None => Ok(()),
        Some((column, found)) => {
            Err(format!("has column {} where {column} belongs", Found(found)).into())
        }
    }
}

/// Checks the row groups against each other, the layout and the manifest entry.
fn check_groups(
    metadata: &ParquetMetaData,
    chunk_columns: &[ChunkColumn<'_>],
    entry: &DataFile,
    table: &Table,
    data_end: u64,
) -> Result<Vec<Group>, Fault> {
    let count = metadata.num_row_groups();
    if count > table.groups_per_file {
        return Err(format!(
            "has {count} row groups, more than the limit of {}",
            table.groups_per_file
        )
        .into());
    }
    let mut chunk_columns = chunk_columns.iter();
    let mut groups: Vec<Group> = Vec::with_capacity(count);
    let mut offset = 0;
    for (index, group) in metadata.row_groups().iter().enumerate() {
        let is_last = index + 1 == count;
        let rows = usize::try_from(group.num_rows())
            .ok()
            .filter(|&rows| {
                rows == table.rows_per_group
                    || (is_last && (1..table.rows_per_group).contains(&rows))
            })
            .ok_or_else(|| {
                format!(
                    "has {} rows in row group {index}; every group but the last must have {}",
                    group.num_rows(),
                    table.rows_per_group
                )
            })?;
        if group.columns().len() != table.columns.len() {
            return Err(format!("has a missing column in row group {index}").into());
        }
        for (chunk, column) in group.columns().iter().zip(&table.columns) {
            check_chunk(chunk, chunk_columns.next(), *column, rows, data_end).map_err(
                |reason| {
                    format!(
                        "describes column {} of row group {index}, which {reason}",
                        column.name
                    )
                },
            )?;
        }
        let (first, last) = group
            .columns()
            .first()
            .and_then(time_range)
            .ok_or_else(|| format!("has no ts statistics for row group {index}"))?;
        if first > last || groups.last().is_some_and(|previous| previous.last > first) {
            return Err(format!("has ts statistics out of order at row group {index}").into());
        }
        groups.push(Group {
            offset,
            rows,
            first,
            last,
        });
        offset += rows as u64;
    }
    let (Some(first), Some(last)) = (groups.first(), groups.last()) else {
        return Err("has no row groups".into());
    };
    if offset != entry.rows {
        return Err(format!("has {offset} rows but the manifest says {}", entry.rows).into());
    }
    for (what, found, listed) in [
        ("first", first.first, entry.first),
        ("last", last.last, entry.last),
    ] {
        if found != listed {
            return Err(format!(
                "puts the {what} ts at {} but the manifest says {}",
                format_utc(found),
                format_utc(listed)
            )
            .into());
        }
    }
    Ok(groups)
}

/// Checks one column chunk's footer entry, so that its byte range can be trusted.
fn check_chunk(
    chunk: &ColumnChunkMetaData,
    stored: Option<&ChunkColumn<'_>>,
    column: Column,
    rows: usize,
    data_end: u64,
) -> Result<(), &'static str> {
    let expected = ChunkColumn {
        physical: column.physical() as i64,
        name: column.name.as_bytes(),
    };
    if stored != Some(&expected) {
        return Err("is stored under another type or name");
    }
    if chunk.compression() != Compression::SNAPPY {
        return Err("is not compressed with Snappy");
    }
    if u64::try_from(chunk.num_values()) != Ok(rows as u64) {
        return Err("has a different number of values than rows");
    }
    let start = chunk
        .dictionary_page_offset()
        .unwrap_or_else(|| chunk.data_page_offset());
    let range = u64::try_from(start)
        .ok()
        .zip(u64::try_from(chunk.compressed_size()).ok())
        .and_then(|(start, length)| Some((start, start.checked_add(length)?)));
    if !range.is_some_and(|(start, end)| start >= MAGIC.len() as u64 && end <= data_end) {
        return Err("lies outside the file");
    }
    if chunk.file_path().is_some() {
        return Err("points to another file");
    }
    if chunk.column_index_offset().is_some()
        || chunk.offset_index_offset().is_some()
        || chunk.bloom_filter_offset().is_some()
    {
        return Err("has a page index or bloom filter");
    }
    if chunk.statistics().is_some() && column.kind != Kind::Time {
        return Err("has statistics, which only ts may have");
    }
    Ok(())
}

fn time_range(chunk: &ColumnChunkMetaData) -> Option<(i64, i64)> {
    match chunk.statistics() {
        Some(Statistics::Int64(range)) => Some((*range.min_opt()?, *range.max_opt()?)),
        _ => None,
    }
}
