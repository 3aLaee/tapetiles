use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use parquet::errors::ParquetError;
use parquet::file::properties::WriterPropertiesPtr;
use parquet::file::writer::SerializedFileWriter;
use parquet::schema::types::TypePtr;
use sha2::{Digest, Sha256};
use tapetiles_core::manifest::DataFile;

use crate::calendar::{Partition, day_of};
use crate::error::{Error, Result};
use crate::input::hex;
use crate::schema::{Column, Decimals, Row, parquet_schema, write_row_group, writer_properties};

/// How much one Parquet file may hold.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FileLimits {
    pub rows_per_group: usize,
    pub groups_per_file: usize,
}

/// Writes one table as a series of Parquet files, holding at most one row group in memory.
pub(crate) struct Table<R: Row> {
    root: PathBuf,
    /// Relative to `root`, with `/` separators as in the manifest.
    folder: String,
    columns: &'static [Column<R>],
    schema: TypePtr,
    properties: WriterPropertiesPtr,
    partition: Partition,
    limits: FileLimits,
    /// The row group being filled.
    rows: Vec<R>,
    /// Day of the last row. The partition can only change when this does.
    day: Option<i64>,
    partition_name: String,
    /// Files finished in the current partition.
    parts: usize,
    open: Option<OpenFile>,
    files: Vec<DataFile>,
}

struct OpenFile {
    path: PathBuf,
    writer: SerializedFileWriter<HashingFile>,
    groups: usize,
    rows: usize,
    first: i64,
    last: i64,
}

impl<R: Row> Table<R> {
    pub fn create(
        root: &Path,
        folder: String,
        columns: &'static [Column<R>],
        decimals: Decimals,
        partition: Partition,
        limits: FileLimits,
    ) -> Result<Self> {
        let path = root.join(&folder);
        fs::create_dir_all(&path).map_err(Error::io(&path))?;
        Ok(Self {
            root: root.to_owned(),
            columns,
            schema: parquet_schema(columns, decimals)
                .map_err(|error| Error::write(&path, error))?,
            properties: writer_properties(columns),
            partition,
            limits,
            rows: Vec::with_capacity(limits.rows_per_group),
            day: None,
            partition_name: String::new(),
            parts: 0,
            open: None,
            files: Vec::new(),
            folder,
        })
    }

    /// Adds the next row in time order.
    pub fn push(&mut self, row: R) -> Result<()> {
        let day = day_of(row.ts());
        if self.day != Some(day) {
            self.day = Some(day);
            let name = self.partition.name(day);
            if name != self.partition_name {
                self.end_partition()?;
                self.partition_name = name;
            }
        }
        self.rows.push(row);
        if self.rows.len() == self.limits.rows_per_group {
            self.write_rows()?;
        }
        Ok(())
    }

    /// Completes the last file and returns all of them in time order.
    pub fn finish(mut self) -> Result<Vec<DataFile>> {
        self.end_partition()?;
        Ok(self.files)
    }

    fn end_partition(&mut self) -> Result<()> {
        self.write_rows()?;
        if let Some(file) = self.open.take() {
            self.close(file)?;
        }
        self.parts = 0;
        Ok(())
    }

    /// Writes the buffered rows as one row group, and ends the file once it is full.
    fn write_rows(&mut self) -> Result<()> {
        let (Some(first), Some(last)) = (self.rows.first(), self.rows.last()) else {
            return Ok(());
        };
        let (first, last) = (first.ts(), last.ts());
        let mut file = match self.open.take() {
            Some(file) => file,
            None => self.open_file(first)?,
        };
        write_row_group(self.columns, &self.rows, &mut file.writer)
            .map_err(|error| Error::write(&file.path, error))?;
        file.groups += 1;
        file.rows += self.rows.len();
        file.last = last;
        self.rows.clear();
        if file.groups == self.limits.groups_per_file {
            self.close(file)
        } else {
            self.open = Some(file);
            Ok(())
        }
    }

    fn open_file(&self, first: i64) -> Result<OpenFile> {
        let name = format!("{}-{:03}.partial", self.partition_name, self.parts);
        let path = self.root.join(&self.folder).join(name);
        let output = HashingFile::create(&path).map_err(Error::io(&path))?;
        let writer =
            SerializedFileWriter::new(output, self.schema.clone(), self.properties.clone())
                .map_err(|error| Error::write(&path, error))?;
        Ok(OpenFile {
            path,
            writer,
            groups: 0,
            rows: 0,
            first,
            last: first,
        })
    }

    /// Finishes a file and gives it its final name, which contains its hash.
    fn close(&mut self, file: OpenFile) -> Result<()> {
        // Without indexes or bloom filters, everything after the last row group is footer.
        let data_bytes = file.writer.bytes_written() as u64;
        let (bytes, sha256) = file
            .writer
            .into_inner()
            .and_then(|output| output.finish().map_err(ParquetError::from))
            .map_err(|error| Error::write(&file.path, error))?;
        let name = format!(
            "{}-{:03}-{}.parquet",
            self.partition_name,
            self.parts,
            &sha256[..16]
        );
        let final_path = file.path.with_file_name(&name);
        fs::rename(&file.path, &final_path).map_err(Error::io(&final_path))?;
        self.files.push(DataFile {
            path: format!("{}/{name}", self.folder),
            sha256,
            rows: file.rows as u64,
            first: file.first,
            last: file.last,
            bytes,
            footer_bytes: bytes - data_bytes,
        });
        self.parts += 1;
        Ok(())
    }
}

/// A file that hashes and counts everything written to it.
struct HashingFile {
    file: File,
    hash: Sha256,
    bytes: u64,
}

impl HashingFile {
    fn create(path: &Path) -> io::Result<Self> {
        Ok(Self {
            file: File::create_new(path)?,
            hash: Sha256::new(),
            bytes: 0,
        })
    }

    /// Returns the size and SHA-256 once the data is safely on disk.
    fn finish(self) -> io::Result<(u64, String)> {
        self.file.sync_all()?;
        Ok((self.bytes, hex(&self.hash.finalize())))
    }
}

impl Write for HashingFile {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let written = self.file.write(buffer)?;
        self.hash.update(&buffer[..written]);
        self.bytes += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}
