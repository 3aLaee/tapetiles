//! A bounded reader for the few Parquet header fields that must be checked before the Parquet
//! library sees them.
//!
//! The library sizes buffers from page headers and builds the schema tree by recursion. A crafted
//! file could use either to exhaust memory or the stack, and neither can be caught afterwards.

pub(crate) type Parsed<T> = Result<T, &'static str>;

pub(crate) const BOOLEAN_TRUE: u8 = 1;
pub(crate) const BOOLEAN_FALSE: u8 = 2;
pub(crate) const BYTE: u8 = 3;
pub(crate) const I16: u8 = 4;
pub(crate) const I32: u8 = 5;
pub(crate) const I64: u8 = 6;
const DOUBLE: u8 = 7;
pub(crate) const BINARY: u8 = 8;
pub(crate) const LIST: u8 = 9;
const SET: u8 = 10;
const MAP: u8 = 11;
pub(crate) const STRUCT: u8 = 12;
const UUID: u8 = 13;

pub(crate) const MAX_DEPTH: u8 = 16;

/// Reads the Thrift compact protocol from a slice.
pub(crate) struct Input<'a> {
    rest: &'a [u8],
}

impl<'a> Input<'a> {
    pub(crate) const fn new(bytes: &'a [u8]) -> Self {
        Self { rest: bytes }
    }

    pub(crate) fn byte(&mut self) -> Parsed<u8> {
        let (&first, rest) = self.rest.split_first().ok_or("ends too early")?;
        self.rest = rest;
        Ok(first)
    }

    pub(crate) fn take(&mut self, count: u64) -> Parsed<&'a [u8]> {
        let (taken, rest) = usize::try_from(count)
            .ok()
            .and_then(|count| self.rest.split_at_checked(count))
            .ok_or("ends too early")?;
        self.rest = rest;
        Ok(taken)
    }

    fn skip_bytes(&mut self, count: u64) -> Parsed<()> {
        self.take(count).map(drop)
    }

    pub(crate) fn varint(&mut self) -> Parsed<u64> {
        let mut value: u64 = 0;
        for shift in (0..64).step_by(7) {
            let byte = self.byte()?;
            let bits = u64::from(byte & 0x7f);
            if (bits << shift) >> shift != bits {
                break;
            }
            value |= bits << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err("has a number that is too large")
    }

    fn zigzag(&mut self) -> Parsed<i64> {
        let value = self.varint()?;
        Ok((value >> 1).cast_signed() ^ -(value & 1).cast_signed())
    }

    fn int(&mut self, kind: u8) -> Parsed<i64> {
        if kind != I32 {
            return Err("has a header field of the wrong type");
        }
        let value = self.zigzag()?;
        i32::try_from(value).map_err(|_| "has a number that is too large")?;
        Ok(value)
    }

    /// Reads a list header: the element type and the number of elements.
    pub(crate) fn list(&mut self) -> Parsed<(u8, u64)> {
        let header = self.byte()?;
        let count = match header >> 4 {
            15 => self.varint()?,
            short => u64::from(short),
        };
        // Every element takes at least one byte, so this also bounds the loop that reads them.
        if usize::try_from(count).is_ok_and(|count| count <= self.rest.len()) {
            Ok((header & 0x0f, count))
        } else {
            Err("has a header list longer than the header")
        }
    }

    fn skip_element(&mut self, kind: u8, depth: u8) -> Parsed<()> {
        match kind {
            BOOLEAN_TRUE | BOOLEAN_FALSE => self.skip_bytes(1),
            other => self.skip(other, depth),
        }
    }

    pub(crate) fn skip(&mut self, kind: u8, depth: u8) -> Parsed<()> {
        let deeper = depth
            .checked_sub(1)
            .ok_or("has a header nested too deeply")?;
        match kind {
            BOOLEAN_TRUE | BOOLEAN_FALSE => Ok(()),
            BYTE => self.skip_bytes(1),
            I16 | I32 | I64 => self.varint().map(drop),
            DOUBLE => self.skip_bytes(8),
            UUID => self.skip_bytes(16),
            BINARY => {
                let length = self.varint()?;
                self.skip_bytes(length)
            }
            LIST | SET => {
                let (element, count) = self.list()?;
                (0..count).try_for_each(|_| self.skip_element(element, deeper))
            }
            MAP => {
                let count = self.varint()?;
                if count == 0 {
                    return Ok(());
                }
                let kinds = self.byte()?;
                (0..count).try_for_each(|_| {
                    self.skip_element(kinds >> 4, deeper)?;
                    self.skip_element(kinds & 0x0f, deeper)
                })
            }
            STRUCT => self.fields(|input, _, kind| input.skip(kind, deeper)),
            _ => Err("has a header field of an unknown type"),
        }
    }

    /// Calls `visit` with the id and type of each field of a struct. `visit` must consume the value.
    pub(crate) fn fields(
        &mut self,
        mut visit: impl FnMut(&mut Self, i64, u8) -> Parsed<()>,
    ) -> Parsed<()> {
        let mut last = 0;
        loop {
            let header = self.byte()?;
            if header == 0 {
                return Ok(());
            }
            let id = match header >> 4 {
                0 => self.zigzag()?,
                delta => last + i64::from(delta),
            };
            // Two parsers could disagree about which of two repeated fields counts.
            if id <= last || id > i64::from(i16::MAX) {
                return Err("has repeated or unordered header fields");
            }
            last = id;
            visit(self, id, header & 0x0f)?;
        }
    }

    /// Calls `visit` with each field of each struct in a list.
    fn structs(&mut self, mut visit: impl FnMut(&mut Self, i64, u8) -> Parsed<()>) -> Parsed<()> {
        let (element, count) = self.list()?;
        expect_struct(element)?;
        (0..count).try_for_each(|_| self.fields(&mut visit))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PageKind {
    Data,
    Dictionary,
}

/// The parts of a Parquet page header that decide how much memory reading the page takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PageHeader {
    pub kind: PageKind,
    /// Size of the header itself.
    pub header_bytes: u64,
    pub compressed_bytes: u64,
    pub uncompressed_bytes: u64,
    pub values: u64,
    /// Code of the encoding in `parquet.thrift`.
    pub encoding: i64,
    pub is_compressed: bool,
}

pub(crate) fn page_header(bytes: &[u8]) -> Parsed<PageHeader> {
    const DATA: i64 = 0;
    const DICTIONARY: i64 = 2;
    const DATA_V2: i64 = 3;

    let mut input = Input::new(bytes);
    let (mut kind, mut uncompressed, mut compressed) = (None, None, None);
    let mut details = None;
    input.fields(|input, id, field| {
        match (id, kind) {
            (1, _) => kind = Some(input.int(field)?),
            (2, _) => uncompressed = Some(input.int(field)?),
            (3, _) => compressed = Some(input.int(field)?),
            (5, Some(DATA)) | (7, Some(DICTIONARY)) => details = Some(page_details(input, field)?),
            (8, Some(DATA_V2)) => details = Some(page_details_v2(input, field)?),
            _ => input.skip(field, MAX_DEPTH)?,
        }
        Ok(())
    })?;
    let size = |value: Option<i64>| {
        value
            .and_then(|value| u64::try_from(value).ok())
            .ok_or("has a page without a valid size")
    };
    let (values, encoding, is_compressed) = details.ok_or("has a page without a usable header")?;
    Ok(PageHeader {
        kind: if kind == Some(DICTIONARY) {
            PageKind::Dictionary
        } else {
            PageKind::Data
        },
        header_bytes: (bytes.len() - input.rest.len()) as u64,
        compressed_bytes: size(compressed)?,
        uncompressed_bytes: size(uncompressed)?,
        values: size(Some(values))?,
        encoding,
        is_compressed,
    })
}

/// Number of values, encoding and compression of a version 1 data page or a dictionary page.
fn page_details(input: &mut Input<'_>, kind: u8) -> Parsed<(i64, i64, bool)> {
    let (mut values, mut encoding) = (None, None);
    expect_struct(kind)?;
    input.fields(|input, id, field| {
        match id {
            1 => values = Some(input.int(field)?),
            2 => encoding = Some(input.int(field)?),
            _ => input.skip(field, MAX_DEPTH)?,
        }
        Ok(())
    })?;
    let (values, encoding) = values
        .zip(encoding)
        .ok_or("has an incomplete page header")?;
    Ok((values, encoding, true))
}

/// Number of values, encoding and compression of a version 2 data page.
fn page_details_v2(input: &mut Input<'_>, kind: u8) -> Parsed<(i64, i64, bool)> {
    let (mut values, mut encoding, mut is_compressed) = (None, None, true);
    expect_struct(kind)?;
    input.fields(|input, id, field| {
        match id {
            1 => values = Some(input.int(field)?),
            4 => encoding = Some(input.int(field)?),
            // Nulls and the sizes of both level lists. Required columns have none.
            2 | 5 | 6 => {
                if input.int(field)? != 0 {
                    return Err(
                        "has a page with nulls or levels, which required columns cannot have",
                    );
                }
            }
            7 => is_compressed = field == BOOLEAN_TRUE,
            _ => input.skip(field, MAX_DEPTH)?,
        }
        Ok(())
    })?;
    let (values, encoding) = values
        .zip(encoding)
        .ok_or("has an incomplete page header")?;
    Ok((values, encoding, is_compressed))
}

fn expect_struct(kind: u8) -> Parsed<()> {
    if kind == STRUCT {
        Ok(())
    } else {
        Err("has a header field of the wrong type")
    }
}

/// What the footer entry of a column chunk says about its column.
///
/// The Parquet library takes both from the schema instead and ignores them here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ChunkColumn<'a> {
    /// Code of the physical type in `parquet.thrift`.
    pub physical: i64,
    pub name: &'a [u8],
}

/// Lists the column chunks in a file's metadata, one row group after the other.
pub(crate) fn chunk_columns(metadata: &[u8]) -> Parsed<Vec<ChunkColumn<'_>>> {
    let mut chunks = Vec::new();
    Input::new(metadata).fields(|input, id, kind| match id {
        4 => input.structs(|input, id, kind| match id {
            1 => input.structs(|input, id, kind| match id {
                3 => {
                    chunks.push(chunk_column(input)?);
                    Ok(())
                }
                _ => input.skip(kind, MAX_DEPTH),
            }),
            _ => input.skip(kind, MAX_DEPTH),
        }),
        _ => input.skip(kind, MAX_DEPTH),
    })?;
    Ok(chunks)
}

fn chunk_column<'a>(input: &mut Input<'a>) -> Parsed<ChunkColumn<'a>> {
    let (mut physical, mut name) = (None, None);
    input.fields(|input, id, kind| {
        match id {
            1 => physical = Some(input.int(kind)?),
            3 => {
                let (_, parts) = input.list()?;
                if parts != 1 {
                    return Err("has nested columns");
                }
                let length = input.varint()?;
                name = Some(input.take(length)?);
            }
            _ => input.skip(kind, MAX_DEPTH)?,
        }
        Ok(())
    })?;
    physical
        .zip(name)
        .map(|(physical, name)| ChunkColumn { physical, name })
        .ok_or("has a column chunk without a type or name")
}

/// The parts of a schema element that give the schema its shape.
struct SchemaElement {
    has_type: bool,
    has_repetition: bool,
    children: i64,
}

/// Calls `visit` with each element of the schema in a file's metadata, parents before children.
fn schema_elements(
    metadata: &[u8],
    mut visit: impl FnMut(SchemaElement) -> Parsed<()>,
) -> Parsed<()> {
    Input::new(metadata).fields(|input, id, kind| {
        if id != 2 {
            return input.skip(kind, MAX_DEPTH);
        }
        if kind != LIST {
            return Err("has a header field of the wrong type");
        }
        let (element, count) = input.list()?;
        expect_struct(element)?;
        (0..count).try_for_each(|_| visit(schema_element(input)?))
    })
}

fn schema_element(input: &mut Input<'_>) -> Parsed<SchemaElement> {
    let mut element = SchemaElement {
        has_type: false,
        has_repetition: false,
        children: 0,
    };
    input.fields(|input, id, kind| {
        match id {
            1 => element.has_type = true,
            3 => element.has_repetition = true,
            5 => {
                element.children = input.int(kind)?;
                return Ok(());
            }
            _ => {}
        }
        input.skip(kind, MAX_DEPTH)
    })?;
    Ok(element)
}

/// Checks that a file's metadata declares a flat list of exactly `columns` columns.
pub(crate) fn check_flat_schema(metadata: &[u8], columns: usize) -> Result<(), String> {
    let mut elements = 0;
    schema_elements(metadata, |element| {
        elements += 1;
        let is_root = elements == 1;
        if is_root || (element.has_type && element.has_repetition && element.children == 0) {
            Ok(())
        } else {
            Err("has nested or incomplete columns")
        }
    })?;
    match elements {
        0 => Err("has no schema".into()),
        _ if elements - 1 == columns => Ok(()),
        _ => Err(format!("has {} columns instead of {columns}", elements - 1)),
    }
}

/// Checks that the schema of any Parquet file has at most 64 groups inside each other.
///
/// The Parquet library builds the schema by recursion without a limit, so a crafted file could
/// exhaust the stack, which cannot be caught. Call this before the library sees the file.
/// `metadata` is the footer without its length and the final `PAR1`.
///
/// # Errors
/// Fails if the schema is nested more deeply or cannot be read. The message continues a sentence
/// that starts with the file, such as "has a schema nested more than 64 levels deep".
pub fn check_schema_depth(metadata: &[u8]) -> Result<(), String> {
    const MAX_GROUPS: usize = 64;

    // Children still to come in each group that is open, from the root down.
    let mut open: Vec<i64> = Vec::new();
    schema_elements(metadata, |element| {
        if let Some(left) = open.last_mut() {
            *left -= 1;
        }
        if element.children > 0 {
            open.push(element.children);
        }
        if open.len() > MAX_GROUPS {
            return Err("has a schema nested more than 64 levels deep");
        }
        while open.last() == Some(&0) {
            open.pop();
        }
        Ok(())
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// type = DATA_PAGE, sizes 300 and 200, a skipped CRC, then 100 values encoded as 5.
    const DATA_PAGE: [u8; 18] = [
        0x15, 0x00, 0x15, 0xd8, 0x04, 0x15, 0x90, 0x03, 0x15, 0x01, 0x1c, 0x15, 0xc8, 0x01, 0x15,
        0x0a, 0x00, 0x00,
    ];

    #[test]
    fn reads_a_data_page_header() {
        assert_eq!(
            page_header(&DATA_PAGE),
            Ok(PageHeader {
                kind: PageKind::Data,
                header_bytes: 18,
                compressed_bytes: 200,
                uncompressed_bytes: 300,
                values: 100,
                encoding: 5,
                is_compressed: true,
            })
        );
    }

    #[test]
    fn every_cut_is_an_error() {
        for length in 0..DATA_PAGE.len() {
            assert!(page_header(&DATA_PAGE[..length]).is_err(), "{length} bytes");
        }
    }

    #[test]
    fn rejects_negative_sizes_and_repeated_fields() {
        let mut negative = DATA_PAGE;
        negative[3] = 0xd9;
        assert_eq!(
            page_header(&negative),
            Err("has a page without a valid size")
        );

        // The long form allows any id, here field 2 again.
        let repeated = [0x15, 0x00, 0x15, 0x02, 0x05, 0x04, 0x02];
        assert_eq!(
            page_header(&repeated),
            Err("has repeated or unordered header fields")
        );
    }

    #[test]
    fn deep_nesting_and_long_lists_stop_early() {
        let nested = [0x1c; 1_000];
        assert_eq!(
            check_flat_schema(&nested, 1),
            Err("has a header nested too deeply".into())
        );
        // Field 2 is a list of 2^32 structs.
        let long = [0x29, 0xfc, 0x80, 0x80, 0x80, 0x80, 0x10];
        assert_eq!(
            check_flat_schema(&long, 1),
            Err("has a header list longer than the header".into())
        );
    }

    /// Metadata whose schema has one element for each number of children.
    fn metadata(children: &[u8]) -> Vec<u8> {
        // Field 2, a list of structs whose length takes two bytes.
        let [high, low] = u16::try_from(children.len()).unwrap().to_be_bytes();
        let mut bytes = vec![0x29, 0xfc, low | 0x80, high << 1 | low >> 7];
        for &children in children {
            // Field 5, a zigzag number.
            bytes.extend([0x55, children * 2, 0x00]);
        }
        bytes.push(0x00);
        bytes
    }

    #[test]
    fn schemas_may_be_64_groups_deep() {
        let nested = |groups: usize| {
            let mut children = vec![1; groups];
            children.push(0);
            children
        };
        assert_eq!(check_schema_depth(&metadata(&nested(64))), Ok(()));
        let too_deep = Err("has a schema nested more than 64 levels deep".into());
        assert_eq!(check_schema_depth(&metadata(&nested(65))), too_deep);
        assert_eq!(check_schema_depth(&metadata(&nested(9_000))), too_deep);

        // A root with 50 groups, each of them holding a column. Only depth counts, not size.
        let mut wide = vec![50];
        wide.extend([1, 0].repeat(50));
        assert_eq!(check_schema_depth(&metadata(&wide)), Ok(()));
        // The root's first child is 63 groups deep. Its second child may be just as deep.
        let mut twice = vec![2];
        twice.extend([nested(63), nested(63)].concat());
        assert_eq!(check_schema_depth(&metadata(&twice)), Ok(()));
        twice.splice(twice.len() - 1.., [1, 0]);
        assert_eq!(check_schema_depth(&metadata(&twice)), too_deep);
    }

    #[test]
    fn varints_stop_at_64_bits() {
        let mut largest = [0xff; 10];
        largest[9] = 0x01;
        assert_eq!(Input::new(&largest).varint(), Ok(u64::MAX));
        largest[9] = 0x02;
        assert!(Input::new(&largest).varint().is_err());
        assert!(Input::new(&[0x80; 20]).varint().is_err());
    }
}
