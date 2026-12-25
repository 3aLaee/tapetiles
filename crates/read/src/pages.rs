//! Decodes one column chunk, checking everything the Parquet library would take on trust.

use std::fs::File;
use std::panic::{self, AssertUnwindSafe};
use std::sync::Arc;
use std::vec;

use parquet::basic::Encoding;
use parquet::column::page::{Page, PageMetadata, PageReader};
use parquet::column::reader::ColumnReaderImpl;
use parquet::data_type::DataType;
use parquet::errors::{ParquetError, Result as ParquetResult};
use parquet::file::metadata::ColumnChunkMetaData;
use parquet::file::reader::{ChunkReader, SerializedPageReader};

use crate::schema::Column;
use crate::shape::PAGE_HEADER;
use crate::thrift::{self, Input, PageKind};

/// Page headers hold a few numbers and at most a pair of short statistics.
const MAX_PAGE_HEADER: u64 = 4_096;

/// A problem inside a file, before the file's name is attached.
#[derive(Debug)]
pub(crate) enum Fault {
    Parquet(ParquetError),
    Layout(String),
}

impl From<ParquetError> for Fault {
    fn from(error: ParquetError) -> Self {
        Self::Parquet(error)
    }
}

impl From<String> for Fault {
    fn from(reason: String) -> Self {
        Self::Layout(reason)
    }
}

impl From<&str> for Fault {
    fn from(reason: &str) -> Self {
        Self::Layout(reason.into())
    }
}

/// Runs library code on untrusted bytes, turning a panic into an error.
///
/// The checks in this crate cover every panic known in the library. This is the last line of
/// defence for the ones that are not known.
pub(crate) fn guarded<T>(decode: impl FnOnce() -> Result<T, Fault>) -> Result<T, Fault> {
    panic::catch_unwind(AssertUnwindSafe(decode))
        .unwrap_or_else(|_| Err("made the Parquet decoder panic".into()))
}

/// Largest page a chunk of `rows` rows can need, compressed or not.
///
/// The widest value takes 16 bytes. The rest is room for block headers, padding and the few bytes
/// that Snappy adds to data it cannot shrink.
const fn max_page_bytes(rows: usize) -> u64 {
    20 * rows as u64 + 65_536
}

/// Walks the page headers of a chunk and checks them against the layout.
///
/// The caller has checked that the chunk lies inside the file.
pub(crate) fn check_pages(
    file: &File,
    chunk: &ColumnChunkMetaData,
    column: Column,
    rows: usize,
) -> Result<(), Fault> {
    let (start, length) = chunk.byte_range();
    let end = start + length;
    let mut at = start;
    for expected in column.pages() {
        if at == end {
            return Err("has too few pages".into());
        }
        let length = usize::try_from((end - at).min(MAX_PAGE_HEADER)).unwrap_or(usize::MAX);
        let bytes = file.get_bytes(at, length)?;
        PAGE_HEADER.check(&bytes)?;
        let header = thrift::page_header(&bytes)?;
        if header.kind != expected.kind {
            return Err(match expected.kind {
                PageKind::Dictionary => "has no dictionary page".into(),
                PageKind::Data => "has a dictionary page where its data page belongs".into(),
            });
        }
        if !expected.codes.contains(&header.encoding) {
            return Err(format!(
                "uses encoding {} instead of {}",
                encoding_name(header.encoding),
                expected.encoding
            )
            .into());
        }
        match expected.kind {
            PageKind::Data if header.values != rows as u64 => {
                return Err(format!(
                    "must hold its {rows} rows in one data page, but the first page has {}",
                    header.values
                )
                .into());
            }
            PageKind::Dictionary if header.values > rows as u64 => {
                return Err("has more dictionary entries than rows".into());
            }
            _ => {}
        }
        let limit = max_page_bytes(rows);
        if header.compressed_bytes > limit || header.uncompressed_bytes > limit {
            return Err(format!("has a page too large for {rows} rows").into());
        }
        // Snappy data starts with its decompressed size. The library pads shorter data with
        // zeros instead of refusing it.
        let decompressed = if header.is_compressed {
            let mut page = Input::new(&bytes);
            page.take(header.header_bytes)?;
            page.varint()?
        } else {
            header.compressed_bytes
        };
        if decompressed != header.uncompressed_bytes {
            return Err("has a page of another size than its header says".into());
        }
        // The library starts at the dictionary page and ignores this offset. Others need it.
        if expected.kind == PageKind::Data && u64::try_from(chunk.data_page_offset()) != Ok(at) {
            return Err("has its data page at another place than the footer says".into());
        }
        at += header.header_bytes + header.compressed_bytes;
        if at > end {
            return Err("has a page that runs past its end".into());
        }
    }
    if at == end {
        Ok(())
    } else {
        Err("has data after its last page".into())
    }
}

fn encoding_name(code: i64) -> String {
    let encoding = match code {
        0 => Encoding::PLAIN,
        2 => Encoding::PLAIN_DICTIONARY,
        3 => Encoding::RLE,
        5 => Encoding::DELTA_BINARY_PACKED,
        6 => Encoding::DELTA_LENGTH_BYTE_ARRAY,
        7 => Encoding::DELTA_BYTE_ARRAY,
        8 => Encoding::RLE_DICTIONARY,
        9 => Encoding::BYTE_STREAM_SPLIT,
        _ => return code.to_string(),
    };
    encoding.to_string()
}

/// Reads a whole column chunk. The result holds exactly `rows` values.
pub(crate) fn read_column<T: DataType>(
    file: &Arc<File>,
    chunk: &ColumnChunkMetaData,
    column: Column,
    rows: usize,
) -> Result<Vec<T::T>, Fault> {
    check_pages(file, chunk, column, rows)?;
    guarded(|| {
        let pages = SerializedPageReader::new(Arc::clone(file), chunk, rows, None)?
            .collect::<ParquetResult<Vec<Page>>>()?;
        for page in &pages {
            check_values(page, rows)?;
        }
        let pages = CheckedPages(pages.into_iter());
        let mut reader = ColumnReaderImpl::<T>::new(chunk.column_descr_ptr(), Box::new(pages));
        let mut values = Vec::with_capacity(rows);
        reader.read_records(rows, None, None, &mut values)?;
        if values.len() == rows {
            Ok(values)
        } else {
            Err(format!("holds {} values instead of {rows}", values.len()).into())
        }
    })
}

/// Checks that a decompressed page holds all the bytes that its encoding promises.
///
/// The library accepts a page that ends early if only unused values are missing. Others do not.
fn check_values(page: &Page, rows: usize) -> Result<(), Fault> {
    if !page.is_data_page() {
        return Ok(());
    }
    let input = Input::new(page.buffer());
    match page.encoding() {
        Encoding::DELTA_BINARY_PACKED => check_delta_blocks(input, rows as u64),
        Encoding::RLE_DICTIONARY | Encoding::PLAIN_DICTIONARY => check_runs(input, rows as u64),
        _ => Ok(()),
    }
}

/// Walks the runs of dictionary indexes in a page.
fn check_runs(mut input: Input<'_>, rows: u64) -> Result<(), Fault> {
    let width = u64::from(input.byte()?);
    if width > 32 {
        return Err("has dictionary indexes wider than 32 bits".into());
    }
    let mut values: u64 = 0;
    while values < rows {
        let run = input.varint()?;
        let count = run >> 1;
        if run & 1 == 1 {
            // Groups of eight packed values. Eight values of n bits take n bytes.
            input.take(count.saturating_mul(width))?;
            values = values.saturating_add(count.saturating_mul(8));
        } else {
            // One repeated value.
            input.take(width.div_ceil(8))?;
            values = values.saturating_add(count);
        }
    }
    Ok(())
}

/// Walks the blocks of a delta-encoded page.
///
/// The library's decoder panics on a count of zero, on overlong numbers and on extreme block sizes.
fn check_delta_blocks(mut input: Input<'_>, rows: u64) -> Result<(), Fault> {
    const MAX_BLOCK: u64 = 65_536;

    let (block, miniblocks, values) = (input.varint()?, input.varint()?, input.varint()?);
    if values != rows {
        return Err(format!("holds {values} values instead of {rows}").into());
    }
    let miniblock = block.checked_div(miniblocks).unwrap_or(0);
    if !(32..=MAX_BLOCK).contains(&miniblock)
        || block > MAX_BLOCK
        || !miniblock.is_multiple_of(32)
        || miniblock * miniblocks != block
    {
        return Err("has an invalid delta block size".into());
    }
    let _first_value = input.varint()?;
    let mut left = values.saturating_sub(1);
    while left > 0 {
        let _smallest_delta = input.varint()?;
        for &width in input.take(miniblocks)? {
            if left == 0 {
                // Widths of miniblocks after the last value mean nothing.
                break;
            }
            if width > 64 {
                return Err("has a delta wider than 64 bits".into());
            }
            // The last miniblock is stored in full, even if only a part of it has values.
            input.take(u64::from(width) * miniblock / 8)?;
            left = left.saturating_sub(miniblock);
        }
    }
    Ok(())
}

/// Feeds pages that are already decompressed and checked to the column decoder.
struct CheckedPages(vec::IntoIter<Page>);

impl Iterator for CheckedPages {
    type Item = ParquetResult<Page>;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(Ok)
    }
}

impl PageReader for CheckedPages {
    fn get_next_page(&mut self) -> ParquetResult<Option<Page>> {
        Ok(self.0.next())
    }

    fn peek_next_page(&mut self) -> ParquetResult<Option<PageMetadata>> {
        // Only skipping rows needs this, and row groups are always read whole.
        Err(ParquetError::NYI("peeking at a page".into()))
    }

    fn skip_next_page(&mut self) -> ParquetResult<()> {
        self.0.next();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_miniblock_must_be_stored_in_full() {
        // Two values in a block of four miniblocks of 32 values. The first miniblock has deltas of
        // one bit, so it takes four bytes.
        let page = [0x80, 0x01, 4, 2, 0, 0, 1, 0, 0, 0, 0b1, 0, 0, 0];
        for length in 0..page.len() {
            assert!(check_delta_blocks(Input::new(&page[..length]), 2).is_err());
        }
        assert!(check_delta_blocks(Input::new(&page), 2).is_ok());
    }

    #[test]
    fn runs_of_indexes_must_be_stored_in_full() {
        // Indexes of 2 bits: 5 times the same one, then 2 groups of 8 packed ones.
        let page = [2, 5 << 1, 0b1, 2 << 1 | 1, 0, 0, 0, 0];
        for length in 0..page.len() {
            assert!(check_runs(Input::new(&page[..length]), 6).is_err());
        }
        assert!(check_runs(Input::new(&page), 21).is_ok());
        assert!(check_runs(Input::new(&page), 22).is_err());
    }
}
