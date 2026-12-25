//! Rows of comma-separated text, from plain or zipped files.

use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use csv::{ErrorKind, StringRecord};
use zip::ZipArchive;
use zip::result::ZipError;

use super::Position;
use crate::error::{Error, Result};

const BUFFER_BYTES: usize = 1 << 16;
/// Far more than any trade needs. Without a limit, a file without line breaks would be
/// collected in memory as a single row.
const MAX_ROW_BYTES: usize = 1 << 20;

/// Calls `each` for the CSV file at `path`, or for every file inside a `.zip`.
pub(super) fn for_each_csv(
    path: &Path,
    mut each: impl FnMut(&mut Rows<'_>) -> Result<()>,
) -> Result<()> {
    let file = path.display().to_string();
    let is = |extension: &str| {
        path.extension()
            .is_some_and(|found| found.eq_ignore_ascii_case(OsStr::new(extension)))
    };
    let open = || File::open(path).map_err(Error::io(path));
    if is("csv") {
        each(&mut Rows::new(&file, &mut open()?))
    } else if is("zip") {
        for_each_entry(&file, &open()?, each)
    } else {
        Err(Error::input(file, "is neither a .csv nor a .zip file"))
    }
}

fn for_each_entry(
    file: &str,
    input: &File,
    mut each: impl FnMut(&mut Rows<'_>) -> Result<()>,
) -> Result<()> {
    let failed = |error: ZipError| Error::input(file, error);
    let mut archive = ZipArchive::new(BufReader::new(input)).map_err(failed)?;
    // The crate keeps only the last of them.
    if archive.has_duplicate_names() {
        return Err(Error::input(file, "holds two files with the same name"));
    }
    if let Some(last) = archive.len().checked_sub(1) {
        let header = archive
            .by_index_raw(last)
            .map_err(failed)?
            .central_header_start();
        if has_uncounted_entries(input, header).map_err(|error| Error::input(file, error))? {
            return Err(Error::input(file, "holds more files than it says"));
        }
    }

    let mut found = false;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(failed)?;
        if entry.is_dir() && entry.size() == 0 {
            continue;
        }
        let name = entry.name().map_err(failed)?;
        let name = format!("{file}/{name}");
        // Skipping an unexpected file could silently leave out trades.
        if !name.to_ascii_lowercase().ends_with(".csv") {
            return Err(Error::input(
                name,
                "is not a .csv file, so the archive is not understood",
            ));
        }
        found = true;
        each(&mut Rows::new(&name, &mut entry))?;
    }
    if found {
        Ok(())
    } else {
        Err(Error::input(file, "holds no .csv file"))
    }
}

/// Whether an archive's directory goes on after the last entry that it counts.
///
/// The crate trusts the count, which some writers keep in 16 bits however many files they add.
fn has_uncounted_entries(mut input: &File, last_header: u64) -> io::Result<bool> {
    const SIGNATURE: [u8; 4] = *b"PK\x01\x02";
    let mut header = [0; 46];
    input.seek(SeekFrom::Start(last_header))?;
    input.read_exact(&mut header)?;
    // The name, the extra field and the comment follow the header, which holds their lengths.
    let rest: i64 = [28, 30, 32]
        .map(|at| i64::from(u16::from_le_bytes([header[at], header[at + 1]])))
        .iter()
        .sum();
    let mut next = [0; 4];
    input.seek(SeekFrom::Current(rest))?;
    input.read_exact(&mut next)?;
    Ok(next == SIGNATURE)
}

/// A cursor over the rows of one file. Every row must have as many cells as the first.
///
/// A cell may be quoted as a whole. The csv crate can do more, but it also repairs broken
/// quotes, which would turn `"1"5` into 15.
pub(super) struct Rows<'a> {
    file: &'a str,
    reader: csv::Reader<Limited<&'a mut dyn Read>>,
    record: StringRecord,
    /// Number of cells in the first row.
    width: usize,
    row: u64,
}

impl<'a> Rows<'a> {
    fn new(file: &'a str, input: &'a mut dyn Read) -> Self {
        let input = Limited {
            input,
            left: MAX_ROW_BYTES,
        };
        Self {
            file,
            reader: csv::ReaderBuilder::new()
                .has_headers(false)
                .quoting(false)
                .flexible(true)
                .buffer_capacity(BUFFER_BYTES)
                .from_reader(input),
            record: StringRecord::new(),
            width: 0,
            row: 0,
        }
    }

    /// Moves to the first row, which every file must have.
    pub fn first(&mut self) -> Result<()> {
        if self.advance()? {
            Ok(())
        } else {
            Err(Error::input(self.file, "is empty"))
        }
    }

    /// Moves to the next row. Returns false when there is none.
    pub fn advance(&mut self) -> Result<bool> {
        self.reader.get_mut().left = MAX_ROW_BYTES;
        self.row += 1;
        match self.reader.read_record(&mut self.record) {
            Ok(false) => Ok(false),
            Ok(true) => self.check_record().map(|()| true),
            Err(error) => Err(describe(&error)),
        }
        .map_err(|reason| self.position().error(reason))
    }

    fn check_record(&mut self) -> Result<(), String> {
        if let Some(index) = self.cells().position(|cell| cell.contains('"')) {
            return Err(format!(
                "column {} has a misplaced quote; quotes must enclose a whole cell, \
                 which cannot hold a comma, a quote or a line break",
                index + 1
            ));
        }
        let width = self.record.len();
        if self.row == 1 {
            self.width = width;
        }
        if width == self.width {
            Ok(())
        } else {
            Err(format!(
                "has {width} columns, but the first row has {}",
                self.width
            ))
        }
    }

    pub fn position(&self) -> Position<'a> {
        Position {
            file: self.file,
            row: self.row,
        }
    }

    /// The cells of the current row, without the quotes around them.
    pub fn cells(&self) -> impl Iterator<Item = &str> {
        self.record.iter().map(unquoted)
    }

    /// One cell of the current row. A column that does not exist is empty.
    pub fn cell(&self, index: usize) -> &str {
        self.record.get(index).map_or("", unquoted)
    }
}

fn unquoted(cell: &str) -> &str {
    cell.strip_prefix('"')
        .and_then(|cell| cell.strip_suffix('"'))
        .unwrap_or(cell)
}

/// The crate's own messages count records and lines in a way that would contradict [`Position`].
fn describe(error: &csv::Error) -> String {
    match error.kind() {
        ErrorKind::Utf8 { err, .. } => format!("column {} is not UTF-8 text", err.field() + 1),
        _ => error.to_string(),
    }
}

/// Stops reading once a single row has used up its allowance.
struct Limited<R> {
    input: R,
    left: usize,
}

impl<R: Read> Read for Limited<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.left == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "is longer than 1 MiB",
            ));
        }
        let allowed = buffer.len().min(self.left);
        let read = self.input.read(&mut buffer[..allowed])?;
        self.left -= read;
        Ok(read)
    }
}
